//! Runs the game's and mods' command scripts against our world.
//!
//! Every unit has a list of command names from its prototype. Each name is
//! an `object … : CommandScript` in `Scripts/Game/Command/*.script`. The UI
//! asks a command `CheckPossible(caller)` to show its button,
//! `CheckTarget(caller, target)` when the player points at something, and
//! `PushActions(caller, target)` to carry it out. Scripts talk to the
//! engine through the functions implemented here.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use glam::{Vec2, Vec3};
use oe_assets::WorldAsset;
use oe_script::{Host, Instance, Program, Value};
use oe_vfs::Vfs;

use crate::actions::{Action, Push};
use crate::persons::Person;
use crate::units::Vehicle;

/// `Vehicle::SetSpeed` value to our speed.
const SCRIPT_SPEED: f32 = 88.0;

/// How far a vehicle's water cannon reaches.
pub const CANNON_RANGE: f32 = 1500.0;

/// Bits of a vehicle prototype's `Flags`. Extinguisher and hose follow from
/// comparing the game's vehicles; the order of axe, shears, chainsaw and
/// jump pad is an assumption (rescue vehicles have all four), just like the
/// order of road block and flash grenade.
const EQUIPMENT_BITS: [(&str, u32); 8] = [
    ("OF_HAS_FIRE_EXTINGUISHER", 16),
    ("OF_HAS_FIREAXE", 17),
    ("OF_HAS_SHEARS", 18),
    ("OF_HAS_CHAINSAW", 19),
    ("OF_HAS_JUMPPAD", 20),
    ("OF_HAS_ROADBLOCK", 21),
    ("OF_HAS_FLASHGRENADE", 22),
    ("OF_HAS_HOSE", 23),
];

/// `SetMedicalLifeGain(2.5)` and the like: engine steps in a second. An
/// estimate: it gives treatment times of about ten seconds.
const STEPS_PER_SECOND: f32 = 20.0;

/// Id used for "the ground where the player clicked".
pub const FLOOR_ID: i64 = 0;

/// Engine constants. Flag families get bits; vehicle types come from the
/// game's own prototypes so `VT_…` matches `GetVehicleType()`.
pub struct Constants {
    values: HashMap<String, i64>,
    next: i64,
}

const ACTORS: [&str; 8] = [
    "ACTOR_FLOOR",
    "ACTOR_OBJECT",
    "ACTOR_PERSON",
    "ACTOR_VEHICLE",
    "ACTOR_HOUSE",
    "ACTOR_OPEN_HOUSE",
    "ACTOR_VIRTUAL",
    "ACTOR_STREET",
];

/// Base prototypes of the vehicle types.
const VEHICLE_TYPES: [(&str, &str); 30] = [
    ("VT_AMBULANCE_NEF", "Prototypes/Vehicles/Ambulance/nef.e4p"),
    ("VT_AMBULANCE_RTW", "Prototypes/Vehicles/Ambulance/rtw.e4p"),
    ("VT_AMBULANCE_RHF", "Prototypes/Vehicles/Ambulance/rhf.e4p"),
    ("VT_AMBULANCE_ITW", "Prototypes/Vehicles/Ambulance/itw.e4p"),
    ("VT_AMBULANCE_RHC", "Prototypes/Vehicles/Ambulance/rhc.e4p"),
    (
        "VT_FIREFIGHTERS_RW",
        "Prototypes/Vehicles/Fire Department/rw.e4p",
    ),
    (
        "VT_FIREFIGHTERS_GTF",
        "Prototypes/Vehicles/Fire Department/gtf.e4p",
    ),
    (
        "VT_FIREFIGHTERS_TLF",
        "Prototypes/Vehicles/Fire Department/tlf.e4p",
    ),
    (
        "VT_FIREFIGHTERS_DLK",
        "Prototypes/Vehicles/Fire Department/dlk.e4p",
    ),
    (
        "VT_FIREFIGHTERS_LPF",
        "Prototypes/Vehicles/Fire Department/lpf.e4p",
    ),
    (
        "VT_FIREFIGHTERS_DEKONP",
        "Prototypes/Vehicles/Fire Department/dekonp.e4p",
    ),
    (
        "VT_FIREFIGHTERS_FMB",
        "Prototypes/Vehicles/Fire Department/fmb.e4p",
    ),
    (
        "VT_FIREFIGHTERS_TFMB",
        "Prototypes/Vehicles/Fire Department/tfmb.e4p",
    ),
    (
        "VT_FIREFIGHTERS_FLB",
        "Prototypes/Vehicles/Fire Department/flb.e4p",
    ),
    (
        "VT_FIREFIGHTERS_LF",
        "Prototypes/Vehicles/Fire Department/lf.e4p",
    ),
    ("VT_FIREFIGHTERS_ASF", "Prototypes/Vehicles/TEC/asf.e4p"),
    ("VT_POLICE_STW", "Prototypes/Vehicles/Police/stw.e4p"),
    ("VT_POLICE_MTW", "Prototypes/Vehicles/Police/mtw.e4p"),
    ("VT_POLICE_SW", "Prototypes/Vehicles/Police/sw.e4p"),
    ("VT_POLICE_WAW", "Prototypes/Vehicles/Police/waw.e4p"),
    ("VT_POLICE_GTW", "Prototypes/Vehicles/Police/gtw.e4p"),
    ("VT_POLICE_PHC", "Prototypes/Vehicles/Police/phc.e4p"),
    (
        "VT_POLICE_GETAWAY",
        "Prototypes/Vehicles/Police/getawaycar.e4p",
    ),
    ("VT_THW_FGRI_EKW", "Prototypes/Vehicles/TEC/fgri.e4p"),
    ("VT_THW_FGRR_BKF", "Prototypes/Vehicles/TEC/fgrr.e4p"),
    ("VT_THW_FGRR_RL", "Prototypes/Vehicles/TEC/rl.e4p"),
    ("VT_THW_FGRR_TRL", "Prototypes/Vehicles/TEC/trl.e4p"),
    ("VT_THW_FGRB_BLF", "Prototypes/Vehicles/TEC/fgrb.e4p"),
    ("VT_THW_FGRT_BH", "Prototypes/Vehicles/TEC/fgrt.e4p"),
    (
        "VT_AMBULANCE_TRANSEVAC",
        "Prototypes/Vehicles/Ambulance/transevac.e4p",
    ),
];

/// Person types by the prototype's file name.
const PERSON_TYPES: [(&str, &str); 13] = [
    ("firefighternorm", "PT_FIREFIGHTER_NORMAL"),
    ("firefightermask", "PT_FIREFIGHTER_MASK"),
    ("firefighterabc", "PT_FIREFIGHTER_ABC"),
    ("diver", "PT_DIVER"),
    ("doctor", "PT_DOCTOR"),
    ("paramedic", "PT_PARAMEDIC"),
    ("leaderrescuedog", "PT_LEADERRESCUEDOG"),
    ("policeman", "PT_POLICEMEN"),
    ("sharpshooter", "PT_SHARPSHOOTER"),
    ("shooter", "PT_SHOOTER"),
    ("scout", "PT_SCOUT"),
    ("profiler", "PT_PSYCHOLOGIST"),
    ("engineer", "PT_ENGINEER"),
];

impl Constants {
    pub fn new(vfs: &Vfs) -> Constants {
        let mut values = HashMap::new();
        for (i, a) in ACTORS.iter().enumerate() {
            values.insert(a.to_string(), 1i64 << i);
        }
        for (k, v) in [
            ("ACTION_NEWLIST", 0),
            ("ACTION_APPEND", 1),
            ("ACTION_INSERT", 2),
            ("MOVE_ABORT", 0),
            ("MOVE_TO_POSITION", 1),
            ("MOVE_INTO_HOUSE", 2),
            ("MOVE_HOUSE_TO_HOUSE", 3),
            ("MOVE_HOUSE_TO_POSITION", 4),
            ("ROLE_CIVILIAN", 1),
            ("ROLE_SQUAD", 2),
            ("ROLE_GANGSTER", 3),
            ("ROLE_ANIMAL", 4),
            ("EQUIP_NONE", 0),
            ("VT_NOSQUAD", 0),
            ("TYPE_PERSON", 4),
            ("TYPE_VEHICLE", 8),
        ] {
            values.insert(k.to_string(), v);
        }
        // vehicle types as the game's prototypes number them
        let mut next_vt = 1000;
        for (name, proto) in VEHICLE_TYPES {
            let tt = vfs
                .read(proto)
                .ok()
                .and_then(|d| oe_formats::e4p::Prototype::parse(&d).ok())
                .and_then(|p| p.int("TaskType"))
                .map(|t| t as i64);
            let v = match tt {
                Some(t) => t,
                None => {
                    next_vt += 1;
                    next_vt
                }
            };
            values.entry(name.to_string()).or_insert(v);
        }
        Constants {
            values,
            next: 10_000,
        }
    }

