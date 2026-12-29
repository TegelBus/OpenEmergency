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
use crate::constants::CONSTANTS;
use crate::persons::Person;
use crate::units::Vehicle;

/// `Vehicle::SetSpeed` value to our speed.
const SCRIPT_SPEED: f32 = 88.0;

/// How far a vehicle's water cannon reaches.
pub const CANNON_RANGE: f32 = 1500.0;
/// The cannon on a ladder reaches further, from up there.
pub const LADDER_CANNON_RANGE: f32 = 2600.0;

/// Id used for "the ground where the player clicked".
pub const FLOOR_ID: i64 = 0;

/// Engine constants. Flag families get bits; vehicle types come from the
/// game's own prototypes so `VT_…` matches `GetVehicleType()`.
pub struct Constants {
    values: HashMap<String, i64>,
    next: i64,
}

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
    pub fn new() -> Constants {
        let values = CONSTANTS.iter().map(|(k, v)| (k.to_string(), *v)).collect();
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

    /// The script name of a value, within one family (`EQUIP_`, …).
    pub fn name_of(&self, family: &str, value: i64) -> Option<String> {
        self.values
            .iter()
            .filter(|(k, v)| **v == value && k.starts_with(family))
            .map(|(k, _)| k)
            .min()
            .cloned()
    }

    /// A value that is there already.
    pub fn known(&self, name: &str) -> Option<i64> {
        self.values.get(name).copied()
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

/// Commands that name no priority; those on lights and engines have 50, so
/// that anything else goes first.
const DEFAULT_PRIORITY: i64 = 100;

/// A command script ready to run.
pub struct CommandDef {
    pub name: String,
    program: usize,
    pub instance: Instance,
    /// The priority of its constructor; `CheckTarget` may set another one
    /// for the target at hand.
    usual: i64,
    /// `SetIcon` name, e.g. "emptycar".
    pub icon: Option<String>,
}

impl CommandDef {
    /// How important it is for the target it was last checked for.
    pub fn priority(&self) -> i64 {
        self.setting_int("SetPriority").unwrap_or(DEFAULT_PRIORITY)
    }

    /// Can it be given on the bare ground, like `MoveTo`?
    fn for_the_floor(&self) -> bool {
        let targets = self.instance.setting("SetValidTargets");
        targets
            .and_then(|a| a.first())
            .is_some_and(|v| v.as_int() & 1 != 0)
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

    /// One of the commands to take equipment from a vehicle.
    pub fn takes_gear(&self, consts: &mut Constants) -> bool {
        let group = self.instance.setting("SetGroupID");
        let group = group.and_then(|a| a.first()).map(|v| v.as_int());
        group.is_some() && group == consts.get("CGROUP_GETEQUIPMENT")
    }

    /// Is it work for the equipment in hand?
    pub fn works_with(&self, held: i64) -> bool {
        self.setting_int("SetPossibleEquipment").unwrap_or(0) & held != 0
    }

    /// Only for what burns: `Extinguish`.
    pub fn for_fires(&self, consts: &mut Constants) -> bool {
        self.flag("SetRestrictions", consts, "RESTRICT_BURNING")
    }

    /// `SetNeedsConnectedHose`: a `CFN_…`, 0 when it does not matter.
    pub fn connected_hose(&self) -> i64 {
        self.setting_int("SetNeedsConnectedHose").unwrap_or(0)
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
            // up on the ladder there is the cannon
            let cannon = matches!(w.find(caller), Ent::Person(i) if w.persons[i].basket.is_some());
            if mask != 0 && is_person && !cannon && w.equipment_of(caller) & mask == 0 {
                return false;
            }
        }
        if let Some(mask) = self.setting_int("SetPossibleExists") {
            if mask != 0 && !w.exists(mask) {
                return false;
            }
        }
        if let Some(flag) = self.setting_int("SetNeedsCarWithFlagSet") {
            if !w.exists_vehicle_with(flag) && !w.exists_thing_with(flag) {
                return false;
            }
        }
        true
    }

    /// `SetValidTargets` and `SetRestrictions`: may this be the target?
    pub fn engine_target(&self, target: i64, w: &mut ScriptWorld) -> bool {
        // first what lies on them has to go
        if matches!(w.find(target), Ent::Person(i) if w.persons[i].is_pinned()) {
            return false;
        }
        for (rule, flag) in [
            ("RESTRICT_BULLDOZABLE", "OF_BULLDOZABLE"),
            ("RESTRICT_CUTABLE", "OF_CUTABLE"),
            ("RESTRICT_PULLABLE", "OF_PULLABLE"),
            ("RESTRICT_USABLE", "OF_USABLE"),
            ("RESTRICT_LOCKED", "OF_LOCKED"),
            ("RESTRICT_ACCESSIBLE", "OF_ACCESSIBLE"),
            ("RESTRICT_FLOTSAM", "OF_FLOTSAM"),
            ("RESTRICT_CARRYABLE_BD", "OF_CARRYABLE_BY_BULLDOZER"),
            ("RESTRICT_HASFIREEXT", "OF_HAS_FIRE_EXTINGUISHER"),
            ("RESTRICT_HASSHEARS", "OF_HAS_SHEARS"),
            ("RESTRICT_HASCHAINSAW", "OF_HAS_CHAINSAW"),
            ("RESTRICT_HASJUMPPAD", "OF_HAS_JUMPPAD"),
            ("RESTRICT_HASROADBLOCK", "OF_HAS_ROADBLOCK"),
            ("RESTRICT_HASFLASHGRENADE", "OF_HAS_FLASHGRENADE"),
            ("RESTRICT_HASFIREAXE", "OF_HAS_FIREAXE"),
            ("RESTRICT_HASFIREHOSE", "OF_HAS_HOSE"),
        ] {
            if self.flag("SetRestrictions", w.consts, rule) {
                let flag = w.consts.get(flag).unwrap_or(-1);
                if !w.has_flag(target, flag) {
                    return false;
                }
            }
        }
        if self.flag("SetRestrictions", w.consts, "RESTRICT_NOTBURNING")
            && w.fires.is_burning(target)
        {
            return false;
        }
        if self.flag("SetRestrictions", w.consts, "RESTRICT_BURNING") && !w.fires.is_burning(target)
        {
            return false;
        }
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
                        let usual = instance.setting("SetPriority");
                        let usual = usual.and_then(|a| a.first());
                        c.defs.push(CommandDef {
                            name,
                            usual: usual.map_or(DEFAULT_PRIORITY, |v| v.as_int()),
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

    pub fn names(&self) -> Vec<String> {
        self.by_name
            .values()
            .map(|&i| self.defs[i].name.clone())
            .collect()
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

    /// What of `names` can be done with `target`, most important first: a
    /// script may think less of it for this very target.
    pub fn fitting(
        &mut self,
        names: &[String],
        caller: i64,
        target: i64,
        child: i64,
        w: &mut ScriptWorld,
    ) -> Vec<(i64, String)> {
        let mut found: Vec<(i64, String)> = Vec::new();
        for name in names {
            let Some(&i) = self.by_name.get(&name.to_lowercase()) else {
                continue;
            };
            let def = &mut self.defs[i];
            let usual = vec![Value::Int(def.usual)];
            def.instance.settings.insert("SetPriority".into(), usual);
            if def.self_execute(w.consts) && target != caller
                || !def.engine_allows(caller, w)
                || !def.engine_target(target, w)
            {
                continue;
            }
            if self.check_possible(name, caller, w)
                && self.check_target(name, caller, target, child, w)
            {
                found.push((self.defs[i].priority(), name.clone()));
            }
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.0));
        found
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

#[path = "mission_host.rs"]
pub mod mission_host;

/// Things scripts asked for that the app has to do afterwards.
#[derive(Default)]
pub struct Requests {
    /// `Game::PlayEmitter`: effect and place.
    pub effects: Vec<(String, Vec3)>,
    /// Actors to take off the map.
    pub remove: Vec<i64>,
    pub explode: Vec<i64>,
    /// Engines and the wagons they pull from now on, and wagons left alone.
    pub couple: Vec<(i64, i64)>,
    pub uncouple: Vec<i64>,
    /// Who has to follow which path of the map.
    pub follow: Vec<(u32, usize, Option<f32>)>,
    /// Sound zones and how loud they are now.
    pub quiet_zones: Vec<(String, f32)>,
    /// The music of a mission.
    pub music: Option<String>,
    /// Calm or exciting, 0 to 1.
    pub music_level: Option<f32>,
    pub messages: Vec<String>,
    /// Close the vehicle menu.
    pub close_menu: bool,
    /// A film over the whole screen.
    pub film: Option<String>,
    /// A film on a texture of the map: texture, film, over and over.
    /// The number of the mission to go on with.
    pub mission: Option<i64>,
    pub texture_film: Option<(String, String, bool)>,
    /// What the supervisor says, by id.
    pub comments: Vec<String>,
    /// `Game::AddToGroup(object, group)`
    pub groups: Vec<(i64, usize)>,
    /// `Game::ShowHelpTextWindow`
    pub help: Vec<String>,
    /// (command, caller, target, child)
    pub execute: Vec<(String, i64, i64, i64)>,
    /// Who gets selected, or no longer, in this order.
    pub select: Vec<(i64, bool)>,
    pub sounds: Vec<crate::audio::SoundRequest>,
    /// `Game::ShowEvent`: id, text, place.
    pub events: Vec<(i64, String, glam::Vec2)>,
    /// `Game::SetEventFinished`: id, solved, points.
    pub finished: Vec<(i64, bool, i64)>,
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
    /// Functions scripts called that this engine does not have.
    pub unknown: &'a mut std::collections::BTreeSet<String>,
    pub selected: &'a [i64],
    pub fires: &'a mut crate::fire::Fires,
    /// Loads person and vehicle assets for `Game::CreatePerson/Vehicle`.
    pub spawner: &'a mut dyn Spawner,
    pub next_id: &'a mut u32,
    pub hydrants: &'a [(u32, Vec3)],
    pub open_houses: &'a mut HashSet<usize>,
    pub mission: &'a mut crate::mission::MissionState,
    /// Where the player looks from.
    pub view: &'a crate::mission::View,
    /// The text that belongs to an id, in the game's language.
    pub lookup: &'a dyn Fn(&str) -> String,
    pub locks: &'a mut crate::app::houses::Locks,
    pub dummies: &'a mut Vec<Dummy>,
    pub things: &'a mut crate::things::Things,
    pub next_sound: &'a mut i64,
    pub objectives: &'a mut Vec<(String, bool)>,
    pub rng: &'a mut crate::particles::Rng,
    /// The Ctrl key, which gives orders priority.
    pub ctrl: bool,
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
    /// A lamp that marks a place, on or off.
    pub lamp: Option<bool>,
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
        0 => Push::Append,
        1 => Push::Insert,
        2 => Push::Second,
        3 => Push::BeforeLast,
        5 => Push::ReplaceFirst,
        _ => Push::NewList,
    }
}

fn vec2(v: &Value) -> Option<Vec2> {
    match v {
        Value::Vec3(a) => Some(Vec2::new(a[0] as f32, a[1] as f32)),
        _ => None,
    }
}

/// The functions of C's `math.h` and the like, which scripts can use too.
fn arithmetic(name: &str, args: &[Value]) -> Option<Value> {
    let n = |i: usize| match args.get(i) {
        Some(Value::Str(s)) => leading_number(s),
        v => v.map_or(0.0, |v| v.as_float()),
    };
    let (a, b) = (n(0), n(1));
    Some(Value::Float(match name {
        "abs" | "atoi" => return Some(Value::Int(if name == "abs" { a.abs() } else { a } as i64)),
        "atof" => a,
        "fabs" => a.abs(),
        "sqrt" => a.max(0.0).sqrt(),
        "pow" => a.powf(b),
        "exp" => a.exp(),
        "log" => a.ln(),
        "log10" => a.log10(),
        "sin" => a.sin(),
        "cos" => a.cos(),
        "tan" => a.tan(),
        "asin" => a.asin(),
        "acos" => a.acos(),
        "atan" => a.atan(),
        "atan2" => a.atan2(b),
        "floor" => a.floor(),
        "ceil" => a.ceil(),
        "fmod" if b != 0.0 => a % b,
        _ => return None,
    }))
}

/// The number a text begins with, like C's `atof`.
fn leading_number(s: &str) -> f64 {
    let s = s.trim_start();
    let all = (0..=s.len()).rev().filter(|i| s.is_char_boundary(*i));
    all.filter_map(|i| s[..i].parse().ok())
        .next()
        .unwrap_or(0.0)
}

pub(crate) fn vec3_value(v: Vec3) -> Value {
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
        if self.fires.object(id as i64).is_some()
            || self.hydrant(id as i64).is_some()
            || self.house_of(id as i64).is_some()
            || self.things.get(id as i64).is_some()
        {
            return Ent::Object;
        }
        if let Some(i) = self.dummies.iter().position(|d| d.id == id) {
            return Ent::Dummy(i);
        }
        let v = id as i64 - VIRTUAL_ID_BASE;
        if v >= 0 && (v as usize) < self.world.map.areas.len() {
            return Ent::Virtual(v as usize);
        }
        Ent::None
    }

    /// Everything that answers to `name` (case-insensitive), or starts with
    /// it when `prefix` is set: vehicles, persons and virtual objects.
    pub fn named(&self, name: &str, prefix: bool, places: bool) -> Vec<Value> {
        // scripts ask for this all the time: no new strings
        let hit = |n: &str| match n.get(..name.len()) {
            Some(start) if prefix || n.len() == name.len() => start.eq_ignore_ascii_case(name),
            _ => false,
        };
        let mut out = Vec::new();
        // the places of the map were there before anything that came driving: a mod looks
        // for the place of a new vehicle by the name they share
        if places {
            let map = &self.world.map;
            let areas = map.areas.iter().map(|a| &a.name).zip(VIRTUAL_ID_BASE..);
            let spots = map.triggers.iter().map(|t| &t.name);
            for (n, id) in areas.chain(spots.zip(crate::mission::TRIGGER_ID_BASE..)) {
                if !n.is_empty() && hit(n) {
                    out.push(Value::handle("Actor", id));
                }
            }
        }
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
        out
    }

    fn area_center(&self, i: usize) -> Vec3 {
        let a = &self.world.map.areas[i];
        let n = a.points.len().max(1) as f32;
        let sum = a.points.iter().fold(Vec3::ZERO, |s, p| s + Vec3::from(*p));
        sum / n
    }

    /// Any spot in an area of the map.
    fn somewhere_in(&mut self, i: usize) -> Vec3 {
        let mid = self.area_center(i);
        let points = &self.world.map.areas[i].points;
        let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
        for p in points {
            lo = lo.min(Vec3::from(*p));
            hi = hi.max(Vec3::from(*p));
        }
        for _ in 0..40 {
            let mut part = || (self.rng.next_u32() % 10_000) as f32 / 10_000.0;
            let p = Vec3::new(
                lo.x + (hi.x - lo.x) * part(),
                lo.y + (hi.y - lo.y) * part(),
                mid.z,
            );
            if oe_formats::e4m::inside(points, p.x, p.y) {
                return p;
            }
        }
        mid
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
        v.fit_out(self.consts);
        v.update_transform(&self.world.map);
        self.vehicles.push(v);
        Value::handle("Vehicle", id as i64)
    }

    /// A vehicle that stands in the map as scenery: still a vehicle.
    pub fn is_wreck(&self, id: i64) -> bool {
        let proto = self.object_prototype(id).to_lowercase();
        proto.contains("prototypes/vehicles/")
    }

    /// The type of `id` as an `ACTOR_…` bit.
    pub fn actor_type(&mut self, id: i64) -> i64 {
        let t = match self.find(id) {
            Ent::Vehicle(_) => "ACTOR_VEHICLE",
            Ent::Person(_) => "ACTOR_PERSON",
            Ent::Object => {
                if self.house_of(id).is_some() {
                    "ACTOR_OPEN_HOUSE"
                } else if self.object_prototype(id).to_lowercase().contains("houses/") {
                    "ACTOR_HOUSE"
                } else if self.is_wreck(id) {
                    "ACTOR_VEHICLE"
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
            (
                "CPE_FREE_HOSE_CONNECTION",
                !self.hydrants.is_empty() || self.free_pump(),
            ),
            (
                "CPE_REPAIRABLE_CAR",
                self.vehicles
                    .iter()
                    .any(|v| !v.ambient && !v.wreck && v.energy < crate::units::MAX_ENERGY),
            ),
            (
                "CPE_FREE_DLK",
                self.vehicles
                    .iter()
                    .any(|v| v.ladder.is_some() && self.basket_of(v.id).is_none()),
            ),
            (
                "CPE_DROWNING_PERSONS",
                self.persons.iter().any(|p| p.drowning),
            ),
            ("CPE_WOUNDED_SQUAD", false),
            ("CPE_LOCKED_HOUSE", self.locks.any()),
            (
                "CPE_ACCESSIBLE_HOUSE",
                self.world.houses.iter().any(|h| h.accessible),
            ),
            (
                "CPE_HOUSE_FOR_JUMPPAD",
                self.world.houses.iter().any(|h| h.jump.is_some()),
            ),
            ("CPE_CUTABLE_OBJECTS", self.exists_thing_with(1 << 9)),
            ("CPE_OBJECTS_PULLABLE", self.exists_thing_with(1 << 5)),
        ] {
            if let Some(b) = self.consts.get(name) {
                known |= b;
                any |= mask & b != 0 && there;
            }
        }
        // the rest we can't judge yet: don't hide the command for it
        any || mask & !known != 0
    }

    /// Who stands in the basket of vehicle `id`.
    fn basket_of(&self, id: u32) -> Option<u32> {
        self.persons
            .iter()
            .find(|p| p.basket == Some(id))
            .map(|p| p.id)
    }

    /// The ladder person `i` stands on.
    fn ladder_under(&self, i: usize) -> Option<&crate::ladder::Ladder> {
        let v = self.persons[i].basket?;
        self.vehicles.iter().find(|x| x.id == v)?.ladder.as_ref()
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

    /// Is there a fire engine with room for a hose?
    fn free_pump(&mut self) -> bool {
        let kind = self.consts.get("VT_FIREFIGHTERS_GTF");
        self.vehicles.iter().any(|v| {
            Some(v.asset.task_type as i64) == kind
                && !v.wreck
                && self.hoses_on(v.id as i64) < crate::app::street::CONNECTORS as i64
        })
    }

    fn hoses_on(&self, source: i64) -> i64 {
        self.persons
            .iter()
            .filter(|p| p.hose.map(|h| h as i64) == Some(source))
            .count() as i64
    }

    /// The house with this object id, if one can go inside.
    pub fn house_of(&self, id: i64) -> Option<usize> {
        let i = usize::try_from(id - crate::fire::OBJECT_ID_BASE as i64).ok()?;
        self.world.houses.iter().position(|h| h.object == i)
    }

    /// The house one can go inside in which this object stands.
    fn house_around(&self, id: i64, at: Vec3) -> Option<usize> {
        self.world.houses.iter().position(|h| {
            crate::fire::OBJECT_ID_BASE as i64 + h.object as i64 != id
                && h.footprint.contains(at.truncate(), 0.0)
                // in one of its rooms, not against its wall outside
                && h.nav.nearest_free(at.truncate()).is_some_and(|f| f.distance(at.truncate()) < 70.0)
                && (h.height[0] - 50.0..=h.height[1] + 50.0).contains(&at.z)
        })
    }

    fn house_id(&self, house: usize) -> i64 {
        crate::fire::OBJECT_ID_BASE as i64 + self.world.houses[house].object as i64
    }

    /// In front of the entrance, or just behind it.
    fn house_door(&self, house: usize, front: bool) -> Option<Vec3> {
        let h = &self.world.houses[house];
        let e = h.entrance?;
        Some(if front {
            // as close to the door as one can walk
            let nav = &self.world.nav_person;
            let step = (e.door.truncate() - e.front).clamp_length_max(25.0);
            let n = (e.door.truncate().distance(e.front) / 25.0) as usize;
            let way = (1..n).map(|i| e.front + step * i as f32);
            let p = way
                .take_while(|p| nav.is_free(*p))
                .last()
                .unwrap_or(e.front);
            p.extend(self.world.map.height_at(p.x, p.y))
        } else {
            e.back.extend(h.floor)
        })
    }

    /// The house whose window person `i` stands at, in the basket.
    fn window_of(&self, i: usize) -> Option<usize> {
        let b = self.persons[i].basket?;
        let v = self.vehicles.iter().find(|v| v.id == b)?;
        let l = v.ladder.as_ref()?;
        v.install_target.filter(|_| l.is_up() && !l.moving())
    }

    /// Where a ladder truck stands to reach the entrance window.
    fn below_window(&self, house: usize) -> Option<Vec3> {
        let e = self.world.houses[house].entrance?;
        let door = e.door.truncate();
        let out = (e.front - door).normalize_or(Vec2::X);
        let nav = &self.world.nav;
        let mut best: Option<(f32, Vec2)> = None;
        for i in -12..=12 {
            for k in 2..16 {
                let turn = Vec2::from_angle(i as f32 * 0.1);
                let p = door + turn.rotate(out) * (k as f32 * 60.0);
                if !nav.is_free(p) || nav.near_road(p).distance(p) > nav.cell {
                    continue;
                }
                let score = (p.distance(door) - 480.0).abs() + (i as f32).abs() * 25.0;
                if best.is_none_or(|b| score < b.0) {
                    best = Some((score, p));
                }
            }
        }
        let p = best.map_or_else(|| nav.near_road(e.front), |b| b.1);
        Some(p.extend(self.world.map.height_at(p.x, p.y)))
    }

    /// The open house the order was given in.
    fn commanded_house(&self) -> Option<usize> {
        let p = self.command_pos;
        self.open_houses.iter().copied().find(|&h| {
            let h = &self.world.houses[h];
            (h.floor - p.z).abs() < 1.0 && h.contains(p.truncate())
        })
    }

    fn heading_of(&self, id: i64) -> f32 {
        match self.find(id) {
            Ent::Vehicle(i) => self.vehicles[i].heading,
            Ent::Person(i) => self.persons[i].heading,
            Ent::Object => {
                let i = (id as u32).wrapping_sub(crate::fire::OBJECT_ID_BASE) as usize;
                self.world
                    .map
                    .objects
                    .get(i)
                    .map_or(0.0, |o| o.rotation[3].atan2(o.rotation[0]))
            }
            _ => 0.0,
        }
    }

    fn object_name(&self, id: i64) -> String {
        if let Some(d) = self.dummies.iter().find(|d| d.id as i64 == id) {
            return d.name.clone();
        }
        match self.find(id) {
            Ent::Virtual(i) => self.world.map.areas[i].name.clone(),
            _ => String::new(),
        }
    }

    fn object_prototype(&self, id: i64) -> String {
        let i = (id - crate::fire::OBJECT_ID_BASE as i64).max(-1);
        usize::try_from(i)
            .ok()
            .and_then(|i| self.world.map.objects.get(i))
            .map_or(String::new(), |o| o.prototype.clone())
    }

    /// `IsFlagSet`: set by a script, or a property of the thing.
    fn has_flag(&mut self, id: i64, flag: i64) -> bool {
        if self
            .script_state(id)
            .is_some_and(|s| s.flags.contains(&flag))
        {
            return true;
        }
        if self.consts.get("OF_PERSON_ENCLOSED") == Some(flag) {
            let me = u32::try_from(id).ok();
            return me.is_some() && self.persons.iter().any(|p| p.trapped_in == me);
        }
        if let Some(n) = self.house_of(id) {
            if self.consts.get("OF_LOCKED") == Some(flag) {
                return self.locks.houses.contains(&n);
            }
            if self.consts.get("OF_USABLE_WITH_MEGAPHONE") == Some(flag)
                && self.locks.listening.contains(&n)
            {
                return true;
            }
            let h = &self.world.houses[n];
            if self.consts.get("OF_ACCESSIBLE") == Some(flag) {
                return h.accessible && h.entrance.is_some();
            }
            let flags = self.world.map.objects[h.object].flags;
            return flags.unwrap_or(0) as i64 & flag != 0;
        }
        if let Some(t) = self.things.get(id) {
            return t.flags as i64 & flag != 0;
        }
        let Ent::Vehicle(i) = self.find(id) else {
            return false;
        };
        if ["OF_TRANSPORTABLE", "OF_RECOVERABLE"]
            .iter()
            .any(|n| self.consts.get(n) == Some(flag))
        {
            // wrecks and broken-down vehicles go on the tow truck, and
            // civilian cars that are in the way
            let v = &self.vehicles[i];
            return v.wreck || v.ambient || v.energy <= crate::units::MAX_ENERGY * 0.1 + 1.0;
        }
        self.vehicle_flag(i, flag)
    }

    /// Does vehicle `i` carry what flag `flag` stands for?
    fn vehicle_flag(&mut self, i: usize, flag: i64) -> bool {
        let bits = self.vehicles[i].asset.flags;
        // what it carries; the rest says what can be done with the vehicle
        flag >= 1 << 16 && bits as i64 & flag != 0
    }

    /// The nearest place to `at`, within `reach`, where `who` stands clear of
    /// everything else.
    fn free_spot(&self, who: i64, at: Vec2, reach: f32) -> Option<Vec2> {
        let vehicle = match self.find(who) {
            Ent::Vehicle(i) => Some(i),
            _ => None,
        };
        let (nav, size) = match vehicle {
            Some(i) => {
                let v = &self.vehicles[i];
                (self.world.nav_for(v.asset.mover), v.asset.size.x * 0.5)
            }
            None => (&self.world.nav_person, 20.0),
        };
        let clear = |p: Vec2| {
            nav.is_free(p)
                && self
                    .vehicles
                    .iter()
                    .all(|v| v.id as i64 == who || !v.takes_up(p, size * 0.7))
                && (vehicle.is_some()
                    || self.persons.iter().all(|x| {
                        x.id as i64 == who || !x.on_foot() || x.position.distance(p) > 45.0
                    }))
        };
        // its own place in a row of parked ones is fine as it is
        let fits = vehicle.is_some_and(|i| {
            let me = &self.vehicles[i];
            nav.is_free(at)
                && self
                    .vehicles
                    .iter()
                    .all(|v| v.id == me.id || !v.takes_up(at, me.berth(v)))
        });
        if fits {
            return Some(at);
        }
        let step = if vehicle.is_some() { 60.0 } else { 45.0 };
        crate::units::nearest_place(at, reach, step, clear)
    }

    /// Can this helicopter land there?
    fn room_to_land(&self, vehicle: usize, at: Vec2) -> bool {
        let r = self.vehicles[vehicle].asset.size.truncate().max_element() * 0.35;
        let free = (0..8)
            .map(|k| at + Vec2::from_angle(k as f32 * std::f32::consts::FRAC_PI_4) * r)
            .chain([at])
            .all(|p| {
                self.world.nav_person.is_free(p) && self.world.map.water_at(p.x, p.y).is_none()
            });
        let shut = self.world.map.areas.iter().any(|a| {
            self.world.terrains.allows(&a.class, "helilanding") == Some(false)
                && oe_formats::e4m::inside(&a.points, at.x, at.y)
        });
        free && !shut
            && self.vehicles.iter().enumerate().all(|(n, v)| {
                n == vehicle || v.hidden || v.position.distance(at) > r + v.asset.size.x * 0.4
            })
    }

    /// Room for a boat at this landing stage (and a road next to it)?
    /// The boat of the command being looked at does not count.
    fn stage_free(&self, stage: usize, road: bool) -> bool {
        let s = &self.world.stages[stage];
        (!road || s.road.is_some())
            && self.mission.points.get(&s.name).is_none_or(|on| *on)
            && !self
                .vehicles
                .iter()
                .filter(|v| !self.selected.contains(&v.id.into()))
                .any(|v| v.is_boat() && v.position.distance(s.water) < v.asset.size.x)
    }

    /// The landing stage nearest to `at`.
    fn stage_near(&self, at: Vec2, reach: f32, road: bool, free: bool) -> Option<usize> {
        let stages = self.world.stages.iter().enumerate();
        stages
            .filter(|(i, s)| {
                if free {
                    self.stage_free(*i, road)
                } else {
                    !road || s.road.is_some()
                }
            })
            .map(|(i, s)| (s.water.distance(at).min(s.shore.distance(at)), i))
            .filter(|(d, _)| *d < reach)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, i)| i)
    }

    fn stage_point(&self, stage: usize, road: bool, water: bool) -> Value {
        let s = &self.world.stages[stage];
        let p = match (water, s.road) {
            (true, _) => s.water,
            (_, Some(r)) if road => r,
            _ => s.shore,
        };
        vec3_value(p.extend(self.world.map.top_at(p.x, p.y)))
    }

    fn exists_injured(&self) -> bool {
        self.persons
            .iter()
            .any(|p| (p.health.injured && !p.health.dead() || p.victim) && p.on_foot())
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

    fn exists_thing_with(&self, flag: i64) -> bool {
        let mut things = self.things.list.iter();
        things.any(|t| !t.gone && t.flags as i64 & flag != 0)
    }

    /// Where the hook of a crane has to go to take this.
    fn top_of(&self, id: i64) -> Option<Vec3> {
        if let Some(t) = self.things.get(id) {
            let (a, b) = t.extent(&t.transform);
            return Some(Vec3::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5, b.z));
        }
        match self.find(id) {
            Ent::Vehicle(i) => {
                let v = &self.vehicles[i];
                Some(v.center() + Vec3::Z * v.asset.size.z * 0.5)
            }
            _ => None,
        }
    }

    /// A free spot from where vehicle `i` can lift what is at `at`.
    fn spot_for_crane(&self, i: usize, top: Vec3, radius: f32) -> Option<Vec2> {
        let v = &self.vehicles[i];
        let at = top.truncate();
        let (near, far) = (radius + 170.0, radius + 420.0);
        // the hook has to get there from that spot, with room to spare for
        // the way the truck comes to stand
        let hook = |p: Vec2, room: f32| {
            let up = top.z - self.world.map.height_at(p.x, p.y);
            let to = Vec3::new(p.distance(at) + room, 0.0, up);
            v.crane.as_ref().is_none_or(|c| c.can_lift(to))
        };
        let good = |p: Vec2| hook(p, 80.0) && hook(p, 0.0);
        let best = self.world.nav.nearest_where(v.position, |p| {
            let d = p.distance(at);
            d > near && d < far && good(p)
        });
        // something long: beside it then
        best.or_else(|| {
            let least = v.half_length() + 100.0;
            let near = |p: Vec2| p.distance(at) > least && good(p);
            self.world.nav.nearest_where(v.position, near)
        })
    }

    /// Where to stand to cut a wreck of the map open: at its door.
    fn wreck_door(&mut self, id: i64, from: Vec3) -> Option<Vec3> {
        let t = self.things.get(id)?;
        let (m, proto) = (t.transform, t.prototype.clone());
        let near = m.inverse().transform_point3(from).truncate();
        let door = self.spawner.vehicle(&proto);
        let door = door.and_then(|a| crate::vdoors::cut_spot(&a, near));
        match door {
            Some(d) => Some(m.transform_point3(d.extend(0.0))),
            None => self.position_of(id),
        }
    }

    /// Where the bulldozer stands with its bucket right before a thing.
    fn spot_for_bucket(&self, i: usize, t: &crate::things::Thing) -> Option<Vec3> {
        let v = &self.vehicles[i];
        v.bucket.as_ref()?;
        let at = t.center().truncate();
        let near = v.asset.center.x + v.asset.size.x * 0.5 + t.radius() * 0.6;
        let p = self.world.nav.nearest_where(v.position, |p| {
            let d = p.distance(at);
            d > near && d < near + 150.0
        })?;
        Some(crate::things::ground(&self.world.map, p))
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
                .filter(|_| !self.things.get(id).is_some_and(|t| t.moved))
                .or_else(|| self.hydrant(id))
                .or_else(|| self.things.get(id).map(|t| t.center()))
                .or_else(|| {
                    let h = &self.world.houses[self.house_of(id)?];
                    Some(h.footprint.center.extend(h.floor))
                }),
            Ent::Virtual(i) => Some(self.area_center(i)),
            Ent::Dummy(i) => Some(self.dummies[i].position),
            Ent::Floor => Some(self.command_pos),
            Ent::None => {
                let i = usize::try_from(id - crate::mission::TRIGGER_ID_BASE).ok()?;
                let t = self.world.map.triggers.get(i)?;
                let sum = t.points.iter().fold(Vec3::ZERO, |s, p| s + Vec3::from(*p));
                Some(sum / t.points.len().max(1) as f32)
            }
        }
    }

    fn actions(&mut self, id: i64) -> Option<&mut crate::actions::ActionList> {
        match self.find(id) {
            Ent::Vehicle(i) => Some(&mut self.vehicles[i].actions),
            Ent::Person(i) => Some(&mut self.persons[i].actions),
            Ent::Dummy(i) => Some(&mut self.dummies[i].actions),
            // named things on the map
            Ent::Object => self
                .dummies
                .iter_mut()
                .find(|d| d.id as i64 == id)
                .map(|d| &mut d.actions),
            _ => None,
        }
    }

    fn script_state(&mut self, id: i64) -> Option<&mut crate::persons::ScriptState> {
        match self.find(id) {
            Ent::Vehicle(i) => Some(&mut self.vehicles[i].script),
            Ent::Person(i) => Some(&mut self.persons[i].script),
            Ent::Dummy(i) => Some(&mut self.dummies[i].script),
            // things on the map, those with a name have more
            Ent::Object => match self.dummies.iter_mut().find(|d| d.id as i64 == id) {
                Some(d) => Some(&mut d.script),
                None => self.things.get_mut(id).map(|t| &mut t.script),
            },
            _ => None,
        }
    }

    fn commands_of(&mut self, id: i64) -> Option<&mut Vec<String>> {
        match self.find(id) {
            Ent::Vehicle(i) => Some(&mut self.vehicles[i].commands),
            Ent::Person(i) => Some(&mut self.persons[i].commands),
            Ent::Dummy(i) => Some(&mut self.dummies[i].commands),
            Ent::Object => self
                .dummies
                .iter_mut()
                .find(|d| d.id as i64 == id)
                .map(|d| &mut d.commands),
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
        let known = PERSON_TYPES.iter().find(|t| file.starts_with(t.0));
        let name = known.map_or(self.persons[i].trade(), |t| t.1);
        self.consts.get(name).unwrap_or(0)
    }

    fn warn(&mut self, what: String) {
        if self.warned.insert(what.clone()) {
            eprintln!("script: {what} is not supported yet");
        }
    }

    /// Not implemented: remember it and answer something harmless.
    fn unknown(&mut self, name: &str) -> Value {
        self.unknown.insert(name.to_string());
        default_result(name)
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
        let shoot = self.consts.get("TARGET_SHOOT");
        let to_shoot = shoot.is_some() && args.get(2).map(|v| v.as_int()) == shoot;
        let known = |w: &Self, t: i64| !matches!(w.find(t), Ent::Object | Ent::None);
        // numbers of places, not of somebody
        let mut to = |n: &str| {
            let want = self.consts.get(n);
            want.is_some() && want == args.get(2).map(|v| v.as_int())
        };
        let (to_site, to_stage) = (to("TARGET_INSTALL_FGRB"), to("TARGET_UNLOAD_TFMB"));
        let action = match args.get(1) {
            Some(v) if to_shoot && known(self, number(v)) => {
                Some(Action::MoveToShoot(number(v) as u32))
            }
            // somebody by number, not a landing stage
            Some(Value::Int(t)) if !to_site && !to_stage && known(self, *t) => {
                Some(Action::MoveToObject(*t as u32))
            }
            Some(v @ Value::Vec3(_)) => vec2(v).map(Action::Move),
            Some(Value::Handle { id: t, .. }) if *t == FLOOR_ID => {
                Some(Action::Move(self.command_pos.truncate()))
            }
            Some(Value::Handle { id: t, .. }) => Some(Action::MoveToObject(*t as u32)),
            Some(Value::Int(site)) if to_site => {
                let site = self.world.map.bridge_sites.get((*site).max(0) as usize);
                let from = self.position_of(id).unwrap_or_default().truncate();
                site.and_then(|s| crate::app::bridge::place_of_truck(self.world, s, from))
                    .map(Action::Move)
            }
            Some(Value::Int(stage)) => usize::try_from(*stage)
                .ok()
                .and_then(|i| self.world.stages.get(i)?.road)
                .map(Action::Move),
            _ => None,
        };
        match action {
            Some(a) => self.push(id, args, a),
            None => Value::Void,
        }
    }
}

/// Which object is meant: scripts give it itself, or its `GetID()`.
fn number(v: &Value) -> i64 {
    match v {
        Value::Int(i) => *i,
        v => v.handle_id(),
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
            return self.mission_list(ty, args);
        }
        // Path p("name")
        if ty == "Path" {
            let list = self.mission_list("PathList", args)?;
            let Value::List(_, items) = list else {
                return None;
            };
            let first = items.borrow().first().cloned();
            return first;
        }
        None
    }

    fn constant(&mut self, name: &str) -> Option<Value> {
        if name == "NULLVECTOR" {
            return Some(vec3_value(Vec3::ZERO));
        }
        self.consts.get(name).map(Value::Int)
    }

    fn call_static(
        &mut self,
        scope: &str,
        name: &str,
        args: &mut [Value],
    ) -> Result<Value, String> {
        if let Some(v) = self.mission_static(scope, name, args) {
            return Ok(v);
        }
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
            ("", "StrCopy") | ("", "strcpy") if args.len() > 1 => {
                args[0] = args[1].clone();
                args[1].clone()
            }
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
            ("Math" | "", "rand") => Value::Int((self.rng.next_u32() % 32768) as i64),
            ("Math", "dist") => {
                let a: Vec<f64> = args.iter().map(|v| v.as_float()).collect();
                let d = if a.len() >= 4 {
                    ((a[0] - a[2]).powi(2) + (a[1] - a[3]).powi(2)).sqrt()
                } else {
                    0.0
                };
                Value::Float(d)
            }
            // matrices are nine numbers, row by row
            ("Math", n) if arithmetic(n, args).is_some() => {
                arithmetic(n, args).unwrap_or(Value::Void)
            }
            ("Math", "RotateVector") => {
                if let Some(m) = args.get(3).and_then(matrix_of) {
                    let v: Vec<f64> = args[..3].iter().map(|a| a.as_float()).collect();
                    for (r, a) in args.iter_mut().take(3).enumerate() {
                        *a = Value::Float((0..3).map(|c| m[r * 3 + c] * v[c]).sum());
                    }
                }
                Value::Void
            }
            ("Math", "EulerToMatrix") => {
                let a: Vec<f64> = args
                    .iter()
                    .take(3)
                    .map(|v| v.as_float().to_radians())
                    .collect();
                if let (3, Some(out)) = (a.len(), args.get(3)) {
                    set_matrix(out, euler_matrix(a[0], a[1], a[2]));
                }
                Value::Void
            }
            ("Math", "MultiplyMatrices") => {
                if let (Some(a), Some(b)) = (
                    args.first().and_then(matrix_of),
                    args.get(1).and_then(matrix_of),
                ) {
                    // the product goes into the first one
                    set_matrix(&args[0], multiply(&b, &a));
                }
                Value::Void
            }
            ("Mission", "RemoveObjective") => {
                let t = args.first().map(|v| v.as_str()).unwrap_or_default();
                self.objectives.retain(|o| o.0 != t);
                Value::Void
            }
            ("Mission", "HasObjective") => {
                let t = args.first().map(|v| v.as_str()).unwrap_or_default();
                Value::Bool(self.objectives.iter().any(|o| o.0 == t))
            }
            ("Mission", "RemoveAllObjectives") => {
                self.objectives.clear();
                Value::Void
            }
            ("Game", "ShowEvent") => {
                *self.next_id += 1;
                let id = *self.next_id as i64;
                let text = args.first().map(|v| v.as_str()).unwrap_or_default();
                let at = args.get(1).and_then(vec2).unwrap_or_default();
                self.requests.events.push((id, text, at));
                Value::Int(id)
            }
            ("Game", "SetEventFinished") => {
                let id = args.first().map_or(-1, |v| v.as_int());
                let good = args.get(1).is_none_or(|v| v.truthy());
                let points = args.get(2).map_or(0, |v| v.as_int());
                self.requests.finished.push((id, good, points));
                Value::Void
            }
            ("Game", "IsBurningObjectInVirtualObject") => {
                let n = args.first().map(|v| v.as_str()).unwrap_or_default();
                let burning = self
                    .world
                    .map
                    .areas
                    .iter()
                    .filter(|a| a.name.eq_ignore_ascii_case(&n))
                    .any(|a| {
                        self.fires.objects.iter().any(|o| {
                            crate::audio::inside(&a.points, o.center.truncate())
                                && self.fires.is_burning(o.id() as i64)
                        })
                    });
                Value::Bool(burning)
            }
            // moves the position to where there is room for it
            ("Game", "FindAvailablePosition" | "FindFreePosition") => {
                let who = args.first().map_or(-1, |v| v.handle_id());
                let reach = args.get(2).map_or(500.0, |v| v.as_float()) as f32;
                let at = args.get(1).and_then(vec2);
                let spot = at.and_then(|at| self.free_spot(who, at, reach));
                if let (Some(p), Some(a)) = (spot, args.get_mut(1)) {
                    let z = self.world.map.height_at(p.x, p.y);
                    *a = vec3_value(p.extend(z));
                }
                Value::Bool(spot.is_some())
            }
            ("Game", "GetNumActors") => {
                let n = args.first().map(|v| v.as_str()).unwrap_or_default();
                Value::Int(self.named(&n, false, true).len() as i64)
            }
            ("Game", "ExistsNonInjuredPerson") => {
                Value::Bool(self.persons.iter().any(|p| p.role == 1 && !p.is_down()))
            }
            ("Game", "ExistsObjectWithFlagSet") => {
                let flag = args.first().map_or(0, |v| v.as_int());
                let ids: Vec<i64> = self.vehicles.iter().map(|v| v.id as i64).collect();
                Value::Bool(
                    self.exists_thing_with(flag)
                        || ids.into_iter().any(|id| self.has_flag(id, flag)),
                )
            }
            ("Game", "ExistsDrowningPerson") => {
                Value::Bool(self.persons.iter().any(|p| p.drowning))
            }
            ("Game", "ExistsDiveArea") => Value::Bool(!self.world.dive_areas.is_empty()),
            ("Game", "IsSubmergible") => Value::Bool(
                args.first()
                    .and_then(vec2)
                    .is_some_and(|p| self.world.can_dive(p)),
            ),
            ("Game", "ExistsFreeLandingStage") => {
                let road = args.first().is_some_and(|v| v.truthy());
                Value::Bool((0..self.world.stages.len()).any(|i| self.stage_free(i, road)))
            }
            ("Game", "ExistsFreeBridgeInstallPoint") => Value::Bool(
                (0..self.world.map.bridge_sites.len())
                    .any(|i| self.things.bridges.iter().all(|b| b.0 != i)),
            ),
            ("Game", "ExistsFreeFMB") => Value::Bool(self.vehicles.iter().any(|v| {
                v.asset.mover == oe_assets::Mover::Boat
                    && !v.leaving
                    && !self.persons.iter().any(|p| p.in_vehicle == Some(v.id))
            })),
            ("Game", "ExistsEmptyFGRR_RL") => {
                Value::Bool(self.vehicles.iter().any(|v| {
                    v.bucket.is_some() && !v.leaving && self.things.carried(v.id).is_none()
                }))
            }
            ("Game", "ExistsEmptyFGRR_TRL") => Value::Bool(
                self.vehicles
                    .iter()
                    .any(|v| v.dozer_transporter() && v.boat_gone),
            ),
            ("Game", "ExistsFreeTFMB") => Value::Bool(
                self.vehicles
                    .iter()
                    .any(|v| v.boat_transporter() && v.boat_gone),
            ),
            ("Game", "IsHomicideEventRunning") => {
                Value::Bool(self.persons.iter().any(|p| p.victim))
            }
            ("Game", "ExistsPickableAnimal") => Value::Bool(false),
            ("Game", "ExistsInstalledJumppad") => {
                let mut all = self.things.list.iter();
                Value::Bool(all.any(|t| t.is_jumppad() && !t.gone && t.on.is_none()))
            }
            ("Game", "ExistsFreeRescueDog") => {
                let mut all = self.persons.iter();
                Value::Bool(all.any(|p| p.dog && p.on_foot() && p.arrested_by.is_none()))
            }
            ("Input", "PriorityKeyPressed" | "LCtrlPressed" | "RCtrlPressed") => {
                Value::Bool(self.ctrl)
            }
            // graphics card questions; the game's own settings decide here
            // the detail setting: everything on
            ("System", "GetEnvInt") => Value::Int(2),
            ("System", "SetGFXFeatureFlag") | ("Game", "ActivateSceneLens") => Value::Void,
            ("System", n) if n.starts_with("GetGFX") => Value::str("OpenEmergency"),
            // the mission is over; the game itself goes on
            ("Process", "Kill") => Value::Void,
            ("", "int") => Value::Int(args.first().map_or(0, |v| v.as_int())),
            ("", "float") => Value::Float(args.first().map_or(0.0, |v| v.as_float())),
            ("Mission", "IsDefaultLogicNegative") => Value::Bool(false),
            ("System", "Error") => {
                eprintln!("[script] {}", format_printf(args));
                Value::Void
            }
            ("Game", "IsMultiplayer") => Value::Bool(self.mission.together),
            ("Game", "GetCommandPos") => vec3_value(self.command_pos),
            ("Game", "GetGroundHeight") | ("Game", "GetFloorHeight") => {
                let x = args.first().map_or(0.0, |v| v.as_float()) as f32;
                let y = args.get(1).map_or(0.0, |v| v.as_float()) as f32;
                Value::Float(self.world.map.height_at(x, y) as f64)
            }
            ("Game", "IsWater") => {
                let at = args.first().and_then(vec2).or_else(|| {
                    let x = args.first()?.as_float() as f32;
                    Some(glam::Vec2::new(x, args.get(1)?.as_float() as f32))
                });
                // not what lies on a bridge over it
                Value::Bool(at.is_some_and(|p| {
                    let map = &self.world.map;
                    map.water_at(p.x, p.y).is_some()
                        && !(map
                            .deck_at(p.x, p.y)
                            .is_some_and(|d| self.command_pos.z > d - 50.0)
                            && p == self.command_pos.truncate())
                }))
            }
            ("Game", "GetActor") => Value::handle("Actor", args.first().map_or(-1, |v| v.as_int())),
            ("Game", "ExecuteCommand") => {
                let cmd = args.first().map(|v| v.as_str()).unwrap_or_default();
                let caller = args.get(1).map_or(-1, number);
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
            ("Game", "AddToGroup") => {
                let id = args.first().map_or(-1, |v| v.handle_id());
                let g = args.get(1).map_or(0, |v| v.as_int()).clamp(0, 9) as usize;
                self.requests.groups.push((id, g));
                Value::Void
            }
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
                Value::Bool(self.exists_thing_with(flag) || self.exists_vehicle_with(flag))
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
                let caller = args.first().map_or(-1, |v| v.handle_id());
                // houses: to the spot that was clicked, inside or outside
                let into = self.commanded_house();
                let pos = if self.house_of(target).is_some() {
                    self.command_pos
                } else {
                    pos
                };
                let (person, from) = match self.find(caller) {
                    Ent::Person(i) => (true, self.persons[i].house.map(|h| h.0)),
                    _ => (false, None),
                };
                let door = |h: Option<usize>, front| {
                    h.and_then(|h| self.house_door(h, front)).unwrap_or(pos)
                };
                let grounded = |h: Option<usize>| {
                    h.is_none_or(|h| self.world.houses[h].ground_entrance().is_some())
                };
                let same = from == into;
                let mode = match (from, into) {
                    _ if same || !person => "MOVE_TO_POSITION",
                    _ if !grounded(from) || !grounded(into) => "MOVE_ABORT",
                    (None, _) => "MOVE_INTO_HOUSE",
                    (_, None) => "MOVE_HOUSE_TO_POSITION",
                    _ => "MOVE_HOUSE_TO_HOUSE",
                };
                let mode = if into.is_some() && !person {
                    "MOVE_ABORT"
                } else {
                    mode
                };
                let steps = match (from, into) {
                    _ if same => (pos, pos),
                    (None, _) => (door(into, true), pos),
                    (_, _) => (door(from, false), door(into, true)),
                };
                let house = |h: Option<usize>| {
                    Value::handle("OpenHouse", h.map_or(-1, |h| self.house_id(h)))
                };
                let (enter, leave) = (house(into), house(from));
                let (installed, up) = match self.find(caller) {
                    Ent::Vehicle(i) => {
                        let v = &self.vehicles[i];
                        (v.installed, v.ladder.as_ref().is_some_and(|l| l.is_up()))
                    }
                    _ => (false, false),
                };
                Value::new_struct(
                    "MoveResult",
                    vec![
                        ("Mode", Value::Int(self.consts.get(mode).unwrap_or(1))),
                        ("Target", vec3_value(pos)),
                        ("Intermediate1", vec3_value(steps.0)),
                        ("Intermediate2", vec3_value(steps.1)),
                        ("UnInstall", Value::Bool(installed)),
                        ("BasketDown", Value::Bool(up)),
                        ("EnterHouse", enter),
                        ("LeaveHouse", leave),
                    ],
                )
            }
            ("Game", "ExistsInstalledRoadblock") => {
                Value::Bool(self.dummies.iter().any(|d| d.barrier.is_some()))
            }
            ("Game", "CreateObject") => {
                let id = *self.next_id;
                *self.next_id += 1;
                let proto = args.first().map(|v| v.as_str()).unwrap_or_default();
                let asset = self.spawner.vehicle(&proto);
                if let Some(a) = asset.filter(|a| !a.parts.is_empty()) {
                    // out of sight until the script gives it a place: helpers a mod only
                    // plays sounds from or remembers something by never get one
                    let nowhere = self.command_pos - Vec3::Z * 1.0e5;
                    let at = glam::Mat4::from_translation(nowhere);
                    self.things.add(id, &a, at);
                }
                self.dummies.push(Dummy {
                    id,
                    name: args.get(1).map(|v| v.as_str()).unwrap_or_default(),
                    position: self.command_pos,
                    script: Default::default(),
                    actions: Default::default(),
                    commands: Vec::new(),
                    barrier: None,
                    lamp: None,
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
            ("Audio", _) | ("Camera", _) | ("Input", _) | ("Process", _) => self.unknown(name),
            _ => {
                self.warn(if scope.is_empty() {
                    name.to_string()
                } else {
                    format!("{scope}::{name}")
                });
                self.unknown(name)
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
            Value::List(_, items) if name.starts_with("Contains") => {
                let ids: Vec<i64> = items.borrow().iter().map(|v| v.handle_id()).collect();
                return Ok(Value::Bool(self.contains(&ids, name)));
            }
            Value::List(_, items) if name == "GetNumBurningObjects" => {
                let items = items.borrow();
                let ids = items.iter().map(|v| v.handle_id());
                let burn = ids.filter(|id| self.fires.is_burning(*id)).count();
                return Ok(Value::Int(burn as i64));
            }
            _ => return Ok(self.unknown(name)),
        };
        if id >= 0 {
            if let Some(v) = self.mission_method(id, name, args) {
                return Ok(v);
            }
        }
        let ent = self.find(id);
        // shared by every kind of object
        match name {
            // a click on the ground has no valid target; scripts check for that
            "IsValid" => return Ok(Value::Bool(!matches!(ent, Ent::None | Ent::Floor))),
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
                let parking = args.get(1).map(|v| v.as_int())
                    == self.consts.get("TARGET_ENTRY_WINDOW_PARKING");
                let caller = args.first().map_or(-1, |c| c.handle_id());
                let scoop = match (self.find(caller), self.things.get(id)) {
                    (Ent::Vehicle(i), Some(t)) => self.spot_for_bucket(i, t),
                    _ => None,
                };
                let random = args.get(1).map(|v| v.as_int()) == self.consts.get("TARGET_RANDOM");
                let p = match ent {
                    Ent::Virtual(i) if random => Some(self.somewhere_in(i)),
                    Ent::Object if scoop.is_some() => scoop,
                    Ent::Object if parking && self.house_of(id).is_some() => {
                        self.below_window(self.house_of(id).unwrap_or(0))
                    }
                    Ent::Object
                        if args.get(1).map(|v| v.as_int())
                            == self.consts.get("TARGET_SHEARSDOOR")
                            && self.things.get(id).is_some_and(|t| t.is_vehicle()) =>
                    {
                        self.wreck_door(id, from)
                    }
                    Ent::Object => self
                        .fires
                        .nearest_fire(id, from)
                        .or_else(|| self.position_of(id)),
                    Ent::Vehicle(i)
                        if args.get(1).map(|v| v.as_int()).is_some()
                            && args.get(1).map(|v| v.as_int())
                                == self.consts.get("TARGET_DLK_BASKET_BASE") =>
                    {
                        // the basket hangs over the front
                        let v = &self.vehicles[i];
                        Some(v.transform.transform_point3(basket_step(v)))
                    }
                    Ent::Vehicle(i) => {
                        let v = &self.vehicles[i];
                        let inside = v.transform.inverse().transform_point3(from).truncate();
                        let want = args.get(1).map(|v| v.as_int());
                        let mut is = |n: &str| want.is_some() && want == self.consts.get(n);
                        let kind = if is("TARGET_SHEARSDOOR") && v.wreck {
                            crate::vdoors::SPECIAL
                        } else if is("TARGET_EQUIPMENTDOOR") || is("TARGET_SHEARSDOOR") {
                            crate::vdoors::EQUIPMENT
                        } else if is("TARGET_PASSENGERDOOR") {
                            crate::vdoors::PERSON
                        } else {
                            crate::vdoors::SPECIAL
                        };
                        let door = crate::vdoors::spot(&v.asset, kind, inside)
                            .filter(|_| !v.flies && !v.is_boat());
                        let door = door.map(|d| v.transform.transform_point3(d.extend(0.0)));
                        // without doors it all comes out at the back
                        door.or(Some(v.transform.transform_point3(Vec3::new(
                            v.asset.center.x - v.asset.size.x * 0.5 - 45.0,
                            0.0,
                            0.0,
                        ))))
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
                let burn = match ent {
                    Ent::Object => self.fires.active_points(id) as i64,
                    _ => 0,
                };
                // what smokes is hot in one place
                return Ok(Value::Int(burn.max(self.fires.smokes(id) as i64)));
            }
            "IsDestroyed" => {
                return Ok(Value::Bool(
                    matches!(ent, Ent::Object) && self.fires.destroyed(id)
                        || matches!(ent, Ent::Vehicle(i) if self.vehicles[i].wreck),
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
            "PushActionEnterHouse" => {
                // the house or its number
                let h = args.get(1).map_or(-1, |v| match v {
                    Value::Handle { id, .. } => *id,
                    v => v.as_int(),
                });
                return Ok(match self.house_of(h) {
                    Some(h) => self.push(id, args, Action::EnterHouse(h)),
                    None => Value::Void,
                });
            }
            "PushActionLeaveHouse" => return Ok(self.push(id, args, Action::LeaveHouse)),
            "IsOpen"
            | "HasGroundEntrance"
            | "GetEntranceDoorID"
            | "GetEntrancePosition"
            | "IsLocked"
                if self.house_of(id).is_some() =>
            {
                let n = self.house_of(id).unwrap_or(0);
                let h = &self.world.houses[n];
                return Ok(match name {
                    "IsOpen" => Value::Bool(self.open_houses.contains(&n)),
                    "IsLocked" => Value::Bool(self.locks.houses.contains(&n)),
                    "HasGroundEntrance" => Value::Bool(h.ground_entrance().is_some()),
                    "GetEntranceDoorID" => {
                        let d = h.doors.iter().find(|d| d.entrance);
                        Value::Int(d.map_or(0, |d| d.child.max(1)))
                    }
                    _ => {
                        let front = args.first().is_some_and(|v| v.truthy());
                        vec3_value(self.house_door(n, front).unwrap_or_default())
                    }
                });
            }
            "IsDoor" | "IsDoorLocked" | "GetDoorPosition" | "GetChildPosition"
                if self.house_of(id).is_some() =>
            {
                let n = self.house_of(id).unwrap_or(0);
                let child = args.first().map_or(0, |v| v.as_int());
                let h = &self.world.houses[n];
                let door = h.doors.iter().find(|d| d.child == child);
                return Ok(match name {
                    "IsDoor" => Value::Bool(door.is_some()),
                    "IsDoorLocked" => Value::Bool(self.locks.inner.contains(&(n, child))),
                    "GetChildPosition" => vec3_value(door.map_or(Vec3::ZERO, |d| d.center)),
                    _ => {
                        let front = args.get(1).is_none_or(|v| v.truthy());
                        let p = door.map(|d| crate::app::houses::beside_door(h, d, front));
                        vec3_value(p.unwrap_or_default())
                    }
                });
            }
            // a named part of a vehicle, or simply where it is
            "GetChildPosition" => {
                let part = args.first().map(|v| v.as_str()).unwrap_or_default();
                let at = match ent {
                    Ent::Vehicle(i) => self.vehicles[i].part_position(&part),
                    _ => None,
                };
                let at = at.or_else(|| self.position_of(id));
                return Ok(vec3_value(at.unwrap_or(Vec3::ZERO)));
            }
            "PushActionScoutHouse" => {
                let h = args.get(1).map_or(-1, number);
                return Ok(match self.house_of(h) {
                    Some(h) => self.push(id, args, Action::ScoutHouse(h)),
                    None => Value::Void,
                });
            }
            "PushActionLetDownEngineer" => return Ok(self.push(id, args, Action::LetDownEngineer)),
            "PushActionLiftWithRope" | "PushActionEvacuatePerson" => {
                let t = args.get(1).map_or(-1, number).max(0) as u32;
                return Ok(self.push(id, args, Action::LiftWithRope(t)));
            }
            "HasJumppadTarget"
            | "GetJumppadTarget"
            | "HasJumppad"
            | "GetJumppadID"
            | "IsJumppadInstalled"
            | "IsJumppadInstalling"
            | "IsJumppadDeinstalling"
                if self.house_of(id).is_some() =>
            {
                let n = self.house_of(id).unwrap_or(0);
                let target = self.world.houses[n].jump;
                let pad = target.and_then(|j| {
                    let mut all = self.things.list.iter();
                    all.find(|t| {
                        t.is_jumppad() && !t.gone && t.center().truncate().distance(j) < 60.0
                    })
                });
                return Ok(match name {
                    "HasJumppadTarget" => Value::Bool(target.is_some()),
                    "GetJumppadTarget" => vec3_value(
                        target.map_or(Vec3::ZERO, |p| p.extend(self.world.map.height_at(p.x, p.y))),
                    ),
                    "GetJumppadID" => Value::Int(pad.map_or(-1, |t| t.id as i64)),
                    "IsJumppadInstalled" => Value::Bool(pad.is_some_and(|t| t.blown >= 1.0)),
                    "IsJumppadInstalling" => Value::Bool(pad.is_some_and(|t| t.blown < 1.0)),
                    "IsJumppadDeinstalling" => Value::Bool(false),
                    _ => Value::Bool(pad.is_some()),
                });
            }
            "IsJumppad" => {
                let is = self.things.get(id).is_some_and(|t| t.is_jumppad());
                return Ok(Value::Bool(is));
            }
            "IsPulling" => {
                let is = matches!(self.find(id), Ent::Person(i) if self.persons[i].pulls);
                return Ok(Value::Bool(is));
            }
            "PushActionPull" => {
                let t = args.get(1).map_or(-1, number).max(0) as u32;
                return Ok(self.push(id, args, Action::Pull(t)));
            }
            "PushActionStopPulling" => return Ok(self.push(id, args, Action::StopPulling)),
            "PushActionDogSearch" => return Ok(self.push(id, args, Action::DogSearch(None))),
            "PushActionCallDog" => return Ok(self.push(id, args, Action::CallDog)),
            "PushActionMoveWithDog" => return Ok(self.push_move(id, args)),
            "PushActionScoutArea" => return Ok(self.push(id, args, Action::ScoutArea)),
            "PushActionUse" => {
                let t = args.get(1).map_or(-1, number);
                return Ok(self.push(id, args, Action::Use(t)));
            }
            "GetHydrant" => {
                let h = match ent {
                    Ent::Person(i) => self.persons[i].hose.map_or(-1, |h| h as i64),
                    _ => -1,
                };
                return Ok(Value::handle("GameObject", h));
            }
            "GetParentHouseID" => {
                let at = self.position_of(id).filter(|_| matches!(ent, Ent::Object));
                let house = at.and_then(|p| self.house_around(id, p));
                return Ok(Value::Int(house.map_or(-1, |h| self.house_id(h))));
            }
            "IsFlagSet" => {
                let flag = args.first().map_or(0, |v| v.as_int());
                return Ok(Value::Bool(self.has_flag(id, flag)));
            }
            "SetFlag" | "ClearFlag" => {
                let flag = args.first().map_or(0, |v| v.as_int());
                let on = name == "SetFlag";
                if self.consts.get("OF_HIDDEN") == Some(flag) {
                    if let Ent::Person(i) = ent {
                        self.persons[i].hidden = on;
                    }
                }
                if let Some(t) = self.things.get_mut(id) {
                    let flag = flag as i32;
                    t.flags = if on { t.flags | flag } else { t.flags & !flag };
                    t.changed = true;
                    return Ok(Value::Void);
                }
                if self.consts.get("OF_LOCKED") == Some(flag) {
                    if let Some(h) = self.house_of(id) {
                        if on {
                            self.locks.houses.insert(h);
                        } else {
                            self.locks.houses.remove(&h);
                        }
                        return Ok(Value::Void);
                    }
                }
                if let Some(s) = self.script_state(id) {
                    if on {
                        s.flags.push(flag);
                    } else {
                        s.flags.retain(|f| *f != flag);
                    }
                }
                return Ok(Value::Void);
            }
            "SetBehaviour" => {
                let b = args.first().map_or(0, |v| v.as_int());
                if let Some(s) = self.script_state(id) {
                    s.behaviour = b;
                }
                if let Ent::Person(i) = ent {
                    let p = &mut self.persons[i];
                    p.danger = crate::app::foes::Danger::of_behaviour(p.role, b);
                }
                return Ok(Value::Void);
            }
            "GetBehaviour" => {
                return Ok(Value::Int(self.script_state(id).map_or(0, |s| s.behaviour)))
            }
            "GetRotation" => {
                let h = self.heading_of(id) as f64;
                let m = euler_matrix(0.0, 0.0, h);
                if args.len() >= 9 {
                    for (a, v) in args.iter_mut().zip(m) {
                        *a = Value::Float(v);
                    }
                } else if let Some(a) = args.first() {
                    set_matrix(a, m);
                }
                return Ok(Value::Void);
            }
            "SetRotation" => {
                let h = match args.first() {
                    Some(Value::Handle { id, .. }) => self.heading_of(*id),
                    Some(a) if args.len() < 9 => {
                        matrix_of(a).map_or(0.0, |m| m[3].atan2(m[0])) as f32
                    }
                    _ if args.len() >= 9 => args[3].as_float().atan2(args[0].as_float()) as f32,
                    _ => return Ok(Value::Void),
                };
                match ent {
                    Ent::Vehicle(i) => {
                        self.vehicles[i].heading = h;
                        self.vehicles[i].update_transform(&self.world.map);
                    }
                    Ent::Person(i) => {
                        self.persons[i].heading = h;
                        self.persons[i].place(&self.world.map);
                    }
                    _ => {}
                }
                return Ok(Value::Void);
            }
            "GetLookatDir" => {
                let h = self.heading_of(id);
                return Ok(vec3_value(Vec3::new(h.cos(), h.sin(), 0.0)));
            }
            "IsCommandInRange" => {
                let r = args.first().map_or(0.0, |v| v.as_float()) as f32;
                let near = self
                    .position_of(id)
                    .is_some_and(|p| p.truncate().distance(self.command_pos.truncate()) <= r);
                return Ok(Value::Bool(near));
            }
            "HasObjectPath" => {
                let on = match ent {
                    Ent::Vehicle(i) => self.vehicles[i].ambient && self.vehicles[i].is_moving(),
                    Ent::Person(i) => self.persons[i].on_route,
                    _ => false,
                };
                return Ok(Value::Bool(on));
            }
            "RemoveObjectPath" => {
                match ent {
                    Ent::Vehicle(i) => self.vehicles[i].stop(),
                    Ent::Person(i) => {
                        self.persons[i].on_route = false;
                        self.persons[i].stop();
                    }
                    _ => {}
                }
                return Ok(Value::Void);
            }
            "SetObjectPath" => {
                let n = args.first().map(|v| v.as_str()).unwrap_or_default();
                let route: Option<Vec<glam::Vec2>> = self
                    .world
                    .map
                    .paths
                    .iter()
                    .find(|p| p.name.eq_ignore_ascii_case(&n))
                    .map(|p| {
                        p.points
                            .iter()
                            .map(|q| glam::Vec2::new(q[0], q[1]))
                            .collect()
                    });
                if let Some(r) = route {
                    match ent {
                        Ent::Vehicle(i) => {
                            self.vehicles[i].path = r;
                            self.vehicles[i].next = 0;
                        }
                        Ent::Person(i) => {
                            self.persons[i].path = r;
                            self.persons[i].next = 0;
                            self.persons[i].on_route = true;
                        }
                        _ => {}
                    }
                }
                return Ok(Value::Void);
            }
            "SetShootPower" => {
                if let Ent::Person(i) = ent {
                    let power = args.first().map_or(100.0, |v| v.as_float()).max(1.0) as f32;
                    self.persons[i].aim.power = Some(power);
                }
                return Ok(Value::Void);
            }
            // nothing in this engine to switch
            "SetDisableGangsterSymbol"
            | "EnableAutoTarget"
            | "SetPlacement"
            | "PlaceObjectInRightHand"
            | "RemoveObjectInRightHand"
            | "SetUpgradeLevel" => return Ok(Value::Void),
            "IsDoor" | "IsDoorLocked" | "IsBridge" | "IsWoundedSquad" => {
                return Ok(Value::Bool(false))
            }
            "IsDecontaminating" => {
                let mut all = self.persons.iter().filter(|p| p.washed > 0.0);
                return Ok(Value::Bool(all.any(|p| {
                    p.id as i64 == id || p.in_vehicle.map(i64::from) == Some(id)
                })));
            }
            "IsInsideWater" => {
                let deep = |at: Vec3| {
                    let top = self.world.map.water_at(at.x, at.y);
                    top.is_some_and(|top| at.z < top - 20.0)
                };
                return Ok(Value::Bool(match ent {
                    Ent::Person(i) => self.persons[i].in_water,
                    // boats lie on it, a car that sank lies below
                    Ent::Vehicle(i) => deep(self.vehicles[i].transform.w_axis.truncate()),
                    _ => self.position_of(id).is_some_and(deep),
                }));
            }
            "SetInsideWater" => {
                if let Ent::Person(i) = ent {
                    self.persons[i].in_water = args.first().is_none_or(|v| v.truthy());
                }
                return Ok(Value::Void);
            }
            "PushActionDive" => {
                let t = args.get(1).map_or(5.0, |v| v.as_float()) as f32;
                return Ok(self.push(id, args, Action::Dive(t)));
            }
            "PushActionEmptyBoat" => return Ok(self.push(id, args, Action::EmptyBoat)),
            // whoever carries nothing has nothing to drop
            "PushActionDrop" if matches!(ent, Ent::Person(_)) => return Ok(Value::Void),
            "PushActionDrop" if matches!(ent, Ent::Vehicle(_)) => {
                return Ok(self.push(id, args, Action::Drop))
            }
            "IsAnimationFinished" => {
                let over = match ent {
                    Ent::Person(i) => {
                        let p = &self.persons[i];
                        let long = p.busy_anim.and_then(|a| p.asset.length(a));
                        long.is_none_or(|l| p.anim_time >= l * 1000.0)
                    }
                    _ => self.things.plays(id).is_none_or(|p| p.1),
                };
                return Ok(Value::Bool(over));
            }
            "IsCurrentAnimation" => {
                let asked = match args.first() {
                    Some(Value::Str(s)) => s.to_lowercase(),
                    _ => String::new(),
                };
                let now = match ent {
                    Ent::Person(i) => self.persons[i].busy_anim.unwrap_or("idle"),
                    _ => self.things.plays(id).map_or("none", |p| p.0),
                };
                return Ok(Value::Bool(now == asked));
            }
            "GetPhysicsLinearVelocity" | "GetPhysicsAngularVelocity" => {
                return Ok(vec3_value(Vec3::ZERO))
            }
            "GetBoundingRadiusXY" => {
                let r = match ent {
                    Ent::Vehicle(i) => self.vehicles[i].half_length(),
                    Ent::Object => match self.things.get(id) {
                        Some(t) => t.radius(),
                        None => self.fires.object(id).map_or(50.0, |o| o.radius),
                    },
                    _ => 30.0,
                };
                return Ok(Value::Float(r as f64));
            }
            "GetBoundingRadiusDistXYToObject" => {
                let t = args.first().map_or(-1, |v| v.handle_id());
                let d = match (self.position_of(id), self.position_of(t)) {
                    (Some(a), Some(b)) => a.truncate().distance(b.truncate()),
                    _ => f32::MAX,
                };
                return Ok(Value::Float(d as f64));
            }
            "PushActionSwitchAnim" => {
                let a = args.get(1).map(|v| v.as_str()).unwrap_or_default();
                return Ok(self.push(id, args, Action::SwitchAnim(crate::names::intern(&a))));
            }
            "PushActionEquipWeapon" => {
                let on = args.get(1).is_none_or(|v| v.truthy());
                return Ok(self.push(id, args, Action::EquipWeapon(on)));
            }
            "PushActionPrepareAim" => return Ok(self.push(id, args, Action::Aim(true))),
            "PushActionAimEnd" => return Ok(self.push(id, args, Action::Aim(false))),
            "PushActionMoveBucket" => {
                let up = args.get(2).is_none_or(|v| v.truthy());
                return Ok(self.push(id, args, Action::MoveBucket(up)));
            }
            "PushActionShoot"
            | "PushActionHeliFollow"
            | "PushActionLoadUp"
            | "PushActionPlanate"
            | "PushActionLiftWithCrane" => {
                let t = args.get(1).map_or(-1, number).max(0) as u32;
                let a = match name {
                    "PushActionShoot" => Action::Shoot(t),
                    "PushActionHeliFollow" => Action::HeliFollow(t),
                    "PushActionPlanate" => Action::Flatten(t),
                    "PushActionLiftWithCrane" => Action::CraneLift(t),
                    _ => Action::LoadUp(t),
                };
                return Ok(self.push(id, args, a));
            }
            "PushActionUnload" | "PushActionDropWithCrane" => {
                // the number of a landing stage, or a place
                if let Some(Value::Int(stage)) = args.get(1) {
                    let stage = (*stage).max(0) as usize;
                    return Ok(self.push(id, args, Action::LaunchBoat(stage)));
                }
                let at = args.get(1).and_then(vec2);
                let a = match at {
                    Some(p) if name == "PushActionDropWithCrane" => Action::CraneDrop(p),
                    _ => Action::Unload(at),
                };
                return Ok(self.push(id, args, a));
            }
            "PushActionCool" => {
                let t = args.get(1).map_or(-1, number);
                return Ok(self.push(id, args, Action::Cool(t)));
            }
            "PushActionThrow" => {
                let at = args
                    .get(1)
                    .and_then(vec2)
                    .unwrap_or(self.command_pos.truncate());
                return Ok(self.push(id, args, Action::Throw(at)));
            }
            "PushActionNegotiate" => {
                let t = args.get(1).map_or(-1, number).max(0) as u32;
                return Ok(self.push(id, args, Action::Negotiate(t)));
            }
            "PushActionWaterOn" => return Ok(self.push(id, args, Action::WaterCannon(true))),
            "PushActionWaterOff" => return Ok(self.push(id, args, Action::WaterCannon(false))),
            // too far to throw: come closer first (true) and where to
            "GetThrowPosition" => {
                let me = self.position_of(id).unwrap_or_default().truncate();
                let to = args.first().and_then(vec2).unwrap_or(me);
                let far = me.distance(to) > THROW_RANGE;
                if far {
                    let p = to + (me - to).normalize_or_zero() * THROW_RANGE * 0.8;
                    args[0] = vec3_value(Vec3::new(p.x, p.y, 0.0));
                }
                return Ok(Value::Bool(far));
            }
            "IsWaterCannonActive" => {
                let on = matches!(ent, Ent::Vehicle(i) if self.vehicles[i].cannon);
                return Ok(Value::Bool(on));
            }
            "PushActionBasketUp" => return Ok(self.push(id, args, Action::BasketUp)),
            "PushActionBasketDown" => {
                let at = args.get(1).and_then(vec2).filter(|p| p.length() > 1.0);
                return Ok(self.push(id, args, Action::BasketDown(at)));
            }
            "PushActionEnterBasket" => {
                let t = args.get(1).map_or(-1, number).max(0) as u32;
                return Ok(self.push(id, args, Action::EnterBasket(t)));
            }
            "PushActionTurnBase" if matches!(ent, Ent::Person(i) if self.persons[i].basket.is_some()) =>
            {
                let t = args.get(1).map_or(-1, number);
                return Ok(self.push(id, args, Action::TurnBase(t)));
            }
            "PushActionCannonExtinguish" if matches!(ent, Ent::Person(i) if self.persons[i].basket.is_some()) =>
            {
                let t = args.get(1).map_or(-1, number);
                let e = args.get(2).map_or(25.0, |v| v.as_float()) as f32;
                return Ok(self.push(id, args, Action::CannonExtinguish(t, e)));
            }
            "PushActionStopUseCannon" => return Ok(self.push(id, args, Action::StopUseCannon)),
            "PushActionInstall" => {
                if let Some(Value::Int(site)) = args.get(1) {
                    let site = (*site).max(0) as usize;
                    return Ok(self.push(id, args, Action::LayBridge(site)));
                }
                let t = args.get(1).map_or(-1, number);
                let a = self
                    .house_of(t)
                    .map_or(Action::Install(true), Action::InstallAt);
                return Ok(self.push(id, args, a));
            }
            "PushActionDeinstall" => return Ok(self.push(id, args, Action::Install(false))),
            "PushActionSendPeople" => {
                let r = args.get(1).map_or(250.0, |v| v.as_float()) as f32;
                let to = args
                    .get(2)
                    .and_then(vec2)
                    .unwrap_or(self.command_pos.truncate());
                return Ok(self.push(id, args, Action::SendPeople(r, to)));
            }
            "PushActionRedirect" => return Ok(self.push(id, args, Action::Redirect)),
            "PushActionFlyTo" => {
                let to = args
                    .get(1)
                    .and_then(vec2)
                    .unwrap_or(self.command_pos.truncate());
                // along a path, from one of its points to another
                if let Some(n) = args.get(1).and_then(|p| self.path_arg(p)) {
                    let points = self.world.map.paths[n].points.clone();
                    let k = |i: usize, or: usize| {
                        let k = args.get(i).map_or(or as i64, |v| v.as_int());
                        (k.max(0) as usize).min(points.len().saturating_sub(1))
                    };
                    let (from, to) = (k(2, 0), k(3, points.len()));
                    let mut args = args.to_vec();
                    for p in points.iter().take(to + 1).skip(from) {
                        let to = glam::Vec2::new(p[0], p[1]);
                        self.push(id, &args, Action::FlyTo(to, false));
                        args[0] = Value::Int(self.consts.get("ACTION_APPEND").unwrap_or(1));
                    }
                    return Ok(Value::Void);
                }
                let land = args.get(2).is_some_and(|v| v.truthy());
                return Ok(self.push(id, args, Action::FlyTo(to, land)));
            }
            "GetEquipment" => return Ok(Value::Int(self.equipment_of(id))),
            "PushActionGetEquipment" => {
                let from = args.get(1).map_or(-1, number);
                let equip = args.get(2).map_or(0, |v| v.as_int());
                return Ok(self.push(id, args, Action::GetEquipment(from.max(0) as u32, equip)));
            }
            "PushActionRemoveEquipment" => return Ok(self.push(id, args, Action::RemoveEquipment)),
            "PushActionExtinguish" | "PushActionCannonExtinguish" => {
                let target = args.get(1).map_or(-1, number);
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
                if let Some(t) = self.things.get(id).filter(|t| t.is_jumppad()) {
                    let at = t.center().truncate();
                    let used =
                        |p: &Person| p.jump.is_some_and(|j| j.to.truncate().distance(at) < 60.0);
                    return Ok(Value::Bool(t.blown < 1.0 || self.persons.iter().any(used)));
                }
                return Ok(Value::Bool(self.actions(id).is_some_and(|a| !a.is_idle())));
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
                let car = args.get(1).map_or(-1, number);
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
            "PushActionHeal" | "PushActionLift" | "PushActionPutInCar" => {
                let t = args.get(1).map_or(-1, number).max(0) as u32;
                let a = match name {
                    "PushActionHeal" => Action::Heal(t),
                    "PushActionLift" => Action::Lift(t),
                    _ => Action::PutInCar(t),
                };
                return Ok(self.push(id, args, a));
            }
            "PushActionFistFight" => {
                let t = args.get(1).map_or(-1, number).max(0) as u32;
                return Ok(self.push(id, args, Action::Fight(t, 0.0)));
            }
            "PushActionArrest" => {
                let t = args.get(1).map_or(-1, number).max(0) as u32;
                let mut args = args.to_vec();
                // whoever is violent does not come along just like that
                let violent = |p: &&Person| p.id == t && p.danger.is_some() && p.held <= 0.0;
                if args.get(2).is_some_and(|f| f.truthy())
                    && self.persons.iter().any(|p| violent(&p))
                {
                    self.push(id, &args, Action::Fight(t, 4.0));
                    args[0] = Value::Int(0);
                }
                return Ok(self.push(id, &args, Action::Arrest(t)));
            }
            "PushActionPutInBase" => return Ok(self.push(id, args, Action::PutInBase)),
            "PushActionCheckVictim" => {
                let t = args.get(1).map_or(-1, number).max(0) as u32;
                return Ok(self.push(id, args, Action::CheckVictim(t)));
            }
            "PushActionEvacuate" => {
                let t = args.get(1).map_or(-1, number);
                let t = if self.position_of(t).is_some() { t } else { -1 };
                return Ok(self.push(id, args, Action::Evacuate(t)));
            }
            "PushActionJump" | "PushActionThrowStone" | "PushActionThrowMolotov" => {
                let Some(at) = args.get(1).and_then(vec2) else {
                    return Ok(Value::Void);
                };
                let a = match name {
                    "PushActionJump" => Action::JumpIn(at),
                    "PushActionThrowStone" => Action::ThrowStone(at),
                    _ => Action::ThrowMolotov(at),
                };
                return Ok(self.push(id, args, a));
            }
            "PushActionRedirectCar" => return Ok(self.push(id, args, Action::RedirectCar)),
            // whoever lies on the stretcher
            "PushActionUnfastenPerson" => return Ok(self.push(id, args, Action::UnloadPerson)),
            "PushActionUnloadTransEvac" => {
                let Ent::Vehicle(i) = ent else {
                    return Ok(Value::Void);
                };
                let vid = self.vehicles[i].id;
                for p in self.persons.iter_mut().filter(|p| p.rides_in(vid)) {
                    p.actions.push(Push::Append, Action::LeaveCar);
                }
                return Ok(Value::Void);
            }
            // straight up (or down) at so many centimetres a second
            "PushActionAppear" | "PushActionLiftDown" => {
                let Some(mut to) = self.position_of(id) else {
                    return Ok(Value::Void);
                };
                let n = |i: usize| args.get(i).map_or(0.0, |v| v.as_float()) as f32;
                let speed = if name == "PushActionAppear" {
                    let water = self.world.map.water_at(to.x, to.y);
                    to.z = water.unwrap_or_else(|| self.world.map.height_at(to.x, to.y));
                    n(1)
                } else {
                    to.z = n(1);
                    n(2)
                };
                let speed = speed / 100.0;
                let like = None;
                return Ok(self.push(id, args, Action::Glide { to, like, speed }));
            }
            "PushActionRelease" => return Ok(self.push(id, args, Action::Release)),
            "PushActionUseEquipment" => {
                // on a spot instead of on something: a road block
                if let Some(Value::Vec3(p)) = args.get(1) {
                    let at = glam::Vec2::new(p[0] as f32, p[1] as f32);
                    return Ok(self.push(id, args, Action::PlaceBarrier(at)));
                }
                let t = args.get(1).map_or(-1, number);
                if t == id && self.consts.get("EQUIP_ROADBLOCK") == Some(self.equipment_of(id)) {
                    let at = self.position_of(id).unwrap_or_default().truncate();
                    return Ok(self.push(id, args, Action::PlaceBarrier(at)));
                }
                let child = args.get(2).map_or(0, |v| v.as_int());
                let time = args.get(3).map_or(1.0, |v| v.as_float()) as f32;
                return Ok(self.push(id, args, Action::UseEquipment(t, child, time)));
            }
            "PushActionMoveWithHose" => return Ok(self.push_move(id, args)),
            "PushActionCheckFreeConnector" => return Ok(self.push(id, args, Action::Wait(0.0))),
            "PushActionAskPerson" => {
                let t = args.get(1).map_or(-1, number).max(0) as u32;
                return Ok(self.push(id, args, Action::Ask(t)));
            }
            "PushActionRepair" | "PushActionPickUp" => {
                let t = args.get(1).map_or(-1, number).max(0) as u32;
                let a = if name == "PushActionRepair" {
                    Action::Repair(t)
                } else {
                    Action::PickUp(t)
                };
                return Ok(self.push(id, args, a));
            }
            "PushActionHalt" => {
                let r = args.get(1).map_or(250.0, |v| v.as_float()) as f32;
                let cars = args.get(2).map(|v| v.as_int());
                if cars.is_some() && cars == self.consts.get("HALT_VEHICLES") {
                    return Ok(self.push(id, args, Action::HaltVehicles(r)));
                }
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
                self.unknown.insert(n.to_string());
                self.warn(n.to_string());
                return Ok(self.push(id, args, Action::Unsupported(n.to_string())));
            }
            "Select" => {
                self.requests.select.push((id, true));
                return Ok(Value::Void);
            }
            "Deselect" => {
                self.requests.select.push((id, false));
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
                    _ if name == "GetName" => self.object_name(id),
                    _ => self.object_prototype(id),
                };
                return Ok(Value::str(&s));
            }
            "HasName" => {
                let want = args.first().map(|v| v.as_str()).unwrap_or_default();
                let n = match ent {
                    Ent::Vehicle(i) => self.vehicles[i].name.clone(),
                    Ent::Person(i) => self.persons[i].name.clone(),
                    _ => self.object_name(id),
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
            "EnableSpecialLights" if matches!(ent, Ent::Object) => {
                let id = id as u32;
                if args.first().is_none_or(|v| v.truthy()) {
                    self.things.lit.insert(id);
                } else {
                    self.things.lit.remove(&id);
                }
                return Ok(Value::Void);
            }
            // it stops with `Audio::StopSample`, and no other actor has it
            "UnattachSound" => return Ok(Value::Void),
            "IsCarried" if self.things.get(id).is_some() => {
                let on = self.things.get(id).is_some_and(|t| t.on.is_some());
                return Ok(Value::Bool(on));
            }
            "SetPosition" if matches!(ent, Ent::Object | Ent::Dummy(_)) => {
                self.place_thing(id, args.first());
                return Ok(Value::Void);
            }
            "SetPosition" if matches!(ent, Ent::Vehicle(_)) => {
                let to = args.first().and_then(|a| {
                    vec2(a).or_else(|| Some(self.position_of(a.handle_id())?.truncate()))
                });
                if let (Ent::Vehicle(i), Some(p)) = (&ent, to) {
                    self.vehicles[*i].position = p;
                    self.vehicles[*i].update_transform(&self.world.map);
                }
                return Ok(Value::Void);
            }
            "IsDead" | "IsInjured" if matches!(ent, Ent::Person(_)) => {}
            "IsDead" | "IsInjured" | "IsContaminated" => return Ok(Value::Bool(false)),
            "GetPlayerMP" => {
                let all = &self.mission.owners;
                let of = u32::try_from(id).ok().and_then(|id| all.get(&id));
                return Ok(Value::Int(of.map_or(0, |p| i64::from(*p))));
            }
            "SetPlayerMP" => {
                let player = args.first().map_or(0, |v| v.as_int());
                if let (Ok(id), Ok(player)) = (u32::try_from(id), u8::try_from(player)) {
                    match player {
                        // alone nobody has to know
                        0 if !self.mission.together => self.mission.owners.remove(&id),
                        _ => self.mission.owners.insert(id, player),
                    };
                }
                return Ok(Value::Void);
            }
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
                // what a vehicle has is there until a script hides it
                let there = matches!(ent, Ent::Vehicle(i) if self.vehicles[i]
                    .asset
                    .parts
                    .iter()
                    .any(|p| p.name.eq_ignore_ascii_case(&child)));
                return Ok(Value::Bool(on.unwrap_or(there)));
            }
            _ => {}
        }
        match ent {
            Ent::Vehicle(i) => self.vehicle_method(i, id, name, args),
            Ent::Person(i) => self.person_method(i, id, name, args),
            // asked about something that can't be so
            _ if ["IsCivilCar", "IsDrowning", "IsEquipped", "IsLocked"].contains(&name) => {
                Ok(Value::Bool(false))
            }
            _ => Ok(self.unknown(name)),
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
            "HasEngineerOnBoard" => {
                let mut all = self.persons.iter();
                Value::Bool(all.any(|p| p.rides_in(vid) && p.is_engineer()))
            }
            "HasTransportOnStretcher" => {
                let mut all = self.persons.iter();
                Value::Bool(all.any(|p| p.patient && p.in_vehicle == Some(vid) && p.health.injured))
            }
            "IsValidEngineerDropPosition" => {
                let at = args.get(1).and_then(vec2).unwrap_or_default();
                Value::Bool(self.world.nav_person.is_free(at))
            }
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
            "IsReady" => Value::Bool(
                self.vehicles[i]
                    .crane
                    .as_ref()
                    .is_none_or(|c| c.goal.is_none()),
            ),
            "CanBeTaken" => {
                let top = self.top_of(args.first().map_or(-1, |v| v.handle_id()));
                let v = &self.vehicles[i];
                let ok = match (&v.crane, top) {
                    (Some(c), Some(p)) => {
                        let at = v.transform.inverse().transform_point3(p);
                        !v.is_moving() && c.can_lift(at)
                    }
                    _ => false,
                };
                Value::Bool(ok)
            }
            // the place is given back through the second argument
            "FindReachablePosition" => {
                let t = args.first().map_or(-1, |v| v.handle_id());
                let radius = self.things.get(t).map_or(170.0, |t| t.radius());
                let top = self.top_of(t);
                let spot = top.and_then(|p| self.spot_for_crane(i, p, radius));
                let top = top.map(|p| p.truncate());
                if let (None, Some(top), Some(a)) = (spot, top, args.get_mut(1)) {
                    // it goes there without asking whether there is one
                    let from = self.vehicles[i].position;
                    let near = self.world.nav.nearest_to(from, top).unwrap_or(from);
                    *a = vec3_value(crate::things::ground(&self.world.map, near));
                }
                if let (Some(p), Some(a)) = (spot, args.get_mut(1)) {
                    *a = vec3_value(crate::things::ground(&self.world.map, p));
                }
                Value::Bool(spot.is_some())
            }
            "CanBeDropped" if self.vehicles[i].crane.is_some() => {
                let at = args.first().and_then(vec2).unwrap_or_default();
                let v = &self.vehicles[i];
                let p = crate::things::ground(&self.world.map, at);
                let free = self.world.nav_person.is_free(at)
                    && !self.vehicles.iter().any(|o| {
                        o.loaded_on.is_none()
                            && o.position.distance(at) < o.asset.size.y * 0.5 + 60.0
                    });
                let local = v.transform.inverse().transform_point3(p + Vec3::Z * 150.0);
                Value::Bool(free && v.crane.as_ref().is_some_and(|c| c.can_lift(local)))
            }
            "IsOnGround" => Value::Bool(self.vehicles[i].altitude < 5.0),
            "IsParking" => Value::Bool(!self.vehicles[i].is_moving()),
            "IsInstalled" => Value::Bool(self.vehicles[i].installed),
            "IsUplifted" => {
                Value::Bool(self.vehicles[i].ladder.as_ref().is_some_and(|l| l.is_up()))
            }
            "IsUplifting" => {
                Value::Bool(self.vehicles[i].ladder.as_ref().is_some_and(|l| l.moving()))
            }
            "GetInstallTargetID" => Value::Int(
                self.vehicles[i]
                    .install_target
                    .map_or(-1, |h| self.house_id(h)),
            ),
            "IsCannonInUse" => Value::Bool(self.persons.iter().any(|p| {
                p.basket == Some(vid)
                    && matches!(p.actions.current, Some(Action::CannonExtinguish(..)))
            })),
            "IsBasketEmpty" => Value::Bool(self.basket_of(vid).is_none()),
            "IsBucketUp" => Value::Bool(self.vehicles[i].bucket.as_ref().is_none_or(|b| !b.down)),
            "IsFGRBEmpty" => {
                Value::Bool(!self.vehicles[i].bridge_layer() || self.vehicles[i].boat_gone)
            }
            "GetBridgeInstallPoint" => {
                /// How far beside it one may click, cm.
                const NEAR: f32 = 400.0;
                let c = |k: usize| args.get(k).map_or(0.0, |v| v.as_float()) as f32;
                let at = glam::Vec2::new(c(0), c(1));
                let sites = self.world.map.bridge_sites.iter().enumerate();
                let free = sites.filter(|(i, _)| self.things.bridges.iter().all(|b| b.0 != *i));
                let found = free
                    .map(|(i, s)| {
                        let [a, b] = s.ends().map(glam::Vec2::from);
                        let t = (at - a).dot(b - a) / (b - a).length_squared().max(1.0);
                        (i, at.distance(a.lerp(b, t.clamp(0.0, 1.0))))
                    })
                    .filter(|f| f.1 < NEAR)
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                Value::Int(found.map_or(-1, |f| f.0 as i64))
            }
            "SetMaxTransports" => {
                self.vehicles[i].transports =
                    args.first().map_or(0, |v| v.as_int()).max(0) as usize;
                Value::Void
            }
            "GetMaxTransports" => Value::Int(self.vehicles[i].transports as i64),
            "HasVehicleUploaded" if self.vehicles[i].dozer_transporter() => {
                Value::Bool(!self.vehicles[i].boat_gone)
            }
            "IsCarryingAnything" | "HasVehicleUploaded" | "IsCarryingObjects" => Value::Bool(
                self.vehicles.iter().any(|v| v.loaded_on == Some(vid))
                    || self.things.carried(vid).is_some(),
            ),
            "GetCarriedObjects" => {
                let l = self
                    .vehicles
                    .iter()
                    .filter(|v| v.loaded_on == Some(vid))
                    .map(|v| v.id)
                    .chain(self.things.carried(vid).map(|t| t.id))
                    .map(|id| Value::handle("GameObject", id as i64))
                    .collect();
                Value::list("GameObjectList", l)
            }
            "IsCarried" => Value::Bool(self.vehicles[i].loaded_on.is_some()),
            "HasBoatUploaded" => {
                let v = &self.vehicles[i];
                Value::Bool(v.boat_transporter() && !v.boat_gone)
            }
            // the place is given back through the second argument: in the
            // water when the third is positive, on land when it is negative
            "FindLandingStage" | "IsInLandingStage" => {
                let road = args.first().is_some_and(|v| v.truthy());
                let at = if name == "IsInLandingStage" {
                    self.vehicles[i].position
                } else {
                    args.get(1).and_then(vec2).unwrap_or_default()
                };
                // a transporter finds its way to the nearest one from anywhere
                let reach = if name == "IsInLandingStage" {
                    600.0
                } else {
                    f32::MAX
                };
                let free = name == "FindLandingStage";
                let found = self.stage_near(at, reach, road, free);
                if let (Some(n), Some(a)) = (found, args.get(1).and_then(vec2).map(|_| 1)) {
                    let water = args.get(2).is_some_and(|v| v.as_float() > 0.0);
                    args[a] = self.stage_point(n, road, water);
                }
                Value::Int(found.map_or(-1, |n| n as i64))
            }
            "FindLandingStageFMB" => {
                let at = args.first().and_then(vec2).unwrap_or_default();
                let found = self.stage_near(at, 2500.0, false, false);
                if let (Some(n), Some(a)) = (found, args.first_mut()) {
                    *a = self.stage_point(n, false, true);
                }
                Value::Bool(found.is_some())
            }
            "CheckUnloadPossible" | "CanBeDropped" => {
                // the place is given back through the second argument
                if let Some(a @ Value::Vec3(_)) = args.get_mut(1) {
                    let v = &self.vehicles[i];
                    let back = glam::Vec2::from_angle(v.heading) * (v.asset.size.x + 120.0);
                    let p = v.position - back;
                    *a = vec3_value(Vec3::new(p.x, p.y, 0.0));
                }
                Value::Bool(true)
            }
            // a pump has room for four hoses
            "IsConnectorFree" => {
                Value::Bool(self.hoses_on(vid as i64) < crate::app::street::CONNECTORS as i64)
            }
            "IsUsingConnector" => {
                let p = args.first().map_or(-1, |v| v.handle_id());
                Value::Bool(
                    self.persons
                        .iter()
                        .any(|x| x.id as i64 == p && x.hose == Some(vid)),
                )
            }
            // where one stands to take the hose off again
            "GetUsedConnectorPosition" => {
                let v = &self.vehicles[i];
                let who = args.first().and_then(|a| self.position_of(a.handle_id()));
                let who = who.unwrap_or(v.transform.w_axis.truncate());
                let half = v.asset.size.truncate() * 0.5 + 60.0;
                let me = v.transform.inverse().transform_point3(who).truncate();
                let side = me.y.signum() * half.y;
                let spot = Vec2::new(me.x.clamp(-half.x, half.x), side);
                let at = v.transform.transform_point3(spot.extend(0.0));
                if let Some(to) = args.get_mut(1) {
                    *to = vec3_value(at);
                }
                Value::Bool(true)
            }
            "IsCivilCar" => {
                // VT_NOSQUAD, VT_TAXI, VT_BUS, VT_DRIVERCAR
                let v = &self.vehicles[i];
                let kind = [0, 25, 26, 27].contains(&v.asset.task_type);
                Value::Bool(v.ambient || v.wreck || v.stolen || kind && !v.selectable)
            }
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
            "EnableSpecialLights" => {
                self.vehicles[i].light_on = args.first().is_none_or(|v| v.truthy());
                Value::Void
            }
            "EnableBlinker" => {
                self.vehicles[i].blinker = args.first().map_or(0, |v| v.as_int());
                Value::Void
            }
            "EnableHeadLights" | "EnableBrakeLights" => Value::Void,
            // which way it would stand there, in degrees; -1: no room
            "GetValidLandingAngle" => {
                let at = args.get(1).and_then(vec2);
                let at = at.unwrap_or(self.command_pos.truncate());
                let turned = self.vehicles[i].heading.to_degrees().rem_euclid(360.0);
                let ok = self.room_to_land(i, at);
                Value::Float(if ok { turned as f64 } else { -1.0 })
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
            // an ordinary vehicle has a thousand
            "GetEnergy" | "GetMaxEnergy" => {
                let v = &self.vehicles[i];
                let part = match name {
                    "GetEnergy" => v.energy / crate::units::MAX_ENERGY,
                    _ => 1.0,
                };
                Value::Float((part * v.toughness * 1000.0) as f64)
            }
            "Damage" => {
                let by = args.first().map_or(0.0, |v| v.as_float()) as f32;
                let v = &mut self.vehicles[i];
                let by = by * crate::units::MAX_ENERGY / 1000.0 / v.toughness;
                v.energy = (v.energy - by).max(0.0);
                if v.energy <= 0.0 {
                    v.stop();
                    v.wreck = true;
                }
                Value::Void
            }
            "Destroy" => {
                let v = &mut self.vehicles[i];
                v.stop();
                v.energy = 0.0;
                v.wreck = true;
                Value::Void
            }
            // where it goes, corner by corner
            "GetDestination" => {
                let v = &self.vehicles[i];
                let to = v.path.get(v.next).copied().unwrap_or(v.position);
                let z = self.world.map.height_at(to.x, to.y);
                for (a, k) in args.iter_mut().zip([to.x, to.y, z]) {
                    *a = Value::Float(k as f64);
                }
                Value::Void
            }
            "CheckCollision" => {
                let to = args.first().and_then(vec2).unwrap_or_default();
                let me = &self.vehicles[i];
                let far = me.half_length() * 2.0;
                let mut others = self.vehicles.iter().filter(|v| v.id != vid && !v.hidden);
                Value::Bool(others.any(|v| v.position.distance(to) < far))
            }
            "GetFollowTarget" => {
                let t = self.vehicles[i].follow.map_or(-1, i64::from);
                Value::handle("GameObject", t)
            }
            // how much more than an ordinary one it can take
            "SetMaxEnergy" => {
                let most = args.first().map_or(0.0, |v| v.as_float()) as f32;
                self.vehicles[i].toughness = (most / 1000.0).max(0.1);
                Value::Void
            }
            "SetEnergy" => {
                let left = args.first().map_or(0.0, |v| v.as_float()) as f32;
                let v = &mut self.vehicles[i];
                let most = crate::units::MAX_ENERGY;
                v.energy = (left * most / 1000.0 / v.toughness).clamp(0.0, most);
                Value::Void
            }
            "AddPassenger" | "AddSquad" => {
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
            "PlayAnimOpenDoor" | "PlayAnimCloseDoor" => {
                let secs = args.get(1).map_or(1.0, |v| v.as_float()) as f32;
                let open = name == "PlayAnimOpenDoor";
                let v = &mut self.vehicles[i];
                match args.first() {
                    Some(Value::Str(door)) => v.doors.set_named(&v.asset, door, open, secs),
                    kind => {
                        let kind = kind.map_or(0, |v| v.as_int()) as i32;
                        v.doors.set(&v.asset, kind, open, secs);
                    }
                }
                Value::Void
            }
            "SetUpgradeLevel" | "UpdatePlacement" => Value::Void,
            "IsDrowning" | "IsEquipped" | "IsLocked" => Value::Bool(false),
            _ => {
                let _ = id;
                self.unknown(name)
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
                let role = args.first().map_or(1, |v| v.as_int()) as i32;
                let p = &mut self.persons[i];
                p.role = role;
                p.drowning |= role == 4;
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
            "IsVictim" => Value::Bool(self.persons[i].victim),
            "IsArrested" => Value::Bool(self.persons[i].arrested_by.is_some()),
            "GetGender" => Value::Int(self.persons[i].asset.gender as i64),
            "GetPersonType" => Value::Int(self.person_type(i)),
            "GetEnteredCarID" => {
                let p = &self.persons[i];
                Value::Int(p.in_vehicle.or(p.basket).map_or(-1, |v| v as i64))
            }
            "GetEnteredHouseID" => {
                Value::Int(self.persons[i].house.map_or(-1, |h| self.house_id(h.0)))
            }
            "IsInHouseWithGroundEntrance" => Value::Bool(
                self.persons[i]
                    .house
                    .is_some_and(|h| self.world.houses[h.0].ground_entrance().is_some()),
            ),
            "GetEnteredHouseEntrancePosition" => {
                let front = args.first().is_some_and(|v| v.truthy());
                let e = self.persons[i]
                    .house
                    .and_then(|h| self.house_door(h.0, front));
                vec3_value(e.unwrap_or(self.persons[i].transform.w_axis.truncate()))
            }
            "CanEnterHouseFromDLK" => {
                let h = self.house_of(args.first().map_or(-1, |v| v.handle_id()));
                Value::Bool(h.is_some() && h == self.window_of(i))
            }
            "GetEnteredCarTargetID" => {
                Value::Int(self.window_of(i).map_or(-1, |h| self.house_id(h)))
            }
            "GetInstallTargetID" => Value::Int(-1),
            "IsEquipped" => Value::Bool(self.persons[i].equipment != 0),
            "RemoveEquipment" => {
                self.persons[i].equipment = 0;
                Value::Void
            }
            "IsCarryingContaminatedPerson" | "IsLinkedWithContaminatedPerson" => {
                let me = self.persons[i].id;
                let mine = |p: &&Person| match name {
                    "IsCarryingContaminatedPerson" => p.carried_by == Some(me),
                    _ => p.arrested_by == Some(me) && p.in_vehicle.is_none(),
                };
                let mut all = self.persons.iter().filter(mine);
                Value::Bool(all.any(|p| p.health.contaminated))
            }
            // carried no more, and by whom that was
            "Carried" => {
                if !args.first().is_some_and(|v| v.truthy()) {
                    self.persons[i].carried_by = None;
                }
                Value::Void
            }
            "SetObjectToEquipmentLocation" => {
                let what = args.first().map_or(-1, |a| a.handle_id());
                let grip = self.persons[i].grip();
                let put = self.things.get(what).is_some();
                if let (Some(at), true) = (grip, put) {
                    self.things.put(what, at);
                }
                Value::Bool(put && grip.is_some())
            }
            "SetEquipment" => {
                self.persons[i].equipment = args.first().map_or(0, |v| v.as_int());
                Value::Void
            }
            "CanUseDLKCannon" => Value::Bool(
                self.ladder_under(i)
                    .is_some_and(|l| l.is_up() && !l.moving()),
            ),
            "CanStopUseDLKCannon" => Value::Bool(matches!(
                self.persons[i].actions.current,
                Some(Action::CannonExtinguish(..))
            )),
            "CanLeaveDLK" => Value::Bool(self.ladder_under(i).is_some_and(|l| !l.moving())),
            "CheckDLKExtinguishDistance" => {
                let t = args.first().map_or(-1, |v| v.handle_id());
                let from = self.persons[i].transform.w_axis.truncate();
                let near = self
                    .fires
                    .nearest_fire(t, from)
                    .is_some_and(|f| f.distance(from) < LADDER_CANNON_RANGE);
                Value::Bool(near)
            }
            "IsInjured" => {
                let h = &self.persons[i].health;
                Value::Bool(h.injured && !h.dead())
            }
            "IsDead" => Value::Bool(self.persons[i].health.dead()),
            "IsHealing" => Value::Bool(self.persons[i].health.healing),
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
            // both in a second
            "SetMedicalLifeGain" => {
                self.persons[i].health.gain = args.first().map_or(0.0, |v| v.as_float()) as f32;
                Value::Void
            }
            "SetInjuredLifeDrain" => {
                self.persons[i].health.drain = args.first().map_or(0.0, |v| v.as_float()) as f32;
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
            "IsAiming" => Value::Bool(self.persons[i].aiming),
            "IsRescueDog" => Value::Bool(self.persons[i].dog),
            "GetCarriedObjects" => Value::list("GameObjectList", vec![]),
            "CanBeAsked" => Value::Bool(self.persons[i].role == 1),
            "IsInDLKBasket" => Value::Bool(self.persons[i].basket.is_some()),
            "GetDogPerceptionRange" => Value::Float(self.persons[i].scent_range as f64),
            "SetDogPerceptionRange" => {
                let r = args.first().map_or(1500.0, |v| v.as_float()) as f32;
                self.persons[i].scent_range = r;
                Value::Void
            }
            "SetFoundByDog" => {
                self.persons[i].found = args.first().is_none_or(|v| v.truthy());
                Value::Void
            }
            "IsRescueDogLeader" => Value::Bool(self.persons[i].leads_dog()),
            "IsDrowning" => Value::Bool(self.persons[i].drowning),
            "IsParamedicTeam" => Value::Bool(self.persons[i].is_paramedic_team()),
            "IsDoctor" => Value::Bool(self.persons[i].is_doctor()),
            "HasAnimation" => {
                let a = args.first().map(|v| v.as_str()).unwrap_or_default();
                Value::Bool(self.persons[i].asset.has_animation(&a))
            }
            "CanEnterDekonP" => Value::Bool(true),
            "SetPosition" => {
                let to = args.first().and_then(|a| {
                    vec2(a).or_else(|| Some(self.position_of(a.handle_id())?.truncate()))
                });
                if let Some(p) = to {
                    self.persons[i].position = p;
                    self.persons[i].place(&self.world.map);
                }
                Value::Void
            }
            "IsCivilCar" | "IsLocked" => Value::Bool(false),
            _ => self.unknown(name),
        })
    }
}

type Matrix = [f64; 9];

/// Where one steps into the basket, in vehicle space.
pub fn basket_step(v: &Vehicle) -> Vec3 {
    Vec3::new(v.asset.center.x + v.asset.size.x * 0.5 + 45.0, 0.0, 0.0)
}

/// How far a flash grenade goes.
const THROW_RANGE: f32 = 900.0;

/// A script array of nine numbers.
fn matrix_of(v: &Value) -> Option<Matrix> {
    let Value::Array(a) = v else { return None };
    let a = a.borrow();
    (a.len() >= 9).then(|| std::array::from_fn(|i| a[i].as_float()))
}

fn set_matrix(v: &Value, m: Matrix) {
    if let Value::Array(a) = v {
        for (x, n) in a.borrow_mut().iter_mut().zip(m) {
            *x = Value::Float(n);
        }
    }
}

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|i| (0..3).map(|k| a[i / 3 * 3 + k] * b[k * 3 + i % 3]).sum())
}

/// Rotation around x, then y, then z (radians).
fn euler_matrix(x: f64, y: f64, z: f64) -> Matrix {
    let (sx, cx) = x.sin_cos();
    let (sy, cy) = y.sin_cos();
    let (sz, cz) = z.sin_cos();
    let rx = [1.0, 0.0, 0.0, 0.0, cx, -sx, 0.0, sx, cx];
    let ry = [cy, 0.0, sy, 0.0, 1.0, 0.0, -sy, 0.0, cy];
    let rz = [cz, -sz, 0.0, sz, cz, 0.0, 0.0, 0.0, 1.0];
    multiply(&rz, &multiply(&ry, &rx))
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
                Some('c') => match rest.next() {
                    // a character is a number to a script
                    Some(Value::Int(c)) => {
                        out.extend(u32::try_from(*c).ok().and_then(char::from_u32));
                    }
                    Some(v) => out.push_str(&v.as_str()),
                    None => {}
                },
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
    // of two that are as important, simply walking there comes last
    let mut v: Vec<((i64, bool), String)> = names
        .iter()
        .filter_map(|n| commands.get(n))
        .map(|d| ((d.usual, !d.for_the_floor()), d.name.clone()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_are_letters_in_text() {
        let c = |c: char| Value::Int(c as i64);
        let args = [
            Value::str("%c%c.%i %s"),
            c('0'),
            c('1'),
            c('2'),
            Value::str("x"),
        ];
        assert_eq!(format_printf(&args), "01.50 x");
    }
}
