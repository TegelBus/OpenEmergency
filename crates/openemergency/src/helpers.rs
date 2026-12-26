//! Rescue dogs, jump pads, and dragging things out of the way.
//! (Part of `App`.)

use super::*;
use glam::Mat4;
use oe_assets::nav::Footprint;

/// The dog every dog leader brings along.
const DOG: &str = "mod:Prototypes/Persons/Ambulance/rescuedog.e4p";
/// How far from where it was sent off a dog looks.
const SEARCH: f32 = 1500.0;
/// Seconds of sniffing at a spot, and of digging for somebody.
const SNIFF: f32 = 1.8;
const DIG: f32 = 4.0;
/// A dog that finds nobody gives up after this many seconds.
const GIVE_UP: f32 = 120.0;
/// `OF_HIDDEN`: buried, nobody sees it.
pub const HIDDEN: i64 = 8192;
/// `OF_FLOTSAM`: floats in the water, a boat can take it along.
pub const FLOTSAM: i64 = 4096;
/// `OF_BLOCKED`: something lies on them, nobody can help until it is gone.
pub const BLOCKED: i64 = i32::MIN as i64;

const PAD: &str = "mod:Prototypes/Objects/Equipment/jumppad02.e4p";
const PAD_SOUNDS: [&str; 3] = [
    "mod:Audio/FX/equipment/Cushion01.wav",
    "mod:Audio/FX/equipment/Cushion02.wav",
    "mod:Audio/FX/equipment/jumpon.wav",
];
/// Seconds to blow it up.
const BLOW_UP: f32 = 4.0;
/// Seconds in the air, and lying on the pad after that.
const FALL: f32 = 1.3;
const LAND: f32 = 2.0;

/// Seconds to get a grip on something heavy, or to put it down.
const GRIP: f32 = 1.3;

/// How far in front of them people hold it.
const ARMS: f32 = 50.0;

/// On the way down to a jump pad.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Jump {
    pub from: Vec3,
    pub to: Vec3,
    pub time: f32,
}

impl Jump {
    /// Where the feet are.
    pub fn at(&self) -> Vec3 {
        let k = (self.time / FALL).clamp(0.0, 1.0);
        let mut p = self.from.lerp(self.to, k);
        p.z = self.from.z + (self.to.z - self.from.z) * k * k + 60.0 * (k - k * k);
        p
    }
}

/// Seen from `who`, looking at the middle of what they drag.
fn grip(who: Vec3, center: Vec3) -> Mat4 {
    let d = center - who;
    Mat4::from_translation(who.truncate().extend(center.z)) * Mat4::from_rotation_z(d.y.atan2(d.x))
}

impl App {
    /// The dog of leader `leader`, in the same vehicle.
    pub(super) fn bring_dog(&mut self, leader: u32) {
        let Some(l) = self.persons.iter().find(|p| p.id == leader) else {
            return;
        };
        if !l.leads_dog() {
            return;
        }
        let (at, heading, vehicle) = (l.position, l.heading, l.in_vehicle);
        let (Some(asset), Some(world)) = (self.person_asset(DOG), self.world.clone()) else {
            return;
        };
        let title = asset.name.clone();
        let mut dog = Person::new(self.next_id, "RESCUEDOG", &title, asset, at, heading);
        self.next_id += 1;
        dog.selectable = false;
        dog.in_vehicle = vehicle;
        dog.arrested_by = Some(leader);
        dog.place(&world.map);
        if let Some(owner) = self.state.owners.get(&leader).copied() {
            self.state.owners.insert(dog.id, owner);
        }
        self.persons.push(dog);
    }

    /// The dog gets into the vehicle after its leader …
    pub(super) fn dog_in(&mut self, leader: u32, vehicle: u32) {
        for p in &mut self.persons {
            if p.dog && p.arrested_by == Some(leader) && p.in_vehicle.is_none() {
                p.stop();
                p.actions.clear();
                p.busy_anim = None;
                p.in_vehicle = Some(vehicle);
            }
        }
    }