    /// Patients a vehicle without unit data can take: one in an ambulance.
    pub fn patient_places(&mut self, task_type: i64) -> usize {
        ["VT_AMBULANCE_RTW", "VT_AMBULANCE_ITW", "VT_AMBULANCE_RHC"]
            .iter()
            .any(|n| self.get(n) == Some(task_type)) as usize
    }

    pub fn get(&mut self, name: &str) -> Option<i64> {
        if let Some(v) = self.values.get(name) {
            return Some(*v);
        }
        // any other ALL_CAPS name the scripts use gets a value of its own;
        // flag families get bits so they can be combined with |
        let looks_like_constant = name.contains('_')
            && name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !looks_like_constant {
            return None;
        }
        let family = name.split('_').next().unwrap_or("");
        let flags = matches!(family, "RESTRICT" | "EQUIP" | "CPE" | "CGROUP");
        let v = if flags {
            let used = self
                .values
                .iter()
                .filter(|(k, _)| k.starts_with(family))
                .count() as i64;
            1i64 << (used.min(60) + 1)
        } else {
            self.next += 1;
            self.next
        };
        self.values.insert(name.to_string(), v);
        Some(v)
    }
}

/// A command script ready to run.
pub struct CommandDef {
    pub name: String,
    program: usize,
    pub instance: Instance,
    /// `SetIcon` name, e.g. "emptycar".
    pub icon: Option<String>,
}

impl CommandDef {
    pub fn priority(&self) -> i64 {
        self.instance
            .setting("SetPriority")
            .and_then(|a| a.first())
            .map_or(0, |v| v.as_int())
    }

    fn flag(&self, setting: &str, consts: &mut Constants, name: &str) -> bool {
        let Some(bit) = consts.get(name) else {
            return false;
        };
        self.instance
            .setting(setting)
            .and_then(|a| a.first())
            .is_some_and(|v| v.as_int() & bit != 0)
    }

    /// Runs on the caller itself, no target to pick.
    pub fn self_execute(&self, consts: &mut Constants) -> bool {
        self.flag("SetRestrictions", consts, "RESTRICT_SELFEXECUTE")
    }

    /// `SetDoubleClickable(true)`: a double click uses it on the caller.
    pub fn double_clickable(&self) -> bool {
        self.instance
            .setting("SetDoubleClickable")
            .and_then(|a| a.first())
            .is_some_and(|v| v.truthy())
    }

    fn setting_int(&self, name: &str) -> Option<i64> {
        self.instance
            .setting(name)
            .and_then(|a| a.first())
            .map(|v| v.as_int())
    }

    /// The checks the engine itself makes before a command is offered:
    /// who may use it, with which equipment, and whether there is anything
    /// in the world to use it on.
    pub fn engine_allows(&self, caller: i64, w: &mut ScriptWorld) -> bool {
        if let Some(mask) = self.setting_int("SetPossibleCallers") {
            if mask != 0 && w.actor_type(caller) & mask == 0 {
                return false;
            }
        }
        if let Some(mask) = self.setting_int("SetPossibleEquipment") {
            let is_person = w.actor_type(caller) == w.consts.get("ACTOR_PERSON").unwrap_or(-1);
            if mask != 0 && is_person && w.equipment_of(caller) & mask == 0 {
                return false;
            }
        }
        if let Some(mask) = self.setting_int("SetPossibleExists") {
            if mask != 0 && !w.exists(mask) {
                return false;
            }
        }
        if let Some(flag) = self.setting_int("SetNeedsCarWithFlagSet") {
            if !w.exists_vehicle_with(flag) {
                return false;
            }
        }
        true
    }

    /// `SetValidTargets`: may this kind of object be the target?
    pub fn engine_target(&self, target: i64, w: &mut ScriptWorld) -> bool {
        match self.setting_int("SetValidTargets") {
            Some(mask) if mask != 0 => w.actor_type(target) & mask != 0,
            _ => true,
        }
    }
}

/// All command scripts of the game and the active mod.
#[derive(Default)]
pub struct Commands {
    programs: Vec<Rc<Program>>,
    defs: Vec<CommandDef>,
    by_name: HashMap<String, usize>,
    pub errors: Vec<String>,
}

impl Commands {
    pub fn load(vfs: &Vfs, host: &mut dyn Host) -> Commands {
        let mut c = Commands::default();
        let files: Vec<String> = vfs
            .files()
            .into_keys()
            .filter(|k| k.starts_with("scripts/game/command/") && k.ends_with(".script"))
            .map(|k| k.to_string())
            .collect();
        for key in files {
            let Ok(data) = vfs.read(&key) else { continue };
            let text = oe_formats::modinfo::decode_text(&data);
            let program = match Program::parse(&key, &text) {
                Ok(p) => Rc::new(p),
                Err(e) => {
                    c.errors.push(format!("{key}: {e}"));
                    continue;
                }
            };
            let index = c.programs.len();
            c.programs.push(program.clone());
            for (name, base) in program.objects() {
                if base.as_deref() != Some("CommandScript") {
                    continue;
                }
                match program.instantiate(&name, host) {
                    Ok(instance) => {
                        let icon = instance
                            .setting("SetIcon")
                            .and_then(|a| a.first())
                            .map(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            // no SetIcon: the game uses the command's name
                            // (UI/Game/Icons/Commands/emptycar_normal.dds)
                            .or_else(|| {
                                let n = name.to_lowercase();
                                vfs.exists(&format!("UI/Game/Icons/Commands/{n}_normal.dds"))
                                    .then_some(n)
                            });
                        // later files (the mod's) win
                        c.by_name.insert(name.to_lowercase(), c.defs.len());
                        c.defs.push(CommandDef {
                            name,
                            program: index,
                            instance,
                            icon,
                        });
                    }
                    Err(e) => c.errors.push(format!("{key} {name}: {e}")),
                }
            }
        }
        c
    }

    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    pub fn get(&self, name: &str) -> Option<&CommandDef> {
        self.by_name
            .get(&name.to_lowercase())
            .map(|&i| &self.defs[i])
    }

    fn call(
        &mut self,
        name: &str,
        method: &str,
        args: Vec<Value>,
        host: &mut dyn Host,
    ) -> Option<Value> {
        let &i = self.by_name.get(&name.to_lowercase())?;
        let def = &mut self.defs[i];
        let program = self.programs[def.program].clone();
        if !program.has_method(&def.instance.object, method) {
            return None;
        }
        match program.call_method(&mut def.instance, method, args, host) {
            Ok(v) => Some(v),
            Err(e) => {
                let msg = format!("{}::{method}: {e}", def.name);
                if !self.errors.contains(&msg) {
                    eprintln!("script error: {msg}");
                    self.errors.push(msg);
                }
                Some(Value::Bool(false))
            }
        }
    }

    /// Should the button be shown for this caller?
    pub fn check_possible(&mut self, name: &str, caller: i64, host: &mut dyn Host) -> bool {
        match self.call(
            name,
            "CheckPossible",
            vec![caller_value(caller, host)],
            host,
        ) {
            Some(v) => v.truthy(),
            None => self.get(name).is_some(),
        }
    }

    /// Commands in a group (lift / lay down) hide one another.
    pub fn check_visible(&mut self, name: &str, caller: i64, host: &mut dyn Host) -> bool {
        self.call(
            name,
            "CheckGroupVisibility",
            vec![caller_value(caller, host)],
            host,
        )
        .is_none_or(|v| v.truthy())
    }

    pub fn check_target(
        &mut self,
        name: &str,
        caller: i64,
        target: i64,
        child: i64,
        host: &mut dyn Host,
    ) -> bool {
        let args = vec![
            caller_value(caller, host),
            actor_value(target, host),
            Value::Int(child),
        ];
        match self.call(name, "CheckTarget", args, host) {
            Some(v) => v.truthy(),
            None => false,
        }
    }

    pub fn push_actions(
        &mut self,
        name: &str,
        caller: i64,
        target: i64,
        child: i64,
        host: &mut dyn Host,
    ) {
        let args = vec![
            caller_value(caller, host),
            actor_value(target, host),
            Value::Int(child),
        ];
        self.call(name, "PushActions", args, host);
    }
}

fn caller_value(id: i64, _host: &mut dyn Host) -> Value {
    Value::handle("GameObject", id)
}

fn actor_value(id: i64, _host: &mut dyn Host) -> Value {
    Value::handle("Actor", id)
}

/// Things scripts asked for that the app has to do afterwards.
#[derive(Default)]
pub struct Requests {
    pub messages: Vec<String>,
    /// `Game::AddToGroup(object, group)`
    pub groups: Vec<(i64, usize)>,
    /// `Game::ShowHelpTextWindow`
    pub help: Vec<String>,
    /// (command, caller, target, child)
    pub execute: Vec<(String, i64, i64, i64)>,
    pub select: Vec<i64>,
    pub deselect: Vec<i64>,
    pub sounds: Vec<crate::audio::SoundRequest>,
}

/// The world as scripts see it, for one call.
pub struct ScriptWorld<'a> {
    pub vehicles: &'a mut Vec<Vehicle>,
    pub persons: &'a mut Vec<Person>,
    pub world: &'a WorldAsset,
    pub consts: &'a mut Constants,
    pub command_pos: Vec3,
    pub requests: &'a mut Requests,
    pub warned: &'a mut HashSet<String>,
    pub selected: &'a [i64],
    pub time: f32,
    pub fires: &'a mut crate::fire::Fires,
    /// Loads person and vehicle assets for `Game::CreatePerson/Vehicle`.
    pub spawner: &'a mut dyn Spawner,
    pub next_id: &'a mut u32,
    pub hydrants: &'a [(u32, Vec3)],
    pub dummies: &'a mut Vec<Dummy>,
    pub next_sound: &'a mut i64,
}

