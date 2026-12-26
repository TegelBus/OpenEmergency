//! Crew members and other persons walking around the map.

use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use oe_assets::nav::NavGrid;
use oe_assets::world::WorldAsset;
use oe_assets::PersonAsset;
use oe_formats::e4m::Map;

use crate::world_renderer::{FrameScene, Ring, SkinnedModel};

/// World units per second.
const WALK_SPEED: f32 = 95.0;
const RUN_SPEED: f32 = 260.0;
/// Paths longer than this are run.
const RUN_DISTANCE: f32 = 900.0;
const SWIM_SPEED: f32 = 70.0;
/// Seconds it takes to get to the bottom, or up again.
const DIVE_TIME: f32 = 2.0;
/// Seconds it takes to pull somebody out of a wreck.
const PULL_TIME: f32 = 1.6;
const TURN_RATE: f32 = 9.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Task {
    Idle,
    Moving,
    /// Walking to a vehicle to get in.
    Boarding(u32),
}

pub struct Person {
    /// Name scripts know it by.
    pub name: String,
    /// The group of texts they pick from when spoken to.
    pub talk: Option<String>,
    /// The player can select and command this person.
    pub selectable: bool,
    pub id: u32,
    /// Personnel id from unit.xml (FIREFIGHTER, DOCTOR, …).
    pub unit: String,
    /// Name for the panel, e.g. "Fire Fighter".
    pub title: String,
    pub asset: Arc<PersonAsset>,
    pub position: Vec2,
    pub heading: f32,
    pub path: Vec<Vec2>,
    pub next: usize,
    pub running: bool,
    pub task: Task,
    pub anim: &'static str,
    pub anim_time: f32,
    pub moving: bool,
    pub transform: Mat4,
    /// The house the person is in, and the height of its floor.
    pub house: Option<(usize, f32)>,
    /// Doors on the way: after this corner of the path the person is in …
    pub doors: Vec<(usize, Option<(usize, f32)>)>,
    /// Below a bridge, not on it.
    pub below: bool,
    /// Inside a house nobody has looked into yet.
    pub unseen: bool,
    /// Whom they cannot get to, so that they look for somebody else.
    pub beyond: Vec<u32>,
    /// Seconds in the showers of a decontamination vehicle.
    pub washed: f32,
    /// Lay down the last time their orders were looked at.
    pub was_down: bool,
    /// The vehicle the person is sitting in.
    pub in_vehicle: Option<u32>,
    pub actions: crate::actions::ActionList,
    /// Commands from the prototype, changed by scripts.
    pub commands: Vec<String>,
    /// `EQUIP_…` value of what the person carries (0: nothing).
    pub equipment: i64,
    /// Animation while standing and working (extinguishing, treating…).
    pub busy_anim: Option<&'static str>,
    pub health: Health,
    /// Whoever carries this person.
    pub carried_by: Option<u32>,
    /// Lies in `in_vehicle` as a patient instead of sitting there as crew.
    pub patient: bool,
    /// Hidden by a script (a mod's stretcher shows the patient itself).
    pub hidden: bool,
    /// Standing in the basket of this ladder.
    pub basket: Option<u32>,
    /// Hanging on a rope, with the hands at this height.
    pub aloft: Option<f32>,
    /// The map put them up here: a window, a roof; until they move.
    pub ledge: Option<(Vec2, f32)>,
    /// Wants to get out of it, and go there.
    pub basket_exit: Option<Vec2>,
    /// What it holds: equipment number and model.
    pub in_hand: (i64, Option<Arc<oe_assets::ModelAsset>>),
    /// Whether it hangs from the arm, in the animation of this name.
    hangs: (&'static str, bool),
    /// What a script lets them do: once, if it is something one does once.
    pub posed: Option<&'static str>,
    /// Taking aim with a rifle.
    pub aiming: bool,
    /// `ROLE_…`: 1 civilian, 2 squad, 3 gangster, 4 drowning, 5 animal.
    pub role: i32,
    /// The officer who leads this person along.
    pub arrested_by: Option<u32>,
    /// The hydrant or vehicle this person's fire hose is connected to.
    pub hose: Option<u32>,
    /// Murdered, and nobody has looked at the body yet.
    pub victim: bool,
    /// Trapped in this crashed vehicle.
    pub trapped_in: Option<u32>,
    /// Being pulled out of a wreck: from where, to where, for how long already.
    pub pulled: Option<(Vec2, Vec2, f32)>,
    /// In the water and unable to get out.
    pub drowning: bool,
    pub in_water: bool,
    /// The corner of the path after which the person is in the water.
    pub swim_from: Option<usize>,
    /// Brings somebody along through the water.
    pub tows: bool,
    /// Seconds spent below the surface, and how long it will be.
    pub dive: Option<(f32, f32)>,
    /// A passer-by the game moves around.
    pub ambient: bool,
    /// Told to stop, for so many more seconds.
    pub held: f32,
    /// Follows one of the map's walking routes.
    pub on_route: bool,
    /// Walks or flies along a path of the map, over and over.
    pub stroll: Option<Stroll>,
    /// What they do when there is nothing to do, if not the usual thing.
    pub stance: Option<&'static str>,
    /// Seconds until a passer-by or suspect walks on.
    pub pause: f32,
    /// Seconds of work done on the current action.
    pub work: f32,
    /// Slower than the crews when below 1.
    pub pace: f32,
    /// A rescue dog.
    pub dog: bool,
    /// How far a dog smells somebody.
    pub scent_range: f32,
    /// A dog has found this person.
    pub found: bool,
    /// Drags something heavy …
    pub pulls: bool,
    /// … away from it, in this direction.
    pub facing: Option<f32>,
    /// On the way down to a jump pad.
    pub jump: Option<crate::app::helpers::Jump>,
    /// Attacks others, and how.
    pub danger: Option<crate::app::foes::Danger>,
    pub aim: crate::app::foes::Aim,
    pub nerves: crate::app::fear::Nerves,
    /// Seconds until the next attack.
    pub reload: f32,
    pub script: ScriptState,
}

/// What scripts store on an actor.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScriptState {
    pub user_data: i64,
    /// Flags set with `SetFlag`, on top of the prototype's.
    pub flags: Vec<i64>,
    pub behaviour: i64,
    /// Child objects switched on or off (`SetChildEnabled`), lower case.
    pub children: std::collections::HashMap<String, bool>,
}

