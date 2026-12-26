//! Orders beyond the everyday ones: weapons, crowds and traffic, towing,
//! helicopters, and what scripts report as events. (Part of `App`.)

use super::*;
use glam::Mat4;

/// How high helicopters fly.
const FLIGHT_HEIGHT: f32 = 700.0;
const CLIMB: f32 = 260.0;
/// Range of the officers' weapons.
const SHOT_RANGE: f32 = 1600.0;

/// An event a script announced (`Game::ShowEvent`).
pub struct ScriptEvent {
    pub id: i64,
    pub text: String,
    /// Saves from before this was kept do not know it.
    pub at: Option<V2>,
}

/// How far a water cannon reaches people.
const CROWD_RANGE: f32 = 1000.0;

impl App {
    /// Flying vehicles: climb, go straight there, land when told to.
    pub(super) fn fly(&mut self, dt: f32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        // where each helicopter stands or goes to
        let taken: Vec<V2> = self
            .vehicles
            .iter()
            .map(|v| match (v.flies, v.flight) {
                (true, Some((to, _))) => to,
                (true, None) => v.position,
                _ => V2::splat(f32::MAX / 4.0),
            })
            .collect();
        // who lies there, and what stands there: how much room each needs
        let mut below: Vec<(V2, f32)> = Vec::new();
        if self.vehicles.iter().any(|v| v.flight.is_some()) {
            let lying = self.persons.iter().filter(|p| p.is_down() && p.on_foot());
            below.extend(lying.map(|p| (p.position, 60.0)));
            let cars = self.vehicles.iter();
            let cars = cars.filter(|v| !v.flies && !v.hidden && !v.is_moving());
            below.extend(cars.map(|v| (v.position, v.half_length())));
        }
        for i in 0..self.vehicles.len() {
            if !self.vehicles[i].flies || self.vehicles[i].raid.is_some() {
                continue;
            }
            // somebody hangs on the rope: keep still
            if self.vehicles[i].rope.is_some() {
                self.vehicles[i].speed = 0.0;
                continue;
            }
            // following somebody
            if let Some(t) = self.vehicles[i].follow {
                // whoever gets into a car is followed in there
                let person = self.persons.iter().find(|p| p.id == t);
                let t = person.and_then(|p| p.in_vehicle).unwrap_or(t);
                let at = person
                    .filter(|p| p.in_vehicle.is_none())
                    .map(|p| p.position)
                    .or_else(|| self.vehicles.iter().find(|v| v.id == t).map(|v| v.position));
                match at {
                    Some(at) => self.vehicles[i].flight = Some((at, false)),
                    None => self.vehicles[i].follow = None,
                }
            }
            let v = &mut self.vehicles[i];
            if let Some((to, land)) = v.flight {
                // not in the water, on a roof, on somebody or on a car
                let to = match land && !v.leaving {
                    true => {
                        // and not on top of each other
                        let half = v.half_length() + 40.0;
                        let clear = |p: V2| {
                            taken[..i].iter().all(|o| o.distance(p) > 480.0)
                                && below.iter().all(|(at, r)| at.distance(p) > half + r)
                        };
                        // flat and empty all around, not over a fence
                        let open = |p: &V2| {
                            let r = v.half_length() * 0.7;
                            (0..8).all(|k| {
                                let q =
                                    *p + V2::from_angle(k as f32 * std::f32::consts::FRAC_PI_4) * r;
                                world.nav_person.is_free(q)
                                    && world.map.water_at(q.x, q.y).is_none()
                            })
                        };
                        let around = |k: i32| {
                            let ring = 150.0 * (1 + k / 16) as f32;
                            to + V2::from_angle(k as f32 * std::f32::consts::FRAC_PI_8) * ring
                        };
                        let there = world.nav.nearest_free(to).filter(|p| clear(*p));
                        let near = || {
                            let all = (0..192).map(around).filter(|p| world.nav.is_free(*p));
                            all.filter(|p| clear(*p)).find(open)
                        };
                        let any = || {
                            let all = (0..192).map(around);
                            let all = all.filter_map(|p| world.nav.nearest_free(p));
                            all.into_iter().find(|p| clear(*p))
                        };
                        there.or_else(near).or_else(any).unwrap_or(to)
                    }
                    false => to,
                };
                // it stays with the place it has found
                v.flight = Some((to, land));
                let d = to - v.position;
                let dist = d.length();
                let high = v.altitude > FLIGHT_HEIGHT * 0.6;
                if dist > 60.0 {
                    v.altitude = (v.altitude + CLIMB * dt).min(FLIGHT_HEIGHT);
                    if high {
                        let turn = wrap(d.y.atan2(d.x) - v.heading);
                        v.heading += turn.clamp(-1.4 * dt, 1.4 * dt);
                        let want = (v.max_speed * 1.6)
                            .min(dist * 0.9 + 40.0)
                            .min(v.max_speed * 1.6 * (1.2 - turn.abs()).max(0.1));
                        v.speed += (want - v.speed).clamp(-500.0 * dt, 350.0 * dt);
                        // sideways drift is fine for a helicopter
                        v.position += d / dist * v.speed.min(dist / dt.max(1e-3)) * dt;
                    }
                } else {
                    v.speed = 0.0;
                    if land && !v.leaving {
                        v.altitude = (v.altitude - CLIMB * dt).max(0.0);
                    }
                    if !land || v.altitude <= 0.0 || v.leaving {
                        v.flight = None;
                    }
                }
            }
            v.update_transform(&world.map);
        }
    }

