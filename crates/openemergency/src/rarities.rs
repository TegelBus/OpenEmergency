//! Events of free play that not every map is made for, and those of special
//! days. (Part of `App`.)

use super::foes::{Danger, Weapon};
use super::incidents::Incident;
use super::*;
use crate::events::EventDef;

const ZOMBIES: usize = 6;
/// Cars that stand still within this distance belong to the same jam.
const BUMPER: f32 = 1100.0;

/// The largest group of `all` with nobody further than `gap` from the next.
fn largest_group(all: &[V2], gap: f32) -> Vec<V2> {
    let mut left = all.to_vec();
    let mut best = Vec::new();
    while let Some(first) = left.pop() {
        let mut group = vec![first];
        let mut n = 0;
        while n < group.len() {
            let at = group[n];
            let (near, far) = left.iter().partition(|p| p.distance(at) < gap);
            left = far;
            group.extend::<Vec<V2>>(near);
            n += 1;
        }
        if group.len() > best.len() {
            best = group;
        }
    }
    best
}

impl App {
    /// Where something of `kind` can happen: what the map has for it, or
    /// else a shop, or else any house one can go into.
    pub(super) fn somewhere_like(&self, kind: &str) -> Vec<(u32, V2)> {
        for kind in [kind, "shop"] {
            let all = self.marked(kind);
            if !all.is_empty() {
                return all;
            }
        }
        let Some(world) = &self.world else {
            return Vec::new();
        };
        let houses = world.houses.iter();
        houses
            .filter_map(|h| {
                let door = h.entrance.filter(|e| e.ground)?;
                Some((h.object as u32 + crate::fire::OBJECT_ID_BASE, door.front))
            })
            .filter(|h| street::in_play(world, h.1) && self.in_quarter(h.1))
            .collect()
    }

    /// Somebody at a window upstairs, on a map that has nobody ready for it.
    pub(super) fn someone_upstairs(&mut self) -> Option<u32> {
        let world = self.world.clone()?;
        let windows: Vec<_> = world
            .houses
            .iter()
            .filter(|h| h.jump.is_some())
            .filter_map(|h| h.entrance.filter(|e| !e.ground))
            .filter(|e| self.in_quarter(e.front))
            .filter(|e| {
                let mut all = self.persons.iter().filter(|p| p.ledge.is_some());
                !all.any(|p| p.position.distance(e.front) < 300.0)
            })
            .collect();
        let e = self.any_of(&windows)?;
        let id = self.new_civilian(e.front)?;
        let p = self.person_mut(id)?;
        let out = e.front - e.back;
        p.stop();
        p.ambient = false;
        p.heading = out.y.atan2(out.x);
        // the event moves them half a metre out, over the sill
        p.position = e.door.truncate() - out.normalize_or_zero() * 25.0;
        p.ledge = Some((p.position, e.door.z));
        Some(id)
    }

    /// Where there are no rails somebody walks onto the road.
    pub(super) fn onto_the_road(&mut self, i: &mut Incident) -> Option<V2> {
        let world = self.world.clone()?;
        let (from, to) = (0..12).find_map(|_| {
            let at = self.random_place()?;
            let road = street::nearest_road(&world, at)?;
            let from = self.walkable_near(road, 900.0)?;
            let way = world.nav_person.find_path(from, road)?;
            let there = way.last().is_some_and(|e| e.distance(road) < 60.0);
            (there && street::in_play(&world, road)).then_some((from, road))
        })?;
        let id = self.new_civilian(from)?;
        self.despair(id);
        i.patients.push(id);
        self.person_mut(id)?.walk_to(&world, to);
        Some(to)
    }

    // ---- a saboteur ----

    pub(super) fn send_saboteur(&mut self, i: &mut Incident) -> Option<V2> {
        // where the player's vehicles are at work, if they are
        let at = match self.worth_sabotage(None) {
            Some((_, at)) => self.walkable_near(at, 2500.0),
            None => self.random_place(),
        }?;
        let id = self.new_adult(at)?;
        self.culprit(id, None, 0.9);
        i.culprits.push(id);
        i.wait = 5.0;
        Some(at)
    }