/// Somebody on a path of the map.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Stroll {
    /// Index into `Map::paths`.
    pub path: usize,
    /// On the way back.
    pub back: bool,
    /// For birds: how high they are at every point of their way.
    pub heights: Vec<f32>,
}

/// `EQUIP_PISTOL`
const PISTOL: i64 = 64;
/// `EQUIP_FIREAXE`
const AXE: i64 = 512;
/// `EQUIP_BOTTLE`
const BOTTLE: i64 = 65536;
/// `EQUIP_RIFLE`
const RIFLE: i64 = 128;

/// The services of `SquadType`.
pub const FIRE_BRIGADE: i32 = 1;
pub const POLICE: i32 = 2;
pub const RESCUE: i32 = 3;
pub const TECHNICAL: i32 = 4;

/// Full health; scripts use the same scale (`GetLife() < 500`).
pub const MAX_LIFE: f32 = 1000.0;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Health {
    pub life: f32,
    /// Needs a doctor, and after that a hospital.
    pub injured: bool,
    /// Life lost per second while untreated.
    pub drain: f32,
    /// The same with something dangerous on them.
    #[serde(default)]
    pub poison: f32,
    /// Life won per second under a doctor's hands.
    pub gain: f32,
    /// A doctor has looked at the patient, who may now be transported.
    pub classified: bool,
    /// Being treated right now.
    pub healing: bool,
    /// Strength of somebody who is well; without any left they collapse.
    pub energy: f32,
    /// Got something dangerous on them.
    pub contaminated: bool,
}

impl Default for Health {
    fn default() -> Health {
        Health {
            life: MAX_LIFE,
            injured: false,
            drain: 2.0,
            poison: 2.0,
            gain: 10.0,
            classified: false,
            healing: false,
            energy: MAX_LIFE,
            contaminated: false,
        }
    }
}

impl Health {
    pub fn dead(&self) -> bool {
        self.life <= 0.0
    }

    pub fn injure(&mut self, life: f32) {
        self.life = life.clamp(1.0, MAX_LIFE);
        self.injured = true;
        self.classified = false;
    }