    /// Take `target` on the back of vehicle `vi`; false when done.
    pub(super) fn load_up(&mut self, vi: usize, target: u32) -> bool {
        if self.vehicles[vi].actions.elapsed < 3.0 {
            return true;
        }
        let (id, at, reach) = {
            let v = &self.vehicles[vi];
            (v.id, v.position, v.half_length() + 700.0)
        };
        if self.vehicles[vi].bucket.is_some() {
            return self.drive_onto(vi, target);
        }
        if self.vehicles[vi].boat_transporter() {
            self.take_boat(vi, target);
            return false;
        }
        let busy = self.load_on(id).is_some();
        let heading = self.vehicles[vi].heading;
        if let Some(t) = self.things.get(target as i64) {
            if !busy && t.center().truncate().distance(at) < reach + t.radius() {
                // along the truck, whatever way it lay there
                let lay = Mat4::from_rotation_z(-heading) * t.turn();
                let wide = |deg: i32| {
                    let m = Mat4::from_rotation_z((deg as f32).to_radians()) * lay;
                    let (low, high) = t.extent(&m);
                    (high.y - low.y, m)
                };
                let turned = (0..18)
                    .flat_map(|n| [n * 5, -n * 5])
                    .map(wide)
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map_or(lay, |w| w.1);
                self.things.take(target as i64, id, turned);
            }
            return false;
        }
        if let Some(t) = self
            .vehicles
            .iter_mut()
            .find(|t| t.id == target && t.id != id)
        {
            if !busy && t.position.distance(at) < reach + t.half_length() {
                t.stop();
                t.loaded_on = Some(id);
            }
        }
        false
    }

    /// Put the load down at `at`, or behind the truck.
    pub(super) fn unload_load(&mut self, vi: usize, at: Option<V2>) {
        let Some(world) = self.world.clone() else {
            return;
        };
        if self.vehicles[vi].dozer_transporter() {
            self.unload_dozer(vi);
            return;
        }
        self.put_down(vi, at);
        let v = &self.vehicles[vi];
        let (id, heading) = (v.id, v.heading);
        let behind = v.position - V2::from_angle(heading) * (v.asset.size.x + 120.0);
        let spot = at
            .filter(|p| p.distance(v.position) < 1500.0)
            .unwrap_or(behind);
        for t in self.vehicles.iter_mut().filter(|t| t.loaded_on == Some(id)) {
            t.loaded_on = None;
            t.position = spot;
            t.update_transform(&world.map);
        }
    }