/// An object made by a script (`Game::CreateObject`): not drawn, but it has
/// a place, a value and actions. Mods hang their siren sounds on them.
pub struct Dummy {
    pub id: u32,
    pub name: String,
    pub position: Vec3,
    pub script: crate::persons::ScriptState,
    pub actions: crate::actions::ActionList,
    pub commands: Vec<String>,
    /// A road block, and which way it stands.
    pub barrier: Option<f32>,
}

/// Map areas (virtual objects) get ids from here on.
pub const VIRTUAL_ID_BASE: i64 = 2_000_000;

/// What scripts need to make new actors.
pub trait Spawner {
    fn person(&mut self, prototype: &str) -> Option<std::sync::Arc<oe_assets::PersonAsset>>;
    fn vehicle(&mut self, prototype: &str) -> Option<std::sync::Arc<oe_assets::VehicleAsset>>;
}

enum Ent {
    Vehicle(usize),
    Person(usize),
    /// A map object that can burn (houses, cars, trees…).
    Object,
    /// A virtual object (named area of the map).
    Virtual(usize),
    Dummy(usize),
    Floor,
    None,
}

fn push_mode(v: Option<&Value>) -> Push {
    match v.map_or(0, |v| v.as_int()) {
        1 => Push::Append,
        2 => Push::Insert,
        _ => Push::NewList,
    }
}

fn vec2(v: &Value) -> Option<Vec2> {
    match v {
        Value::Vec3(a) => Some(Vec2::new(a[0] as f32, a[1] as f32)),
        _ => None,
    }
}

fn vec3_value(v: Vec3) -> Value {
    Value::Vec3([v.x as f64, v.y as f64, v.z as f64])
}

