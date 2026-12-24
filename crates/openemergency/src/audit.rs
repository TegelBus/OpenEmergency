//! `--scenario audit`: does this engine have everything the scripts of the
//! game and the active mod ask for? Works for any mod. (Part of `App`.)

use super::*;
use oe_script::{EngineCall, Host, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Class names used as conversions, `Vehicle(target)`.
const CLASSES: &[&str] = &[
    "Vehicle",
    "Person",
    "GameObject",
    "Actor",
    "OpenHouse",
    "Vector",
    "GameObjectList",
    "PersonList",
    "ActorList",
    "VehicleList",
    "Engineer",
    "FireObject",
];

impl App {
    pub(super) fn audit_scripts(&mut self) {
        self.audit_functions();
        self.audit_commands();
    }

    /// Ask the engine for every function any script mentions.
    fn audit_functions(&mut self) {
        let Some(vfs) = self.vfs.clone() else { return };
        let mut used: BTreeMap<EngineCall, BTreeSet<String>> = BTreeMap::new();
        let (mut files, mut broken) = (0, 0);
        for key in vfs.files().into_keys() {
            if !key.ends_with(".script") {
                continue;
            }
            let Ok(data) = vfs.read(key) else { continue };
            let text = oe_formats::modinfo::decode_text(&data);
            files += 1;
            match oe_script::Program::parse(key, &text) {
                Ok(p) => {
                    for c in p.engine_calls {
                        used.entry(c)
                            .or_default()
                            .insert(key.rsplit('/').next().unwrap_or(key).to_string());
                    }
                }
                Err(e) => {
                    broken += 1;
                    println!("audit: can't read {key}: {e}");
                }
            }
        }
        let someone = |on: Option<u32>| on.map_or(-1, |i| i as i64);
        let object = self.fires.objects.first().map_or(-1, |o| o.id() as i64);
        let probes = [
            someone(self.vehicles.first().map(|v| v.id)),
            someone(self.persons.first().map(|p| p.id)),
            object,
        ];
        let calls: Vec<EngineCall> = used.keys().cloned().collect();
        let missing = self
            .with_scripts(Vec3::ZERO, |_, w| {
                let args = || vec![Value::Int(0); 10];
                let mut missing = Vec::new();
                for call in calls {
                    let known = match &call {
                        EngineCall::Static(scope, name) => {
                            if scope.is_empty() && CLASSES.contains(&name.as_str()) {
                                continue;
                            }
                            w.unknown.clear();
                            let _ = w.call_static(scope, name, &mut args());
                            w.unknown.is_empty()
                        }
                        // lists and vectors answer this themselves
                        EngineCall::Method(name) if LIST_METHODS.contains(&name.as_str()) => true,
                        EngineCall::Method(name) => probes.iter().any(|&id| {
                            w.unknown.clear();
                            let target = Value::handle("GameObject", id);
                            let _ = w.call_method(&target, name, &mut args());
                            w.unknown.is_empty()
                        }),
                    };
                    if !known {
                        missing.push(call);
                    }
                }
                w.unknown.clear();
                // the probing itself should not have consequences
                *w.requests = Default::default();
                missing
            })
            .unwrap_or_default();
        println!(
            "audit: {files} scripts ({broken} unreadable), {} engine functions used, {} missing",
            used.len(),
            missing.len()
        );
        for c in missing {
            let by: Vec<&str> = used[&c].iter().take(4).map(|s| s.as_str()).collect();
            let name = match &c {
                EngineCall::Static(s, n) => format!("{s}::{n}"),
                EngineCall::Method(n) => n.clone(),
            };
            println!("  {name}  ({}x: {})", used[&c].len(), by.join(", "));
        }
    }

    /// Run every command for every kind of unit on every kind of target.
    fn audit_commands(&mut self) {
        let mut callers: Vec<i64> = Vec::new();
        let mut kinds = BTreeSet::new();
        for v in &self.vehicles {
            if kinds.insert(v.asset.prototype.clone()) {
                callers.push(v.id as i64);
            }
        }
        for p in &self.persons {
            if kinds.insert(p.asset.prototype.clone()) {
                callers.push(p.id as i64);
            }
        }
        // a mod has hundreds of kinds: a sample of them will do as targets
        let every = (callers.len() / 100) * 12 + 1;
        let mut targets: Vec<i64> = callers.iter().copied().step_by(every).collect();
        targets.extend(self.fires.objects.iter().take(3).map(|o| o.id() as i64));
        targets.push(-1);
        let Some(world) = self.world.clone() else {
            return;
        };
        let spot = self.vehicles.first().map_or(Vec3::ZERO, |v| {
            Vec3::new(
                v.position.x,
                v.position.y,
                world.map.height_at(v.position.x, v.position.y),
            )
        });
        let before = self.commands.as_ref().map_or(0, |c| c.errors.len());
        let ran = self
            .with_scripts(spot, |commands, w| {
                let names = commands.names();
                let (mut possible, mut pushed) = (0, 0);
                for name in &names {
                    let (mut can, mut did) = (false, 0);
                    for &c in &callers {
                        commands.check_visible(name, c, w);
                        if !commands.check_possible(name, c, w) {
                            continue;
                        }
                        can = true;
                        for &t in &targets {
                            if commands.check_target(name, c, t, 0, w) {
                                // alarm scripts bring a whole column each time
                                if did < 40 {
                                    commands.push_actions(name, c, t, 0, w);
                                }
                                did += 1;
                            }
                        }
                    }
                    possible += can as usize;
                    pushed += (did > 0) as usize;
                }
                (names.len(), possible, pushed)
            })
            .unwrap_or_default();
        println!(
            "audit: {} commands, {} usable by the {} unit kinds here, {} with a target",
            ran.0,
            ran.1,
            callers.len(),
            ran.2
        );
        if let Some(c) = &self.commands {
            println!("audit: {} commands failed", c.errors.len() - before);
            for e in &c.errors[before..] {
                println!("  {e}");
            }
        }
    }
}

const LIST_METHODS: &[&str] = &[
    "GetNumObjects",
    "GetNumPersons",
    "GetNumActors",
    "GetNumVehicles",
    "GetObject",
    "GetPerson",
    "GetActor",
    "GetVehicle",
    "GetLen",
    "GetLength",
    "Clear",
    "Add",
    "Remove",
    "IsEmpty",
    "Length",
    "Normalize",
];