    /// An officer shoots at `target`; false when it is over.
    pub(super) fn shoot(&mut self, pi: usize, target: u32) -> bool {
        let me = self.persons[pi].position;
        let rifle = self.holds(pi, "EQUIP_RIFLE");
        let at = self
            .persons
            .iter()
            .find(|p| p.id == target && p.on_foot() && !p.is_down())
            .map(|p| p.position)
            .or_else(|| {
                let v = self.vehicles.iter().find(|v| v.id == target)?;
                (!v.wreck).then_some(v.position)
            })
            .or_else(|| {
                let t = self.things.get(target as i64).filter(|t| !t.gone)?;
                Some(t.center().truncate())
            });
        let dummy = self.holds(pi, "EQUIP_DUMMYRIFLE");
        let p = &mut self.persons[pi];
        let gangster = p.role == 3;
        // a little more than what they walk up to
        let range = p.aim.range.map_or(SHOT_RANGE, |r| r * 1.1);
        let Some(at) = at.filter(|a| a.distance(me) < range) else {
            p.busy_anim = None;
            p.aim.target = None;
            return false;
        };
        p.heading = (at - me).y.atan2((at - me).x);
        p.busy_anim = Some(if dummy {
            "idle"
        } else if rifle {
            "shootrifle"
        } else {
            "pistolshoot"
        });
        if p.actions.elapsed < 1.0 {
            return true;
        }
        let (id, from) = (p.id, p.center());
        if dummy {
            self.dummy_shoots(pi, target);
        } else {
            self.sound_at(foes::Weapon::Gun.sound(0), from);
        }
        if gangster {
            return self.fire_on(pi, target);
        }
        self.persons[pi].busy_anim = None;
        self.has_hit(id, target);
        if let Some(t) = self.persons.iter_mut().find(|p| p.id == target) {
            t.stop();
            t.ambient = false;
            // stopped, and in need of a doctor
            t.health.injure(600.0);
        } else if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == target) {
            // flat tyres
            v.stop();
            v.wreck = true;
            v.energy = v.energy.min(units::MAX_ENERGY * 0.4);
        }
        false
    }

    /// Gangsters go on shooting until their target is down, and don't always
    /// hit it.
    fn fire_on(&mut self, pi: usize, target: u32) -> bool {
        let n = self.incident_rng.next_u32() % 5;
        let p = &mut self.persons[pi];
        p.aim.target = Some(target);
        p.actions.elapsed = 1.0 - p.aim.every.unwrap_or(2.0);
        let (id, power) = (p.id, p.aim.power.unwrap_or(100.0));
        let house = |p: &Person| p.house.map(|h| h.0);
        let mine = house(&self.persons[pi]);
        let mut all = self.persons.iter();
        let behind = all.any(|t| t.id == target && house(t).is_some() && house(t) != mine);
        // the walls of a house stop it too
        if n < 2 || behind {
            return true;
        }
        self.has_hit(id, target);
        let down = match self.persons.iter_mut().find(|p| p.id == target) {
            Some(t) => {
                let vest = t.resists(super::fear::SHOT);
                if t.health.hurt((power - vest).max(0.0)) {
                    t.stop();
                    t.ambient = false;
                    t.busy_anim = None;
                }
                t.is_down()
            }
            None => {
                self.dent(target, power);
                let v = self.vehicles.iter().find(|v| v.id == target);
                v.is_none_or(|v| v.wreck)
            }
        };
        if down {
            self.persons[pi].busy_anim = None;
            self.persons[pi].aim.target = None;
        }
        !down
    }

    /// Closer to somebody or something, until a shot can hit it.
    pub(super) fn close_in(&mut self, pi: usize, target: u32) -> bool {
        let Some(world) = self.world.clone() else {
            return false;
        };
        let at = self
            .place_of(target)
            .map(|m| m.w_axis.truncate().truncate());
        let p = &mut self.persons[pi];
        let range = p.aim.range.unwrap_or(1100.0) * 0.9;
        let Some(at) = at.filter(|a| a.distance(p.position) > range) else {
            p.stop();
            return false;
        };
        let lost = p.path.last().is_none_or(|e| e.distance(at) > range * 0.5);
        if lost || !p.is_moving() {
            // no way there
            if !lost && p.actions.elapsed > 1.0 {
                return false;
            }
            p.walk_to(&world, at);
            p.running = true;
        }
        true
    }

    /// Wet something near a fire; false when it is wet through.
    pub(super) fn cool(&mut self, pi: usize, target: i64, dt: f32) -> bool {
        let p = &self.persons[pi];
        let (pid, me) = (p.id, p.position);
        let hands = p
            .transform
            .transform_point3(Vec3::new(30.0, 0.0, p.asset.height * 0.55));
        let near = self
            .fires
            .object(target)
            .filter(|o| o.center.truncate().distance(me) < o.radius + 900.0)
            .map(|o| o.center);
        // a vehicle that smokes gets better by itself then, see `smoulder`
        let hot = self.vehicles.iter().find(|v| {
            v.id as i64 == target
                && v.smoke.is_some_and(|s| s.on)
                && v.position.distance(me) < v.half_length() + 900.0
        });
        let hot = hot.map(|v| v.center());
        let going = !self.persons[pi].is_moving() && near.or(hot).is_some();
        let going = going && (hot.is_some() || self.fires.cool(target, 20.0, dt));
        let near = near.or(hot);
        let Some(to) = near.filter(|_| going) else {
            self.persons[pi].busy_anim = None;
            self.fires.stop_spray(pid);
            return false;
        };
        let p = &mut self.persons[pi];
        p.heading = (to - hands).y.atan2((to - hands).x);
        p.busy_anim = Some("usehose");
        if let Some(vfs) = self.vfs.clone() {
            self.fires.spray(&vfs, pid, hands, to, "waterjet01");
        }
        true
    }

    /// A flash grenade: everybody near it is stunned for a while.
    pub(super) fn throw_flash(&mut self, pi: usize, at: V2) -> bool {
        let p = &mut self.persons[pi];
        p.busy_anim = Some("throwgrenade01");
        if p.actions.elapsed < 1.0 {
            return true;
        }
        p.busy_anim = None;
        p.equipment = 0;
        if let (Some(world), Some(vfs)) = (self.world.clone(), self.vfs.clone()) {
            let z = world.map.height_at(at.x, at.y);
            self.fires
                .effect(&vfs, "explosioncar01", Vec3::new(at.x, at.y, z + 20.0));
        }
        for p in &mut self.persons {
            if p.role != 2 && p.on_foot() && p.position.distance(at) < 350.0 {
                p.stop();
                p.held = 12.0;
                p.pause = 12.0;
            }
        }
        false
    }

    /// Talking takes time; then the other one gives up or calms down.
    pub(super) fn negotiate(&mut self, pi: usize, target: u32) -> bool {
        let me = self.persons[pi].position;
        let done = self.persons[pi].actions.elapsed > 6.0;
        if self
            .street
            .incidents
            .iter()
            .any(|i| i.object == Some(target))
        {
            // with whoever is in that house
            if done {
                self.talk_to_house(target);
            }
            self.persons[pi].busy_anim = (!done).then_some("talkmegaphone");
            return !done;
        }
        let Some(t) = self
            .persons
            .iter_mut()
            .find(|p| p.id == target && p.on_foot() && !p.is_down())
            .filter(|t| t.position.distance(me) < 1500.0)
        else {
            self.persons[pi].busy_anim = None;
            return false;
        };
        let at = t.position;
        t.stop();
        t.held = if done { 60.0 } else { 1.0 };
        t.pause = t.held;
        if done {
            t.script.behaviour = if t.role == 3 { 5 } else { 0 };
        }
        let p = &mut self.persons[pi];
        p.heading = (at - me).y.atan2((at - me).x);
        p.busy_anim = (!done).then_some("talkmegaphone");
        !done
    }

    /// Water cannons fight what burns around them by themselves.
    pub(super) fn water_cannons(&mut self, dt: f32) {
        for i in 0..self.vehicles.len() {
            let v = &self.vehicles[i];
            if !v.cannon || v.is_moving() {
                continue;
            }
            let id = v.id;
            let from = v.transform.transform_point3(Vec3::new(0.0, 0.0, 260.0));
            let burning = self
                .fires
                .objects
                .iter()
                .map(|o| (o.id() as i64, o.center.distance(from) - o.radius))
                .filter(|o| o.1 < script_host::CANNON_RANGE && self.fires.is_burning(o.0))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let hit = burning.is_some_and(|(t, _)| {
                self.fires
                    .extinguish(t, from, script_host::CANNON_RANGE, 40.0, dt)
            });
            let to = burning.and_then(|(t, _)| self.fires.nearest_fire(t, from));
            // without a fire it drives a crowd apart
            let at = from.truncate();
            let crowd = self.persons.iter().filter(|p| {
                let there = p.on_foot() && !p.is_down() && !p.hidden && p.house.is_none();
                there && [1, 3].contains(&p.role) && !p.selectable && p.arrested_by.is_none()
            });
            let crowd = crowd.map(|p| (p.id, p.center(), p.position.distance(at)));
            let crowd = crowd.filter(|p| p.2 < CROWD_RANGE);
            let wet = crowd.min_by(|a, b| a.2.total_cmp(&b.2)).filter(|_| !hit);
            if let Some((who, _, _)) = wet {
                self.drench(who, at);
            }
            match (self.vfs.clone(), to.filter(|_| hit).or(wet.map(|w| w.1))) {
                (Some(vfs), Some(to)) => self.fires.spray(&vfs, id, from, to, "waterjet01"),
                _ => self.fires.stop_spray(id),
            }
        }
    }

    /// Send passers-by around the officer away to `to`.
    pub(super) fn send_people(&mut self, pi: usize, radius: f32, to: V2) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let me = self.persons[pi].position;
        let mut n = 0;
        for p in &mut self.persons {
            if p.role != 1 || !p.on_foot() || p.is_down() || p.arrested_by.is_some() {
                continue;
            }
            if p.selectable || p.position.distance(me) > radius {
                continue;
            }
            // not all on the same spot
            let a = n as f32 * 2.4;
            let spot = to + V2::from_angle(a) * (40.0 + 18.0 * n as f32);
            p.on_route = false;
            p.walk_to(&world, spot);
            p.running = false;
            p.pause = 25.0;
            n += 1;
        }
    }

    /// Traffic near the officer turns around, for as long as the order lasts:
    /// what comes up to them, and what stands still around them.
    pub(super) fn redirect(&mut self, pi: usize) -> bool {
        const NEAR: f32 = 450.0;
        const QUEUE: f32 = 800.0;
        let (officer, me) = (self.persons[pi].id, self.persons[pi].position);
        let mut nearest: Option<(f32, V2)> = None;
        let mut in_the_way = false;
        for i in 0..self.vehicles.len() {
            let v = &self.vehicles[i];
            let to = me - v.position;
            let far = to.length();
            let coming = to.dot(V2::from_angle(v.heading)) > 0.0 && far < NEAR;
            let stands = v.waiting > 1.0 && v.is_moving() && far < QUEUE;
            if v.selectable || v.sent_back > 0.0 || !(coming || stands) {
                continue;
            }
            if self.refuses("OnRedirectVehicle", officer, v.id) || !self.vehicles[i].ambient {
                continue;
            }
            let v = &mut self.vehicles[i];
            // further away it drives on until it can turn, so that it does
            // not stand in the middle of a crossing
            if far < NEAR {
                v.held_up = 0.5;
            }
            v.turn_round = true;
            in_the_way |= v.waiting > 3.0 && far < 350.0;
            if nearest.is_none_or(|n| far < n.0) {
                nearest = Some((far, v.position));
            }
        }
        if in_the_way {
            self.step_off_the_road(pi);
        }
        self.signal(pi, "sendvehicle", nearest.map(|n| n.1));
        true
    }

    /// Cars stop for the officer.
    pub(super) fn halt_vehicles(&mut self, pi: usize, radius: f32) -> bool {
        let (officer, me) = (self.persons[pi].id, self.persons[pi].position);
        let mut nearest: Option<(f32, V2)> = None;
        for i in 0..self.vehicles.len() {
            let v = &self.vehicles[i];
            let near = !v.selectable && v.position.distance(me) < radius + v.half_length();
            if near && !self.refuses("OnHalt", officer, v.id) {
                let v = &mut self.vehicles[i];
                if v.ambient || v.stolen {
                    v.held_up = 0.5;
                    let far = v.position.distance(me);
                    if nearest.is_none_or(|n| far < n.0) {
                        nearest = Some((far, v.position));
                    }
                }
            }
        }
        self.signal(pi, "stopvehicle", nearest.map(|n| n.1));
        true
    }

    /// The gesture of an officer, towards who it is meant for.
    fn signal(&mut self, pi: usize, gesture: &'static str, to: Option<V2>) {
        let p = &mut self.persons[pi];
        if p.is_moving() {
            p.busy_anim = None;
            return;
        }
        if let Some(d) = to.map(|to| to - p.position) {
            p.heading = d.y.atan2(d.x);
        }
        p.busy_anim = Some(gesture);
    }

    /// Bystanders go out of the way of a vehicle of the player that comes
    /// their way, or that stands where they are.
    pub(super) fn make_way(&mut self) {
        /// How close they let it come, and how far they go at least, cm.
        const NEAR: f32 = 30.0;
        const ROOM: f32 = 60.0;
        let Some(world) = self.world.clone() else {
            return;
        };
        let nav = &world.nav_person;
        let patients = |id: u32| {
            let mut all = self.street.incidents.iter();
            all.any(|i| i.patients.contains(&id))
        };
        let mut go = Vec::new();
        for (pi, p) in self.persons.iter().enumerate() {
            let stands = p.role == 1
                && !p.selectable
                && p.on_foot()
                && !p.is_moving()
                && !p.is_down()
                && !p.victim
                && !p.flies()
                && p.house.is_none()
                && p.trapped_in.is_none()
                && p.arrested_by.is_none()
                && p.jump.is_none()
                && p.busy_anim.is_none()
                && p.held <= 0.0
                && p.actions.is_idle();
            if !stands {
                continue;
            }
            let at = p.position;
            let ours = || self.vehicles.iter().filter(|v| v.selectable);
            if !ours().any(|v| v.comes_by(at, NEAR)) || patients(p.id) {
                continue;
            }
            let ring = |r: i32| {
                let turn = std::f32::consts::TAU / 16.0;
                (0..16).map(move |a| V2::from_angle(a as f32 * turn) * r as f32 * 40.0)
            };
            let good = |q: &V2| nav.is_free(*q) && !ours().any(|v| v.comes_by(*q, ROOM));
            if let Some(to) = (1..=12).flat_map(ring).map(|d| at + d).find(good) {
                go.push((pi, to));
            }
        }
        for (pi, to) in go {
            let p = &mut self.persons[pi];
            p.path = vec![p.position, to];
            p.next = 1;
            p.running = true;
        }
    }

    /// Somebody who stands where cars have to turn makes room for them.
    fn step_off_the_road(&mut self, pi: usize) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let p = &mut self.persons[pi];
        if p.is_moving() || !world.nav.is_road(p.position) {
            return;
        }
        let ring = |r: i32| {
            let r = r as f32 * 50.0;
            (0..16).map(move |a| V2::from_angle(a as f32 * std::f32::consts::TAU / 16.0) * r)
        };
        let from = p.position;
        let aside = |q: &V2| !world.nav.is_road(*q) && world.nav_person.is_free(*q);
        let to = (1..=14).flat_map(ring).map(|d| from + d).find(aside);
        if let Some(to) = to {
            p.walk_to(&world, to);
        }
    }

    pub(super) fn show_event(&mut self, id: i64, text: String, at: V2) {
        self.toast(text.clone());
        self.incident_marker = Some((at, self.sim_time));
        self.script_events.push(ScriptEvent {
            id,
            text,
            at: Some(at),
        });
    }

    pub(super) fn finish_event(&mut self, id: i64, good: bool, points: i64) {
        let Some(i) = self.script_events.iter().position(|e| e.id == id) else {
            return;
        };
        let e = self.script_events.remove(i);
        if good {
            self.street.score += points;
        }
        self.toast(format!(
            "{}: {}",
            e.text,
            if good { "solved" } else { "failed" }
        ));
    }

    /// The mission's goals, top left.
    pub(super) fn objectives_list(&mut self, ui: &mut egui::Ui, rect: Rect) {
        // title, whether it is done, and where it is
        let shown = self.objectives.iter().filter(|o| !o.0.is_empty());
        let shown = shown.map(|(text, done)| {
            let told = self.script_events.iter().find(|e| e.text == *text);
            (text.clone(), *done, told.and_then(|e| e.at))
        });
        let events = self.street.incidents.iter().filter_map(|i| {
            let e = self.street.params.any_event(&i.tag)?;
            Some((
                self.event_title(&e.title),
                false,
                Some(V2::from_array(i.at)),
            ))
        });
        let shown: Vec<_> = shown.chain(events).collect();
        if shown.is_empty() && !self.state.lesson.on {
            return;
        }
        let open = shown.iter().filter(|o| !o.1).count();
        self.goals_button(ui, rect, open);
        if self.state.lesson.goals_hidden {
            return;
        }
        if self.hud_top(rect) > 0.0 {
            self.goal_cards(ui, rect, &shown);
            return;
        }
        let painter = ui.painter();
        let mut y = rect.top() + 56.0;
        for (text, done, _) in &shown {
            let color = if *done {
                Color32::from_rgb(120, 220, 130)
            } else {
                Color32::WHITE
            };
            let mark = if *done { "[x]" } else { "[ ]" };
            let galley = painter.layout(
                format!("{mark} {}", self.text(text)),
                FontId::proportional(14.0),
                color,
                360.0,
            );
            let size = galley.size();
            let r = Rect::from_min_size(
                egui::pos2(rect.left() + 14.0, y),
                size + Vec2::new(16.0, 8.0),
            );
            painter.rect_filled(r, 5.0, PANEL);
            painter.galley(r.min + Vec2::new(8.0, 4.0), galley, color);
            y += r.height() + 4.0;
        }
    }

    /// The goals in the modern look; a click looks at the place.
    fn goal_cards(&mut self, ui: &mut egui::Ui, rect: Rect, shown: &[(String, bool, Option<V2>)]) {
        use crate::hud::theme;
        let k = crate::app::hud_modern::scale(rect.size());
        let mut y = rect.top() + self.hud_top(rect) + 14.0;
        // the rest does not fit above the buttons
        let most = rect.bottom() - self.hud_height(rect) * 1.9;
        for (text, done, at) in shown {
            let color = if *done { theme::MUTED } else { theme::TEXT };
            let edge = match done {
                true => Color32::from_rgb(90, 200, 120),
                false => Color32::from_rgb(255, 176, 60),
            };
            let font = FontId::proportional((13.0 * k).max(11.0));
            let galley = ui.painter().layout(self.text(text), font, color, 250.0 * k);
            let size = galley.size() + Vec2::new(50.0, 20.0) * k;
            let r = Rect::from_min_size(egui::pos2(rect.left() + 14.0 * k, y), size);
            if r.bottom() > most {
                break;
            }
            let id = ui.scope_id().with(("goal", y as i32));
            let hit = ui.interact(r, id, egui::Sense::click());
            let fill = match hit.hovered() && at.is_some() {
                true => theme::TILE_HOVER,
                false => theme::PANEL,
            };
            let p = ui.painter();
            p.rect_filled(r, 7.0 * k, fill);
            let side = Rect::from_min_size(r.min, Vec2::new(4.0 * k, r.height()));
            p.rect_filled(side.shrink2(Vec2::new(0.0, 6.0 * k)), 2.0, edge);
            let mark = egui::pos2(r.left() + 22.0 * k, r.center().y);
            let line = Stroke::new(2.0 * k, edge);
            if *done {
                let of = |x: f32, y: f32| mark + Vec2::new(x, y) * k;
                p.add(egui::Shape::line(
                    vec![of(-6.0, 0.0), of(-1.5, 5.0), of(6.0, -5.0)],
                    line,
                ));
            } else {
                p.circle_stroke(mark, 5.5 * k, line);
            }
            p.galley(r.min + Vec2::new(38.0, 10.0) * k, galley, color);
            if let Some(at) = at.filter(|_| hit.on_hover_text("Look there").clicked()) {
                self.camera.target.x = at.x;
                self.camera.target.y = at.y;
            }
            y += r.height() + 6.0 * k;
        }
    }
}

fn wrap(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}
