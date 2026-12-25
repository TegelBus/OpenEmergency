//! Going into houses. (Part of `App`.)

use super::*;
use oe_assets::house::{House, HouseDoor};

/// Which doors are still locked, by number in `WorldAsset::houses`.
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Locks {
    /// The way in is locked.
    pub houses: std::collections::BTreeSet<usize>,
    /// Doors inside, by child id.
    pub inner: std::collections::BTreeSet<(usize, i64)>,
    /// Broken open.
    pub broken: Vec<(usize, i64)>,
    /// Somebody in there can be talked to with a megaphone.
    #[serde(skip)]
    pub listening: std::collections::BTreeSet<usize>,
    /// To be taken out of the route grids.
    #[serde(skip)]
    pub opened: Vec<(usize, i64)>,
}

impl Locks {
    pub fn of(world: &WorldAsset) -> Locks {
        let mut l = Locks::default();
        for (n, h) in world.houses.iter().enumerate() {
            if h.locked {
                l.houses.insert(n);
            }
            let inner = h.doors.iter().filter(|d| d.locked && !d.entrance);
            l.inner.extend(inner.map(|d| (n, d.child)));
        }
        l
    }

    pub fn any(&self) -> bool {
        !self.houses.is_empty() || !self.inner.is_empty()
    }
}

/// Where one stands to open an inner door; `front` is the side one gets to
/// from the entrance.
pub fn beside_door(h: &House, d: &HouseDoor, front: bool) -> Vec3 {
    let at = d.center.truncate();
    let side = |s: f32| {
        let p = at + d.through * s;
        let ok = h.nav.near_road(p);
        if ok.distance(p) < 60.0 {
            ok
        } else {
            p
        }
    };
    let (a, b) = (side(75.0), side(-75.0));
    let from = h.entrance.map(|e| e.back);
    let reached = |p: V2| {
        let end = from.and_then(|f| h.nav.find_path(f, p)?.last().copied());
        end.is_some_and(|e| e.distance(p) < 30.0)
    };
    let a_first = reached(a) || !reached(b);
    let p = if a_first == front { a } else { b };
    p.extend(h.floor)
}

/// Seconds it takes to look around in a house from its door.
const SCOUT: f32 = 4.0;

impl App {
    pub(super) fn sound_at(&mut self, path: &str, at: Vec3) {
        if let Some(vfs) = self.vfs.clone() {
            let id = self.next_sound;
            self.next_sound += 1;
            let play = crate::audio::SoundRequest::Play {
                id,
                path: path.into(),
                at: Some(at),
                looped: false,
            };
            self.audio.request(&vfs, play);
        }
    }

    /// A sound that goes on until [`App::stop_sound`].
    pub(super) fn keep_sounding(&mut self, path: &str, at: Vec3) -> i64 {
        let id = self.next_sound;
        self.next_sound += 1;
        self.sound_request(crate::audio::SoundRequest::Play {
            id,
            path: path.into(),
            at: Some(at),
            looped: true,
        });
        id
    }

    pub(super) fn stop_sound(&mut self, id: i64) {
        self.sound_request(crate::audio::SoundRequest::Stop(id));
    }

    pub(super) fn attach_sound(&mut self, id: i64, actor: u32) {
        self.sound_request(crate::audio::SoundRequest::Attach(id, actor as i64));
    }

    fn sound_request(&mut self, r: crate::audio::SoundRequest) {
        if let Some(vfs) = self.vfs.clone() {
            self.audio.request(&vfs, r);
        }
    }

    pub(super) fn effect_at(&mut self, name: &str, at: Vec3) {
        if let Some(vfs) = self.vfs.clone() {
            self.fires.effect(&vfs, name, at);
        }
    }