    /// Smoke, heat or a blow; true when that is too much.
    pub fn hurt(&mut self, amount: f32) -> bool {
        if self.injured || self.dead() {
            return false;
        }
        self.energy = (self.energy - amount).max(0.0);
        if self.energy <= 0.0 {
            self.injure(MAX_LIFE * 0.8);
            return true;
        }
        false
    }

    /// One step; true when the person dies in it.
    pub fn update(&mut self, dt: f32) -> bool {
        if self.contaminated && !self.injured && !self.dead() {
            self.hurt(self.poison * dt);
            return false;
        }
        if !self.injured || self.dead() {
            return false;
        }
        if self.healing {
            self.life = (self.life + self.gain * dt).min(MAX_LIFE);
        } else if self.life < MAX_LIFE || !self.classified {
            // once a doctor brought them back to full life they stay stable
            let drain = match self.contaminated {
                true => self.drain.max(self.poison),
                false => self.drain,
            };
            self.life = (self.life - drain * dt).max(0.0);
        }
        self.dead()
    }

    pub fn percent(&self) -> i32 {
        (self.life / MAX_LIFE * 100.0).ceil() as i32
    }
}

fn wrap_angle(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

/// Animations of those who lie there.
fn is_lying(name: &str) -> bool {
    ["laying", "unconscious", "die", "dead"]
        .iter()
        .any(|w| name.starts_with(w))
}

impl Person {
    pub fn new(
        id: u32,
        unit: &str,
        title: &str,
        asset: Arc<PersonAsset>,
        position: Vec2,
        heading: f32,
    ) -> Person {
        let commands = asset.commands.clone();
        let role = asset.role;
        let mut p = Person {
            id,
            unit: unit.to_string(),
            title: title.to_string(),
            position,
            heading,
            path: Vec::new(),
            next: 0,
            running: false,
            task: Task::Idle,
            anim: "idle",
            anim_time: (id as f32 * 977.0) % 5000.0,
            moving: false,
            transform: Mat4::IDENTITY,
            house: None,
            doors: Vec::new(),
            below: false,
            unseen: false,
            beyond: Vec::new(),
            washed: 0.0,
            was_down: false,
            in_vehicle: None,
            actions: Default::default(),
            commands: Vec::new(),
            // sharpshooters never let go of their rifle
            equipment: if asset.idle.contains("rifle") {
                RIFLE
            } else {
                0
            },
            asset,
            busy_anim: None,
            health: Health::default(),
            carried_by: None,
            patient: false,
            hidden: false,
            basket: None,
            aloft: None,
            ledge: None,
            basket_exit: None,
            in_hand: (0, None),
            hangs: ("", true),
            posed: None,
            aiming: false,
            role,
            arrested_by: None,
            victim: false,
            hose: None,
            trapped_in: None,
            pulled: None,
            drowning: false,
            in_water: false,
            swim_from: None,
            tows: false,
            dive: None,
            ambient: false,
            held: 0.0,
            on_route: false,
            stroll: None,
            stance: None,
            pause: 0.0,
            work: 0.0,
            pace: 1.0,
            dog: false,
            scent_range: 1500.0,
            found: false,
            pulls: false,
            facing: None,
            jump: None,
            danger: None,
            aim: Default::default(),
            nerves: Default::default(),
            reload: 0.0,
            script: Default::default(),
            name: unit.to_string(),
            selectable: true,
            talk: None,
        };
        p.commands = commands;
        p.dog = p.file_name().starts_with("rescuedog");
        p
    }

    /// File name of the prototype, in lower case.
    pub fn file_name(&self) -> String {
        let path = self.asset.prototype.to_lowercase();
        path.rsplit('/').next().unwrap_or_default().to_string()
    }

    pub fn leads_dog(&self) -> bool {
        self.file_name().starts_with("leaderrescuedog")
    }

    /// Under snow or rubble: only a dog finds this person.
    pub fn is_buried(&self) -> bool {
        self.script.flags.contains(&crate::app::helpers::HIDDEN)
    }

    /// Something lies on them.
    pub fn is_pinned(&self) -> bool {
        self.script.flags.contains(&crate::app::helpers::BLOCKED)
    }

    /// Trained to dive (and so to go into the water)?
    pub fn is_diver(&self) -> bool {
        self.commands
            .iter()
            .any(|c| c.to_lowercase().starts_with("dive"))
    }

    /// Where this person can go outside.
    fn nav<'a>(&self, world: &'a WorldAsset) -> &'a oe_assets::nav::NavGrid {
        if self.is_diver() {
            &world.nav_diver
        } else {
            &world.nav_person
        }
    }

    /// The way there for somebody outside. Divers get into and out of the
    /// water at its edge, so that it is clear who is on a bridge and who is
    /// below it. Also gives the corner after which they are in the water.
    fn route(
        &self,
        world: &WorldAsset,
        from: Vec2,
        to: Vec2,
    ) -> Option<(Vec<Vec2>, Option<usize>)> {
        let nav = self.nav(world);
        let wet = world.can_dive(to) && self.is_diver();
        let z = (self.below && from == self.position).then_some(self.transform.w_axis.z);
        if wet == self.in_water {
            return Some((nav.find_path_at(from, z, to)?, self.in_water.then_some(0)));
        }
        let map = &world.map;
        let dry = |p: Vec2| map.water_at(p.x, p.y).is_none() && map.deck_at(p.x, p.y).is_none();
        let edge = world
            .nav_person
            .nearest_where(if wet { to } else { from }, dry)?;
        let (first, second) = if wet {
            (&world.nav_person, nav)
        } else {
            (nav, &world.nav_person)
        };
        let mut path = first.find_path_at(from, z, edge)?;
        let corner = path.len();
        path.extend(second.find_path(edge, to)?.into_iter().skip(1));
        Some((path, wet.then_some(corner)))
    }

    /// Go to a spot, and out of the house if it is not in there.
    pub fn walk_to(&mut self, world: &WorldAsset, to: Vec2) -> bool {
        let stay = self
            .house
            .map(|h| h.0)
            .filter(|&h| world.houses.get(h).is_some_and(|h| h.contains(to)));
        self.walk_into(world, to, stay)
    }

    /// Go to a spot inside `house`, or outside for `None`, through the
    /// doors on the way.
    pub fn walk_into(&mut self, world: &WorldAsset, to: Vec2, house: Option<usize>) -> bool {
        self.doors.clear();
        let mut swim_from = None;
        let here = self.house.map(|h| h.0);
        let mut path = vec![self.position];
        let mut doors = Vec::new();
        let ok = (|| {
            if here == house {
                path = match here {
                    Some(h) => world.houses[h].nav.find_path(self.position, to)?,
                    None => {
                        let (way, corner) = self.route(world, self.position, to)?;
                        swim_from = corner;
                        way
                    }
                };
                return Some(());
            }
            if let Some(h) = here {
                // out first
                let h = &world.houses[h];
                let e = h.ground_entrance()?;
                path = h.nav.find_path(self.position, e.back)?;
                path.extend([e.door.truncate(), e.front]);
                doors.push((path.len() - 2, None));
            }
            let from = *path.last()?;
            match house {
                None => {
                    let (way, corner) = self.route(world, from, to)?;
                    swim_from = corner.map(|c| c + path.len() - 1);
                    path.extend(way.into_iter().skip(1));
                }
                Some(i) => {
                    let h = &world.houses[i];
                    let e = h.ground_entrance()?;
                    path.extend(self.route(world, from, e.front)?.0.into_iter().skip(1));
                    path.extend([e.front, e.door.truncate()]);
                    doors.push((path.len() - 1, Some((i, h.floor))));
                    path.extend(h.nav.find_path(e.back, to)?);
                }
            }
            Some(())
        })();
        if ok.is_none() {
            return false;
        }
        self.doors = doors;
        self.swim_from = swim_from;
        match Some(path) {
            Some(path) if path.len() >= 2 => {
                let length: f32 = path.windows(2).map(|w| w[0].distance(w[1])).sum();
                self.running = length > RUN_DISTANCE;
                self.path = path;
                self.next = 1;
                self.task = Task::Moving;
                true
            }
            Some(_) => {
                self.stop();
                true
            }
            None => false,
        }
    }

    /// Sits in vehicle `v` as crew (not as a patient).
    pub fn rides_in(&self, v: u32) -> bool {
        self.in_vehicle == Some(v) && !self.patient && !self.dog
    }

    /// Standing or lying on the map by themselves.
    pub fn on_foot(&self) -> bool {
        self.in_vehicle.is_none() && self.carried_by.is_none() && !self.hidden
    }

    /// Lying down: hurt or dead.
    pub fn is_down(&self) -> bool {
        self.health.injured || self.health.dead()
    }

    /// The service they work for, as their own file says it: every mod names
    /// its people in its own language.
    pub fn serves(&self, service: i32) -> bool {
        self.asset.role == 2 && self.asset.squad_type == service
    }

    pub fn is_engineer(&self) -> bool {
        self.serves(TECHNICAL)
    }

    /// Two people with a stretcher between them.
    pub fn is_paramedic_team(&self) -> bool {
        self.serves(RESCUE) && self.asset.bones.len() > 30
    }

    pub fn is_doctor(&self) -> bool {
        let heals = |c: &String| c.eq_ignore_ascii_case("Heal");
        let file = self.asset.prototype.to_lowercase();
        self.serves(RESCUE)
            && !self.is_paramedic_team()
            && (self.asset.commands.iter().any(heals) || file.contains("doctor"))
    }

    /// The `PT_…` of the scripts for somebody whose file has a name of its
    /// own.
    pub fn trade(&self) -> &'static str {
        let has = |c: &str| {
            self.asset
                .commands
                .iter()
                .any(|k| k.eq_ignore_ascii_case(c))
        };
        match self.asset.squad_type {
            _ if self.asset.role != 2 => "PT_NOSQUAD",
            FIRE_BRIGADE if self.sealed() => "PT_FIREFIGHTER_ABC",
            FIRE_BRIGADE => "PT_FIREFIGHTER_NORMAL",
            POLICE => "PT_POLICEMEN",
            RESCUE if self.is_doctor() => "PT_DOCTOR",
            RESCUE if self.is_paramedic_team() => "PT_PARAMEDIC",
            RESCUE if has("SendDog") => "PT_LEADERRESCUEDOG",
            TECHNICAL => "PT_ENGINEER",
            _ => "PT_UNKNOWN",
        }
    }

    /// Put the person somewhere outside.
    pub fn outdoors(&mut self) {
        self.house = None;
        self.doors.clear();
    }

    pub fn stop(&mut self) {
        self.swim_from = None;
        self.doors.clear();
        self.path.clear();
        self.next = 0;
        self.task = Task::Idle;
    }

    pub fn is_moving(&self) -> bool {
        self.next < self.path.len()
    }

    /// Returns true when the person has reached the end of its path.
    pub fn update(&mut self, dt: f32, map: &Map) -> bool {
        let mut arrived = false;
        self.slide_out(dt);
        self.wade(map);
        let speed = match (self.in_water, self.running) {
            (true, _) => SWIM_SPEED,
            _ if self.pulls => WALK_SPEED * 0.7,
            (_, true) => RUN_SPEED,
            _ => WALK_SPEED,
        };
        self.held = (self.held - dt).max(0.0);
        let pace = if self.held > 0.0 { 0.0 } else { self.pace };
        let mut step = speed * pace * dt;
        let was_moving = self.is_moving();
        let was = self.position;
        while self.next < self.path.len() && step > 0.0 {
            let target = self.path[self.next];
            let to = target - self.position;
            let dist = to.length();
            if dist <= step {
                self.position = target;
                step -= dist;
                self.next += 1;
                if self.doors.first().is_some_and(|d| d.0 < self.next) {
                    self.house = self.doors.remove(0).1;
                }
                continue;
            }
            let want = to.y.atan2(to.x);
            let diff = wrap_angle(want - self.heading);
            self.heading = wrap_angle(self.heading + diff.clamp(-TURN_RATE * dt, TURN_RATE * dt));
            // turn on the spot first when facing the wrong way
            if diff.abs() < 1.2 {
                self.position += to / dist * step;
            }
            step = 0.0;
        }
        if self.position != was {
            self.below = crate::units::goes_below(map, was, self.position, self.below);
        }
        if was_moving && !self.is_moving() {
            self.wade(map);
            self.path.clear();
            self.swim_from = None;
            self.next = 0;
            arrived = true;
            if self.task == Task::Moving {
                self.task = Task::Idle;
            }
        }
        let moving = self.is_moving() && self.held <= 0.0;
        let equipped = self.equipment != 0;
        let rifle = self.equipment == RIFLE;
        let gun = self.equipment == PISTOL;
        let axe = self.equipment == AXE;
        self.dive = self
            .dive
            .map(|(t, long)| (t + dt, long))
            .filter(|(t, long)| t < long && self.in_water);
        let anim: &'static str = match (moving, self.running, equipped) {
            _ if self.aloft.is_some() && self.is_down() => "victim_roping",
            _ if self.aloft.is_some() => "engineer_roping",
            _ if self.drowning && self.in_water && !self.health.dead() => {
                ["drown1", "drown2", "drown3"][self.id as usize % 3]
            }
            _ if self.in_water && self.is_down() => "swimpersonidle",
            _ if self.dive.is_some() => match self.dive {
                Some((t, _)) if t < DIVE_TIME => "diverdown",
                Some((t, long)) if t > long - DIVE_TIME => "diverup",
                _ => "diverswim",
            },
            _ if self.in_water && self.tows => {
                if moving {
                    "swimperson"
                } else {
                    "swimpersonidle"
                }
            }
            _ if self.in_water && moving => "swim",
            _ if self.in_water => "swimidle",
            _ if self.flies() => self.stance.unwrap_or("flying"),
            _ if self.is_down() && self.stance.is_some_and(is_lying) => {
                self.stance.unwrap_or_default()
            }
            _ if self.is_down() => {
                ["unconscious01", "unconscious02", "unconscious03"][self.id as usize % 3]
            }
            _ if self.pulls && moving => "dragheavyobj",
            _ if self.pulls && self.busy_anim.is_none() => "idleheavyobj",
            (false, _, _) => match self.busy_anim {
                Some(a) => a,
                None if self.stance.is_some() => self.stance.unwrap_or_default(),
                None if rifle && self.aiming => "targetrifle",
                None if rifle => "idlerifle",
                None if gun && self.aiming => "pistoltarget",
                None if gun => "idlegun",
                None if axe => "idleequipped2",
                None if self.equipment == BOTTLE => "drunkenwaiting",
                None if equipped => "idleequipped",
                None => crate::names::intern(&self.asset.idle),
            },
            (true, true, true) if rifle => "runrifle",
            (true, false, true) if rifle => "walkrifle",
            (true, true, true) if axe => "runequipped2",
            (true, false, true) if axe => "walkequipped2",
            (true, true, true) if gun => "rungun",
            (true, false, true) if gun => "walkgun",
            (true, true, true) => "runequipped",
            (true, true, false) => "run",
            (true, false, true) => "walkequipped",
            (true, false, false) => "walk",
        };
        if equipped && self.hangs.0 != anim {
            let hangs = self.asset.arm_hangs(self.asset.animation(anim));
            self.hangs = (anim, hangs);
        }
        if anim != self.anim {
            self.anim = anim;
            self.anim_time = 0.0;
        }
        if moving && !self.flies() && self.stance.is_some_and(|s| !s.starts_with("idle")) {
            self.stance = None;
        }
        self.moving = moving;
        self.anim_time += dt * 1000.0;
        if self.stance == Some(anim) && self.asset.plays_once(anim) {
            // they lay there already
            self.anim_time = f32::MAX;
        }
        let (x, y) = (self.position.x, self.position.y);
        let water = map.water_at(x, y).filter(|_| self.in_water);
        let z = match (self.house, water) {
            (Some(h), _) => h.1,
            _ if self.flies() => self.altitude(),
            _ if self.ledge.is_some_and(|l| l.0 == self.position) => {
                self.ledge.map_or(0.0, |l| l.1)
            }
            (_, Some(z)) => z - self.depth(z - map.terrain_at(x, y)),
            _ if self.below => map.terrain_at(x, y),
            _ => map.height_at(x, y),
        };
        // from the height of the seat down to the ground
        let z = z + self.pulled.map_or(0.0, |p| 45.0 * (1.0 - p.2));
        self.transform = Mat4::from_translation(Vec3::new(self.position.x, self.position.y, z))
            * Mat4::from_rotation_z(match self.facing {
                Some(a) if self.pulls => a,
                _ => self.heading,
            });
        arrived
    }

    /// A bird on its way through the air.
    pub fn flies(&self) -> bool {
        self.stroll.as_ref().is_some_and(|s| !s.heights.is_empty())
    }

    fn altitude(&self) -> f32 {
        let Some(s) = &self.stroll else { return 0.0 };
        let at = |i: usize| s.heights.get(i).or(s.heights.last()).copied();
        let (a, b) = (self.next.saturating_sub(1), self.next);
        let (from, to) = (at(a).unwrap_or(0.0), at(b).unwrap_or(0.0));
        let (Some(p), Some(q)) = (self.path.get(a), self.path.get(b)) else {
            return to;
        };
        let k = self.position.distance(*p) / p.distance(*q).max(1.0);
        from + (to - from) * k.clamp(0.0, 1.0)
    }

    /// Has the person got into the water, or out of it?
    fn wade(&mut self, map: &Map) {
        let (x, y) = (self.position.x, self.position.y);
        if self.swim_from.is_some_and(|i| self.next >= i.max(1)) {
            self.in_water = true;
        }
        let swims = self.drowning || self.in_water || self.is_diver();
        // whoever is on a bridge is not in the water below it
        self.in_water = swims
            && self.house.is_none()
            && self.basket.is_none()
            && map.water_at(x, y).is_some()
            && (self.in_water || self.drowning || map.deck_at(x, y).is_none());
    }

    /// How far below the surface: nothing, or while diving to the bottom.
    fn depth(&self, bottom: f32) -> f32 {
        let Some((t, long)) = self.dive else {
            return 0.0;
        };
        let k = (t / DIVE_TIME).min((long - t) / DIVE_TIME).clamp(0.0, 1.0);
        k * (bottom - 40.0).clamp(0.0, 250.0)
    }

    pub fn place(&mut self, map: &Map) {
        self.update(0.0, map);
    }

    /// Out of the wreck, through the hole where the door was.
    fn slide_out(&mut self, dt: f32) {
        let Some((from, to, t)) = self.pulled else {
            return;
        };
        let t = t + dt / PULL_TIME;
        self.pulled = (t < 1.0 && self.carried_by.is_none()).then_some((from, to, t));
        if self.carried_by.is_none() {
            self.position = from.lerp(to, t.min(1.0));
        }
    }

    pub fn center(&self) -> Vec3 {
        self.transform
            .transform_point3(Vec3::Z * self.asset.height * 0.5)
    }

    /// Where something is that this person holds.
    pub fn grip(&self) -> Option<glam::Mat4> {
        Some(self.transform * self.asset.hand(&self.pose(), self.hangs.1)?)
    }

    fn pose(&self) -> oe_assets::person::Pose {
        let anim = self.asset.animation(self.anim).or_else(|| {
            self.asset
                .animation(if self.moving { "walk" } else { "idle" })
        });
        let posed = self.posed == Some(self.anim) || self.stance == Some(self.anim);
        let once = posed && self.asset.plays_once(self.anim);
        self.asset.pose(anim, self.anim_time, !once)
    }

    pub fn draw(&self, scene: &mut FrameScene, selected: bool) {
        let pose = self.pose();
        scene.skinned.push(SkinnedModel {
            model: self.asset.model.clone(),
            surfaces: self.asset.skin(&pose),
            transform: self.transform,
        });
        if let (Some(tool), Some(hand)) = (&self.in_hand.1, self.asset.hand(&pose, self.hangs.1)) {
            scene.dynamic.push(crate::world_renderer::DynamicModel {
                model: tool.clone(),
                transform: self.transform * hand,
            });
        }
        for c in &self.asset.children {
            // named ones only appear when a script says so
            let on = self.script.children.get(&c.name).copied();
            if on.unwrap_or(c.name.is_empty()) {
                scene.dynamic.push(crate::world_renderer::DynamicModel {
                    model: c.model.clone(),
                    transform: self.transform * c.local,
                });
            }
        }
        if self.health.injured && !self.health.dead() && self.carried_by.is_none() {
            // red while in danger, green once stable
            let k = self.health.life / MAX_LIFE;
            scene.rings.push(Ring {
                center: self.transform.transform_point3(Vec3::ZERO),
                radius: 48.0,
                color: [1.0 - 0.75 * k, 0.2 + 0.7 * k, 0.2, 0.9],
            });
        }
        if selected {
            scene.rings.push(Ring {
                center: self.transform.transform_point3(Vec3::ZERO),
                radius: 32.0,
                color: [0.35, 0.95, 0.45, 1.0],
            });
        }
    }
}

