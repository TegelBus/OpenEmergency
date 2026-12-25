//! Saved games: everything on the map, as a small JSON file.
//!
//! Units keep driving and walking where they were going; what they were
//! doing (treating, extinguishing, …) starts again after loading. In a
//! mission the variables of its script are saved, too. Equipment, flags and
//! behaviour are stored by their script names, because their numbers can
//! differ from one start to the next.
//! (Part of `App`.)

use super::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const VERSION: u32 = 1;
/// The file F5 writes and F9 reads.
const QUICK: &str = "quicksave";

#[derive(Serialize, Deserialize)]
pub struct Save {
    version: u32,
    #[serde(rename = "mod")]
    active_mod: Option<String>,
    map: String,
    title: String,
    time: f32,
    #[serde(default)]
    clock: Option<f32>,
    /// Which weather, and for how long still.
    #[serde(default)]
    weather: Option<(usize, f32)>,
    next_id: u32,
    next_incident: f32,
    money: i64,
    #[serde(default)]
    fleet: Option<HashMap<String, u32>>,
    #[serde(default)]
    difficulty: crate::events::Difficulty,
    #[serde(default)]
    challenge: bool,
    /// The mission's script, and what scripts keep in the engine.
    #[serde(default)]
    run: Option<super::campaign::SavedRun>,
    #[serde(default)]
    kept: Option<crate::mission::MissionState>,
    #[serde(default)]
    effects: Vec<(u32, bool, bool, f32)>,
    #[serde(default)]
    bridges: Vec<(usize, f32)>,
    #[serde(default)]
    lit: std::collections::BTreeSet<u32>,
    #[serde(default)]
    thing_states: Vec<(u32, SavedState)>,
    #[serde(default)]
    script_events: Vec<(i64, String)>,
    #[serde(default)]
    crews: std::collections::BTreeMap<String, Vec<String>>,
    /// Between two missions of the campaign.
    #[serde(default)]
    round: Option<super::round::Progress>,
    score: i64,
    arrests: usize,
    #[serde(default)]
    crashes: Vec<String>,
    rescued: usize,
    camera: [f32; 5],
    vehicles: Vec<SavedVehicle>,
    persons: Vec<SavedPerson>,
    /// Map objects of the houses somebody has been in.
    #[serde(default)]
    open_houses: Vec<usize>,
    #[serde(default)]
    locks: Option<super::houses::Locks>,
    fires: Vec<crate::fire::SavedPoint>,
    #[serde(default)]
    incidents: Vec<super::incidents::Incident>,
    #[serde(default)]
    solved: usize,
    objects: Vec<SavedObject>,
    /// Things on the map that were moved or taken away.
    #[serde(default)]
    things: Vec<things::SavedThing>,
    objectives: Vec<(String, bool)>,
    groups: [Vec<u32>; 6],
}

#[derive(Serialize, Deserialize)]
struct SavedState {
    user_data: i64,
    flags: Vec<String>,
    behaviour: Option<String>,
    children: std::collections::BTreeMap<String, bool>,
}

#[derive(Serialize, Deserialize)]
struct SavedVehicle {
    id: u32,
    name: String,
    unit: String,
    prototype: String,
    selectable: bool,
    position: [f32; 2],
    heading: f32,
    max_speed: f32,
    path: Vec<[f32; 2]>,
    next: usize,
    blue_lights: bool,
    light_on: bool,
    siren: bool,
    leaving: bool,
    crew: Vec<String>,
    capacity: usize,
    transports: usize,
    ambient: bool,
    #[serde(default)]
    route: Option<usize>,
    wreck: bool,
    energy: f32,
    #[serde(default)]
    toughness: Option<f32>,
    #[serde(default)]
    smoke: Option<units::Smoke>,
    flies: bool,
    altitude: f32,
    #[serde(default)]
    below: bool,
    flight: Option<([f32; 2], bool)>,
    #[serde(default)]
    raid: Option<fire_plane::Raid>,
    loaded_on: Option<u32>,
    #[serde(default)]
    hangs: Option<f32>,
    /// Turned, raised, out and cable, when the crane is at work.
    #[serde(default)]
    crane: Option<[f32; 4]>,
    #[serde(default)]
    rope: Option<rope::Rope>,
    #[serde(default)]
    bucket_down: bool,
    #[serde(default)]
    boat_gone: bool,
    #[serde(default)]
    from_base: Option<String>,
    #[serde(default)]
    garage: Option<[f32; 2]>,
    installed: bool,
    /// Map object of the house the ladder stands at.
    #[serde(default)]
    install_target: Option<usize>,
    cannon: bool,
    /// Turned, raised and out, when the ladder is up.
    #[serde(default)]
    ladder: Option<[f32; 3]>,
    commands: Vec<String>,
    state: SavedState,
    #[serde(default)]
    more: Option<MoreVehicle>,
}