impl ScriptWorld<'_> {
    fn find(&self, id: i64) -> Ent {
        if id == FLOOR_ID {
            return Ent::Floor;
        }
        if id < 0 {
            return Ent::None;
        }
        let id = id as u32;
        if let Some(i) = self.vehicles.iter().position(|v| v.id == id) {
            return Ent::Vehicle(i);
        }
        if let Some(i) = self.persons.iter().position(|p| p.id == id) {
            return Ent::Person(i);
        }
        if let Some(i) = self.dummies.iter().position(|d| d.id == id) {
            return Ent::Dummy(i);
        }
        if self.fires.object(id as i64).is_some() || self.hydrant(id as i64).is_some() {
            return Ent::Object;
        }
        let v = id as i64 - VIRTUAL_ID_BASE;
        if v >= 0 && (v as usize) < self.world.map.areas.len() {
            return Ent::Virtual(v as usize);
        }
        Ent::None
    }

    /// Everything that answers to `name` (case-insensitive), or starts with
    /// it when `prefix` is set: vehicles, persons and virtual objects.
    pub fn named(&self, name: &str, prefix: bool, areas: bool) -> Vec<Value> {
        let name = name.to_lowercase();
        let hit = |n: &str| {
            let n = n.to_lowercase();
            if prefix {
                n.starts_with(&name)
            } else {
                n == name
            }
        };
        let mut out = Vec::new();
        for v in self.vehicles.iter() {
            if hit(&v.name) {
                out.push(Value::handle("Vehicle", v.id as i64));
            }
        }
        for p in self.persons.iter() {
            if hit(&p.name) {
                out.push(Value::handle("Person", p.id as i64));
            }
        }
        for d in self.dummies.iter() {
            if hit(&d.name) {
                out.push(Value::handle("GameObject", d.id as i64));
            }
        }
        if areas {
            for (i, a) in self.world.map.areas.iter().enumerate() {
                if !a.name.is_empty() && hit(&a.name) {
                    out.push(Value::handle("Actor", VIRTUAL_ID_BASE + i as i64));
                }
            }
        }
        out
    }

    fn area_center(&self, i: usize) -> Vec3 {
        let a = &self.world.map.areas[i];
        let n = a.points.len().max(1) as f32;
        let sum = a.points.iter().fold(Vec3::ZERO, |s, p| s + Vec3::from(*p));
        sum / n
    }

    fn create_person(&mut self, proto: &str, name: &str) -> Value {
        let Some(asset) = self.spawner.person(proto) else {
            return Value::handle("Person", -1);
        };
        let id = *self.next_id;
        *self.next_id += 1;
        let title = asset.name.clone();
        let mut p = Person::new(id, name, &title, asset, glam::Vec2::ZERO, 0.0);
        p.name = name.to_string();
        p.place(&self.world.map);
        self.persons.push(p);
        Value::handle("Person", id as i64)
    }

    fn create_vehicle(&mut self, proto: &str, name: &str) -> Value {
        let Some(asset) = self.spawner.vehicle(proto) else {
            return Value::handle("Vehicle", -1);
        };
        let id = *self.next_id;
        *self.next_id += 1;
        let mut v = Vehicle::new(id, name, asset, 100.0, glam::Vec2::ZERO, 0.0);
        v.name = name.to_string();
        v.capacity = 6;
        v.transports = self.patient_places(v.asset.task_type as i64);
        v.update_transform(&self.world.map);
        self.vehicles.push(v);
        Value::handle("Vehicle", id as i64)
    }

    /// Patients a vehicle without unit data can take: one in an ambulance.
    pub fn patient_places(&mut self, task_type: i64) -> usize {
        self.consts.patient_places(task_type)
    }

    /// The type of `id` as an `ACTOR_…` bit.
    pub fn actor_type(&mut self, id: i64) -> i64 {
        let t = match self.find(id) {
            Ent::Vehicle(_) => "ACTOR_VEHICLE",
            Ent::Person(_) => "ACTOR_PERSON",
            Ent::Object => {
                if self.fires.object(id).is_some_and(|o| o.house) {
                    "ACTOR_HOUSE"
                } else {
                    "ACTOR_OBJECT"
                }
            }
            Ent::Floor => "ACTOR_FLOOR",
            Ent::Virtual(_) => "ACTOR_VIRTUAL",
            Ent::Dummy(_) | Ent::None => "ACTOR_OBJECT",
        };
        self.consts.get(t).unwrap_or(0)
    }

    pub fn equipment_of(&self, id: i64) -> i64 {
        match self.find(id) {
            Ent::Person(i) => self.persons[i].equipment,
            _ => 0,
        }
    }

    /// For `SetPossibleExists(CPE_…)`: does the world hold such a thing?
    pub fn exists(&mut self, mask: i64) -> bool {
        let mut known = 0;
        let mut any = false;
        if let Some(b) = self.consts.get("CPE_EXTINGUISHABLE_OBJECTS") {
            known |= b;
            if mask & b != 0 && self.fires.any_burning() {
                any = true;
            }
        }
        for (name, there) in [
            ("CPE_INJURED_PERSON", self.exists_injured()),
            (
                "CPE_CAR_W_ENCLOSED_PERSON",
                self.persons.iter().any(|p| p.trapped_in.is_some()),
            ),
            ("CPE_FREE_HOSE_CONNECTION", !self.hydrants.is_empty()),
            (
                "CPE_REPAIRABLE_CAR",
                self.vehicles
                    .iter()
                    .any(|v| !v.ambient && !v.wreck && v.energy < crate::units::MAX_ENERGY),
            ),
            ("CPE_DROWNING_PERSONS", false),
            ("CPE_WOUNDED_SQUAD", false),
        ] {
            if let Some(b) = self.consts.get(name) {
                known |= b;
                any |= mask & b != 0 && there;
            }
        }
        // the rest we can't judge yet: don't hide the command for it
        any || mask & !known != 0
    }

    /// Where hydrant `id` stands.
    fn hydrant(&self, id: i64) -> Option<Vec3> {
        self.hydrants.iter().find(|h| h.0 as i64 == id).map(|h| h.1)
    }

    /// Whoever `officer` leads along.
    fn arrested(&self, officer: u32) -> i64 {
        self.persons
            .iter()
            .find(|p| p.arrested_by == Some(officer) && p.in_vehicle.is_none())
            .map_or(-1, |p| p.id as i64)
    }

    fn hoses_on(&self, source: i64) -> i64 {
        self.persons
            .iter()
            .filter(|p| p.hose.map(|h| h as i64) == Some(source))
            .count() as i64
    }

    /// Does vehicle `i` carry what flag `flag` stands for?
    fn vehicle_flag(&mut self, i: usize, flag: i64) -> bool {
        if self.consts.get("OF_PERSON_ENCLOSED") == Some(flag) {
            let id = self.vehicles[i].id;
            return self.persons.iter().any(|p| p.trapped_in == Some(id));
        }
        let bits = self.vehicles[i].asset.flags;
        for (name, bit) in EQUIPMENT_BITS {
            if self.consts.get(name) == Some(flag) {
                return bits & (1 << bit) != 0;
            }
        }
        false
    }

    fn exists_injured(&self) -> bool {
        self.persons
            .iter()
            .any(|p| p.health.injured && !p.health.dead() && p.on_foot())
    }

    fn carried(&self, carrier: u32) -> Option<&Person> {
        self.persons.iter().find(|p| p.carried_by == Some(carrier))
    }

    /// Ids of the patients lying in a vehicle.
    fn transported(&self, vehicle: u32) -> Vec<Value> {
        self.persons
            .iter()
            .filter(|p| p.patient && p.in_vehicle == Some(vehicle))
            .map(|p| Value::handle("Person", p.id as i64))
            .collect()
    }

    pub fn exists_vehicle_with(&mut self, flag: i64) -> bool {
        (0..self.vehicles.len()).any(|i| self.vehicle_flag(i, flag))
    }

    fn position_of(&self, id: i64) -> Option<Vec3> {
        match self.find(id) {
            Ent::Vehicle(i) => Some(self.vehicles[i].transform.w_axis.truncate()),
            Ent::Person(i) => {
                let p = &self.persons[i];
                if let Some(v) = p.in_vehicle {
                    if let Some(v) = self.vehicles.iter().find(|x| x.id == v) {
                        return Some(v.transform.w_axis.truncate());
                    }
                }
                Some(p.transform.w_axis.truncate())
            }
            Ent::Object => self
                .fires
                .object(id)
                .map(|o| o.center)
                .or_else(|| self.hydrant(id)),
            Ent::Virtual(i) => Some(self.area_center(i)),
            Ent::Dummy(i) => Some(self.dummies[i].position),
            Ent::Floor => Some(self.command_pos),
            Ent::None => None,
        }
    }

    fn actions(&mut self, id: i64) -> Option<&mut crate::actions::ActionList> {
        match self.find(id) {
            Ent::Vehicle(i) => Some(&mut self.vehicles[i].actions),
            Ent::Person(i) => Some(&mut self.persons[i].actions),
            Ent::Dummy(i) => Some(&mut self.dummies[i].actions),
            _ => None,
        }
    }

    fn script_state(&mut self, id: i64) -> Option<&mut crate::persons::ScriptState> {
        match self.find(id) {
            Ent::Vehicle(i) => Some(&mut self.vehicles[i].script),
            Ent::Person(i) => Some(&mut self.persons[i].script),
            Ent::Dummy(i) => Some(&mut self.dummies[i].script),
            _ => None,
        }
    }

    fn commands_of(&mut self, id: i64) -> Option<&mut Vec<String>> {
        match self.find(id) {
            Ent::Vehicle(i) => Some(&mut self.vehicles[i].commands),
            Ent::Person(i) => Some(&mut self.persons[i].commands),
            Ent::Dummy(i) => Some(&mut self.dummies[i].commands),
            _ => None,
        }
    }

    fn passengers(&self, vehicle: u32) -> Vec<Value> {
        self.persons
            .iter()
            .filter(|p| p.rides_in(vehicle))
            .map(|p| Value::handle("Person", p.id as i64))
            .collect()
    }

    fn person_type(&mut self, i: usize) -> i64 {
        let proto = self.persons[i].asset.prototype.to_lowercase();
        let file = proto.rsplit('/').next().unwrap_or(&proto).to_string();
        for (prefix, name) in PERSON_TYPES {
            if file.starts_with(prefix) {
                return self.consts.get(name).unwrap_or(0);
            }
        }
        0
    }

    fn warn(&mut self, what: String) {
        if self.warned.insert(what.clone()) {
            eprintln!("script: {what} is not supported yet");
        }
    }

    fn push(&mut self, id: i64, args: &[Value], action: Action) -> Value {
        let mode = push_mode(args.first());
        if let Some(list) = self.actions(id) {
            list.push(mode, action);
        }
        Value::Void
    }

    /// `PushActionMove(mode, target-or-position, …)`
    fn push_move(&mut self, id: i64, args: &[Value]) -> Value {
        let action = match args.get(1) {
            Some(v @ Value::Vec3(_)) => vec2(v).map(Action::Move),
            Some(Value::Handle { id: t, .. }) if *t == FLOOR_ID => {
                Some(Action::Move(self.command_pos.truncate()))
            }
            Some(Value::Handle { id: t, .. }) => Some(Action::MoveToObject(*t as u32)),
            _ => None,
        };
        match action {
            Some(a) => self.push(id, args, a),
            None => Value::Void,
        }
    }
}

/// What unknown functions give back, judged by their name, so scripts can
/// carry on.
fn default_result(name: &str) -> Value {
    if name.starts_with("Is")
        || name.starts_with("Has")
        || name.starts_with("Can")
        || name.starts_with("Exists")
    {
        Value::Bool(false)
    } else if name.starts_with("GetNum") || name.starts_with("Count") {
        Value::Int(0)
    } else if name.ends_with("ID") || name.ends_with("Id") {
        Value::Int(-1)
    } else if name.ends_with("List")
        || name.starts_with("GetPassengers")
        || name.starts_with("GetTransports")
        || name.starts_with("GetCarried")
        || name.starts_with("GetGameObjects")
        || name.starts_with("GetActors")
        || name.starts_with("GetVehicles")
        || name.starts_with("GetPersons")
    {
        Value::list("GameObjectList", vec![])
    } else if name.starts_with("GetPosition") || name.ends_with("Position") || name.ends_with("Pos")
    {
        Value::Vec3([0.0; 3])
    } else if name.starts_with("Get") {
        Value::Int(0)
    } else {
        Value::Void
    }
}

