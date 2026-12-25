//! What the script of a mission hears about without asking: who was selected,
//! hurt or killed, what stopped burning, who stands in whose way.
//! (Part of `App`.)

use super::*;
use oe_script::Value;
use std::collections::{BTreeMap, BTreeSet};

/// What the script was told last.
#[derive(Default)]
pub struct Known {
    selected: BTreeSet<u32>,
    menu: Option<String>,
    placing: Option<usize>,
    /// Whether they are hurt, and whether they are dead.
    persons: BTreeMap<u32, (bool, bool)>,
    burning: BTreeSet<u32>,
    burned: BTreeSet<u32>,
    /// Who is in whose way, or was reached by whom; seconds until it is told
    /// again.
    contacts: BTreeMap<(u32, u32), f32>,
    /// Orders of an officer the script did not allow.
    refused: BTreeSet<(u32, u32)>,
}

/// Who gives orders to whom, or comes into contact: told once a second.
const AGAIN: f32 = 1.0;

fn no(answer: Option<Value>) -> bool {
    matches!(answer, Some(Value::Bool(false) | Value::Int(0)))
}

impl App {
    /// Compare with the last step and tell the script what is new. The first
    /// time everything is taken as it is.
    pub(super) fn tell_news(&mut self, dt: f32) {
        let Some(run) = &mut self.run else { return };
        let old = run.known.take();
        let first = old.is_none();
        let mut old = old.unwrap_or_default();
        for left in old.contacts.values_mut() {
            *left -= dt;
        }
        old.contacts.retain(|_, left| *left > 0.0);
        let burning = |o: &&crate::fire::FireObject| self.fires.is_burning(o.id() as i64);
        let burned = |o: &&crate::fire::FireObject| self.fires.destroyed(o.id() as i64);
        let objects = &self.fires.objects;
        let new = Known {
            selected: self.selected_ids().into_iter().collect(),
            menu: self.hud.menu.clone(),
            placing: self.placing,
            persons: self
                .persons
                .iter()
                .map(|p| (p.id, (p.health.injured, p.health.dead())))
                .collect(),
            burning: objects.iter().filter(burning).map(|o| o.id()).collect(),
            burned: objects.iter().filter(burned).map(|o| o.id()).collect(),
            contacts: old.contacts,
            refused: old.refused,
        };
        let mut calls: Vec<(&str, Vec<Value>)> = Vec::new();
        if !first {
            for id in new.selected.difference(&old.selected) {
                calls.push(("OnUnitSelected", vec![self.handle(*id)]));
            }
            for id in old.burning.difference(&new.burning) {
                calls.push(("OnStopBurning", vec![self.handle(*id)]));
            }
            for id in new.burned.difference(&old.burned) {
                calls.push(("OnObjectFullburned", vec![self.handle(*id)]));
            }
            for (id, (hurt, dead)) in &new.persons {
                let Some(before) = old.persons.get(id) else {
                    continue;
                };
                if *hurt && !before.0 {
                    calls.push(("OnPersonInjured", vec![self.handle(*id)]));
                }
                if *dead && !before.1 {
                    calls.push(("OnPersonKilled", vec![self.handle(*id)]));
                }
            }
            if let Some(m) = new.menu.as_ref().filter(|_| new.menu != old.menu) {
                let m = m.to_lowercase();
                let groups = [("fire", 0), ("police", 1), ("ambulance", 2)];
                let group = groups.iter().find(|g| m.contains(g.0)).map_or(3, |g| g.1);
                calls.push(("OnVehicleBrowserOpened", vec![Value::Int(group)]));
            }
            if let Some(i) = new.placing.filter(|_| new.placing != old.placing) {
                let kind = self.unit_type(&self.catalog[i].prototype.clone());
                calls.push(("OnVehicleBrowserClicked", vec![Value::Int(kind)]));
            }
        }
        if let Some(run) = &mut self.run {
            run.known = Some(new);
        }
        for (what, args) in calls {
            self.mission_call(Vec3::ZERO, what, args);
        }
        self.tell_contacts();
        self.tell_helicopters();
    }

    /// The `VT_…` number of a prototype.
    fn unit_type(&self, prototype: &str) -> i64 {
        let data = self.vfs.as_ref().and_then(|v| v.read(prototype).ok());
        let proto = data.and_then(|d| oe_formats::e4p::Prototype::parse(&d).ok());
        proto.and_then(|p| p.int("TaskType")).map_or(0, i64::from)
    }

