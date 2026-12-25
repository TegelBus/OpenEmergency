//! Things only a few scripts ask for: handing a suspect in, examining a
//! victim, clearing a house, throwing, jumping. (Part of `App`.)

use super::foes::Weapon;
use super::*;
use oe_script::Value;

/// How long an investigator looks at a victim.
const EXAMINE: f32 = 5.0;

impl App {
    /// Whoever this officer brought along goes into the building: the
    /// suspect to a cell, the patient to a bed.
    pub(super) fn put_in_base(&mut self, by: u32) {
        let with = |p: &Person| {
            !p.dog
                && p.in_vehicle.is_none()
                && (p.arrested_by == Some(by) || p.carried_by == Some(by))
        };
        let (mut saved, mut arrested) = (0, 0);
        let mut gone = Vec::new();
        for p in self.persons.iter().filter(|p| with(p)) {
            if p.health.injured && !p.health.dead() {
                saved += 1;
            } else if p.arrested_by.is_some() {
                arrested += 1;
            }
            gone.push(p.id);
        }
        for id in &gone {
            self.mission_left(*id);
        }
        self.handed_in(saved, arrested);
        self.persons.retain(|p| !gone.contains(&p.id));
    }

    /// A vehicle of the map never leaves it. Once it is back where it stands
    /// and the crew is gone, so are those it brought along; unless the
    /// scripts of the mod do something with them first.
    pub(super) fn back_in_the_garage(&mut self, dt: f32) {
        if !self.freeplay || self.in_mission() {
            return;
        }
        let mut back = Vec::new();
        for v in &mut self.vehicles {
            let Some((place, time)) = &mut v.garage else {
                continue;
            };
            let there = v.position.distance(*place) < 1500.0 && v.path.is_empty();
            let mut inside = self.persons.iter().filter(|p| p.in_vehicle == Some(v.id));
            if !there || !v.actions.is_idle() || !inside.all(|p| p.patient) {
                *time = 0.0;
                continue;
            }
            *time += dt;
            if *time > 6.0 {
                *time = 0.0;
                back.push(v.id);
            }
        }
        if back.is_empty() {
            return;
        }
        self.deliver(&back);
        self.persons
            .retain(|p| !p.in_vehicle.is_some_and(|v| back.contains(&v)));
    }

    /// An investigator looks at a dead body; false when done.
    pub(super) fn examine(&mut self, pi: usize, victim: u32) -> bool {
        let me = self.persons[pi].position;
        let there = self.persons.iter().find(|p| p.id == victim);
        let near = there
            .filter(|p| p.position.distance(me) < 250.0)
            .map(|p| p.position);
        let p = &mut self.persons[pi];
        let Some(at) = near else {
            p.busy_anim = None;
            return false;
        };
        p.heading = (at - me).y.atan2((at - me).x);
        if p.actions.elapsed < EXAMINE {
            p.busy_anim = Some("treatinjured1");
            return true;
        }
        p.busy_anim = None;
        if let Some(v) = self.person_mut(victim) {
            v.victim = false;
        }
        self.used(victim as i64);
        false
    }

    /// Everybody who can walk gets out of this house; without one, away
    /// from the caller.
    pub(super) fn evacuate(&mut self, from: V2, house: i64) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let object = house - crate::fire::OBJECT_ID_BASE as i64;
        let h = world.houses.iter().position(|h| h.object as i64 == object);
        for i in 0..self.persons.len() {
            let p = &self.persons[i];
            if p.role != 1 || !p.on_foot() || p.is_down() || p.arrested_by.is_some() {
                continue;
            }
            match h {
                Some(h) if p.house.is_some_and(|x| x.0 == h) => {
                    self.persons[i].unseen = false;
                    self.persons[i].busy_anim = None;
                    self.leave_house(i, &world);
                }
                None if p.house.is_none() && p.position.distance(from) < 1500.0 => {
                    let away = (p.position - from).normalize_or(V2::X) * 2500.0;
                    let to = world.nav_person.near_road(p.position + away);
                    let p = &mut self.persons[i];
                    p.walk_to(&world, to);
                    p.running = true;
                }
                _ => {}
            }
        }
    }

    /// Off a railing or a ship, into the water.
    pub(super) fn jump_in(&mut self, pi: usize, to: V2) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let wet = world.map.water_at(to.x, to.y);
        let z = wet.unwrap_or_else(|| world.map.height_at(to.x, to.y));
        let p = &mut self.persons[pi];
        let from = p.transform.w_axis.truncate();
        p.stop();
        p.outdoors();
        p.ambient = false;
        p.busy_anim = Some("jump");
        p.jump = Some(helpers::Jump {
            from,
            to: to.extend(z),
            time: 0.0,
        });
    }

    /// Throw a stone or a bottle of petrol; false when it is gone.
    pub(super) fn hurl(&mut self, pi: usize, at: V2, weapon: Weapon) -> bool {
        let p = &mut self.persons[pi];
        let to = at - p.position;
        p.heading = to.y.atan2(to.x);
        p.busy_anim = Some(weapon.animation());
        if p.actions.elapsed < 1.0 {
            return true;
        }
        p.busy_anim = None;
        let from = p.center();
        self.sound_at(weapon.sound(0), from);
        if weapon == Weapon::Molotov {
            self.throw_molotov(at);
        }
        let p = &mut self.persons[pi];
        if std::mem::take(&mut p.actions.reports) {
            // in the original the stone is an object too
            let stone = self.handle(self.persons[pi].id);
            let z = self
                .world
                .as_ref()
                .map_or(0.0, |w| w.map.height_at(at.x, at.y));
            let place = [at.x, at.y, z].map(|n| Value::Float(n as f64));
            let mut args = vec![stone.clone(), stone];
            args.extend(place);
            args.push(Value::Float(1.0));
            self.mission_call(at.extend(z), "OnContact", args);
        }
        false
    }
}