/// The person under a ray, if any: (distance along the ray, id).
pub fn pick_person(persons: &[Person], origin: Vec3, dir: Vec3) -> Option<(f32, u32)> {
    let mut best: Option<(f32, u32)> = None;
    for p in persons
        .iter()
        .filter(|p| p.on_foot() && !p.unseen && !p.hidden && !p.is_buried())
    {
        let c = p.center();
        let mut c = c;
        if p.is_down() {
            c.z -= p.asset.height * 0.4;
        }
        let r = p.asset.height * 0.4;
        let t = (c - origin).dot(dir);
        if t < 0.0 {
            continue;
        }
        if (origin + dir * t).distance_squared(c) <= r * r && best.is_none_or(|b| t < b.0) {
            best = Some((t, p.id));
        }
    }
    best
}

/// Spots around `center` for a group, so they don't all stand on one point.
pub fn formation(center: Vec2, count: usize, spacing: f32) -> Vec<Vec2> {
    let cols = (count as f32).sqrt().ceil().max(1.0) as usize;
    (0..count)
        .map(|i| {
            let (x, y) = ((i % cols) as f32, (i / cols) as f32);
            let off = (cols as f32 - 1.0) / 2.0;
            center + Vec2::new((x - off) * spacing, (y - off) * spacing)
        })
        .collect()
}