    /// Is it time to tell about these two (again)?
    fn is_news(&mut self, a: u32, b: u32) -> bool {
        let Some(known) = self.run.as_mut().and_then(|r| r.known.as_mut()) else {
            return false;
        };
        match known.contacts.entry((a, b)) {
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(AGAIN);
                true
            }
            _ => false,
        }
    }

    /// `OnCheckMoveCollision`: something that moves meets somebody or a
    /// vehicle. The script may say that it goes on regardless.
    fn tell_contacts(&mut self) {
        if !self.hears("OnCheckMoveCollision") {
            return;
        }
        let mut pairs = Vec::new();
        for v in self.vehicles.iter().filter(|v| v.is_moving() && !v.flies) {
            let ahead = V2::from_angle(v.heading);
            let meets = |at: V2, half: V2| {
                let d = at - v.position;
                let (along, side) = (d.dot(ahead), d.perp_dot(ahead).abs());
                along > 0.0
                    && along < v.half_length() + half.x + 80.0
                    && side < v.asset.size.y * 0.5 + half.y
            };
            for o in self.vehicles.iter().filter(|o| o.id != v.id && !o.hidden) {
                if meets(o.position, V2::new(o.half_length(), o.asset.size.y * 0.5)) {
                    pairs.push((v.id, o.id));
                }
            }
            for p in self.persons.iter().filter(|p| p.on_foot() && !p.hidden) {
                if meets(p.position, V2::splat(25.0)) {
                    pairs.push((v.id, p.id));
                }
            }
        }
        for id in self.moved_things() {
            let Some(t) = self.things.get(id as i64) else {
                continue;
            };
            let (low, high) = t.extent(&t.transform);
            let touches = |at: V2, r: f32| {
                (at + r).cmpge(low.truncate()).all() && (at - r).cmple(high.truncate()).all()
            };
            let on_foot = self.persons.iter().filter(|p| p.on_foot() && !p.hidden);
            pairs.extend(
                on_foot
                    .filter(|p| touches(p.position, 25.0))
                    .map(|p| (id, p.id)),
            );
            let cars = self.vehicles.iter().filter(|v| !v.hidden && !v.flies);
            pairs.extend(
                cars.filter(|v| touches(v.position, v.asset.size.y * 0.5))
                    .map(|v| (id, v.id)),
            );
        }
        for (a, b) in pairs {
            if !self.is_news(a, b) {
                continue;
            }
            let args = vec![self.handle(a), self.handle(b)];
            let answer = self.mission_call(Vec3::ZERO, "OnCheckMoveCollision", args);
            // MCC_IGNORE_…
            if answer.is_some_and(|v| [1, 3, 5].contains(&v.as_int())) {
                if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == a) {
                    v.passing = Some((b, AGAIN * 1.5));
                }
            }
        }
    }

    /// `OnHeliHasReachedFollowTarget`, for as long as it is there.
    fn tell_helicopters(&mut self) {
        if !self.hears("OnHeliHasReachedFollowTarget") {
            return;
        }
        let follows = self.vehicles.iter().filter_map(|v| {
            let to = self.place_of(v.follow?)?.w_axis.truncate().truncate();
            (to.distance(v.position) < 700.0).then_some((v.id, v.follow?))
        });
        for (v, t) in follows.collect::<Vec<_>>() {
            if self.is_news(v, t) {
                let args = vec![self.handle(v), self.handle(t)];
                self.mission_call(Vec3::ZERO, "OnHeliHasReachedFollowTarget", args);
            }
        }
    }

    /// An officer stops somebody (`OnHalt`) or sends a car another way
    /// (`OnRedirectVehicle`). True when the script does not want that.
    pub(super) fn refuses(&mut self, what: &str, officer: u32, other: u32) -> bool {
        if !self.hears(what) {
            return false;
        }
        let pair = (officer, other);
        if self.is_news(officer, other) {
            let args = vec![self.handle(officer), self.handle(other)];
            let no = no(self.mission_call(Vec3::ZERO, what, args));
            if let Some(known) = self.run.as_mut().and_then(|r| r.known.as_mut()) {
                match no {
                    true => known.refused.insert(pair),
                    false => known.refused.remove(&pair),
                };
            }
        }
        let known = self.run.as_ref().and_then(|r| r.known.as_ref());
        known.is_some_and(|k| k.refused.contains(&pair))
    }

    /// A blow or a shot that takes so much of a vehicle; an ordinary one has
    /// a thousand.
    pub(super) fn dent(&mut self, id: u32, power: f32) {
        let Some(v) = self.vehicles.iter_mut().find(|v| v.id == id) else {
            return;
        };
        let left = v.energy - power * units::MAX_ENERGY / 1000.0 / v.toughness;
        v.energy = left.max(0.0);
        if v.energy <= 0.0 && !v.wreck {
            v.stop();
            v.wreck = true;
            self.doomed.push(id);
        }
    }
}