    /// The locked door inside an open house the mouse is on: how far, the
    /// house's object and the door's child id.
    pub(super) fn pick_door(&self, origin: Vec3, dir: Vec3) -> Option<(f32, i64, i64)> {
        let world = self.world.as_ref()?;
        self.locks
            .inner
            .iter()
            .filter(|(h, _)| self.open_houses.contains(h))
            .filter_map(|&(h, child)| {
                let house = &world.houses[h];
                let d = house.doors.iter().find(|d| d.child == child)?;
                let id = crate::fire::OBJECT_ID_BASE as i64 + house.object as i64;
                Some((d.hit(origin, dir)?, id, child))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// The door of `target` that was clicked, for the scripts.
    pub(super) fn clicked_door(&self, target: i64) -> i64 {
        match self.door_under_mouse.get() {
            Some((id, child)) if id == target => child,
            _ => 0,
        }
    }

    /// The door goes to pieces: it is not drawn any more, and one can walk
    /// through.
    pub(super) fn open_door(&mut self, house: usize, child: i64) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let doors = world.houses[house].doors.iter();
        for d in doors.filter(|d| d.child == child) {
            self.things.hide(&d.instances);
        }
        if self.locks.inner.remove(&(house, child)) {
            self.locks.opened.push((house, child));
        }
        self.locks.broken.push((house, child));
    }

    /// Axe or chainsaw: something is cut up, or a door broken open; false
    /// when done.
    pub(super) fn chop(
        &mut self,
        pi: usize,
        target: i64,
        child: i64,
        time: f32,
        saw: bool,
    ) -> bool {
        let Some(world) = self.world.clone() else {
            return false;
        };
        let object = target - crate::fire::OBJECT_ID_BASE as i64;
        let house = world.houses.iter().position(|h| h.object as i64 == object);
        // the door, or the thing
        let door = house.and_then(|n| {
            let outside = self.locks.houses.contains(&n);
            let inside = self.locks.inner.contains(&(n, child));
            let mut doors = world.houses[n].doors.iter();
            let d = doors.find(|d| {
                if outside {
                    d.entrance
                } else {
                    inside && d.child == child
                }
            })?;
            Some((n, d.child, d.center))
        });
        let at = match (door, self.things.get(target)) {
            (Some(d), _) => d.2,
            (_, Some(t)) => {
                let c = t.center();
                c.truncate().extend(t.transform.w_axis.z + 60.0)
            }
            _ => return false,
        };
        let me = self.persons[pi].position;
        let reach = 350.0 + self.things.get(target).map_or(0.0, |t| t.radius());
        if me.distance(at.truncate()) > reach {
            self.persons[pi].busy_anim = None;
            return false;
        }
        let d = at.truncate() - me;
        let p = &mut self.persons[pi];
        let elapsed = p.actions.elapsed;
        p.heading = d.y.atan2(d.x);
        if elapsed < time {
            p.busy_anim = Some(match (saw, door.is_some()) {
                (true, _) => "usesaw",
                (_, true) => "useaxedoor",
                _ => "useaxe",
            });
            // splinters fly at every blow
            if p.work <= elapsed || p.work > elapsed + 1.5 {
                p.work = elapsed + 1.2;
                let hit = at
                    .truncate()
                    .lerp(me, (40.0 / d.length().max(1.0)).min(1.0));
                let (effect, sound) = if saw {
                    ("sawssplints01", "mod:Audio/FX/equipment/chainsaw02.wav")
                } else {
                    ("axesplints", "mod:Audio/FX/equipment/axe01.wav")
                };
                self.effect_at(effect, hit.extend(at.z));
                self.sound_at(sound, at);
            }
            return true;
        }
        p.busy_anim = None;
        p.work = 0.0;
        if let Some((n, child, _)) = door {
            self.locks.houses.remove(&n);
            self.open_door(n, child);
            self.effect_at("doorsplints01", at);
            self.sound_at("mod:Audio/FX/destruction/doordown01.wav", at);
        } else {
            self.fires.douse(target);
            self.things.remove(target);
            self.effect_at("lumberdust01", at);
        }
        false
    }

    /// Somebody looks around from the door; false when done.
    pub(super) fn scout_house(&mut self, pi: usize, house: usize) -> bool {
        let p = &mut self.persons[pi];
        let busy = p.actions.elapsed < SCOUT;
        p.busy_anim = busy.then_some("observe");
        // the player sees what is inside while they still look around
        if p.actions.elapsed >= SCOUT * 0.5 {
            self.open_houses.insert(house);
        }
        busy
    }

    /// Somebody looks for mines; false when done.
    pub(super) fn scout_area(&mut self, pi: usize) -> bool {
        let p = &mut self.persons[pi];
        let at = p.transform.w_axis.truncate();
        let elapsed = p.actions.elapsed;
        if elapsed >= SCOUT {
            p.busy_anim = None;
            return false;
        }
        if p.busy_anim.replace("scout_work").is_none() {
            self.effect_at("minescan", at + Vec3::Z * 20.0);
        }
        true
    }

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
    pub(super) fn trapped_inside(&mut self, object: u32) -> Option<u32> {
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
        // some are unharmed, wave at a window and can jump
        let waves = !door.ground && h.jump.is_some() && self.random() < 0.5;
        let p = self.person_mut(id)?;
        p.stop();
        p.actions.clear();
        p.ambient = false;
        p.position = spot;
        p.house = Some((n, h.floor));
        if waves {
            p.busy_anim = Some("jumppad_wave");
            p.position = door.back;
        } else {
            p.health.injure(life);
        }
        p.place(&world.map);
        self.toast(if door.ground {
            "Somebody is still inside!"
        } else if waves {
            "Somebody at a window wants to jump: bring a jump pad!"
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
        if self.locks.houses.contains(&house) {
            self.persons[pi].actions.clear();
            self.toast("The door is locked: break it open with an axe");
            return;
        }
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

    /// `--scenario doors`: scout a house, break its door open with the axe, and
    /// a door inside; then cut down a tree.
    pub(super) fn test_doors(&mut self, crew: &[u32]) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let stop = std::env::var("OE_STOP").unwrap_or_default();
        let run = |app: &mut App, me: u32, secs: usize| {
            for s in 0..secs * 30 {
                let mut idle = app.persons.iter().filter(|p| p.id == me);
                if s > 5 && idle.any(|p| p.actions.is_idle() && !p.is_moving()) {
                    return s / 30;
                }
                app.simulate(1.0 / 30.0);
            }
            secs
        };
        println!(
            "locked houses: {:?}, doors inside: {:?}",
            self.locks.houses, self.locks.inner
        );
        let has = |app: &App, id: u32, c: &str| {
            let mut all = app.persons.iter().filter(|p| p.id == id);
            all.any(|p| p.commands.iter().any(|x| x == c))
        };
        let Some(me) = crew.iter().copied().find(|&id| has(self, id, "UseAxe")) else {
            println!("nobody here can use an axe");
            self.test_scout(crew);
            return;
        };
        let car = self
            .vehicles
            .iter()
            .filter(|v| v.selectable)
            .map(|v| v.id)
            .next_back();
        self.selected = None;
        self.selected_persons = vec![me];
        let car = car.unwrap_or(0) as i64;
        let at = self
            .persons
            .iter()
            .find(|p| p.id == me)
            .map_or(V2::ZERO, |p| p.position);
        let id_of = |n: usize| crate::fire::OBJECT_ID_BASE as i64 + world.houses[n].object as i64;
        let near = |n: &usize| world.houses[*n].footprint.center.distance(at);
        let bring = |app: &mut App, to: V2| {
            // it may be far; don't walk all the way
            let nav = &world.nav_person;
            if let Some(p) = app.persons.iter_mut().find(|p| p.id == me) {
                p.outdoors();
                p.stop();
                p.position = nav.near_road(to + (at - to).normalize_or(V2::X) * 600.0);
                p.place(&world.map);
            }
        };
        println!(
            "GetAxe -> {}",
            self.run_command("GetAxe", Some(car), Vec3::ZERO)
        );
        run(self, me, 40);
        let mut locked: Vec<usize> = self.locks.houses.iter().copied().collect();
        locked.sort_by(|a, b| near(a).total_cmp(&near(b)));
        if let Some(&n) = locked.first() {
            let house = &world.houses[n];
            let (id, c) = (id_of(n), house.footprint.center.extend(0.0));
            println!("house {n} at {:.0}", house.footprint.center);
            if let Some(e) = house.entrance {
                bring(self, e.front);
            }
            let ok = self.run_command("EnterHouse", Some(id), c);
            println!("EnterHouse with the axe -> {ok}");
            let ok = self.default_command(id, c);
            if stop == "axe" {
                run(self, me, 12);
                self.test_look = house.entrance.map(|e| e.front);
                return;
            }
            let t = run(self, me, 60);
            println!(
                "right-click -> {ok}; after {t} s locked: {}",
                self.locks.houses.contains(&n)
            );
            let ok = self.default_command(id, c);
            run(self, me, 40);
            let inside = self.persons.iter().any(|p| p.id == me && p.house.is_some());
            println!("again -> {ok}; inside: {inside}");
            if stop == "in" {
                self.test_look = house.entrance.map(|e| e.back);
                return;
            }
        }
        let mut inner: Vec<(usize, i64)> = self.locks.inner.iter().copied().collect();
        inner.sort_by(|a, b| near(&a.0).total_cmp(&near(&b.0)).then(a.1.cmp(&b.1)));
        let found = inner
            .iter()
            .find(|(n, _)| world.houses[*n].ground_entrance().is_some());
        if let Some(&(n, child)) = found {
            let house = &world.houses[n];
            let id = id_of(n);
            if let Some(e) = house.entrance {
                bring(self, e.front);
            }
            println!("door {child} in house {n}");
            let c = house.footprint.center.extend(0.0);
            let ok = self.run_command("EnterHouse", Some(id), c);
            let t = run(self, me, 40);
            println!("EnterHouse -> {ok} after {t} s");
            self.door_under_mouse.set(Some((id, child)));
            let ok = self.default_command(id, c);
            self.door_under_mouse.set(None);
            if stop == "inner" {
                run(self, me, 7);
                self.test_look = self.persons.iter().find(|p| p.id == me).map(|p| p.position);
                return;
            }
            let t = run(self, me, 40);
            println!(
                "right-click -> {ok}; after {t} s locked: {}",
                self.locks.inner.contains(&(n, child))
            );
        }
        bring(self, at);
        println!(
            "GetChainsaw -> {}",
            self.run_command("GetChainsaw", Some(car), Vec3::ZERO)
        );
        run(self, me, 40);
        let tree = self
            .things
            .list
            .iter()
            .filter(|t| !t.gone && t.has("OF_CUTABLE") && t.prototype.contains("Trees"))
            .min_by(|a, b| {
                let d = |t: &things::Thing| t.center().truncate().distance(at);
                d(a).total_cmp(&d(b))
            })
            .map(|t| (t.id as i64, t.center()));
        if let Some((id, c)) = tree {
            bring(self, c.truncate());
            let ok = self.run_command("UseChainSaw", Some(id), c);
            if stop == "saw" {
                run(self, me, 8);
                self.test_look = Some(c.truncate());
                return;
            }
            let t = run(self, me, 60);
            println!(
                "saw -> {ok}; after {t} s there: {}",
                self.things.get(id).is_some()
            );
        }
        self.test_scout(crew);
    }

    fn test_scout(&mut self, crew: &[u32]) {
        let (Some(world), Some(&id)) = (self.world.clone(), crew.first()) else {
            return;
        };
        // scouts have to be ordered separately: anybody will do here
        let Some(p) = self.person_mut(id) else {
            return;
        };
        p.commands.push("ScoutHouse".into());
        let at = p.position;
        self.selected_persons = vec![id];
        let shut = (0..world.houses.len()).filter(|n| !self.open_houses.contains(n));
        let far = |n: &usize| world.houses[*n].footprint.center.distance(at);
        let Some(n) = shut.min_by(|a, b| far(a).total_cmp(&far(b))) else {
            return;
        };
        let house = &world.houses[n];
        let target = crate::fire::OBJECT_ID_BASE as i64 + house.object as i64;
        let c = house.footprint.center.extend(0.0);
        let ok = self.run_command("ScoutHouse", Some(target), c);
        for _ in 0..90 * 30 {
            if self.open_houses.contains(&n) {
                break;
            }
            self.simulate(1.0 / 30.0);
        }
        let open = self.open_houses.contains(&n);
        println!("ScoutHouse -> {ok}; open: {open}");
        self.test_look = Some(house.footprint.center);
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
        let victim = self.trapped_inside(id);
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