/// Units with nothing to do make room for each other.
pub fn spread(persons: &mut [Person], nav: &NavGrid, dt: f32) {
    /// Room for one, cm.
    const ROOM: f32 = 45.0;
    let idle = |p: &Person| {
        p.selectable
            && p.on_foot()
            && !p.is_down()
            && !p.is_moving()
            && (p.actions.is_idle()
                || matches!(
                    p.actions.current,
                    Some(crate::actions::Action::Extinguish(..))
                ))
            && p.house.is_none()
            && p.basket.is_none()
            && p.aloft.is_none()
            && p.jump.is_none()
            && p.arrested_by.is_none()
    };
    let who: Vec<usize> = (0..persons.len()).filter(|i| idle(&persons[*i])).collect();
    for (n, &i) in who.iter().enumerate() {
        for &k in &who[n + 1..] {
            let d = persons[k].position - persons[i].position;
            let far = d.length();
            if far >= ROOM {
                continue;
            }
            // on the very same spot: each its own way
            let way = d.try_normalize();
            let way = way.unwrap_or_else(|| Vec2::from_angle(persons[k].id as f32 * 2.4));
            let step = way * ((ROOM - far) * 0.5).min(35.0 * dt);
            for (p, s) in [(i, -step), (k, step)] {
                let to = persons[p].position + s;
                if nav.is_free(to) || !nav.is_free(persons[p].position) {
                    persons[p].position = to;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formation_is_centred() {
        let f = formation(Vec2::new(100.0, 100.0), 4, 50.0);
        let mean = f.iter().copied().sum::<Vec2>() / 4.0;
        assert!(mean.distance(Vec2::new(100.0, 100.0)) < 1e-3);
        assert_eq!(formation(Vec2::ZERO, 1, 50.0), vec![Vec2::ZERO]);
    }
}

#[cfg(test)]
mod health_tests {
    use super::*;

    #[test]
    fn injured_treated_stable() {
        let mut h = Health::default();
        assert!(!h.update(1000.0), "a healthy person loses nothing");
        h.injure(500.0);
        h.update(10.0);
        assert_eq!(h.life, 480.0);
        h.healing = true;
        h.update(60.0);
        assert_eq!(h.life, MAX_LIFE);
        h.healing = false;
        h.classified = true;
        h.update(1000.0);
        assert_eq!(h.life, MAX_LIFE, "stable patients stay stable");
    }

    #[test]
    fn untreated_dies_once() {
        let mut h = Health::default();
        h.injure(100.0);
        assert!(h.update(60.0));
        assert!(h.dead());
        assert!(!h.update(1.0));
    }
}