    /// One of the player's vehicles standing out there, the nearest to
    /// `from`.
    fn worth_sabotage(&self, from: Option<V2>) -> Option<(u32, V2)> {
        let far = |p: V2| from.map_or(0.0, |f| f.distance(p));
        let world = self.world.as_ref()?;
        self.vehicles
            .iter()
            .filter(|v| v.selectable && !v.wreck && !v.hidden && !v.leaving && !v.on_rails)
            .filter(|v| !v.flies && !v.is_moving() && v.speed < 1.0)
            .filter(|v| v.garage.is_none_or(|g| g.0.distance(v.position) > 1200.0))
            .filter(|v| street::in_play(world, v.position))
            .min_by(|a, b| far(a.position).total_cmp(&far(b.position)))
            .map(|v| (v.id, v.position))
    }

    /// Looks for a vehicle, works on it for a while, and some time later it
    /// blows up; unless the police has the saboteur by then.
    pub(super) fn sabotage(&mut self, e: &EventDef, i: &mut Incident) {
        let Some(&id) = i.culprits.first() else {
            return;
        };
        let Some(p) = self.persons.iter().find(|p| p.id == id) else {
            return;
        };
        if p.arrested_by.is_some() || p.is_down() || !p.on_foot() {
            i.car = None;
            i.step = 0;
            return;
        }
        if p.held > 0.0 || !p.actions.is_idle() {
            return;
        }
        let (at, moving) = (p.position, p.is_moving());
        i.at = at.to_array();
        let place = |app: &App, id: u32| {
            let v = app.vehicles.iter().find(|v| v.id == id && !v.wreck)?;
            Some((v.position, v.half_length()))
        };
        match i.step {
            // on the way to one
            0 => {
                if i.wait > 0.0 {
                    self.stroll(id);
                    return;
                }
                let Some((car, _)) = self.worth_sabotage(Some(at)) else {
                    self.stroll(id);
                    return;
                };
                let Some((to, half)) = place(self, car) else {
                    return;
                };
                if to.distance(at) < half + 160.0 {
                    let d = to - at;
                    if let Some(p) = self.person_mut(id) {
                        p.stop();
                        p.heading = d.y.atan2(d.x);
                        p.busy_anim = Some("useobjmidloop");
                    }
                    i.car = Some(car);
                    i.wait = e.number("saboteurtime", 15.0);
                    i.step = 1;
                } else if !moving {
                    if let (Some(world), Some(p)) = (self.world.clone(), self.person_mut(id)) {
                        p.walk_to(&world, to);
                    }
                }
            }
            // at work
            1 => {
                let here = i.car.and_then(|c| place(self, c));
                if here.is_none_or(|(to, half)| to.distance(at) > half + 260.0) {
                    // driven away under their hands
                    i.car = None;
                    i.wait = 3.0;
                    i.step = 0;
                } else if i.wait <= 0.0 {
                    let fuse = e.number("averagetimetillexplode", 90.0);
                    i.wait = fuse * (0.5 + self.random());
                    i.step = 2;
                } else {
                    return;
                }
                if let Some(p) = self.person_mut(id) {
                    p.busy_anim = None;
                }
            }
            // and away from it
            _ => {
                self.stroll(id);
                if i.wait > 0.0 {
                    return;
                }
                if let Some((at, _)) = i.car.take().and_then(|c| {
                    let there = place(self, c);
                    self.dent(c, f32::MAX);
                    there
                }) {
                    self.blast(i, at, 500.0, 0);
                    self.toast("One of your vehicles was sabotaged!");
                }
                i.wait = e.number("waittime", 30.0);
                i.step = 0;
            }
        }
    }

    // ---- a traffic jam ----

    /// Cars that stand still in one long row: how many, and where.
    fn jam(&self) -> (usize, V2) {
        let cars = self
            .vehicles
            .iter()
            .filter(|v| v.ambient && !v.wreck && !v.hidden && v.waiting > 6.0);
        let all: Vec<V2> = cars.map(|v| v.position).collect();
        let group = largest_group(&all, BUMPER);
        let sum = group.iter().fold(V2::ZERO, |a, b| a + *b);
        (group.len(), sum / group.len().max(1) as f32)
    }

