//! Going into houses. (Part of `App`.)

use super::*;

impl App {
    /// Which house a person walks into, and what the player sees of it.
    pub(super) fn look_inside(&mut self) {
        for p in &self.persons {
            if let Some((h, _)) = p.house {
                if p.selectable && p.in_vehicle.is_none() {
                    self.open_houses.insert(h);
                }
            }
        }
        for p in &mut self.persons {
            p.unseen = p.house.is_some_and(|h| !self.open_houses.contains(&h.0));
        }
    }

    /// Can the crews walk into this map object?
    pub(super) fn enterable(&self, object: u32) -> bool {
        self.house_with_door(object).is_some()
    }

    fn house_with_door(&self, object: u32) -> Option<usize> {
        let i = object.checked_sub(crate::fire::OBJECT_ID_BASE)? as usize;
        let houses = &self.world.as_ref()?.houses;
        houses
            .iter()
            .position(|h| h.object == i && h.entrance.is_some())
    }

    /// Somebody did not get out of a burning house.
    pub(super) fn trapped_inside(&mut self, object: u32, score: i64) -> Option<u32> {
        let n = self.house_with_door(object)?;
        let world = self.world.clone()?;
        let h = &world.houses[n];
        let door = h.entrance?;
        let cells = h.nav.width * h.nav.height;
        let spot = (0..200).find_map(|_| {
            let i = ((self.random() * cells as f32) as usize).min(cells - 1);
            let p = h.nav.center(i % h.nav.width, i / h.nav.width);
            let end = h.nav.find_path(door.back, p)?.last().copied()?;
            (h.nav.is_free(p) && end.distance(p) < 1.0).then_some(p)
        })?;
        let id = self.new_civilian(door.front)?;
        let life = 500.0 + 300.0 * self.random();
        let p = self.person_mut(id)?;
        p.stop();
        p.actions.clear();
        p.ambient = false;
        p.position = spot;
        p.house = Some((n, h.floor));
        p.health.injure(life);
        p.score = score;
        p.place(&world.map);
        self.toast(if door.ground {
            "Somebody is still inside!"
        } else {
            "Somebody is trapped upstairs: bring a ladder truck!"
        });
        Some(id)
    }

    pub(super) fn enter_house(&mut self, pi: usize, house: usize, world: &WorldAsset) {
        // off the ladder, through the window
        if let Some(vid) = self.persons[pi].basket {
            let v = self.vehicles.iter().find(|v| v.id == vid);
            let h = &world.houses[house];
            let there = v.is_some_and(|v| {
                v.install_target == Some(house)
                    && v.ladder.as_ref().is_some_and(|l| l.is_up() && !l.moving())
            });
            if let (true, Some(e)) = (there, h.entrance) {
                let p = &mut self.persons[pi];
                p.stop();
                p.basket = None;
                p.basket_exit = None;
                p.house = Some((house, h.floor));
                p.position = e.back;
                p.place(&world.map);
            }
            return;
        }
        let Some(e) = world.houses.get(house).and_then(|h| h.ground_entrance()) else {
            return;
        };
        if self.persons[pi].in_vehicle.is_none() {
            self.persons[pi].walk_into(world, e.back, Some(house));
        }
    }

    pub(super) fn leave_house(&mut self, pi: usize, world: &WorldAsset) {
        let p = &mut self.persons[pi];
        let e = p
            .house
            .and_then(|h| world.houses.get(h.0)?.ground_entrance());
        if let Some(e) = e {
            p.walk_into(world, e.front, None);
        }
    }

    /// Somebody who is in a burning house fights the fire from inside.
    pub(super) fn fire_in_my_house(
        &self,
        pi: usize,
        target: i64,
        world: &WorldAsset,
    ) -> Option<(usize, V2)> {
        let (h, _) = self.persons[pi].house?;
        let object = world.houses[h].object as i64 + crate::fire::OBJECT_ID_BASE as i64;
        if object != target {
            return None;
        }
        let me = self.persons[pi].transform.w_axis.truncate();
        Some((h, self.fires.nearest_fire(target, me)?.truncate()))
    }