impl Host for ScriptWorld<'_> {
    fn construct(&mut self, ty: &str, args: &[Value]) -> Option<Value> {
        // ActorList list("name"): every actor with that name
        if ty.ends_with("List") {
            if let Some(Value::Str(n)) = args.first() {
                let n = n.to_string();
                return Some(Value::list(ty, self.named(&n, false, true)));
            }
        }
        None
    }

    fn constant(&mut self, name: &str) -> Option<Value> {
        self.consts.get(name).map(Value::Int)
    }

    fn call_static(
        &mut self,
        scope: &str,
        name: &str,
        args: &mut [Value],
    ) -> Result<Value, String> {
        Ok(match (scope, name) {
            ("", "StrCompare") | ("", "strcmp") => {
                let (a, b) = (args[0].as_str(), args[1].as_str());
                Value::Int(match a.cmp(&b) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                })
            }
            ("", "StrFind") | ("", "strstr") => {
                Value::Bool(args[0].as_str().contains(&args[1].as_str()))
            }
            ("", "StrLen") | ("", "strlen") => Value::Int(args[0].as_str().chars().count() as i64),
            ("", "StrCopy") | ("", "strcpy") => args.get(1).cloned().unwrap_or(Value::Void),
            ("System", "Print") | ("System", "Log") => {
                let text = format_printf(args);
                eprintln!("[script] {text}");
                Value::Void
            }
            ("Mission", "PlayHint")
            | ("ScriptInterface", "ShowMessageTickerTextForSinglePlayer") => {
                let text = args.iter().rev().find_map(|a| match a {
                    Value::Str(s) => Some(s.to_string()),
                    _ => None,
                });
                if let Some(t) = text {
                    self.requests.messages.push(t);
                }
                Value::Void
            }
            ("Math", "rand") => {
                let x = (self.time * 1000.0) as i64 ^ 0x5DEECE66D;
                Value::Int((x.wrapping_mul(6364136223846793005) >> 33).abs() % 32768)
            }
            ("Math", "dist") => {
                let a: Vec<f64> = args.iter().map(|v| v.as_float()).collect();
                let d = if a.len() >= 4 {
                    ((a[0] - a[2]).powi(2) + (a[1] - a[3]).powi(2)).sqrt()
                } else {
                    0.0
                };
                Value::Float(d)
            }
            ("Game", "IsFreeplay") => Value::Bool(true),
            ("Game", "IsMultiplayer") => Value::Bool(false),
            ("Game", "GetCommandPos") => vec3_value(self.command_pos),
            ("Game", "GetGroundHeight") | ("Game", "GetFloorHeight") => {
                let x = args.first().map_or(0.0, |v| v.as_float()) as f32;
                let y = args.get(1).map_or(0.0, |v| v.as_float()) as f32;
                Value::Float(self.world.map.height_at(x, y) as f64)
            }
            ("Game", "IsWater") => Value::Bool(false),
            ("Game", "GetActor") => Value::handle("Actor", args.first().map_or(-1, |v| v.as_int())),
            ("Game", "ExecuteCommand") => {
                let cmd = args.first().map(|v| v.as_str()).unwrap_or_default();
                let caller = args.get(1).map_or(-1, |v| v.handle_id());
                let target = args.get(2).map_or(caller, |v| v.handle_id());
                let child = args.get(3).map_or(0, |v| v.as_int());
                self.requests.execute.push((cmd, caller, target, child));
                Value::Bool(true)
            }
            ("Game", "GetSelectedGameObjects") => Value::list(
                "GameObjectList",
                self.selected
                    .iter()
                    .map(|id| Value::handle("GameObject", *id))
                    .collect(),
            ),
            ("Game", "ExistsFreeVehicle") => {
                // ExistsFreeVehicle(type..., passengers, transports)
                let n = args.len().saturating_sub(2);
                let types: Vec<i64> = args[..n].iter().map(|v| v.as_int()).collect();
                let ok = self.vehicles.iter().any(|v| {
                    types.contains(&(v.asset.task_type as i64))
                        && v.capacity > self.persons.iter().filter(|p| p.rides_in(v.id)).count()
                });
                Value::Bool(ok)
            }
            ("Game", "ExistsExtinguishableObject") => Value::Bool(self.fires.any_burning()),
            ("Game", "GetGameObjects")
            | ("Game", "GetActors")
            | ("Game", "GetVehicles")
            | ("Game", "GetPersons")
                if !args.is_empty() =>
            {
                let n = args[0].as_str();
                let mut items = self.named(&n, false, name == "GetActors");
                if name == "GetVehicles" {
                    items.retain(
                        |v| matches!(v, Value::Handle { class, .. } if &**class == "Vehicle"),
                    );
                }
                if name == "GetPersons" {
                    items.retain(
                        |v| matches!(v, Value::Handle { class, .. } if &**class == "Person"),
                    );
                }
                Value::list("GameObjectList", items)
            }
            ("Game", "GetGameObjectsWithPrefix") | ("Game", "GetActorsWithPrefix") => {
                let n = args.first().map(|v| v.as_str()).unwrap_or_default();
                Value::list(
                    "GameObjectList",
                    self.named(&n, true, name == "GetActorsWithPrefix"),
                )
            }
            ("Game", "CreatePerson") => {
                let proto = args.first().map(|v| v.as_str()).unwrap_or_default();
                let n = args.get(1).map(|v| v.as_str()).unwrap_or_default();
                self.create_person(&proto, &n)
            }
            ("Game", "CreateVehicle") => {
                let proto = args.first().map(|v| v.as_str()).unwrap_or_default();
                let n = args.get(1).map(|v| v.as_str()).unwrap_or_default();
                self.create_vehicle(&proto, &n)
            }
            ("Game", "FindFreePosition") => Value::Bool(true),
            ("Game", "AddToGroup") => {
                let id = args.first().map_or(-1, |v| v.handle_id());
                let g = args.get(1).map_or(0, |v| v.as_int()).clamp(0, 9) as usize;
                self.requests.groups.push((id, g));
                Value::Void
            }
            ("Game", "IsInTrigger") => Value::Bool(false),
            ("Game", "ShowHelpTextWindow") | ("Mission", "ShowHelpText") => {
                if let Some(t) = args.first() {
                    self.requests.help.push(t.as_str());
                }
                Value::Void
            }
            ("Game", "ExistsInjuredPerson") => Value::Bool(self.exists_injured()),
            ("Game", "IsParamedicWithInjuredInSelection") => {
                let sel = self.selected;
                Value::Bool(self.persons.iter().any(|p| {
                    sel.contains(&(p.id as i64))
                        && p.is_paramedic_team()
                        && self.carried(p.id).is_some()
                }))
            }
            ("Game", "ExistsNormalObjectWithFlagSet") => {
                let flag = args.first().map_or(0, |v| v.as_int());
                Value::Bool(self.exists_vehicle_with(flag))
            }
            ("Commands", "IsEnterCarPossible") => {
                // CheckTarget looks at the vehicle itself
                let id = args.first().map_or(-1, |v| v.handle_id());
                let outside = matches!(self.find(id), Ent::Person(i) if self.persons[i].on_foot());
                Value::Bool(outside && !self.vehicles.is_empty())
            }
            ("Commands", "CheckMoveConditions") => {
                let target = args.get(1).map_or(FLOOR_ID, |v| v.handle_id());
                let pos = match self.find(target) {
                    Ent::Floor | Ent::None => self.command_pos,
                    _ => self.position_of(target).unwrap_or(self.command_pos),
                };
                let pos = if target == FLOOR_ID {
                    self.command_pos
                } else {
                    pos
                };
                Value::new_struct(
                    "MoveResult",
                    vec![
                        (
                            "Mode",
                            Value::Int(self.consts.get("MOVE_TO_POSITION").unwrap_or(1)),
                        ),
                        ("Target", vec3_value(pos)),
                        ("Intermediate1", vec3_value(pos)),
                        ("Intermediate2", vec3_value(pos)),
                        ("UnInstall", Value::Bool(false)),
                        ("BasketDown", Value::Bool(false)),
                        ("EnterHouse", Value::Int(0)),
                        ("LeaveHouse", Value::Int(0)),
                    ],
                )
            }
            ("Game", "ExistsInstalledRoadblock") => {
                Value::Bool(self.dummies.iter().any(|d| d.barrier.is_some()))
            }
            ("Game", "CreateObject") => {
                let id = *self.next_id;
                *self.next_id += 1;
                self.dummies.push(Dummy {
                    id,
                    name: args.get(1).map(|v| v.as_str()).unwrap_or_default(),
                    position: self.command_pos,
                    script: Default::default(),
                    actions: Default::default(),
                    commands: Vec::new(),
                    barrier: None,
                });
                Value::handle("GameObject", id as i64)
            }
            ("Audio", "PlaySample") | ("Audio", "PlaySample3D") => {
                *self.next_sound += 1;
                let id = *self.next_sound;
                let at = match args.get(1) {
                    Some(Value::Vec3(p)) if name == "PlaySample3D" => {
                        Some(Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32))
                    }
                    _ => None,
                };
                self.requests.sounds.push(crate::audio::SoundRequest::Play {
                    id,
                    path: args.first().map(|v| v.as_str()).unwrap_or_default(),
                    at,
                    looped: at.is_some() && args.get(2).is_some_and(|v| v.truthy()),
                });
                Value::Int(id)
            }
            ("Audio", "StopSample") => {
                let id = args.first().map_or(0, |v| v.as_int());
                self.requests
                    .sounds
                    .push(crate::audio::SoundRequest::Stop(id));
                Value::Void
            }
            ("Audio", _) | ("Camera", _) | ("Input", _) | ("Process", _) => default_result(name),
            _ => {
                self.warn(if scope.is_empty() {
                    name.to_string()
                } else {
                    format!("{scope}::{name}")
                });
                default_result(name)
            }
        })
    }

    fn call_method(
        &mut self,
        target: &Value,
        name: &str,
        args: &mut [Value],
    ) -> Result<Value, String> {
        let id = match target {
            Value::Handle { id, .. } => *id,
            Value::Null => return Err(format!("{name} on a null object")),
            _ => return Ok(default_result(name)),
        };
        let ent = self.find(id);
        // shared by every kind of object
        match name {
            "IsValid" => return Ok(Value::Bool(!matches!(ent, Ent::None))),
            "GetID" => return Ok(Value::Int(id)),
            "GetType" => return Ok(Value::Int(self.actor_type(id))),
            "GetObjectType" => {
                let t = match ent {
                    Ent::Vehicle(_) => "TYPE_VEHICLE",
                    Ent::Person(_) => "TYPE_PERSON",
                    _ => "TYPE_OBJECT",
                };
                return Ok(Value::Int(self.consts.get(t).unwrap_or(0)));
            }
            "GetPosition" => return Ok(vec3_value(self.position_of(id).unwrap_or(Vec3::ZERO))),
            "GetTargetPoint" => {
                let from = args
                    .first()
                    .and_then(|c| self.position_of(c.handle_id()))
                    .unwrap_or(Vec3::ZERO);
                let p = match ent {
                    Ent::Object => self
                        .fires
                        .nearest_fire(id, from)
                        .or_else(|| self.position_of(id)),
                    Ent::Vehicle(i) => {
                        // the equipment comes out at the back
                        let v = &self.vehicles[i];
                        Some(v.transform.transform_point3(Vec3::new(
                            v.asset.center.x - v.asset.size.x * 0.5 - 45.0,
                            0.0,
                            0.0,
                        )))
                    }
                    _ => self.position_of(id),
                };
                return Ok(vec3_value(p.unwrap_or(Vec3::ZERO)));
            }
            "IsBurning" | "IsBurningOutside" => {
                return Ok(Value::Bool(
                    matches!(ent, Ent::Object) && self.fires.is_burning(id),
                ))
            }
            "IsBurningInside" => return Ok(Value::Bool(false)),
            "GetNumActiveFireChilds" => {
                return Ok(Value::Int(if matches!(ent, Ent::Object) {
                    self.fires.active_points(id) as i64
                } else {
                    0
                }))
            }
            "IsDestroyed" => {
                return Ok(Value::Bool(
                    matches!(ent, Ent::Object) && self.fires.destroyed(id),
                ))
            }
            "IsHydrant" => return Ok(Value::Bool(self.hydrant(id).is_some())),
            "IsHydrantInUse" => return Ok(Value::Bool(self.hoses_on(id) > 0)),
            // for a person: what the hose is connected to; for a hydrant: itself
            "GetFirehoseID" => {
                let hose = match ent {
                    Ent::Person(i) => self.persons[i].hose.map_or(0, |h| h as i64),
                    _ if self.hoses_on(id) > 0 => id,
                    _ => 0,
                };
                return Ok(Value::Int(hose));
            }
            "GetHydrant" => {
                let h = match ent {
                    Ent::Person(i) => self.persons[i].hose.map_or(-1, |h| h as i64),
                    _ => -1,
                };
                return Ok(Value::handle("GameObject", h));
            }
            "GetParentHouseID" => return Ok(Value::Int(-1)),
            "IsFlagSet" => {
                let flag = args.first().map_or(0, |v| v.as_int());
                let set = match ent {
                    Ent::Vehicle(i) => self.vehicle_flag(i, flag),
                    _ => false,
                };
                return Ok(Value::Bool(set));
            }
            "GetEquipment" => return Ok(Value::Int(self.equipment_of(id))),
            "PushActionGetEquipment" => {
                let from = args.get(1).map_or(-1, |v| v.handle_id());
                let equip = args.get(2).map_or(0, |v| v.as_int());
                return Ok(self.push(id, args, Action::GetEquipment(from.max(0) as u32, equip)));
            }
            "PushActionRemoveEquipment" => return Ok(self.push(id, args, Action::RemoveEquipment)),
            "PushActionExtinguish" | "PushActionCannonExtinguish" => {
                let target = args.get(1).map_or(-1, |v| v.handle_id());
                let energy = args.get(2).map_or(10.0, |v| v.as_float()) as f32;
                return Ok(self.push(id, args, Action::Extinguish(target, energy)));
            }
            "HasCommand" | "IsCommandEnabled" => {
                let cmd = args.first().map(|v| v.as_str()).unwrap_or_default();
                let has = self
                    .commands_of(id)
                    .is_some_and(|c| c.iter().any(|x| x.eq_ignore_ascii_case(&cmd)));
                return Ok(Value::Bool(has));
            }
            "AssignCommand" => {
                let cmd = args.first().map(|v| v.as_str()).unwrap_or_default();
                if let Some(c) = self.commands_of(id) {
                    if !c.iter().any(|x| x.eq_ignore_ascii_case(&cmd)) {
                        c.push(cmd);
                    }
                }
                return Ok(Value::Void);
            }
            "RemoveCommand" => {
                let cmd = args.first().map(|v| v.as_str()).unwrap_or_default();
                if let Some(c) = self.commands_of(id) {
                    c.retain(|x| !x.eq_ignore_ascii_case(&cmd));
                }
                return Ok(Value::Void);
            }
            "IsCurrentAction" => {
                let want = args.first().map(|v| v.as_str()).unwrap_or_default();
                let cur = self.actions(id).map(|a| a.current_name()).unwrap_or("");
                return Ok(Value::Bool(
                    !cur.is_empty()
                        && (cur.eq_ignore_ascii_case(&want)
                            // a move starts with finding the way
                            || (cur == "EActionMove"
                                && want.eq_ignore_ascii_case("EActionFindPath"))),
                ));
            }
            "HasAnyAction" => {
                return Ok(Value::Bool(self.actions(id).is_some_and(|a| !a.is_idle())))
            }
            "GetNumActions" => {
                return Ok(Value::Int(
                    self.actions(id)
                        .map_or(0, |a| a.queue.len() + a.current.is_some() as usize)
                        as i64,
                ))
            }
            "ClearActions" => {
                if let Some(a) = self.actions(id) {
                    a.clear();
                }
                return Ok(Value::Void);
            }
            "CanStopAction" => return Ok(Value::Bool(true)),
            "PushActionMove" => return Ok(self.push_move(id, args)),
            "PushActionWait" => {
                let t = args.get(1).map_or(0.0, |v| v.as_float()) as f32;
                return Ok(self.push(id, args, Action::Wait(t)));
            }
            "PushActionTurnTo" | "PushActionTurnBase" => {
                let a = match args.get(1) {
                    Some(v @ Value::Vec3(_)) => Action::TurnTo(vec2(v).unwrap_or_default()),
                    Some(Value::Handle { id: t, .. }) => Action::TurnToObject(*t as u32),
                    _ => return Ok(Value::Void),
                };
                return Ok(self.push(id, args, a));
            }
            "PushActionEnterCar" => {
                let car = args.get(1).map_or(-1, |v| v.handle_id());
                return Ok(self.push(id, args, Action::EnterCar(car.max(0) as u32)));
            }
            "PushActionLeaveCar" => return Ok(self.push(id, args, Action::LeaveCar)),
            "PushActionReturnToBase" => return Ok(self.push(id, args, Action::ReturnToBase)),
            "PushActionDeleteOwner" => return Ok(self.push(id, args, Action::DeleteOwner)),
            "PushActionLightOn" => {
                let on = args.get(1).is_none_or(|v| v.truthy());
                return Ok(self.push(id, args, Action::LightOn(on)));
            }
            "PushActionExecuteCommand" => {
                let cmd = args.get(1).map(|v| v.as_str()).unwrap_or_default();
                let target = args.get(2).map_or(id, |v| v.handle_id());
                let child = args.get(3).map_or(0, |v| v.as_int());
                return Ok(self.push(id, args, Action::ExecuteCommand(cmd, target, child)));
            }
            "PushActionTag" => return Ok(self.push(id, args, Action::Wait(0.0))),
            "PushActionHeal" | "PushActionLift" | "PushActionPutInCar" => {
                let t = args.get(1).map_or(-1, |v| v.handle_id()).max(0) as u32;
                let a = match name {
                    "PushActionHeal" => Action::Heal(t),
                    "PushActionLift" => Action::Lift(t),
                    _ => Action::PutInCar(t),
                };
                return Ok(self.push(id, args, a));
            }
            "PushActionArrest" | "PushActionFistFight" => {
                let t = args.get(1).map_or(-1, |v| v.handle_id()).max(0) as u32;
                return Ok(self.push(id, args, Action::Arrest(t)));
            }
            "PushActionRelease" => return Ok(self.push(id, args, Action::Release)),
            "PushActionUseEquipment" => {
                // on a spot instead of on something: a road block
                if let Some(Value::Vec3(p)) = args.get(1) {
                    let at = glam::Vec2::new(p[0] as f32, p[1] as f32);
                    return Ok(self.push(id, args, Action::PlaceBarrier(at)));
                }
                let t = args.get(1).map_or(-1, |v| v.handle_id());
                if t == id && self.consts.get("EQUIP_ROADBLOCK") == Some(self.equipment_of(id)) {
                    let at = self.position_of(id).unwrap_or_default().truncate();
                    return Ok(self.push(id, args, Action::PlaceBarrier(at)));
                }
                let time = args.get(3).map_or(1.0, |v| v.as_float()) as f32;
                return Ok(self.push(id, args, Action::UseEquipment(t, time)));
            }
            "PushActionMoveWithHose" => return Ok(self.push_move(id, args)),
            "PushActionCheckFreeConnector" => return Ok(self.push(id, args, Action::Wait(0.0))),
            "PushActionAskPerson" => return Ok(self.push(id, args, Action::Wait(2.0))),
            "PushActionRepair" | "PushActionPickUp" => {
                let t = args.get(1).map_or(-1, |v| v.handle_id()).max(0) as u32;
                let a = if name == "PushActionRepair" {
                    Action::Repair(t)
                } else {
                    Action::PickUp(t)
                };
                return Ok(self.push(id, args, a));
            }
            "PushActionHalt" => {
                let r = args.get(1).map_or(250.0, |v| v.as_float()) as f32;
                return Ok(self.push(id, args, Action::Halt(r)));
            }
            "IsRoadblock" => {
                let is = matches!(ent, Ent::Dummy(i) if self.dummies[i].barrier.is_some());
                return Ok(Value::Bool(is));
            }
            "PushActionShowHide" => {
                let hide = args.get(1).is_none_or(|v| v.truthy());
                return Ok(self.push(id, args, Action::ShowHide(hide)));
            }
            "PushActionUnloadPerson" => return Ok(self.push(id, args, Action::UnloadPerson)),
            n if n.starts_with("PushAction") => {
                self.warn(n.to_string());
                return Ok(self.push(id, args, Action::Unsupported(n.to_string())));
            }
            "Select" => {
                self.requests.select.push(id);
                return Ok(Value::Void);
            }
            "Deselect" => {
                self.requests.deselect.push(id);
                return Ok(Value::Void);
            }
            "IsSelected" => return Ok(Value::Bool(self.selected.contains(&id))),
            "GetName" | "GetPrototypeFileName" => {
                let s = match ent {
                    Ent::Vehicle(i) => {
                        if name == "GetName" {
                            self.vehicles[i].name.clone()
                        } else {
                            self.vehicles[i].asset.prototype.clone()
                        }
                    }
                    Ent::Person(i) => {
                        if name == "GetName" {
                            self.persons[i].name.clone()
                        } else {
                            self.persons[i].asset.prototype.clone()
                        }
                    }
                    _ => String::new(),
                };
                return Ok(Value::str(&s));
            }
            "HasName" => {
                let want = args.first().map(|v| v.as_str()).unwrap_or_default();
                let n = match ent {
                    Ent::Vehicle(i) => self.vehicles[i].name.clone(),
                    Ent::Person(i) => self.persons[i].name.clone(),
                    _ => String::new(),
                };
                return Ok(Value::Bool(n.eq_ignore_ascii_case(&want)));
            }
            "AttachSound" => {
                let s = args.first().map_or(0, |v| v.as_int());
                self.requests
                    .sounds
                    .push(crate::audio::SoundRequest::Attach(s, id));
                return Ok(Value::Void);
            }
            "SetPosition" if matches!(ent, Ent::Dummy(_)) => {
                if let (Ent::Dummy(i), Some(Value::Vec3(p))) = (&ent, args.first()) {
                    self.dummies[*i].position = Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32);
                }
                return Ok(Value::Void);
            }
            "IsDead" | "IsInjured" | "IsHidden" if matches!(ent, Ent::Person(_)) => {}
            "IsDead" | "IsInjured" | "IsContaminated" | "IsHidden" => {
                return Ok(Value::Bool(false))
            }
            "GetPlayerMP" => return Ok(Value::Int(0)),
            "GetUserData" => {
                return Ok(Value::Int(self.script_state(id).map_or(0, |s| s.user_data)))
            }
            "SetUserData" => {
                let v = args.first().map_or(0, |v| v.as_int());
                if let Some(s) = self.script_state(id) {
                    s.user_data = v;
                }
                return Ok(Value::Void);
            }
            "SetChildEnabled" => {
                let child = args.first().map(|v| v.as_str()).unwrap_or_default();
                let on = args.get(1).is_none_or(|v| v.truthy());
                if let Some(s) = self.script_state(id) {
                    s.children.insert(child.to_lowercase(), on);
                }
                return Ok(Value::Void);
            }
            "IsChildEnabled" => {
                let child = args.first().map(|v| v.as_str()).unwrap_or_default();
                let on = self
                    .script_state(id)
                    .and_then(|s| s.children.get(&child.to_lowercase()).copied());
                return Ok(Value::Bool(on.unwrap_or(false)));
            }
            _ => {}
        }
        match ent {
            Ent::Vehicle(i) => self.vehicle_method(i, id, name, args),
            Ent::Person(i) => self.person_method(i, id, name, args),
            _ => Ok(default_result(name)),
        }
    }

    fn get_member(&mut self, _target: &Value, _field: &str) -> Option<Value> {
        None
    }
}