    /// … and out again.
    pub(super) fn dog_out(&mut self, leader: u32, vehicle: u32, world: &WorldAsset) {
        let Some(l) = self.persons.iter().find(|p| p.id == leader) else {
            return;
        };
        let spot = l.position - V2::from_angle(l.heading).perp() * 60.0;
        let (at, heading) = (world.nav_person.near_road(spot), l.heading);
        for p in &mut self.persons {
            if p.dog && p.arrested_by == Some(leader) && p.in_vehicle == Some(vehicle) {
                p.in_vehicle = None;
                p.outdoors();
                p.position = at;
                p.heading = heading;
                p.place(&world.map);
            }
        }
    }

    /// The nearest dog without a leader comes to `leader`.
    pub(super) fn call_dog(&mut self, leader: u32) {
        let Some(at) = self.person_mut(leader).map(|p| p.position) else {
            return;
        };
        let free = self
            .persons
            .iter_mut()
            .filter(|p| p.dog && p.on_foot() && p.arrested_by.is_none())
            .min_by(|a, b| a.position.distance(at).total_cmp(&b.position.distance(at)));
        if let Some(d) = free {
            d.actions.clear();
            d.stop();
            d.busy_anim = None;
            d.work = 0.0;
            d.arrested_by = Some(leader);
        }
    }

