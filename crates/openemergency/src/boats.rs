//! On and in the water: boats and their transporters, landing stages, divers
//! and people who are drowning. (Part of `App`.)

use super::*;
use oe_assets::world::LandingStage;
use oe_assets::Mover;

/// How far a boat may lie from its landing stage, cm.
const MOORED: f32 = 600.0;
/// How far one reaches out of the boat for somebody in the water.
const REACH: f32 = 450.0;

/// Where person number `n` gets out of the boat: on the landing stage, or
/// for divers also into the water where one can dive.
pub(super) fn ashore(
    boat: &Vehicle,
    n: usize,
    person: &Person,
    world: &WorldAsset,
) -> Option<(V2, f32)> {
    let to = |spot: V2| {
        let d = spot - boat.position;
        (spot, d.y.atan2(d.x))
    };
    if let Some(s) = stage_at(boat, world) {
        let spots = persons::formation(s.shore, 9, 45.0);
        let free = |p: &V2| world.nav_person.is_free(*p) && world.nav_person.line_free(s.shore, *p);
        let free: Vec<V2> = spots.into_iter().filter(free).collect();
        let spot = free.get(n % free.len().max(1)).copied();
        return Some(to(spot.unwrap_or(s.shore)));
    }
    if !person.is_diver() {
        return None;
    }
    let side = if n.is_multiple_of(2) { 1.0 } else { -1.0 };
    let out = V2::from_angle(boat.heading).perp() * side * (boat.asset.size.y * 0.5 + 60.0);
    [boat.position + out, boat.position - out]
        .into_iter()
        .find(|p| world.can_dive(*p))
        .map(to)
}

fn stage_at<'a>(boat: &Vehicle, world: &'a WorldAsset) -> Option<&'a LandingStage> {
    let far = |s: &&LandingStage| s.water.distance(boat.position);
    world
        .stages
        .iter()
        .filter(|s| far(s) < MOORED)
        .min_by(|a, b| far(a).total_cmp(&far(b)))
}

impl App {
    /// The game's (or mod's) motor boat.
    fn motor_boat(&mut self) -> Option<(UnitEntry, Arc<VehicleAsset>)> {
        let kind = self.consts.as_mut()?.get("VT_FIREFIGHTERS_FMB");
        // most are hidden from the menu: look at those first
        let mut units = self.catalog.clone();
        units.sort_by_key(|u| !u.hidden);
        units.into_iter().find_map(|u| {
            let a = self.vehicle_asset(&u.prototype).ok()?;
            (a.mover == Mover::Boat && Some(a.task_type as i64) == kind).then_some((u, a))
        })
    }