impl ScriptWorld<'_> {
    fn vehicle_method(
        &mut self,
        i: usize,
        id: i64,
        name: &str,
        args: &mut [Value],
    ) -> Result<Value, String> {
        let vid = self.vehicles[i].id;
        Ok(match name {
            "GetVehicleType" => Value::Int(self.vehicles[i].asset.task_type as i64),
            "GetNumPassengers" => Value::Int(self.passengers(vid).len() as i64),
            "GetPassengers" => Value::list("PersonList", self.passengers(vid)),
            "GetFreeTransports" => {
                let used = self.transported(vid).len();
                Value::Int(self.vehicles[i].transports.saturating_sub(used) as i64)
            }
            "GetTransports" => Value::list("PersonList", self.transported(vid)),
            "GetFreePassengers" => {
                let used = self.passengers(vid).len();
                Value::Int(self.vehicles[i].capacity.saturating_sub(used) as i64)
            }
            "GetMaxPassengers" => Value::Int(self.vehicles[i].capacity as i64),
            "SetMaxPassengers" => {
                self.vehicles[i].capacity = args.first().map_or(0, |v| v.as_int()).max(0) as usize;
                Value::Void
            }
            "GetNumTransported" => Value::Int(self.transported(vid).len() as i64),
            "IsOnGround" | "IsReady" => Value::Bool(true),
            // a pump has room for four hoses
            "IsConnectorFree" => Value::Bool(self.hoses_on(vid as i64) < 4),
            "IsUsingConnector" => {
                let p = args.first().map_or(-1, |v| v.handle_id());
                Value::Bool(
                    self.persons
                        .iter()
                        .any(|x| x.id as i64 == p && x.hose == Some(vid)),
                )
            }
            "GetUsedConnectorPosition" => Value::Bool(true),
            "HasEnclosedPerson" => {
                Value::Bool(self.persons.iter().any(|p| p.trapped_in == Some(vid)))
            }
            "IsCivilCar" => Value::Bool(self.vehicles[i].ambient || self.vehicles[i].wreck),
            "IsLightOn" | "IsSearchlightOn" => Value::Bool(self.vehicles[i].light_on),
            "EnableBlueLights" => {
                self.vehicles[i].blue_lights = args.first().is_none_or(|v| v.truthy());
                Value::Void
            }
            "IsBlueLightEnabled" => Value::Bool(self.vehicles[i].blue_lights),
            "EnableSiren" => {
                self.vehicles[i].siren = args.first().is_none_or(|v| v.truthy());
                Value::Void
            }
            "EnableSpecialLights" | "EnableHeadLights" | "EnableBlinker" | "EnableBrakeLights" => {
                if name == "EnableSpecialLights" {
                    self.vehicles[i].light_on = args.first().is_none_or(|v| v.truthy());
                }
                Value::Void
            }
            "GetSpeed" => Value::Float(self.vehicles[i].speed as f64),
            "SetSpeed" => {
                let s = args.first().map_or(0.0, |v| v.as_float()) as f32;
                // scripts give m/s-like values (14 for a run with the
                // siren); our units are about 1/24 of that
                if s > 0.0 {
                    self.vehicles[i].max_speed = s * SCRIPT_SPEED;
                }
                Value::Void
            }
            "IsMoving" => Value::Bool(self.vehicles[i].is_moving()),
            "SetPosition" => {
                if let Some(p) = args.first().and_then(vec2) {
                    let v = &mut self.vehicles[i];
                    v.position = p;
                    v.update_transform(&self.world.map);
                }
                Value::Void
            }
            "CheckExtinguishDistance" => {
                let t = args.first().map_or(-1, |v| v.handle_id());
                let from = self.vehicles[i].transform.w_axis.truncate();
                let ok = self
                    .fires
                    .nearest_fire(t, from)
                    .is_some_and(|p| p.truncate().distance(from.truncate()) < CANNON_RANGE);
                Value::Bool(ok)
            }
            "GetEnergy" => Value::Float(self.vehicles[i].energy as f64),
            "GetMaxEnergy" => Value::Float(crate::units::MAX_ENERGY as f64),
            "SetEnergy" => {
                self.vehicles[i].energy = args
                    .first()
                    .map_or(0.0, |v| v.as_float() as f32)
                    .clamp(0.0, crate::units::MAX_ENERGY);
                Value::Void
            }
            "AddPassenger" => {
                let p = args.first().map_or(-1, |v| v.handle_id());
                if let Some(person) = self.persons.iter_mut().find(|x| x.id as i64 == p) {
                    person.in_vehicle = Some(vid);
                }
                Value::Void
            }
            "AddTransport" => {
                let p = args.first().map_or(-1, |v| v.handle_id());
                if let Some(person) = self.persons.iter_mut().find(|x| x.id as i64 == p) {
                    person.in_vehicle = Some(vid);
                    person.carried_by = None;
                    person.patient = true;
                    person.hidden = false;
                }
                Value::Void
            }
            "RemoveTransport" => {
                let p = args.first().map_or(-1, |v| v.handle_id());
                if let Some(person) = self.persons.iter_mut().find(|x| x.id as i64 == p) {
                    person.in_vehicle = None;
                    person.patient = false;
                }
                Value::Void
            }
            "RemovePassenger" => {
                let p = args.first().map_or(-1, |v| v.handle_id());
                if let Some(person) = self.persons.iter_mut().find(|x| x.id as i64 == p) {
                    person.in_vehicle = None;
                }
                Value::Void
            }
            "PlayAnimOpenDoor" | "PlayAnimCloseDoor" | "AttachSound" | "UnattachSound"
            | "SetSelectable" | "SetCommandable" | "Hide" | "SetUpgradeLevel"
            | "UpdatePlacement" => Value::Void,
            _ => {
                let _ = id;
                default_result(name)
            }
        })
    }

    fn person_method(
        &mut self,
        i: usize,
        _id: i64,
        name: &str,
        args: &mut [Value],
    ) -> Result<Value, String> {
        Ok(match name {
            "GetRole" => Value::Int(self.persons[i].role as i64),
            "SetRole" => {
                self.persons[i].role = args.first().map_or(1, |v| v.as_int()) as i32;
                Value::Void
            }
            "GetState" => {
                let p = &self.persons[i];
                let normal = !p.is_down() && p.arrested_by.is_none() && p.trapped_in.is_none();
                let name = if normal {
                    "PERSONSTATE_NORMAL"
                } else {
                    "PERSONSTATE_OTHER"
                };
                Value::Int(self.consts.get(name).unwrap_or(0))
            }
            "GetArrested" => Value::handle("Person", self.arrested(self.persons[i].id)),
            "GetArrestedID" => Value::Int(self.arrested(self.persons[i].id)),
            "IsLinkedWithPerson" => Value::Bool(self.arrested(self.persons[i].id) >= 0),
            "IsArrested" => Value::Bool(self.persons[i].arrested_by.is_some()),
            "GetGender" => Value::Int(self.persons[i].asset.gender as i64),
            "GetPersonType" => Value::Int(self.person_type(i)),
            "GetEnteredCarID" => Value::Int(self.persons[i].in_vehicle.map_or(-1, |v| v as i64)),
            "GetEnteredCarTargetID" | "GetEnteredHouseID" | "GetInstallTargetID" => Value::Int(-1),
            "IsEquipped" => Value::Bool(self.persons[i].equipment != 0),
            "SetEquipment" => {
                self.persons[i].equipment = args.first().map_or(0, |v| v.as_int());
                Value::Void
            }
            "CanUseDLKCannon" | "CheckDLKExtinguishDistance" => Value::Bool(false),
            "IsInjured" => {
                let h = &self.persons[i].health;
                Value::Bool(h.injured && !h.dead())
            }
            "IsDead" => Value::Bool(self.persons[i].health.dead()),
            "IsHealing" => Value::Bool(self.persons[i].health.healing),
            "IsHidden" => Value::Bool(self.persons[i].hidden),
            "Hide" => {
                self.persons[i].hidden = true;
                Value::Void
            }
            "Show" => {
                self.persons[i].hidden = false;
                Value::Void
            }
            "SetClassified" => {
                self.persons[i].health.classified = args.first().is_none_or(|v| v.truthy());
                Value::Void
            }
            "IsClassified" => Value::Bool(self.persons[i].health.classified),
            "GetLife" => Value::Float(self.persons[i].health.life as f64),
            "SetLife" => {
                self.persons[i].health.life = args.first().map_or(0.0, |v| v.as_float()) as f32;
                Value::Void
            }
            // scripts give these per engine step, we keep them per second
            "SetMedicalLifeGain" => {
                self.persons[i].health.gain =
                    args.first().map_or(0.0, |v| v.as_float()) as f32 * STEPS_PER_SECOND;
                Value::Void
            }
            "SetInjuredLifeDrain" => {
                self.persons[i].health.drain =
                    args.first().map_or(0.0, |v| v.as_float()) as f32 * STEPS_PER_SECOND;
                Value::Void
            }
            "IsCarried" => Value::Bool(self.persons[i].carried_by.is_some()),
            "IsCarryingPerson" | "IsCarryingAnything" => {
                Value::Bool(self.carried(self.persons[i].id).is_some())
            }
            "GetCarried" => Value::handle(
                "Person",
                self.carried(self.persons[i].id).map_or(-1, |p| p.id as i64),
            ),
            "IsPulling" | "IsInDLKBasket" | "IsDrowning" | "IsAiming" => Value::Bool(false),
            "IsParamedicTeam" => Value::Bool(self.persons[i].is_paramedic_team()),
            "IsDoctor" => Value::Bool(
                self.persons[i]
                    .asset
                    .prototype
                    .to_lowercase()
                    .contains("doctor"),
            ),
            "HasAnimation" => {
                let a = args.first().map(|v| v.as_str()).unwrap_or_default();
                Value::Bool(self.persons[i].asset.has_animation(&a))
            }
            "CanEnterDekonP" => Value::Bool(true),
            "SetPosition" => {
                if let Some(p) = args.first().and_then(vec2) {
                    self.persons[i].position = p;
                }
                Value::Void
            }
            _ => default_result(name),
        })
    }
}