    /// Whom a dog at `at` smells: hurt or buried, and not found before.
    fn scent(&self, at: V2, range: f32) -> Option<(u32, V2)> {
        let world = self.world.as_ref()?;
        self.persons
            .iter()
            .filter(|p| !p.dog && !p.found && p.on_foot() && p.role != 5)
            .filter(|p| p.is_buried() || p.health.injured && !p.health.dead())
            .filter_map(|p| {
                // a dog barks at the door of a house
                let spot = match p.house {
                    Some((h, _)) => world.houses.get(h)?.ground_entrance()?.front,
                    None => p.position,
                };
                Some((p.id, spot, spot.distance(at)))
            })
            .filter(|s| s.2 < range)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|s| (s.0, s.1))
    }

    /// A dog looks around `start`; false when it is done.
    pub(super) fn dog_search(&mut self, pi: usize, start: V2, dt: f32) -> bool {
        let Some(world) = self.world.clone() else {
            return false;
        };
        let (at, range) = (self.persons[pi].position, self.persons[pi].scent_range);
        if self.persons[pi].actions.elapsed > GIVE_UP {
            let p = &mut self.persons[pi];
            p.stop();
            p.busy_anim = None;
            self.toast("The dog has found nobody");
            return false;
        }
        let Some((who, spot)) = self.scent(at, range) else {
            if self.persons[pi].is_moving() {
                return true;
            }
            self.persons[pi].work += dt;
            self.persons[pi].busy_anim = Some("snif");
            if self.persons[pi].work > SNIFF {
                let to = V2::from_angle(self.random() * std::f32::consts::TAU)
                    * (SEARCH * self.random().sqrt());
                let to = world.nav_person.near_road(start + to);
                let p = &mut self.persons[pi];
                p.work = 0.0;
                p.busy_anim = None;
                p.walk_to(&world, to);
            }
            return true;
        };
        let far = at.distance(spot);
        // as close as it gets, when the last bit cannot be walked
        let there = far < 250.0 && !self.persons[pi].is_moving();
        if far > 90.0 && !there {
            let p = &mut self.persons[pi];
            if p.path.last().is_some_and(|e| e.distance(spot) < 80.0) {
                return true;
            }
            p.busy_anim = None;
            p.work = 0.0;
            if p.walk_to(&world, spot) {
                p.running = true;
                return true;
            }
            // out of reach: bark at it from here, or not this one
            if far > 600.0 {
                if let Some(p) = self.person_mut(who) {
                    p.found = true;
                }
                return true;
            }
        }
        let buried = self.person_mut(who).is_some_and(|p| p.is_buried());
        let p = &mut self.persons[pi];
        p.stop();
        p.heading = (spot - at).y.atan2((spot - at).x);
        if buried && p.work < DIG {
            let begins = p.work == 0.0;
            p.work += dt;
            p.busy_anim = Some("findperson");
            if begins {
                self.effect_at("dogsnow01", things::ground(&world.map, spot));
            }
            return true;
        }
        p.work = 0.0;
        p.busy_anim = Some("bark");
        let inside = self.person_mut(who).and_then(|p| {
            p.found = true;
            p.script.flags.retain(|f| *f != HIDDEN);
            p.house
        });
        if let Some((h, _)) = inside {
            self.open_houses.insert(h);
        }
        let ground = things::ground(&world.map, spot);
        self.sound_at("mod:Audio/FX/animals/dog01.wav", ground);
        self.toast(if inside.is_some() {
            "The dog has found somebody in a house!"
        } else {
            "The dog has found somebody!"
        });
        false
    }

    // ---- jump pads ----

    /// The pad is on the ground in front of `house`; it blows itself up.
    pub(super) fn set_up_pad(&mut self, pi: usize, target: i64) {
        let object = target - crate::fire::OBJECT_ID_BASE as i64;
        let Some(world) = self.world.clone() else {
            return;
        };
        let mut houses = world.houses.iter();
        let house = houses.find(|h| h.object as i64 == object);
        let Some(spot) = house.and_then(|h| h.jump) else {
            return;
        };
        let asset = match self.vehicle_asset(PAD) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("{e}");
                return;
            }
        };
        let id = self.next_id;
        self.next_id += 1;
        self.things.add(id, &asset, Mat4::IDENTITY);
        let rows = &world.map.objects[object as usize].rotation;
        let turn = Mat4::from_mat3(oe_assets::world::rotation_from_rows(rows));
        let ground = things::ground(&world.map, spot);
        if let Some(t) = self.things.get_mut(id as i64) {
            t.transform = t.standing(ground, turn);
            t.blown = 0.05;
        }
        self.persons[pi].equipment = 0;
        self.sound_at(PAD_SOUNDS[0], ground);
    }

    /// Pads fill with air, and whoever is waiting at a window jumps.
    pub(super) fn jump_pads(&mut self, dt: f32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let mut full = Vec::new();
        for t in self.things.list.iter_mut().filter(|t| t.blown < 1.0) {
            t.blown = (t.blown + dt / BLOW_UP).min(1.0);
            if t.blown >= 1.0 {
                full.push(t.id);
            }
        }
        for id in full {
            self.has_done(id, "EActionJumppadBlowup", &Action::Wait(0.0));
        }
        self.keep_off_pads(&world);
        let pads: Vec<(Vec3, Vec3)> = self
            .things
            .list
            .iter()
            .filter(|t| t.is_jumppad() && !t.gone && t.on.is_none() && t.blown >= 1.0)
            .map(|t| t.extent(&t.transform))
            .collect();
        for (low, high) in pads {
            let mid = ((low + high) * 0.5).truncate();
            let near = |h: &oe_assets::house::House| h.jump.is_some_and(|j| j.distance(mid) < 60.0);
            let Some(h) = world.houses.iter().position(near) else {
                continue;
            };
            let house = &world.houses[h];
            let landing = mid.extend(low.z + (high.z - low.z) * 0.6);
            let busy = |p: &Person| p.jump.is_some_and(|j| j.to.distance(landing) < 60.0);
            if self.persons.iter().any(busy) {
                continue;
            }
            // through the window (or door) on that side
            let sill = match house.entrance {
                Some(e) if !e.ground => e.back,
                _ => house.nav.near_road(mid),
            };
            let ready = self.persons.iter_mut().find(|p| {
                p.house.is_some_and(|x| x.0 == h) && p.role == 1 && !p.is_down() && p.on_foot()
            });
            let Some(p) = ready else {
                continue;
            };
            if p.position.distance(sill) > 40.0 && p.is_moving() {
                continue;
            }
            if p.position.distance(sill) > 40.0 && p.walk_into(&world, sill, Some(h)) {
                p.busy_anim = None;
                if p.is_moving() {
                    continue;
                }
            }
            let from = p.transform.w_axis.truncate();
            p.stop();
            p.outdoors();
            p.unseen = false;
            p.busy_anim = Some(if p.id.is_multiple_of(2) {
                "jump"
            } else {
                "jump02"
            });
            let d = landing - from;
            p.heading = d.y.atan2(d.x);
            p.jump = Some(Jump {
                from,
                to: landing,
                time: 0.0,
            });
        }
        self.fall_down(&world, dt);
    }

    /// A pad is in the way like anything else that big: who stands there steps
    /// aside while it fills, and who comes along walks around it.
    fn keep_off_pads(&mut self, world: &WorldAsset) {
        /// How far ahead people look, and how much room they leave, cm.
        const AHEAD: f32 = 300.0;
        const ROOM: f32 = 30.0;
        let mut pads = Vec::new();
        let lies = |t: &&mut things::Thing| t.is_jumppad() && !t.gone && t.on.is_none();
        for t in self.things.list.iter_mut().filter(lies) {
            if t.blocks.is_empty() {
                t.blocks = vec![Footprint::from_bounds(t.bounds, &t.transform)];
                self.things.changes.push((t.blocks.clone(), true));
            }
            pads.push((t.blocks[0], t.blown < 1.0));
        }
        let nav = &world.nav_person;
        for (pad, fills) in pads {
            let crosses = |a: V2, b: V2, most: f32| {
                let long = a.distance(b);
                let steps = (long.min(most) / 20.0).ceil() as i32;
                (1..=steps).any(|n| {
                    let at = a + (b - a).normalize_or_zero() * (n as f32 * 20.0).min(long);
                    pad.contains(at, 0.0)
                })
            };
            for p in &mut self.persons {
                let at = p.position;
                let walks = p.on_foot()
                    && !p.is_down()
                    && !p.flies()
                    && p.house.is_none()
                    && p.jump.is_none()
                    && p.basket.is_none()
                    && p.aloft.is_none()
                    && p.held <= 0.0;
                if !walks || !pad.contains(at, AHEAD) {
                    continue;
                }
                if pad.contains(at, 0.0) {
                    if fills && !p.is_moving() {
                        let ring = |r: i32| {
                            let turn = std::f32::consts::TAU / 16.0;
                            (0..16).map(move |a| V2::from_angle(a as f32 * turn) * r as f32 * 40.0)
                        };
                        let good = |q: &V2| !pad.contains(*q, ROOM) && nav.is_free(*q);
                        let to = (1..=12).flat_map(ring).map(|d| at + d).find(good);
                        if let Some(to) = to {
                            p.path = vec![at, to];
                            p.next = 1;
                        }
                    }
                    continue;
                }
                if !p.is_moving() || !p.doors.is_empty() || p.swim_from.is_some() {
                    continue;
                }
                let (mut from, mut left) = (at, AHEAD);
                let hit = (p.next..p.path.len()).find(|&n| {
                    let to = p.path[n];
                    let hit = left > 0.0 && crosses(from, to, left);
                    left -= from.distance(to);
                    from = to;
                    hit
                });
                let Some(hit) = hit else { continue };
                let behind = (hit..p.path.len()).find(|&n| !pad.contains(p.path[n], ROOM));
                let Some(behind) = behind else {
                    // that is where they wanted to be: this is near enough
                    p.path.truncate(hit);
                    continue;
                };
                let to = p.path[behind];
                let way = nav.find_path(at, to).filter(|w| {
                    w.last().is_some_and(|e| e.distance(to) < 100.0)
                        && w.windows(2).all(|l| !crosses(l[0], l[1], f32::MAX))
                });
                match way {
                    Some(way) => {
                        p.path.splice(p.next..=behind, way.into_iter().skip(1));
                    }
                    // no room to pass: wait and look again
                    None => p.held = 1.0,
                }
            }
        }
    }

    fn fall_down(&mut self, world: &WorldAsset, dt: f32) {
        let mut sounds = Vec::new();
        for p in &mut self.persons {
            let Some(j) = &mut p.jump else { continue };
            let before = j.time;
            j.time += dt;
            let at = j.at();
            if before < FALL && j.time >= FALL {
                sounds.push(at);
                p.busy_anim = Some("standup3");
            }
            p.position = at.truncate();
            p.transform = Mat4::from_translation(at) * Mat4::from_rotation_z(p.heading);
            if j.time < FALL + LAND {
                continue;
            }
            p.jump = None;
            p.busy_anim = None;
            if world.map.water_at(p.position.x, p.position.y).is_some() {
                p.drowning = true;
                p.health.injure(700.0);
                p.place(&world.map);
                continue;
            }
            p.ambient = true;
            let away = V2::from_angle(p.heading) * 330.0;
            let to = world.nav_person.near_road(p.position + away);
            p.walk_to(world, to);
        }
        for at in sounds {
            self.sound_at(PAD_SOUNDS[2], at);
        }
    }

    /// Back into the bag it came from.
    pub(super) fn pack_up_pad(&mut self, pi: usize, id: u32) {
        let me = self.persons[pi].position;
        let Some(t) = self.things.get(id as i64) else {
            return;
        };
        let at = t.center();
        if !t.is_jumppad() || at.truncate().distance(me) > t.radius() + 200.0 {
            return;
        }
        self.things.remove(id as i64);
        self.sound_at(PAD_SOUNDS[1], at);
        let equip = self.consts.as_mut().and_then(|c| c.get("EQUIP_JUMPPAD"));
        self.persons[pi].equipment = equip.unwrap_or(0);
    }

    // ---- dragging ----

    /// Take hold of thing `target`; false when done.
    pub(super) fn pull(&mut self, pi: usize, target: u32) -> bool {
        let (me, elapsed) = (self.persons[pi].position, self.persons[pi].actions.elapsed);
        let id = self.persons[pi].id;
        let there = self.things.get(target as i64).filter(|t| {
            let near = t.beside(me, 45.0).distance(me) < 150.0;
            t.on.is_none() && near
        });
        let (Some(t), false) = (there, self.things.carried(id).is_some()) else {
            self.persons[pi].busy_anim = None;
            return false;
        };
        let (at, mut transform) = (t.center(), t.transform);
        let (low, gap) = (t.foot(&transform), t.beside(me, 0.0).distance(me));
        let p = &mut self.persons[pi];
        p.stop();
        let d = at.truncate() - me;
        p.heading = d.y.atan2(d.x);
        if elapsed < GRIP {
            p.busy_anim = Some("getheavyobj");
            return true;
        }
        p.busy_anim = None;
        p.pulls = true;
        // within reach of the hands, and on the ground
        let ground = self.world.as_ref().map(|w| w.map.height_at(at.x, at.y));
        let shift =
            (d.normalize_or_zero() * (ARMS - gap).min(0.0)).extend(ground.unwrap_or(low) - low);
        transform.w_axis += shift.extend(0.0);
        let at = at + shift;
        let rel = grip(me.extend(0.0), at).inverse() * transform;
        self.things.take(target as i64, id, rel);
        if let Some(t) = self.things.get_mut(target as i64) {
            t.transform = transform;
        }
        false
    }

    /// Put it down again; false when done.
    pub(super) fn stop_pulling(&mut self, pi: usize) -> bool {
        let p = &mut self.persons[pi];
        p.stop();
        if p.pulls && p.actions.elapsed < GRIP {
            p.busy_anim = Some("putheavyobj");
            return true;
        }
        p.busy_anim = None;
        let id = p.id;
        self.let_go(id);
        false
    }

    fn let_go(&mut self, person: u32) {
        let held = self.things.carried(person).map(|t| (t.id, t.transform));
        if let Some((id, at)) = held {
            self.things.put(id as i64, at);
        }
        if let Some(p) = self.person_mut(person) {
            p.pulls = false;
        }
    }

    /// What people drag comes along behind them, like a trailer.
    pub(super) fn drag_along(&mut self) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let mut dropped = Vec::new();
        // maps have thousands of things and hundreds of persons
        let loads: Vec<(u32, usize)> = self
            .things
            .list
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.gone)
            .filter_map(|(n, t)| Some((t.on?, n)))
            .collect();
        for i in 0..self.persons.len() {
            let p = &self.persons[i];
            let load = loads.iter().find(|l| l.0 == p.id);
            let Some(t) = load.map(|l| &self.things.list[l.1]) else {
                if p.pulls {
                    self.persons[i].pulls = false;
                }
                continue;
            };
            if p.is_down() || !p.on_foot() || p.in_water {
                dropped.push(p.id);
                continue;
            }
            let (id, turned, was) = (t.id as i64, t.turned, t.center());
            let mut at = grip(p.position.extend(0.0), was) * turned;
            // it follows the ground
            let (low, high) = t.extent(&at);
            let mid = ((low + high) * 0.5).truncate();
            at.w_axis.z += world.map.height_at(mid.x, mid.y) - world.map.height_at(was.x, was.y);
            // the animation turns the body round itself, to walk backwards
            let d = p.position - mid;
            let p = &mut self.persons[i];
            p.pulls = true;
            p.facing = Some(d.y.atan2(d.x));
            if let Some(t) = self.things.get_mut(id) {
                t.transform = at;
            }
        }
        for id in dropped {
            self.let_go(id);
        }
    }
}