    /// The transporter lets its boat into the water.
    pub(super) fn launch_boat(&mut self, vi: usize, stage: usize) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let v = &self.vehicles[vi];
        let Some(s) = world.stages.get(stage) else {
            return;
        };
        if v.boat_gone
            || !v.boat_transporter()
            || s.road.is_none_or(|r| r.distance(v.position) > 1000.0)
        {
            return;
        }
        let Some((unit, asset)) = self.motor_boat() else {
            self.toast("This mod has no boat");
            return;
        };
        let away = s.water - s.shore;
        let heading = away.perp().y.atan2(away.perp().x);
        let mut boat = Vehicle::new(
            self.next_id,
            &unit.name,
            asset,
            unit.speed.unwrap_or(60.0),
            s.water,
            heading,
        );
        self.next_id += 1;
        boat.capacity = unit.space.map_or(4, |s| s.max(1) as usize);
        boat.transports = unit.loadspace.map_or(4, |s| s.max(0) as usize);
        boat.update_transform(&world.map);
        self.vehicles[vi].boat_gone = true;
        self.vehicles.push(boat);
    }

    /// The transporter takes an empty boat out of the water.
    pub(super) fn take_boat(&mut self, vi: usize, boat: u32) {
        let v = &self.vehicles[vi];
        let near = |b: &Vehicle| {
            b.id == boat && b.is_boat() && b.position.distance(v.position) < MOORED + 1000.0
        };
        let empty = !self.persons.iter().any(|p| p.in_vehicle == Some(boat));
        if !v.boat_gone || !empty || !self.vehicles.iter().any(near) {
            return;
        }
        self.vehicles[vi].boat_gone = false;
        self.vehicles[vi].leaving = false;
        if self.selected == Some(boat) {
            self.selected = None;
        }
        // the lists are in use: it goes with the next step
        if let Some(b) = self.vehicles.iter_mut().find(|b| b.id == boat) {
            b.stop();
            b.speed = 0.0;
            b.leaving = true;
        }
    }

    pub(super) fn empty_boat(&mut self, vi: usize) {
        let id = self.vehicles[vi].id;
        for p in self.persons.iter_mut().filter(|p| p.rides_in(id)) {
            p.actions
                .push(crate::actions::Push::NewList, Action::LeaveCar);
        }
    }

    /// Those who were rescued are laid down on the landing stage.
    pub(super) fn bring_ashore(&mut self, vi: usize) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let v = &self.vehicles[vi];
        let Some(s) = stage_at(v, &world) else {
            return;
        };
        let id = v.id;
        let mut spots = persons::formation(s.shore, 9, 70.0)
            .into_iter()
            .filter(|p| world.nav_person.is_free(*p))
            .cycle();
        for p in &mut self.persons {
            if p.patient && p.in_vehicle == Some(id) {
                p.in_vehicle = None;
                p.patient = false;
                p.position = spots.next().unwrap_or(s.shore);
                p.place(&world.map);
            }
        }
    }

    /// The crew of boat `vi` pulls somebody out of the water; false when done.
    pub(super) fn fish_out(&mut self, vi: usize, target: u32) -> bool {
        let v = &self.vehicles[vi];
        let (id, at, room) = (v.id, v.position, v.transports);
        let used = self
            .persons
            .iter()
            .filter(|p| p.patient && p.in_vehicle == Some(id))
            .count();
        let reach = v.half_length() + REACH;
        let elapsed = v.actions.elapsed;
        let floats = |p: &Person| p.drowning || p.script.flags.contains(&helpers::FLOTSAM);
        let mut all = self.persons.iter_mut();
        let Some(p) = all.find(|p| p.id == target && floats(p) && p.on_foot()) else {
            return false;
        };
        if used >= room {
            return false;
        }
        if p.position.distance(at) >= reach {
            // drifted off: after them, for a while
            let (to, world) = (p.position, self.world.clone());
            let v = &mut self.vehicles[vi];
            if let Some(world) = world.filter(|_| !v.is_moving()) {
                let to = world.nav_boat.nearest_free(to).unwrap_or(to);
                if v.position.distance(to) < 150.0 || !v.drive_to(&world.nav_boat, to) {
                    return false;
                }
            }
            return elapsed < 60.0;
        }
        self.vehicles[vi].stop();
        if elapsed < 3.0 {
            return true;
        }
        p.stop();
        p.drowning = false;
        p.in_water = false;
        p.in_vehicle = Some(id);
        p.patient = true;
        false
    }

    /// Somebody in the water who can't get out any more.
    pub(super) fn drowning_person(&mut self) -> Option<u32> {
        let world = self.world.clone()?;
        let mut spots = world.dive_spots();
        // one at a time in the same place
        spots.retain(|s| {
            let mut drowning = self.persons.iter().filter(|p| p.drowning);
            !drowning.any(|p| p.position.distance(*s) < 300.0)
        });
        // not below a bridge, where nobody sees it, if there is a choice
        if spots.iter().any(|p| world.map.deck_at(p.x, p.y).is_none()) {
            spots.retain(|p| world.map.deck_at(p.x, p.y).is_none());
        }
        let at = *spots.get(self.incident_rng.next_u32() as usize % spots.len().max(1))?;
        self.drowning_at(at)
    }

    fn drowning_at(&mut self, at: V2) -> Option<u32> {
        let world = self.world.clone()?;
        let id = self.new_civilian(at)?;
        let life = 600.0 + 300.0 * self.random();
        let p = self.person_mut(id)?;
        p.drowning = true;
        p.health.injure(life);
        p.place(&world.map);
        Some(id)
    }

    /// (test) the fire boat puts out what burns near the water.
    pub(super) fn test_fire_boat(&mut self, vid: u32) {
        let Some(at) = self.vehicles.iter().find(|v| v.id == vid) else {
            return;
        };
        let (at, afloat) = (at.position, at.is_boat());
        let nearest = self
            .fires
            .objects
            .iter()
            .min_by(|a, b| {
                let d = |o: &crate::fire::FireObject| o.center.truncate().distance(at);
                d(a).total_cmp(&d(b))
            })
            .map(|o| (o.id() as i64, o.center));
        let Some((id, center)) = nearest.filter(|_| afloat) else {
            println!("order a fire boat first");
            return;
        };
        self.fires.ignite(id, true);
        self.selected = Some(vid);
        self.selected_persons.clear();
        println!(
            "Extinguish, {:.0} cm away -> {}",
            center.truncate().distance(at),
            self.run_command("Extinguish", Some(id), center)
        );
        for t in 1..=12 {
            for _ in 0..150 {
                self.simulate(1.0 / 30.0);
            }
            if !self.fires.is_burning(id) {
                println!("out after {} s", t * 5);
                return;
            }
            if t == 2 && std::env::var("OE_STOP").is_ok_and(|s| s == "spray") {
                return;
            }
        }
        println!("still burning");
    }

    /// (test) a drowning person is rescued: by a diver, or with the boat.
    /// `OE_STOP` = swim, tow, boat, pickup or ashore ends it there.
    pub(super) fn test_water(&mut self, with_boat: bool, vid: u32, crew: &[u32]) {
        let step = |app: &mut App, secs: f32| {
            for _ in 0..(secs * 30.0) as usize {
                app.simulate(1.0 / 30.0);
            }
        };
        let stop = |app: &mut App, what: &str| {
            let here = std::env::var("OE_STOP").is_ok_and(|s| s == what);
            if here {
                println!("stopped at {what}");
                app.selected_persons.clear();
            }
            here
        };
        let Some(world) = self.world.clone() else {
            return;
        };
        let from = self
            .vehicles
            .iter()
            .find(|v| v.id == vid)
            .map_or(V2::ZERO, |v| v.position);
        let nearest = world
            .dive_spots()
            .into_iter()
            .min_by(|a, b| a.distance(from).total_cmp(&b.distance(from)));
        let Some(at) = nearest.filter(|p| self.drowning_at(*p).is_some()) else {
            println!("no diving area on this map");
            return;
        };
        let Some(victim) = self.persons.last().map(|p| p.id) else {
            return;
        };
        self.test_look = Some(at);
        let state = |app: &App, what: &str| {
            if let Some(p) = app.persons.iter().find(|p| p.id == victim) {
                println!(
                    "{what}: drowning {}, in the water {}, carried {}, in vehicle {:?}, life {:.0}, at ({:.0}, {:.0})",
                    p.drowning,
                    p.in_water,
                    p.carried_by.is_some(),
                    p.in_vehicle,
                    p.health.life,
                    p.position.x,
                    p.position.y
                );
            }
        };
        state(self, "victim");
        self.selected = None;
        self.selected_persons.clear();
        if with_boat {
            self.selected = Some(vid);
            let near = world
                .stages
                .iter()
                .filter(|s| s.road.is_some())
                .min_by(|a, b| a.water.distance(at).total_cmp(&b.water.distance(at)));
            let Some(stage) = near else {
                println!("no landing stage with a road");
                return;
            };
            let w = stage.water;
            let pos = Vec3::new(w.x, w.y, world.map.top_at(w.x, w.y));
            println!(
                "ShipDropWater -> {}",
                self.run_command("ShipDropWater", Some(FLOOR_ID), pos)
            );
            let boat = |app: &App| app.vehicles.iter().find(|v| v.is_boat()).map(|v| v.id);
            for _ in 0..60 {
                step(self, 2.0);
                if boat(self).is_some() {
                    break;
                }
            }
            let Some(boat) = boat(self) else {
                println!("no boat in the water");
                return;
            };
            self.test_look = Some(w);
            if stop(self, "boat") {
                return;
            }
            if !crew.is_empty() {
                self.selected = None;
                self.selected_persons = crew.to_vec();
                println!(
                    "EnterCar -> {}",
                    self.run_command("EnterCar", Some(boat as i64), pos)
                );
                step(self, 40.0);
                self.selected_persons.clear();
            }
            let aboard = |app: &App| app.persons.iter().filter(|p| p.rides_in(boat)).count();
            println!("{} of {} aboard", aboard(self), crew.len());
            self.selected = Some(boat);
            println!(
                "PickUp -> {}",
                self.run_command("PickUp", Some(victim as i64), at.extend(0.0))
            );
            for _ in 0..40 {
                step(self, 2.0);
                let aboard = |p: &&Person| p.id == victim && p.in_vehicle == Some(boat);
                if self.persons.iter().any(|p| aboard(&p)) {
                    break;
                }
            }
            state(self, "picked up");
            self.test_look = self
                .vehicles
                .iter()
                .find(|v| v.id == boat)
                .map(|v| v.position);
            if stop(self, "save") {
                self.test_save_run();
                return;
            }
            if stop(self, "pickup") {
                return;
            }
            let shore = stage.shore;
            let pos = Vec3::new(shore.x, shore.y, world.map.height_at(shore.x, shore.y));
            println!(
                "ShipAnchor -> {}",
                self.run_command("ShipAnchor", Some(FLOOR_ID), pos)
            );
            for _ in 0..40 {
                step(self, 2.0);
                if self
                    .persons
                    .iter()
                    .any(|p| p.id == victim && p.in_vehicle.is_none())
                {
                    break;
                }
            }
            state(self, "ashore");
            step(self, 3.0);
            println!("{} still aboard", aboard(self));
            self.test_look = Some(shore);
            if stop(self, "ashore") {
                return;
            }
            self.selected = Some(vid);
            println!(
                "ShipUpWater -> {}",
                self.run_command("ShipUpWater", Some(boat as i64), w.extend(pos.z))
            );
            step(self, 60.0);
            println!(
                "boat back on the transporter: {}",
                self.vehicles.iter().any(|v| v.id == vid && !v.boat_gone)
            );
            return;
        }
        let diver = self
            .persons
            .iter()
            .find(|p| crew.contains(&p.id) && p.is_diver())
            .map(|p| p.id)
            .or_else(|| {
                // the crew came without one: add one next to the vehicle
                let u = self
                    .personnel
                    .iter()
                    .find(|u| u.id.eq_ignore_ascii_case("DIVER"))
                    .cloned()?;
                let asset = self.person_asset(&u.prototype)?;
                let spot = world.nav_person.nearest_free(from + V2::new(0.0, 250.0))?;
                let id = self.next_id;
                self.next_id += 1;
                let mut p = Person::new(id, &u.id, &u.name, asset, spot, 0.0);
                p.place(&world.map);
                self.persons.push(p);
                Some(id)
            });
        let Some(diver) = diver else {
            println!("no diver in the crew");
            return;
        };
        self.selected_persons = vec![diver];
        println!(
            "Lift -> {}",
            self.run_command("Lift", Some(victim as i64), at.extend(0.0))
        );
        for _ in 0..120 {
            step(self, 1.0);
            let wet = |p: &&Person| p.id == diver && p.in_water;
            if self.persons.iter().any(|p| wet(&p)) && stop(self, "swim") {
                step(self, 1.0);
                self.test_look = self.person_mut(diver).map(|p| p.position);
                return;
            }
            if self
                .persons
                .iter()
                .any(|p| p.id == victim && p.carried_by == Some(diver))
            {
                break;
            }
        }
        state(self, "lifted");
        let land = world.nav_person.near_road(from + V2::new(0.0, 250.0));
        println!(
            "MoveTo -> {}",
            self.run_command(
                "MoveTo",
                Some(FLOOR_ID),
                land.extend(world.map.height_at(land.x, land.y))
            )
        );
        step(self, 2.0);
        self.test_look = self.person_mut(diver).map(|p| p.position);
        if stop(self, "tow") {
            return;
        }
        step(self, 60.0);
        println!(
            "UnloadPerson -> {}",
            self.run_command("UnloadPerson", Some(diver as i64), Vec3::ZERO)
        );
        step(self, 2.0);
        state(self, "on land");
        self.test_look = self.person_mut(victim).map(|p| p.position);
        println!(
            "Dive -> {}",
            self.run_command(
                "Dive",
                Some(FLOOR_ID),
                at.extend(world.map.top_at(at.x, at.y))
            )
        );
        for _ in 0..90 {
            step(self, 1.0);
            if self
                .person_mut(diver)
                .is_some_and(|p| p.dive.is_some_and(|d| d.0 > 1.0))
            {
                let z = self.person_mut(diver).map(|p| p.transform.w_axis.z);
                println!("the diver is below the surface, at {z:?}");
                break;
            }
        }
    }
}