/// `System::Print("%s %d", …)` formatting.
fn format_printf(args: &[Value]) -> String {
    let Some(fmt) = args.first() else {
        return String::new();
    };
    let fmt = fmt.as_str();
    let mut out = String::new();
    let mut rest = args[1..].iter();
    let mut chars = fmt.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            while chars
                .peek()
                .is_some_and(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
            {
                chars.next();
            }
            match chars.next() {
                Some('%') => out.push('%'),
                Some(_) => out.push_str(&rest.next().map(|v| v.as_str()).unwrap_or_default()),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A list of command names with a priority, for the right-click default.
pub fn by_priority(commands: &Commands, names: &[String]) -> Vec<String> {
    let mut v: Vec<(i64, String)> = names
        .iter()
        .filter_map(|n| commands.get(n).map(|d| (d.priority(), d.name.clone())))
        .collect();
    v.sort_by_key(|b| std::cmp::Reverse(b.0));
    v.into_iter().map(|(_, n)| n).collect()
}

/// Host used while loading command scripts (constructors only set things
/// up; they don't look at the world).
pub struct LoadHost<'a> {
    pub consts: &'a mut Constants,
}

impl Host for LoadHost<'_> {
    fn constant(&mut self, name: &str) -> Option<Value> {
        self.consts.get(name).map(Value::Int)
    }
    fn call_static(
        &mut self,
        _scope: &str,
        name: &str,
        _args: &mut [Value],
    ) -> Result<Value, String> {
        Ok(default_result(name))
    }
    fn call_method(
        &mut self,
        _target: &Value,
        name: &str,
        _args: &mut [Value],
    ) -> Result<Value, String> {
        Ok(default_result(name))
    }
}