// ---- tests ----

impl App {
    fn run_for(&mut self, secs: usize, until: &dyn Fn(&App) -> bool) -> usize {
        for s in 0..secs * 30 {
            if until(self) {
                return s / 30;
            }
            self.simulate(1.0 / 30.0);
        }
        secs
    }

    fn can(&mut self) -> String {
        let all = self.available_commands().into_iter();
        all.map(|c| c.0).collect::<Vec<_>>().join(" ")
    }

    /// `--scenario dog`: somebody is buried; the dog finds them.
    pub(super) fn test_dog(&mut self, crew: &[u32]) {
        let leader = crew.iter().copied().find(|id| {
            let p = self.persons.iter().find(|p| p.id == *id);
            p.is_some_and(|p| p.leads_dog())
        });
        let Some(leader) = leader else {
            println!("no dog leader here (--spawn RHF)");
            return;
        };
        let at = self.person_mut(leader).map_or(V2::ZERO, |p| p.position);
        let linked = |app: &App| {
            let mut all = app.persons.iter();
            all.any(|p| p.dog && p.on_foot() && p.arrested_by == Some(leader))
        };
        println!("dog out of the car with its leader: {}", linked(self));
        let Some(spot) = self.walkable_near(at, 1800.0) else {
            return;
        };
        let Some(victim) = self.new_civilian(spot) else {
            return;
        };
        if let Some(p) = self.person_mut(victim) {
            p.stop();
            p.actions.clear();
            p.ambient = false;
            p.health.injure(900.0);
            p.script.flags.push(HIDDEN);
        }
        self.selected_persons = vec![leader];
        println!("can: {}", self.can());
        let ok = self.run_command("SendDog", Some(leader as i64), Vec3::ZERO);
        println!("SendDog -> {ok}");
        self.run_for(2, &|_| false);
        println!("can: {}", self.can());
        let stop = std::env::var("OE_STOP").unwrap_or_default();
        let digs = |a: &App| a.persons.iter().any(|p| p.busy_anim == Some("findperson"));
        let t = self.run_for(120, &digs);
        println!("  digs after {t} s");
        self.test_look = Some(spot);
        if stop == "dig" {
            self.run_for(1, &|_| false);
            return;
        }
        let found = |a: &App| a.persons.iter().any(|p| p.id == victim && !p.is_buried());
        let t = self.run_for(20, &found);
        println!("  found: {} after {t} s more", found(self));
        self.run_for(1, &|_| false);
        if stop == "found" {
            return;
        }
        let ok = self.run_command("CallDog", Some(leader as i64), Vec3::ZERO);
        println!("CallDog -> {ok}");
        let beside = |a: &App| {
            let l = a.persons.iter().find(|p| p.id == leader);
            let mut all = a.persons.iter();
            all.any(|p| p.dog && l.is_some_and(|l| l.position.distance(p.position) < 150.0))
        };
        let t = self.run_for(60, &beside);
        println!(
            "  back: {} after {t} s, linked {}",
            beside(self),
            linked(self)
        );
        self.test_look = self.persons.iter().find(|p| p.dog).map(|p| p.position);
    }