    pub(super) fn notice_jam(&mut self, e: &EventDef, i: &mut Incident) -> Option<V2> {
        let (cars, at) = self.jam();
        if cars < e.number("numcarsstart", 20.0) as usize {
            return None;
        }
        i.going = true;
        i.wait = e.number("countdowntime", 300.0);
        Some(at)
    }

    pub(super) fn traffic_jam(&mut self, e: &EventDef, i: &mut Incident) {
        let (cars, at) = self.jam();
        if cars <= e.number("numcarsfinish", 10.0) as usize {
            i.going = false;
        } else if i.wait <= 0.0 {
            i.going = false;
            i.lost = true;
        } else {
            i.at = at.to_array();
        }
    }

    // ---- special days ----

    pub(super) fn light_fireworks(&mut self, e: &EventDef, i: &mut Incident) -> Option<V2> {
        i.going = true;
        i.wait = 0.0;
        i.step = e.number("duration", 90.0) as u32;
        self.random_place()
    }

    pub(super) fn fireworks(&mut self, i: &mut Incident) {
        if i.age > i.step as f32 {
            i.going = false;
            return;
        }
        if i.wait > 0.0 {
            return;
        }
        i.wait = 0.4 + 1.4 * self.random();
        let Some(world) = self.world.clone() else {
            return;
        };
        // where the player looks, and elsewhere where nobody sees it
        let turn = V2::from_angle(self.random() * std::f32::consts::TAU);
        let at = self.camera.target.truncate() + turn * (3000.0 * self.random().sqrt());
        // they still rise some ten metres
        let up = 200.0 + 900.0 * self.random();
        let at = at.extend(world.map.height_at(at.x, at.y) + up);
        let n = 1 + (self.random() * 4.99) as u32;
        self.effect_at(&format!("firework0{n}"), at);
        self.sound_at("mod:Audio/FX/misc/fireworks01.wav", at);
    }

    /// They come out of the ground somewhere, all together.
    pub(super) fn raise_zombies(&mut self, i: &mut Incident) -> Option<V2> {
        let at = self.random_place()?;
        let files = self.vfs.as_ref()?.files();
        let all: Vec<String> = files
            .into_keys()
            .filter(|k| k.starts_with("prototypes/persons/") && k.ends_with(".e4p"))
            .filter(|k| k.contains("zombie"))
            .map(str::to_string)
            .collect();
        for _ in 0..ZOMBIES {
            let Some(spot) = self.walkable_near(at, 700.0) else {
                continue;
            };
            let id = self.new_adult(spot)?;
            if let Some(asset) = self.any_of(&all).and_then(|p| self.person_asset(&p)) {
                self.person_mut(id)?.asset = asset;
            }
            self.culprit(id, Some(Danger::new(Weapon::Fists, true, 2500.0)), 1.1);
            i.culprits.push(id);
        }
        i.wait = 4.0;
        (!i.culprits.is_empty()).then_some(at)
    }

    pub(super) fn zombies(&mut self, i: &mut Incident) {
        for id in i.culprits.clone() {
            self.stroll(id);
            self.victims_of(id, i);
            // the dead are in no hurry, until somebody is within reach
            let me = self.persons.iter().find(|p| p.id == id);
            let prey = me.and_then(|p| Some((p.position, p.aim.target?)));
            let close = prey.is_some_and(|(at, t)| {
                let t = self.persons.iter().find(|p| p.id == t);
                t.is_some_and(|t| t.position.distance(at) < 900.0)
            });
            if let Some(p) = self.person_mut(id) {
                p.running &= close;
            }
        }
        if i.wait > 0.0 {
            return;
        }
        i.wait = 6.0 + 6.0 * self.random();
        let all = i.culprits.clone();
        let one = self.any_of(&all);
        if let Some(p) = one.and_then(|id| self.persons.iter().find(|p| p.id == id)) {
            let at = p.center();
            self.sound_at("mod:Audio/FX/misc/zombie_walking.wav", at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jam_is_one_row() {
        let row = (0..12).map(|n| V2::new(n as f32 * 600.0, 0.0));
        let others = (0..5).map(|n| V2::new(n as f32 * 5000.0, 90_000.0));
        let all: Vec<V2> = others.chain(row).collect();
        assert_eq!(largest_group(&all, 1100.0).len(), 12);
        assert!(largest_group(&[], 1100.0).is_empty());
    }
}