/// What earlier versions did not save.
#[derive(Serialize, Deserialize)]
struct MoreVehicle {
    orders: Vec<Action>,
    hidden: bool,
    script_speed: Option<f32>,
    stolen: bool,
    blinker: i64,
    held_up: f32,
    part_anim: Option<(String, f32)>,
    hatch: Option<(bool, f32)>,
    follow: Option<u32>,
}

#[derive(Serialize, Deserialize)]
struct MorePerson {
    orders: Vec<Action>,
    health: crate::persons::Health,
    unseen: bool,
    busy_anim: Option<String>,
    aloft: Option<f32>,
    aiming: bool,
    tows: bool,
    held: f32,
    pause: f32,
    found: bool,
    pulls: bool,
    facing: Option<f32>,
    jump: Option<super::helpers::Jump>,
    danger: Option<super::foes::Danger>,
    #[serde(default)]
    aim: super::foes::Aim,
    #[serde(default)]
    nerves: super::fear::Nerves,
    #[serde(default)]
    talk: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct SavedPerson {
    id: u32,
    name: String,
    unit: String,
    title: String,
    prototype: String,
    selectable: bool,
    position: [f32; 2],
    heading: f32,
    path: Vec<[f32; 2]>,
    next: usize,
    running: bool,
    in_vehicle: Option<u32>,
    /// The house (map object) and the doors still to come.
    #[serde(default)]
    house: Option<usize>,
    #[serde(default)]
    doors: Vec<(usize, Option<usize>)>,
    boarding: Option<u32>,
    commands: Vec<String>,
    equipment: Option<String>,
    life: f32,
    injured: bool,
    drain: f32,
    gain: f32,
    classified: bool,
    carried_by: Option<u32>,
    patient: bool,
    hidden: bool,
    #[serde(default)]
    basket: Option<u32>,
    role: i32,
    arrested_by: Option<u32>,
    hose: Option<u32>,
    trapped_in: Option<u32>,
    #[serde(default)]
    victim: bool,
    #[serde(default)]
    drowning: bool,
    #[serde(default)]
    in_water: bool,
    #[serde(default)]
    below: bool,
    #[serde(default)]
    swim_from: Option<usize>,
    #[serde(default)]
    ledge: Option<([f32; 2], f32)>,
    ambient: bool,
    on_route: bool,
    #[serde(default)]
    stroll: Option<crate::persons::Stroll>,
    #[serde(default)]
    stance: Option<String>,
    pace: f32,
    state: SavedState,
    #[serde(default)]
    more: Option<MorePerson>,
}

/// A named map object that changed, or a road block.
#[derive(Serialize, Deserialize)]
struct SavedObject {
    id: u32,
    name: String,
    position: [f32; 3],
    commands: Vec<String>,
    barrier: Option<f32>,
    state: SavedState,
    #[serde(default)]
    lamp: Option<bool>,
    #[serde(default)]
    orders: Vec<Action>,
}

fn folder() -> Option<PathBuf> {
    Some(eframe::storage_dir("OpenEmergency")?.join("saves"))
}

/// (test) the first place where two saved games are not the same.
fn difference(at: &str, a: &serde_json::Value, b: &serde_json::Value) -> Option<String> {
    use serde_json::Value;
    match (a, b) {
        (Value::Object(x), Value::Object(y)) if x.len() == y.len() => {
            x.iter().find_map(|(k, v)| {
                let other = y.get(k).unwrap_or(&Value::Null);
                difference(&format!("{at}.{k}"), v, other)
            })
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            let mut both = x.iter().zip(y).enumerate();
            both.find_map(|(i, (v, w))| difference(&format!("{at}[{i}]"), v, w))
        }
        _ if a == b => None,
        _ => {
            let cut = |v: &Value| v.to_string().chars().take(300).collect::<String>();
            Some(format!("{at}: was {} now {}", cut(a), cut(b)))
        }
    }
}

fn flat(p: &[V2]) -> Vec<[f32; 2]> {
    p.iter().map(|p| p.to_array()).collect()
}

fn points(p: &[[f32; 2]]) -> Vec<V2> {
    p.iter().map(|p| V2::from_array(*p)).collect()
}

impl App {
    fn constant_name(&self, family: &str, value: i64) -> Option<String> {
        self.consts.as_ref()?.name_of(family, value)
    }