    /// The spot under the mouse: for the marker, and as scripts get it (a
    /// height of 0 stands for the ground outside).
    pub(super) fn pick_spot(
        &self,
        world: &WorldAsset,
        origin: Vec3,
        dir: Vec3,
    ) -> (Option<Vec3>, Vec3) {
        let ground = units::pick_ground(&world.map, origin, dir);
        let inside = self
            .open_houses
            .iter()
            .filter_map(|&h| world.houses.get(h)?.floor_hit(origin, dir))
            .min_by(|a, b| a.distance(origin).total_cmp(&b.distance(origin)));
        match inside {
            Some(p) if ground.is_none_or(|g| p.distance(origin) < g.distance(origin) + 100.0) => {
                (Some(p), p)
            }
            _ => (
                ground,
                ground.map_or(Vec3::ZERO, |g| Vec3::new(g.x, g.y, 0.0)),
            ),
        }
    }

    /// A house with its roof on: the whole of it can be clicked.
    pub(super) fn pick_house(&self, origin: Vec3, dir: Vec3) -> Option<(f32, u32)> {
        let world = self.world.as_ref()?;
        // from the basket one climbs into the house, roof or no roof
        let at_window: Vec<usize> = self
            .persons
            .iter()
            .filter(|p| self.selected_persons.contains(&p.id))
            .filter_map(|p| {
                let v = self.vehicles.iter().find(|v| Some(v.id) == p.basket)?;
                v.install_target
            })
            .collect();
        world
            .houses
            .iter()
            .enumerate()
            .filter(|(n, _)| !self.open_houses.contains(n) || at_window.contains(n))
            .filter_map(|(_, h)| {
                let id = crate::fire::OBJECT_ID_BASE + h.object as u32;
                Some((h.hit(origin, dir)?, id))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Something that can burn. Open houses only count while they do.
    pub(super) fn pick_object(&self, origin: Vec3, dir: Vec3) -> Option<(f32, u32)> {
        self.fires.pick(origin, dir).filter(|(_, id)| {
            let i = (*id - crate::fire::OBJECT_ID_BASE) as usize;
            let house = self
                .world
                .as_ref()
                .is_some_and(|w| w.houses.iter().any(|h| h.object == i));
            !house || self.fires.is_burning(*id as i64)
        })
    }

    /// `--scenario house`: a crew looks for a victim inside, treats them and
    /// carries them out, all with right-clicks.
    pub(super) fn test_house(&mut self, crew: &[u32]) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let at = V2::new(self.camera.target.x, self.camera.target.y);
        let Some((n, house)) = world
            .houses
            .iter()
            .enumerate()
            .filter(|(_, h)| h.ground_entrance().is_some())
            .min_by(|a, b| {
                let d = |h: &oe_assets::house::House| h.footprint.center.distance(at);
                d(a.1).total_cmp(&d(b.1))
            })
        else {
            println!("no house with a door on this map");
            return;
        };
        let door = house.ground_entrance().expect("filtered");
        let run = |app: &mut App, secs: usize| {
            for _ in 0..secs * 30 {
                app.simulate(1.0 / 30.0);
            }
        };
        let report = |app: &App, what: &str| {
            let inside: Vec<String> = app
                .persons
                .iter()
                .filter(|p| p.house.is_some())
                .map(|p| format!("{} ({:.0} life)", p.unit, p.health.life))
                .collect();
            println!(
                "{what}: roof off {}, inside: {}",
                app.open_houses.contains(&n),
                inside.join(", ")
            );
        };
        // somebody hurt, as far from the door as it gets
        let far = (0..house.nav.width * house.nav.height)
            .map(|i| house.nav.center(i % house.nav.width, i / house.nav.width))
            .filter(|p| {
                // not behind a wall for the camera
                [V2::ZERO, V2::X, V2::Y, -V2::X, -V2::Y]
                    .iter()
                    .all(|d| house.nav.is_free(*p + *d * 190.0))
            })
            .filter(|p| {
                let last = house.nav.find_path(door.back, *p);
                last.and_then(|l| l.last().copied()) == Some(*p)
            })
            .max_by(|a, b| a.distance(door.back).total_cmp(&b.distance(door.back)))
            .unwrap_or(door.back);
        let Some(victim) = self
            .walkable_near(door.front, 100.0)
            .and_then(|p| self.new_civilian(p))
        else {
            return;
        };
        if let Some(p) = self.person_mut(victim) {
            p.stop();
            p.actions.clear();
            p.position = far;
            p.house = Some((n, house.floor));
            p.health.injure(600.0);
            p.place(&world.map);
        }
        run(self, 1);
        report(self, "before");
        let unit = |app: &App, what: &str| {
            crew.iter().copied().find(|id| {
                app.persons.iter().any(|p| {
                    p.id == *id
                        && (p.unit.contains(what) || what == "TEAM" && p.is_paramedic_team())
                })
            })
        };
        let id = crate::fire::OBJECT_ID_BASE as i64 + house.object as i64;
        let leader = unit(self, "FIREFIGHTER").or(crew.first().copied());
        self.selected_persons = leader.into_iter().collect();
        println!(
            "right-click on the house -> {}",
            self.default_command(id, house.footprint.center.extend(0.0))
        );
        run(self, 25);
        report(self, "after 25 s");
        println!(
            "walk through the house -> {}",
            self.default_command(FLOOR_ID, far.extend(house.floor))
        );
        run(self, 15);
        for p in self.persons.iter().filter(|p| Some(p.id) == leader) {
            println!("  {:.0} cm from the victim", p.position.distance(far));
        }
        for (who, secs) in [("DOCTOR", 40), ("TEAM", 60)] {
            let Some(id) = unit(self, who) else {
                println!("no {who} here");
                continue;
            };
            self.selected_persons = vec![id];
            println!("{who} can: {}", self.unit_commands(id).join(" "));
            println!(
                "{who} to the victim -> {}",
                self.default_command(victim as i64, far.extend(house.floor))
            );
            run(self, secs);
            report(self, &format!("after {secs} s"));
        }
        let car = self
            .vehicles
            .iter()
            .find(|v| v.unit.contains("RTW"))
            .map(|v| v.id);
        if let Some(car) = car {
            println!(
                "to the ambulance -> {}",
                self.default_command(car as i64, Vec3::ZERO)
            );
            run(self, 60);
            if let Some(p) = self.persons.iter().find(|p| p.id == victim) {
                println!("  victim in the vehicle: {}", p.in_vehicle == Some(car));
            }
        }
        self.selected_persons = leader.into_iter().collect();
        if std::env::var_os("OE_STOP").is_none() {
            println!(
                "out again -> {}",
                self.default_command(FLOOR_ID, door.front.extend(0.0))
            );
            run(self, 25);
        }
        report(self, "end");
        self.test_look = self
            .persons
            .iter()
            .find(|p| Some(p.id) == leader)
            .map(|p| p.position);
    }

    /// `--scenario window`: rescue somebody from upstairs with the ladder,
    /// with right-clicks only. The last vehicle is the ladder truck.
    pub(super) fn test_window(&mut self, vid: u32, crew: &[u32]) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let at = V2::new(self.camera.target.x, self.camera.target.y);
        let upstairs = |h: &&oe_assets::house::House| h.entrance.is_some_and(|e| !e.ground);
        let Some(house) = world.houses.iter().filter(upstairs).min_by(|a, b| {
            let d = |h: &oe_assets::house::House| h.footprint.center.distance(at);
            d(a).total_cmp(&d(b))
        }) else {
            println!("no house with a window to go through");
            return;
        };
        let n = world.houses.iter().position(|h| h.object == house.object);
        let back = house.entrance.map_or(at, |e| e.back);
        let id = crate::fire::OBJECT_ID_BASE + house.object as u32;
        let run = |app: &mut App, secs: usize| {
            for _ in 0..secs * 30 {
                app.simulate(1.0 / 30.0);
            }
        };
        let victim = self.trapped_inside(id, 0);
        let me = crew.iter().copied().find(|id| {
            self.persons
                .iter()
                .any(|p| p.id == *id && p.commands.iter().any(|c| c == "EnterBasket"))
        });
        let (Some(victim), Some(me)) = (victim, me) else {
            println!("victim {victim:?}, firefighter {me:?}");
            return;
        };
        let spot = self
            .persons
            .iter()
            .find(|p| p.id == victim)
            .map_or(back, |p| p.position);
        let state = |app: &App, what: &str| {
            let v = app.vehicles.iter().find(|v| v.id == vid);
            let p = app.persons.iter().find(|p| p.id == me);
            let t = app.persons.iter().find(|p| p.id == victim);
            println!(
                "{what}: ladder at window {}, firefighter in basket {} in house {}, victim in house {} carried {}, height {:.0}",
                v.is_some_and(|v| v.install_target == n),
                p.is_some_and(|p| p.basket.is_some()),
                p.is_some_and(|p| p.house.is_some()),
                t.is_some_and(|p| p.house.is_some()),
                t.is_some_and(|p| p.carried_by.is_some()),
                p.map_or(0.0, |p| p.transform.w_axis.z),
            );
            if let Some(v) = v {
                println!(
                    "  truck {} at {:.0}, {} waypoints to go, {:.0} cm from the window",
                    v.actions.current_name(),
                    v.position,
                    v.path.len() - v.next,
                    house
                        .entrance
                        .map_or(0.0, |e| e.door.truncate().distance(v.position))
                );
            }
        };
        self.selected_persons.clear();
        self.selected = Some(vid);
        let ok = self.default_command(id as i64, house.footprint.center.extend(0.0));
        // it may have to come from far
        for _ in 0..30 {
            if self
                .vehicles
                .iter()
                .any(|v| v.id == vid && v.install_target == n)
            {
                break;
            }
            run(self, 5);
        }
        run(self, 5);
        state(self, &format!("ladder truck to the house -> {ok}"));
        self.selected = None;
        self.selected_persons = vec![me];
        let ok = self.default_command(vid as i64, Vec3::ZERO);
        for _ in 0..24 {
            if self
                .persons
                .iter()
                .any(|p| p.id == me && p.basket.is_some())
            {
                break;
            }
            run(self, 5);
        }
        // and the ladder goes up
        run(self, 25);
        state(self, &format!("into the basket -> {ok}"));
        if std::env::var("OE_STOP").is_ok_and(|v| v == "basket") {
            self.test_look = Some(back);
            return;
        }
        let ok = self.default_command(id as i64, house.footprint.center.extend(0.0));
        run(self, 5);
        state(self, &format!("through the window -> {ok}"));
        println!("can: {}", self.unit_commands(me).join(" "));
        println!("  can: {}", self.unit_commands(me).join(" "));
        let ok = self.default_command(victim as i64, spot.extend(house.floor));
        run(self, 15);
        state(self, &format!("to the victim -> {ok}"));
        let ok = self.default_command(vid as i64, Vec3::ZERO);
        run(self, 15);
        state(self, &format!("back into the basket -> {ok}"));
        let door = house.entrance.map_or(at, |e| e.front);
        let ok = self.default_command(FLOOR_ID, door.extend(0.0));
        run(self, 40);
        state(self, &format!("down -> {ok}"));
        self.test_look = self.persons.iter().find(|p| p.id == me).map(|p| p.position);
    }
}