    /// `--scenario jump`: somebody at a window, and a jump pad below it.
    pub(super) fn test_jump(&mut self, vid: u32, crew: &[u32]) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let at = V2::new(self.camera.target.x, self.camera.target.y);
        let with = world.houses.iter().enumerate();
        let Some((n, house, pad)) = with
            .filter_map(|(n, h)| Some((n, h, h.jump?)))
            .min_by(|a, b| a.2.distance(at).total_cmp(&b.2.distance(at)))
        else {
            println!("no house to jump from");
            return;
        };
        println!("{} ({:.0} away)", n, pad.distance(at));
        let inside = house.entrance.map_or(pad, |e| e.back);
        let inside = house.nav.near_road(inside);
        for _ in 0..2 {
            let Some(id) = self.new_civilian(world.nav_person.near_road(pad)) else {
                return;
            };
            if let Some(p) = self.person_mut(id) {
                p.stop();
                p.actions.clear();
                p.ambient = false;
                p.position = inside;
                p.house = Some((n, house.floor));
                p.unit = "JUMPER".into();
                p.place(&world.map);
            }
        }
        let near = world.nav_person.near_road(pad + V2::new(500.0, 500.0));
        if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == vid) {
            v.stop();
            v.actions.clear();
            v.position = near;
            v.update_transform(&world.map);
        }
        self.selected_persons = crew.first().copied().into_iter().collect();
        for id in crew {
            if let Some(p) = self.person_mut(*id) {
                p.stop();
                p.actions.clear();
                p.position = near + V2::new(150.0, 100.0);
            }
        }
        self.run_for(1, &|_| false);
        println!("can: {}", self.can());
        let ok = self.run_command("GetJumppad", Some(vid as i64), Vec3::ZERO);
        println!("GetJumppad -> {ok}");
        let who = crew.first().copied().unwrap_or(0);
        let idle = move |a: &App| {
            let p = a.persons.iter().find(|p| p.id == who);
            p.is_some_and(|p| p.actions.is_idle())
        };
        self.run_for(30, &idle);
        println!("can: {}", self.can());
        let id = crate::fire::OBJECT_ID_BASE as i64 + house.object as i64;
        let ok = self.run_command("UseJumppad", Some(id), pad.extend(0.0));
        println!("UseJumppad -> {ok}");
        self.test_look = Some(pad);
        let jumps = |a: &App| {
            a.persons
                .iter()
                .any(|p| p.jump.is_some_and(|j| j.time > 0.7))
        };
        let t = self.run_for(60, &jumps);
        println!("  first jump after {t} s");
        if std::env::var_os("OE_STOP").is_some() {
            return;
        }
        self.run_for(20, &|_| false);
        for p in self.persons.iter().filter(|p| p.unit == "JUMPER") {
            println!("  outside: {}, hurt: {}", p.house.is_none(), p.is_down());
        }
        let pad_id = self.things.list.iter().find(|t| t.is_jumppad());
        let pad_id = pad_id.map(|t| t.id as i64);
        let ok = self.run_command("PickUp", pad_id, pad.extend(0.0));
        println!("PickUp -> {ok}");
        self.run_for(30, &idle);
        let has = self.persons.iter().find(|p| p.id == who);
        println!("  equipment {}", has.map_or(0, |p| p.equipment));
    }

    /// `--scenario pull`: drag something out of the way.
    pub(super) fn test_pull(&mut self, crew: &[u32]) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let strong = crew.iter().copied().find(|id| {
            let all = self.unit_commands(*id);
            all.iter().any(|c| c.eq_ignore_ascii_case("Pull"))
        });
        let Some(who) = strong else {
            println!("nobody can pull");
            return;
        };
        let at = self.person_mut(who).map_or(V2::ZERO, |p| p.position);
        let reach = |t: &things::Thing| {
            let end = world.nav_person.find_path(at, t.beside(at, 45.0));
            let end = end.and_then(|p| p.last().copied());
            end.is_some_and(|e| e.distance(t.beside(at, 45.0)) < 60.0)
        };
        let mut all: Vec<(f32, u32)> = self
            .things
            .list
            .iter()
            .filter(|t| t.has("OF_PULLABLE") && !t.gone)
            .map(|t| (t.center().truncate().distance(at), t.id))
            .collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let found = all.iter().take(40);
        let mut found = found.filter(|t| self.things.get(t.1 as i64).is_some_and(reach));
        let Some(&(far, id)) = found.next() else {
            println!("nothing to pull ({} things)", all.len());
            return;
        };
        let t = self.things.get(id as i64).expect("just found");
        println!("{} ({far:.0} away)", t.prototype);
        let (start, center) = (t.beside(at, 45.0), t.center());
        if let Some(p) = self.person_mut(who) {
            p.position = start + (start - center.truncate()).normalize_or(V2::X) * 200.0;
            p.position = world.nav_person.near_road(p.position);
        }
        self.selected_persons = vec![who];
        println!("can: {}", self.can());
        let ok = self.run_command("Pull", Some(id as i64), center);
        println!("Pull -> {ok}");
        let holds = move |a: &App| a.persons.iter().any(|p| p.id == who && p.pulls);
        let t = self.run_for(20, &holds);
        println!("  holds it: {} after {t} s", holds(self));
        println!("can: {}", self.can());
        let me = self.person_mut(who).map_or(V2::ZERO, |p| p.position);
        let to = me + (me - center.truncate()).normalize_or(V2::X) * 500.0 + V2::new(200.0, 0.0);
        let to = world.nav_person.near_road(to);
        let ok = self.run_command("MoveTo", Some(FLOOR_ID), to.extend(0.0));
        println!("MoveTo -> {ok}");
        self.run_for(4, &|_| false);
        self.test_look = self
            .persons
            .iter()
            .find(|p| p.id == who)
            .map(|p| p.position);
        if std::env::var_os("OE_STOP").is_some() {
            return;
        }
        self.run_for(20, &|_| false);
        let ok = self.run_command("StopPull", Some(who as i64), Vec3::ZERO);
        println!("StopPull -> {ok}");
        self.run_for(4, &|_| false);
        let t = self.things.get(id as i64).expect("still there");
        println!(
            "  moved {:.0} cm, on its own: {}",
            t.center().distance(center),
            t.on.is_none()
        );
    }
}