    fn constant(&mut self, name: &Option<String>) -> i64 {
        name.as_ref()
            .and_then(|n| self.consts.as_mut()?.get(n))
            .unwrap_or(0)
    }

    fn save_state(&self, s: &crate::persons::ScriptState) -> SavedState {
        SavedState {
            user_data: s.user_data,
            flags: s
                .flags
                .iter()
                .filter_map(|f| self.constant_name("OF_", *f))
                .collect(),
            behaviour: self.constant_name("BEHAVIOUR_", s.behaviour),
            children: s.children.clone().into_iter().collect(),
        }
    }

    fn load_state(&mut self, s: SavedState) -> crate::persons::ScriptState {
        crate::persons::ScriptState {
            user_data: s.user_data,
            flags: s
                .flags
                .into_iter()
                .map(|f| self.constant(&Some(f)))
                .collect(),
            behaviour: self.constant(&s.behaviour),
            children: s.children.into_iter().collect(),
        }
    }

    fn snapshot(&self) -> Save {
        let c = &self.camera;
        let world = self.world.clone();
        let object_of = |h: usize| Some(world.as_ref()?.houses.get(h)?.object);
        let vehicles = self.vehicles.iter().map(|v| SavedVehicle {
            id: v.id,
            name: v.name.clone(),
            unit: v.unit.clone(),
            prototype: v.asset.prototype.clone(),
            selectable: v.selectable,
            position: v.position.to_array(),
            heading: v.heading,
            max_speed: v.max_speed,
            path: flat(&v.path),
            next: v.next,
            blue_lights: v.blue_lights,
            light_on: v.light_on,
            siren: v.siren,
            leaving: v.leaving,
            crew: v.crew.clone(),
            capacity: v.capacity,
            transports: v.transports,
            ambient: v.ambient,
            route: v.route,
            wreck: v.wreck,
            energy: v.energy,
            toughness: Some(v.toughness),
            smoke: v.smoke,
            flies: v.flies,
            altitude: v.altitude,
            below: v.below,
            flight: v.flight.map(|(p, land)| (p.to_array(), land)),
            raid: v.raid,
            loaded_on: v.loaded_on,
            hangs: v.hangs,
            rope: v.rope.clone(),
            crane: v
                .crane
                .as_ref()
                .filter(|c| c.goal.is_some())
                .map(|c| [c.now.yaw, c.now.pitch, c.now.out, c.now.drop]),
            bucket_down: v.bucket.as_ref().is_some_and(|b| b.down),
            boat_gone: v.boat_gone,
            from_base: v.from_base.clone(),
            garage: v.garage.map(|g| g.0.to_array()),
            installed: v.installed,
            install_target: v.install_target.and_then(object_of),
            cannon: v.cannon,
            ladder: v
                .ladder
                .as_ref()
                .filter(|l| l.goal.is_some())
                .map(|l| [l.now.yaw, l.now.pitch, l.now.out]),
            commands: v.commands.clone(),
            state: self.save_state(&v.script),
            more: Some(MoreVehicle {
                orders: v.actions.orders(),
                hidden: v.hidden,
                script_speed: v.script_speed,
                stolen: v.stolen,
                blinker: v.blinker,
                held_up: v.held_up,
                part_anim: v.part_anim.clone(),
                hatch: v.hatch,
                follow: v.follow,
            }),
        });
        let persons = self.persons.iter().map(|p| SavedPerson {
            id: p.id,
            name: p.name.clone(),
            unit: p.unit.clone(),
            title: p.title.clone(),
            prototype: p.asset.prototype.clone(),
            selectable: p.selectable,
            position: p.position.to_array(),
            heading: p.heading,
            path: flat(&p.path),
            next: p.next,
            running: p.running,
            in_vehicle: p.in_vehicle,
            house: p.house.and_then(|h| object_of(h.0)),
            doors: p
                .doors
                .iter()
                .map(|d| (d.0, d.1.and_then(|h| object_of(h.0))))
                .collect(),
            boarding: match &p.task {
                crate::persons::Task::Boarding(v) => Some(*v),
                _ => None,
            },
            commands: p.commands.clone(),
            equipment: self.constant_name("EQUIP_", p.equipment),
            life: p.health.life,
            injured: p.health.injured,
            drain: p.health.drain,
            gain: p.health.gain,
            classified: p.health.classified,
            carried_by: p.carried_by,
            patient: p.patient,
            hidden: p.hidden,
            basket: p.basket,
            role: p.role,
            arrested_by: p.arrested_by,
            hose: p.hose,
            trapped_in: p.trapped_in,
            victim: p.victim,
            drowning: p.drowning,
            in_water: p.in_water,
            below: p.below,
            swim_from: p.swim_from,
            ledge: p.ledge.map(|l| (l.0.to_array(), l.1)),
            ambient: p.ambient,
            on_route: p.on_route,
            stroll: p.stroll.clone(),
            stance: p.stance.map(String::from),
            pace: p.pace,
            state: self.save_state(&p.script),
            more: Some(MorePerson {
                orders: p.actions.orders(),
                health: p.health.clone(),
                unseen: p.unseen,
                busy_anim: p.busy_anim.map(str::to_string),
                aloft: p.aloft,
                aiming: p.aiming,
                tows: p.tows,
                held: p.held,
                pause: p.pause,
                found: p.found,
                pulls: p.pulls,
                facing: p.facing,
                jump: p.jump,
                danger: p.danger,
                aim: p.aim,
                nerves: p.nerves.clone(),
                talk: p.talk.clone(),
            }),
        });
        // objects scripts made for a moment (sirens) come back by themselves
        let objects = self
            .dummies
            .iter()
            .filter(|d| {
                let made = d.barrier.is_none() && d.id < crate::fire::OBJECT_ID_BASE;
                !made || self.in_mission()
            })
            .map(|d| SavedObject {
                id: d.id,
                name: d.name.clone(),
                position: d.position.to_array(),
                commands: d.commands.clone(),
                barrier: d.barrier,
                state: self.save_state(&d.script),
                lamp: d.lamp,
                orders: d.actions.orders(),
            });
        Save {
            version: VERSION,
            active_mod: self.active_mod.clone(),
            map: self.map_path.clone(),
            title: self.map_title.clone(),
            time: self.sim_time,
            clock: Some(self.state.clock),
            weather: self
                .street
                .climate
                .kind
                .map(|k| (k, self.street.climate.left)),
            next_id: self.next_id,
            next_incident: self.next_incident,
            money: self.hud.money,
            fleet: Some(self.fleet.clone()),
            difficulty: self.difficulty,
            challenge: self.challenge,
            run: self.save_run(),
            kept: Some(self.state.clone()),
            effects: self.fires.save_effects(),
            bridges: self.things.bridges.clone(),
            lit: self.things.lit.clone(),
            thing_states: self
                .things
                .list
                .iter()
                .filter(|t| t.script != Default::default())
                .map(|t| (t.id, self.save_state(&t.script)))
                .collect(),
            script_events: self
                .script_events
                .iter()
                .map(|e| (e.id, e.text.clone()))
                .collect(),
            crews: self.crews.clone().into_iter().collect(),
            round: self.round.as_ref().map(|r| r.progress.clone()),
            score: self.street.score,
            arrests: self.street.arrests,
            crashes: self.street.crashes.clone(),
            rescued: self.rescued,
            camera: [c.target.x, c.target.y, c.distance, c.yaw, c.pitch],
            vehicles: vehicles.collect(),
            persons: persons.collect(),
            open_houses: self
                .open_houses
                .iter()
                .filter_map(|&h| object_of(h))
                .collect(),
            locks: Some(self.locks.clone()),
            fires: self.fires.save(),
            incidents: self.street.incidents.clone(),
            solved: self.street.solved,
            objects: objects.collect(),
            things: self.things.save(),
            objectives: self.objectives.clone(),
            groups: self.groups.clone(),
        }
    }

    pub(super) fn save_game(&mut self, name: &str) {
        let write = || -> Result<(), String> {
            let dir = folder().ok_or("no folder for saved games")?;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let text = serde_json::to_string(&self.snapshot()).map_err(|e| e.to_string())?;
            // never leave half a file in place of a good one
            let tmp = dir.join(format!("{name}.tmp"));
            std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, dir.join(format!("{name}.json"))).map_err(|e| e.to_string())
        };
        match write() {
            Ok(()) => self.toast("Game saved"),
            Err(e) => self.toast(format!("Saving failed: {e}")),
        }
    }

    pub(super) fn quick_save(&mut self) {
        if !self.can_save() {
            self.toast("The game can't be saved right now");
            return;
        }
        self.save_game(QUICK);
    }

    pub(super) fn quick_load(&mut self, ctx: &egui::Context) {
        self.load_game(ctx, QUICK);
    }

    /// A new file for every save from the menu.
    pub(super) fn save_new(&mut self) {
        let used = self.saved_games();
        let n = (1..)
            .find(|n| !used.iter().any(|(u, _)| *u == format!("game {n:03}")))
            .unwrap_or(1);
        self.save_game(&format!("game {n:03}"));
    }

    /// Name and time of every saved game, newest first.
    pub(super) fn saved_games(&self) -> Vec<(String, std::time::SystemTime)> {
        let mut list: Vec<_> = folder()
            .and_then(|d| std::fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if path.extension()? != "json" {
                    return None;
                }
                let name = path.file_stem()?.to_str()?.to_string();
                Some((name, e.metadata().ok()?.modified().ok()?))
            })
            .collect();
        list.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
        list
    }

    pub(super) fn load_game(&mut self, ctx: &egui::Context, name: &str) {
        let read = || -> Result<Save, String> {
            let path = folder()
                .ok_or("no folder for saved games")?
                .join(format!("{name}.json"));
            let text = std::fs::read_to_string(path).map_err(|_| "there is no such saved game")?;
            let save: Save =
                serde_json::from_str(&text).map_err(|e| format!("the file is damaged ({e})"))?;
            if save.version != VERSION {
                return Err("it was made by another version".into());
            }
            let known = |m: &String| self.mods.iter().any(|i| i.folder == *m);
            match &save.active_mod {
                Some(m) if !known(m) => Err(format!("the mod {m} is not installed")),
                _ => Ok(save),
            }
        };
        match read() {
            Ok(save) => {
                self.select_mod(save.active_mod.clone());
                self.challenge = save.challenge;
                self.difficulty = save.difficulty;
                if let Some(p) = &save.round {
                    self.resume_round(p.clone());
                }
                let (map, title) = (save.map.clone(), save.title.clone());
                self.start_loading(ctx, &map, &title);
                // continue once the map is there
                self.pending_save = self.loading.is_some().then(|| Box::new(save));
            }
            Err(e) => {
                let text = format!("Could not load the game: {e}");
                self.toast(text.clone());
                self.message = Some((text, WARN));
            }
        }
    }

    /// Put everything back in place of what the map started with.
    pub(super) fn restore(&mut self, save: Save) {
        let Some(world) = self.world.clone() else {
            return;
        };
        self.vehicles.clear();
        self.persons.clear();
        self.selected = None;
        self.selected_persons.clear();
        self.group.clear();
        let mut missing = 0;
        for s in save.vehicles {
            let Ok(asset) = self.vehicle_asset(&s.prototype) else {
                missing += 1;
                continue;
            };
            let at = V2::from_array(s.position);
            let mut v = Vehicle::new(s.id, &s.unit, asset, 100.0, at, s.heading);
            v.name = s.name;
            v.selectable = s.selectable;
            v.max_speed = s.max_speed;
            v.path = points(&s.path);
            v.next = s.next.min(v.path.len());
            v.blue_lights = s.blue_lights;
            v.light_on = s.light_on;
            v.siren = s.siren;
            v.leaving = s.leaving;
            v.crew = s.crew;
            v.capacity = s.capacity;
            v.transports = s.transports;
            v.ambient = s.ambient;
            v.route = s.route;
            v.wreck = s.wreck;
            v.energy = s.energy;
            v.toughness = s.toughness.unwrap_or(1.0);
            v.smoke = s.smoke;
            v.flies = s.flies;
            v.altitude = s.altitude;
            v.below = s.below;
            v.flight = s.flight.map(|(p, land)| (V2::from_array(p), land));
            v.raid = s.raid;
            v.loaded_on = s.loaded_on;
            v.boat_gone = s.boat_gone;
            v.from_base = s.from_base;
            v.garage = s.garage.map(|g| (V2::from_array(g), 0.0));
            v.hangs = s.hangs;
            v.rope = s.rope;
            if let (Some(c), Some([yaw, pitch, out, drop])) = (&mut v.crane, s.crane) {
                c.now = crane::Pose {
                    yaw,
                    pitch,
                    out,
                    drop,
                };
                c.goal = Some(c.now);
            }
            if let Some(b) = &mut v.bucket {
                b.down = s.bucket_down;
            }
            v.installed = s.installed;
            v.install_target = s
                .install_target
                .and_then(|o| world.houses.iter().position(|h| h.object == o));
            v.cannon = s.cannon;
            if let (Some(l), Some([yaw, pitch, out])) = (&mut v.ladder, s.ladder) {
                l.now = crate::ladder::Reach { yaw, pitch, out };
                l.goal = Some(l.now);
            }
            v.commands = s.commands;
            v.script = self.load_state(s.state);
            if let Some(m) = s.more {
                v.actions = crate::actions::ActionList::from_orders(m.orders);
                v.hidden = m.hidden;
                v.script_speed = m.script_speed;
                v.stolen = m.stolen;
                v.blinker = m.blinker;
                v.held_up = m.held_up;
                v.part_anim = m.part_anim;
                v.hatch = m.hatch;
                v.follow = m.follow;
            }
            v.update_transform(&world.map);
            self.vehicles.push(v);
        }
        let house_at = |object: usize| {
            let h = world.houses.iter().position(|h| h.object == object)?;
            Some((h, world.houses[h].floor))
        };
        self.open_houses = save
            .open_houses
            .iter()
            .filter_map(|&o| Some(house_at(o)?.0))
            .collect();
        if let Some(l) = save.locks {
            for (h, child) in l.broken.clone() {
                self.open_door(h, child);
            }
            self.locks.houses = l.houses;
            self.locks.inner = l.inner;
        }
        for s in save.persons {
            let Some(asset) = self.person_asset(&s.prototype) else {
                missing += 1;
                continue;
            };
            let at = V2::from_array(s.position);
            let mut p = Person::new(s.id, &s.unit, &s.title, asset, at, s.heading);
            p.name = s.name;
            p.selectable = s.selectable;
            p.path = points(&s.path);
            p.next = s.next.min(p.path.len());
            p.running = s.running;
            p.in_vehicle = s.in_vehicle;
            p.commands = s.commands;
            p.equipment = self.constant(&s.equipment);
            p.health.life = s.life;
            p.health.injured = s.injured;
            p.health.drain = s.drain;
            p.health.gain = s.gain;
            p.health.classified = s.classified;
            p.carried_by = s.carried_by;
            p.patient = s.patient;
            p.hidden = s.hidden;
            p.basket = s.basket;
            p.role = s.role;
            p.arrested_by = s.arrested_by;
            p.hose = s.hose;
            p.trapped_in = s.trapped_in;
            p.victim = s.victim;
            p.drowning = s.drowning;
            p.in_water = s.in_water;
            p.below = s.below;
            p.swim_from = s.swim_from;
            p.ledge = s.ledge.map(|l| (V2::from_array(l.0), l.1));
            p.ambient = s.ambient;
            p.on_route = s.on_route;
            p.stroll = s.stroll.clone();
            p.stance = s.stance.as_deref().map(crate::names::intern);
            p.pace = s.pace;
            p.script = self.load_state(s.state);
            if let Some(m) = s.more {
                p.actions = crate::actions::ActionList::from_orders(m.orders);
                p.health = m.health;
                p.unseen = m.unseen;
                p.busy_anim = m.busy_anim.as_deref().map(crate::names::intern);
                p.aloft = m.aloft;
                p.aiming = m.aiming;
                p.tows = m.tows;
                p.held = m.held;
                p.pause = m.pause;
                p.found = m.found;
                p.pulls = m.pulls;
                p.facing = m.facing;
                p.jump = m.jump;
                p.danger = m.danger;
                p.aim = m.aim;
                p.nerves = m.nerves;
                p.talk = m.talk;
            }
            if let Some(v) = s.boarding {
                p.actions
                    .push(crate::actions::Push::Append, Action::EnterCar(v));
            }
            p.house = s.house.and_then(house_at);
            p.doors = s
                .doors
                .iter()
                .map(|d| (d.0, d.1.and_then(house_at)))
                .collect();
            p.place(&world.map);
            self.persons.push(p);
        }
        // whoever sat in something that could not be loaded gets out
        let there: Vec<u32> = self.vehicles.iter().map(|v| v.id).collect();
        for p in &mut self.persons {
            if p.in_vehicle.is_some_and(|v| !there.contains(&v)) {
                p.in_vehicle = None;
                p.patient = false;
            }
        }
        self.things = things::Things::of(&world);
        self.street.crashes = save.crashes.clone();
        self.hide_crashes();
        for t in &save.things {
            let made = t
                .prototype
                .as_ref()
                .and_then(|p| self.vehicle_asset(p).ok());
            if let Some(asset) = made {
                self.things.add(t.id, &asset, glam::Mat4::IDENTITY);
            }
        }
        self.things.restore(&save.things);
        self.things.lit = save.lit;
        for (site, time) in save.bridges {
            let there = world.map.bridge_sites.get(site);
            if there.is_some_and(|s| time >= bridge::time_to_lay(s)) {
                self.things.new_bridges.push(site);
            }
            self.things.bridges.push((site, time));
        }
        for (id, state) in save.thing_states {
            let state = self.load_state(state);
            if let Some(t) = self.things.get_mut(id as i64) {
                t.script = state;
            }
        }
        self.dummies.clear();
        for o in save.objects {
            let script = self.load_state(o.state);
            self.dummies.push(script_host::Dummy {
                id: o.id,
                name: o.name,
                position: Vec3::from_array(o.position),
                script,
                actions: crate::actions::ActionList::from_orders(o.orders),
                commands: o.commands,
                barrier: o.barrier,
                lamp: o.lamp,
            });
        }
        if let Some(vfs) = self.vfs.clone() {
            self.fires.restore(&vfs, &save.fires);
            self.fires.restore_effects(&save.effects);
        }
        self.street.incidents = save.incidents;
        self.street.solved = save.solved;
        self.hide_props();
        self.street.score = save.score;
        self.street.arrests = save.arrests;
        self.rescued = save.rescued;
        self.hud.money = save.money;
        if let Some(f) = save.fleet {
            self.fleet = f;
        }
        self.next_id = self.next_id.max(save.next_id);
        self.next_incident = save.next_incident;
        self.objectives = save.objectives;
        self.groups = save.groups;
        let [x, y, d, yaw, pitch] = save.camera;
        self.camera.target = Vec3::new(x, y, world.map.height_at(x, y));
        self.camera.distance = d;
        self.camera.yaw = yaw;
        self.camera.pitch = pitch;
        self.sim_time = save.time;
        self.script_events = save
            .script_events
            .into_iter()
            .map(|(id, text)| tactics::ScriptEvent { id, text })
            .collect();
        self.crews.extend(save.crews);
        if let Some(kept) = save.kept {
            self.state = kept;
        }
        if let Some(run) = save.run {
            self.resume_run(run);
        }
        if let Some(c) = save.clock {
            self.state.clock = c;
        }
        if let Some((kind, left)) = save.weather {
            self.street.climate = super::sky::Changing::resume(kind, left);
        }
        self.prepare_train();
        self.toast(match missing {
            0 => "Game loaded".to_string(),
            n => format!("Game loaded; {n} units could not be placed"),
        });
    }

    pub(super) fn saves_screen(&mut self, ui: &mut egui::Ui) {
        let saves = self.saved_games();
        let now = std::time::SystemTime::now();
        let ctx = ui.ctx().clone();
        let (back, choice) = Self::page(ui, "Load game", |ui| {
            if saves.is_empty() {
                ui.label("No saved games yet. Save from the pause menu, or with F5.");
            }
            let mut choice = None;
            for (name, time) in &saves {
                let ago = now.duration_since(*time).unwrap_or_default().as_secs() / 60;
                let when = match ago {
                    0 => "just now".to_string(),
                    1..=119 => format!("{ago} minutes ago"),
                    120..=2879 => format!("{} hours ago", ago / 60),
                    _ => format!("{} days ago", ago / 1440),
                };
                ui.horizontal(|ui| {
                    if Self::big_button(ui, name, true).clicked() {
                        choice = Some(name.clone());
                    }
                    ui.label(RichText::new(when).color(Color32::GRAY));
                });
                ui.add_space(6.0);
            }
            choice
        });
        if let Some(name) = choice {
            self.load_game(&ctx, &name);
        } else if back {
            self.screen = Screen::Menu;
        }
    }

    /// (test) Save, change everything, load, and compare.
    pub(super) fn test_save_run(&mut self) {
        for _ in 0..60 {
            self.simulate(1.0 / 30.0);
        }
        let text = |app: &App| serde_json::to_string(&app.snapshot()).unwrap_or_default();
        let before = text(self);
        for _ in 0..600 {
            self.simulate(1.0 / 30.0);
        }
        let later = text(self);
        match serde_json::from_str::<Save>(&before) {
            Ok(s) => {
                // like after a fresh start
                self.next_id = 0;
                self.restore(s);
            }
            Err(e) => println!("save: can't read it back: {e}"),
        }
        let after = text(self);
        let value = |t: &str| serde_json::from_str::<serde_json::Value>(t).ok();
        let same = value(&before) == value(&after);
        println!(
            "save: {} bytes, {} vehicles, {} persons; game went on {}; restored the same {}",
            before.len(),
            self.vehicles.len(),
            self.persons.len(),
            later != before,
            same
        );
        if !same {
            let empty = serde_json::Value::Null;
            let (a, b) = (value(&before), value(&after));
            let (a, b) = (a.as_ref().unwrap_or(&empty), b.as_ref().unwrap_or(&empty));
            println!("  {}", difference("", a, b).unwrap_or_default());
        }
        for _ in 0..600 {
            self.simulate(1.0 / 30.0);
        }
        println!("save: played on after loading");
        self.quick_save();
    }
}
