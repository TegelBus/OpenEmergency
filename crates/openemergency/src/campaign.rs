//! The campaign: which missions there are, their texts, and how a mission's
//! script is run. (Part of `App`.)

use std::collections::{BTreeSet, HashSet};

use super::*;
use crate::mission::{fall, Event, MissionState, Mover, View};
use crate::persons::MAX_LIFE;
use oe_formats::e4m::Trigger;
use oe_formats::modinfo::decode_text;
use oe_script::{Instance, Memory, Program, Value};
use serde::{Deserialize, Serialize};

/// A mission as `Specs/campaign.xml` has it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CampaignMission {
    /// Id of the title.
    pub name: String,
    pub index: i32,
    pub order: i32,
    pub budget: i64,
    pub map: String,
    pub script: String,
    pub tutorial: bool,
    /// The film before it.
    pub video: String,
    /// The last one: the end of the game comes after it.
    pub last: bool,
}

/// Everything the game says, by id.
pub type Texts = HashMap<String, String>;

fn plain(path: &str) -> String {
    let path = path.to_lowercase().replace('\\', "/");
    let path = path.trim_start_matches("mod:");
    path.trim_start_matches("base:").to_string()
}

pub fn read_campaign(text: &str) -> Vec<CampaignMission> {
    let mut all: Vec<CampaignMission> = Vec::new();
    for t in oe_formats::emitter::xml_tags(text) {
        if !t.name.eq_ignore_ascii_case("mission") {
            continue;
        }
        let get = |k: &str| t.attrs.get(k).cloned().unwrap_or_default();
        let number = |k: &str| get(k).trim().parse::<i64>().unwrap_or(0);
        if get("map").is_empty() || get("script").is_empty() {
            continue;
        }
        all.push(CampaignMission {
            name: get("name"),
            index: number("index") as i32,
            order: number("order") as i32,
            // some missions start with units that are there already
            budget: number("budget").max(number("transevacbudget")),
            map: plain(&get("map")),
            script: plain(&get("script")),
            tutorial: number("tutorial") != 0,
            video: plain(&get("video")),
            last: number("final") != 0,
        });
    }
    all.sort_by_key(|m| (!m.tutorial, m.order));
    all
}

/// `<string name="ID">text</string>`, with `\n` for a new line.
pub fn read_strings(text: &str, into: &mut Texts) {
    for part in text.split("<string ").skip(1) {
        let Some((head, rest)) = part.split_once('>') else {
            continue;
        };
        let Some(name) = head
            .split_once("name")
            .and_then(|(_, r)| r.split('"').nth(1))
        else {
            continue;
        };
        let body = rest.split("</string").next().unwrap_or_default();
        let body = body
            .replace("\\n", "\n")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&");
        into.insert(name.to_string(), body.trim().to_string());
    }
}

/// The texts in the best language there is.
pub fn load_texts(vfs: &Vfs) -> Texts {
    let mut texts = Texts::new();
    // the later one wins; `Strings` holds the texts of a mod for every language
    for folder in ["lang/fr/", "lang/de/", "lang/en/", "strings/"] {
        for key in vfs.files().into_keys() {
            let Some(file) = key.strip_prefix(folder) else {
                continue;
            };
            if file.contains('/') || !file.ends_with(".xml") {
                continue;
            }
            if let Ok(data) = vfs.read(key) {
                read_strings(&decode_text(&data), &mut texts);
            }
        }
    }
    texts
}

/// How a mission ended.
#[derive(Clone)]
pub(super) struct Outcome {
    pub won: bool,
    pub reason: String,
    pub comment: String,
    pub result: awards::Result,
    pub time: f32,
    pub spent: i64,
    pub awards: Vec<awards::Award>,
}

/// The mission being played.
pub struct MissionRun {
    program: Program,
    instance: Instance,
    pub info: CampaignMission,
    trigger_wait: f32,
    state_wait: f32,
    /// What the script was told already.
    pub(super) known: Option<super::news::Known>,
    /// Problems already reported.
    errors: BTreeSet<String>,
    /// Who the script knows to have arrived.
    pub(super) outcome: Option<Outcome>,
    /// Show the order first.
    pub briefing: bool,
}

/// How far a mission is, in a saved game.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedRun {
    memory: Memory,
}

/// One unit of a script's speed, in the map's units per second.
const SPEED: f32 = 100.0;

/// What the script of a mission says about an action about to start.
#[derive(PartialEq, Clone, Copy)]
pub(super) enum Verdict {
    Go,
    Skip,
    Clear,
}

/// Knocked out on dry land; the water carries people along a path.
fn stays_down(p: &Person, world: &WorldAsset) -> bool {
    let at = p.position;
    p.is_down() && !p.drowning && !p.in_water && world.map.water_at(at.x, at.y).is_none()
}

impl App {
    /// The text for an id; anything else stays as it is.
    pub(super) fn text(&self, id: &str) -> String {
        self.texts.get(id).cloned().unwrap_or(id.to_string())
    }

    /// The name of an event. Some mods leave out a few: `…_EVENT_BIRDFLU`.
    pub(super) fn event_title(&self, id: &str) -> String {
        if let Some(t) = self.texts.get(id) {
            return t.trim_end_matches(['.', '!', ' ']).to_string();
        }
        let id = id.trim_start_matches("ID_FREEPLAY_EVENT_");
        let id = id.replace('_', " ").to_lowercase();
        let mut all = id.chars();
        let first = all.next().map(|c| c.to_ascii_uppercase());
        first.into_iter().chain(all).collect()
    }

    pub(super) fn in_mission(&self) -> bool {
        self.run.is_some()
    }

    /// The campaign mission that plays on this map.
    pub(super) fn mission_of(&self, map: &str) -> Option<&CampaignMission> {
        let map = plain(map);
        self.campaign.iter().find(|m| m.map == map)
    }

    pub(super) fn mission_title(&self, m: &CampaignMission) -> String {
        let t = self.text(&m.name);
        match t == m.name {
            true if m.tutorial => "Tutorial".to_string(),
            true => format!("Mission {}", m.index),
            false => t,
        }
    }

    /// Load the script of the mission on this map and let it begin.
    pub(super) fn start_campaign_mission(&mut self, vfs: &Vfs) {
        self.run = None;
        let Some(info) = self.mission_of(&self.map_path).cloned() else {
            return;
        };
        let Ok(data) = vfs.read(&info.script) else {
            eprintln!("no script {}", info.script);
            return;
        };
        let program = match Program::parse(&info.script, &decode_text(&data)) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("mission script {}: {e}", info.script);
                return;
            }
        };
        let object = program.objects().into_iter().rev().find_map(|(n, base)| {
            let base = base.unwrap_or_default();
            base.contains("MissionScript").then_some(n)
        });
        let Some(object) = object else {
            eprintln!("{} has no mission", info.script);
            return;
        };
        let mut state = MissionState::new(true);
        self.set_sky(&mut state);
        self.state = state;
        self.fires.ask = program.has_method(&object, "OnExplode");
        let started = self.with_scripts(Vec3::ZERO, |_, w| program.instantiate(&object, w));
        let instance = match started {
            Some(Ok(i)) => i,
            Some(Err(e)) => {
                eprintln!("mission {object}: {e}");
                return;
            }
            None => return,
        };
        self.hud.money = info.budget;
        println!("mission {object} starts with {} to spend", info.budget);
        self.run = Some(MissionRun {
            program,
            instance,
            info,
            trigger_wait: 0.0,
            state_wait: 2.0,
            known: None,
            errors: BTreeSet::new(),
            outcome: None,
            briefing: self.screenshot.is_none(),
        });
        self.state.count_people(&self.persons);
        self.mission_call(Vec3::ZERO, "Start", Vec::new());
        self.take_away();
    }

    pub(super) fn save_run(&self) -> Option<SavedRun> {
        self.run.as_ref().map(|r| SavedRun {
            memory: Memory::of(&r.program, &r.instance),
        })
    }

    /// The mission has begun anew; go on where it was.
    pub(super) fn resume_run(&mut self, saved: SavedRun) {
        if let Some(r) = &mut self.run {
            saved.memory.recall(&r.program, &mut r.instance);
            r.briefing = false;
        }
        // those of before the game was saved first
        let mut areas: Vec<_> = self.state.changed_areas.clone().into_iter().collect();
        areas.append(&mut self.state.areas);
        self.state.areas = areas;
    }

    /// Not while somebody tells a story, nor when it is over.
    pub(super) fn can_save(&self) -> bool {
        !self.state.cut_scene && !self.mission_waits() && self.finish.is_none() && !self.is_guest()
    }

    pub(super) fn hears(&self, method: &str) -> bool {
        self.run
            .as_ref()
            .is_some_and(|r| r.program.has_method(&r.instance.object, method))
    }

    /// Call a function of the mission's script, if it has it.
    pub(super) fn mission_call(
        &mut self,
        pos: Vec3,
        method: &str,
        args: Vec<Value>,
    ) -> Option<Value> {
        if !self.hears(method) {
            return None;
        }
        let mut run = self.run.take()?;
        let r = self.with_scripts(pos, |_, w| {
            run.program.call_method(&mut run.instance, method, args, w)
        });
        let r = match r {
            Some(Ok(v)) => Some(v),
            Some(Err(e)) => {
                let text = format!("{method}: {e}");
                if run.errors.insert(text.clone()) {
                    eprintln!("mission script {text}");
                }
                None
            }
            None => None,
        };
        self.run = Some(run);
        r
    }

    pub(super) fn handle(&self, id: u32) -> Value {
        let class = if self.vehicles.iter().any(|v| v.id == id) {
            "Vehicle"
        } else if self.persons.iter().any(|p| p.id == id) {
            "Person"
        } else {
            "GameObject"
        };
        Value::handle(class, id as i64)
    }

    // ---- one step ---------------------------------------------------------

    /// Everything the mission has to hear about since the last step.
    pub(super) fn mission_step(&mut self, dt: f32) {
        if self.run.is_none() && !self.state.followers.is_empty() {
            // the scripts of a mod send them along paths without a mission too
            self.move_along(dt);
            self.hold_paused();
        }
        if self.run.as_ref().is_none_or(|r| r.outcome.is_some()) {
            return;
        }
        self.state.opened.menu = self.hud.menu.clone();
        if let Some(m) = &self.hud.menu {
            // found it
            let blink = &mut self.state.lesson.blink;
            blink.retain(|b| !m.to_lowercase().contains(b.as_str()));
        }
        self.state.opened.placing = self.placing.map(|i| self.catalog[i].id.clone());
        self.state.opened.command = self.targeting.clone();
        self.state.opened.comment = self.supervisor.speaks();
        self.state.opened.equipment = self.hud.equipment;
        let unit = self.placing.map(|i| self.catalog[i].clone());
        self.state.opened.crew = unit.map_or(0, |u| self.crew_of(&u).len() as i64);
        self.state.update(dt);
        self.state.count_people(&self.persons);
        self.free_the_pinned();
        self.fire_news();
        self.drop_things(dt);
        self.move_along(dt);
        self.arrivals();
        self.tell_news(dt);
        self.hold_paused();
        for e in std::mem::take(&mut self.state.events) {
            self.tell(e);
        }
        let run = self.run.as_mut().expect("a mission is running");
        run.trigger_wait -= dt;
        run.state_wait -= dt;
        let (look, judge) = (run.trigger_wait <= 0.0, run.state_wait <= 0.0);
        if look {
            run.trigger_wait = 0.1;
            self.check_triggers();
            self.mission_call(Vec3::ZERO, "Update", Vec::new());
            if self.state.cut_scene {
                self.mission_call(Vec3::ZERO, "UpdateCutScene", Vec::new());
            }
        }
        if judge {
            if let Some(r) = self.run.as_mut() {
                r.state_wait = 0.5;
            }
            self.judge();
        }
        self.take_away();
        let mut state = std::mem::take(&mut self.state);
        state.pursue(dt, self.view(), |id| {
            let at = self.place_of(u32::try_from(id).ok()?)?;
            Some(at.w_axis.truncate())
        });
        let shift = state.shaken(dt);
        self.state = state;
        if shift != Vec3::ZERO && self.state.view.is_none() {
            self.camera.target += shift * 0.2;
        }
        let view = self.state.view.map(|mut v| {
            v.eye += shift;
            v
        });
        if let (Some(v), Some(w)) = (view, &self.world) {
            self.camera = v.camera(&w.map);
        }
    }

    /// Whoever comes near something radioactive carries it along; only the
    /// right suit keeps it out.
    fn spread_poison(&mut self) {
        let sources = self.state.poison.clone();
        let mut victim = None;
        for (id, r) in sources {
            let Ok(id) = u32::try_from(id) else { continue };
            let Some(at) = self.place_of(id) else {
                continue;
            };
            for p in &mut self.persons {
                let near = p.on_foot() && p.position.distance(at.w_axis.truncate().truncate()) < r;
                if near && !p.sealed() && !p.health.dead() && !p.health.contaminated {
                    victim = Some(p.id);
                    p.health.contaminated = true;
                }
            }
        }
        if let Some(id) = victim {
            self.scream(id, "Contamination");
        }
    }

    fn tell(&mut self, e: Event) {
        let none = Vec3::ZERO;
        match e {
            Event::Timer(name, time) => {
                let args = vec![Value::str(&name), Value::Float(time as f64)];
                self.mission_call(none, "OnTimer", args);
            }
            Event::CameraDone => {
                self.mission_call(none, "OnCameraTransitionFinished", Vec::new());
            }
            Event::CountDownEnded => {
                self.mission_call(none, "OnCountDownEnded", Vec::new());
            }
            Event::Physics(id) => {
                let args = vec![self.handle(id)];
                self.mission_call(none, "OnPhysicsEvent", args);
            }
            Event::Collision(a, b) => {
                let args = vec![self.handle(a), self.handle(b)];
                self.mission_call(none, "OnCollision", args);
            }
            Event::Tag(tag) => {
                self.mission_call(none, "OnActionTag", vec![Value::str(&tag)]);
            }
            Event::Arrived(id) => {
                let args = vec![Value::handle("Vehicle", id as i64)];
                self.mission_call(none, "OnSquadVehicleArrived", args);
                let inside = self.persons.iter().filter(|p| p.rides_in(id));
                for p in inside.map(|p| p.id).collect::<Vec<_>>() {
                    let args = vec![Value::handle("Person", p as i64)];
                    self.mission_call(none, "OnSquadArrived", args);
                }
            }
        }
    }

    /// Somebody or something is about to leave the map.
    pub(super) fn mission_left(&mut self, id: u32) {
        let args = vec![self.handle(id)];
        self.mission_call(Vec3::ZERO, "OnMissionLeft", args);
    }

    /// The units ordered from headquarters that got where they were sent.
    fn arrivals(&mut self) {
        // they are there as soon as they come onto the map
        let new = std::mem::take(&mut self.state.coming);
        self.state
            .events
            .extend(new.into_iter().map(Event::Arrived));
    }

    /// What started to burn, and what is about to explode.
    fn fire_news(&mut self) {
        for id in std::mem::take(&mut self.fires.started) {
            let args = vec![self.handle(id)];
            let r = self.mission_call(Vec3::ZERO, "OnStartBurning", args);
            if r.is_some_and(|v| matches!(v, Value::Bool(false))) {
                self.fires.calm(id as i64);
            }
        }
        for id in std::mem::take(&mut self.doomed) {
            let args = vec![self.handle(id)];
            let r = self.mission_call(Vec3::ZERO, "OnExplode", args);
            let vfs = self.vfs.clone().filter(|_| r.is_none_or(|v| v.truthy()));
            if let Some(vfs) = vfs {
                self.blow_up(&vfs, id as i64);
            }
        }
        for i in std::mem::take(&mut self.fires.ready) {
            let Some(id) = self.fires.owner(i) else {
                continue;
            };
            let args = vec![self.handle(id)];
            let r = self.mission_call(Vec3::ZERO, "OnExplode", args);
            let go = r.is_none_or(|v| v.truthy());
            if let Some(vfs) = self.vfs.clone() {
                self.fires.decide(&vfs, i, go);
            }
        }
    }

    /// Who is in which trigger? The script hears it as long as they are.
    fn check_triggers(&mut self) {
        if !self.hears("OnTrigger") {
            return;
        }
        let Some(world) = self.world.clone() else {
            return;
        };
        // something fast may be past a trigger already
        let mut ways = Vec::new();
        for d in &self.dummies {
            let from = self.state.places.insert(d.id, d.position);
            let step = from.map_or(Vec3::ZERO, |f| d.position - f);
            let n = match step.length() {
                far if far > 5000.0 => 1,
                far => 1 + (far / 60.0) as usize,
            };
            let at = |k: usize| d.position - step * (k as f32 / n as f32);
            ways.push((d, (0..n).map(at).collect::<Vec<_>>()));
        }
        let mut hits = Vec::new();
        for (i, t) in world.map.triggers.iter().enumerate() {
            if t.kind == 0 || self.state.quiet.contains(&t.name.to_lowercase()) {
                continue;
            }
            let on = |bit: u32| t.kind & bit != 0;
            let kinds = t.kind & !Trigger::NAMED;
            let named = |n: &str| !on(Trigger::NAMED) || n.eq_ignore_ascii_case(&t.only);
            let inside = |p: Vec3| script_host::mission_host::within(&t.points, t.height, p);
            for v in &self.vehicles {
                let fits = kinds == 0
                    || on(Trigger::VEHICLES)
                    || on(Trigger::SQUAD_VEHICLES) && v.selectable;
                if fits && !v.hidden && named(&v.name) && inside(v.transform.w_axis.truncate()) {
                    hits.push((i, v.id));
                }
            }
            for p in &self.persons {
                let fits =
                    kinds == 0 || on(Trigger::PERSONS) || on(Trigger::SQUAD_PERSONS) && p.role == 2;
                let there = p.in_vehicle.is_none() && !p.hidden;
                if fits && there && named(&p.name) && inside(p.transform.w_axis.truncate()) {
                    hits.push((i, p.id));
                }
            }
            if kinds == 0 || on(Trigger::OBJECTS) {
                for (d, way) in &ways {
                    if named(&d.name) && way.iter().any(|p| inside(*p)) {
                        hits.push((i, d.id));
                    }
                }
            }
        }
        for (i, id) in hits {
            let name = &world.map.triggers[i].name;
            // an earlier call may have switched it off
            if self.state.quiet.contains(&name.to_lowercase()) {
                continue;
            }
            let args = vec![Value::str(name), self.handle(id)];
            self.mission_call(Vec3::ZERO, "OnTrigger", args);
        }
    }

    /// Let loose objects fall, and see what they hit.
    fn drop_things(&mut self, dt: f32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let mut events = Vec::new();
        for i in 0..self.state.bodies.len() {
            let b = &mut self.state.bodies[i];
            if b.frozen || b.resting {
                continue;
            }
            let id = b.id;
            let Some((at, foot, center, tall)) = self.things.get(id as i64).map(|t| {
                let (low, high) = t.extent(&t.transform);
                let foot = t.foot(&t.transform);
                (t.transform, foot, t.center(), high.z - low.z)
            }) else {
                b.resting = true;
                continue;
            };
            let ground = world.map.height_at(center.x, center.y);
            let water = world.map.water_at(center.x, center.y).map(|w| (w, tall));
            let new = fall(b, at, foot, ground, water, dt);
            if b.resting {
                self.things.put(id as i64, new);
            } else {
                self.things.swing(id as i64, new);
            }
            self.fires.carry(id as i64, new * at.inverse());
            let Some(t) = self.things.get(id as i64) else {
                continue;
            };
            let (low, high) = t.extent(&new);
            let touches = |a: Vec3, z: Vec3| low.cmple(z).all() && high.cmpge(a).all();
            if let Some(d) = self.dummies.iter_mut().find(|d| d.id == id) {
                d.position = new.w_axis.truncate();
            }
            // everything with a name of its own
            for other in self.dummies.iter().map(|d| d.id) {
                if other == id || b.hit.contains(&other) {
                    continue;
                }
                let house = self.things.house(other, &world);
                let there = self.things.get(other as i64).or(house.as_ref());
                let Some(o) = there.filter(|o| !o.hidden && !o.gone) else {
                    continue;
                };
                if t.touches(&new, o) && b.hit.insert(other) {
                    events.push(Event::Collision(id, other));
                }
            }
            for p in self.persons.iter().filter(|p| p.on_foot() && !p.hidden) {
                let a = p.transform.w_axis.truncate();
                let z = a + Vec3::new(20.0, 20.0, p.asset.height);
                if touches(a - Vec3::new(20.0, 20.0, 0.0), z) && b.hit.insert(p.id) {
                    events.push(Event::Collision(id, p.id));
                }
            }
            for v in self.vehicles.iter().filter(|v| !v.hidden) {
                let r = v.asset.size.y * 0.5;
                let c = v.center();
                if touches(c - r, c + r) && b.hit.insert(v.id) {
                    events.push(Event::Collision(id, v.id));
                }
            }
        }
        self.state.events.extend(events);
    }

    /// Those who lay under something that is gone can be helped now.
    fn free_the_pinned(&mut self) {
        let Some(world) = self.world.clone() else {
            return;
        };
        for name in self.things.freed(&world) {
            let who = self.persons.iter_mut();
            for p in who.filter(|p| p.name.eq_ignore_ascii_case(&name)) {
                p.script.flags.retain(|f| *f != super::helpers::BLOCKED);
            }
        }
    }

    /// Parts of the map that became passable, or stopped being so.
    pub(super) fn change_areas(&mut self) {
        if self.state.areas.is_empty() {
            return;
        }
        // only possible while nobody else looks at the world
        let Some(world) = self.world.as_mut().and_then(Arc::get_mut) else {
            return;
        };
        for (i, class) in std::mem::take(&mut self.state.areas) {
            self.state.changed_areas.insert(i, class.clone());
            let class = class.to_lowercase();
            let shut = class.contains("water") || class.contains("barricade");
            world.shut_area(i, shut);
        }
    }

    // ---- paths ------------------------------------------------------------

    /// Send somebody or something along a path of the map.
    pub(super) fn follow_path(&mut self, id: u32, path: usize, speed: Option<f32>) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let Some(points) = world.map.paths.get(path).map(|p| &p.points) else {
            return;
        };
        let points: Vec<Vec3> = points.iter().map(|p| Vec3::from(*p)).collect();
        // whoever is on it already goes on from there
        let rest = |me: V2| {
            let far = |p: &Vec3| p.truncate().distance(me);
            let first = points.first().map_or(0.0, far);
            let near =
                (0..points.len()).min_by(|a, b| far(&points[*a]).total_cmp(&far(&points[*b])));
            match near {
                Some(n) if far(&points[n]) < first * 0.5 => n,
                _ => 0,
            }
        };
        if self
            .persons
            .iter()
            .any(|p| p.id == id && stays_down(p, &world))
        {
            return;
        }
        self.state.followers.insert(id, path);
        self.state.path_speed.insert(id, speed);
        self.state.held_off.remove(&id);
        if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == id && !v.flies) {
            let from = rest(v.position);
            v.path = std::iter::once(v.position)
                .chain(points[from..].iter().map(|p| p.truncate()))
                .collect();
            v.next = 1;
            v.script_speed = speed.map(|s| s * SPEED);
            return;
        }
        if let Some(p) = self.persons.iter_mut().find(|p| p.id == id) {
            let from = rest(p.position);
            p.stop();
            p.path = std::iter::once(p.position)
                .chain(points[from..].iter().map(|p| p.truncate()))
                .collect();
            p.next = 1;
            p.task = Task::Moving;
            p.running = speed.map_or(self.state.fleeing.contains(&id), |s| s >= 2.0);
            return;
        }
        let mover = Mover {
            points,
            next: 0,
            speed: speed.unwrap_or(6.0).max(1.0) * SPEED,
        };
        self.state.movers.insert(id, mover);
    }

    /// Move what follows a path without wheels of its own, and hear what is
    /// to happen with those at the end of theirs.
    fn move_along(&mut self, dt: f32) {
        let mut done = Vec::new();
        let mut movers = std::mem::take(&mut self.state.movers);
        movers.retain(|id, m| {
            if !self.state.followers.contains_key(id) {
                return false;
            }
            if self.state.paused.contains(id) {
                return true;
            }
            // nothing but gravity and pushes moves it now
            if self.state.bodies.iter().any(|b| b.id == *id) {
                self.state.followers.remove(id);
                return false;
            }
            let Some(at) = self.place_of(*id) else {
                return false;
            };
            let mut pos = at.w_axis.truncate();
            let mut step = m.speed * dt;
            let mut way = Vec3::ZERO;
            while let Some(to) = m.points.get(m.next).copied() {
                let d = to - pos;
                way = d;
                if d.length() > step {
                    pos += d.normalize() * step;
                    break;
                }
                step -= d.length();
                pos = to;
                m.next += 1;
            }
            let turn = if way.truncate().length() > 1.0 {
                glam::Mat4::from_rotation_z(way.y.atan2(way.x))
            } else {
                let mut t = at;
                t.w_axis = glam::Vec4::W;
                t
            };
            self.set_place(*id, glam::Mat4::from_translation(pos) * turn);
            if m.next >= m.points.len() {
                done.push(*id);
                return false;
            }
            true
        });
        self.back_on_the_path();
        for id in self.state.followers.keys() {
            let person = self.persons.iter().find(|p| p.id == *id);
            // they do something else first
            if self.state.held_off.contains(id) {
                continue;
            }
            let vehicle = self.vehicles.iter().find(|v| v.id == *id && !v.flies);
            let there = person.is_some_and(|p| !p.is_moving())
                || vehicle.is_some_and(|v| v.next >= v.path.len());
            if there {
                done.push(*id);
            }
        }
        // a path may lead through the door of a house
        if let Some(world) = self.world.clone() {
            let on = &self.state.followers;
            let walkers = self.persons.iter_mut();
            for p in walkers.filter(|p| p.on_foot() && on.contains_key(&p.id)) {
                p.house = world.house_at(p.position);
            }
        }
        self.state.movers.extend(movers);
        done.sort_unstable();
        done.dedup();
        for id in done {
            self.end_of_path(id);
        }
    }

    /// Whoever got something else to do on their path goes on when that is
    /// done; who was knocked out or arrested does not.
    fn back_on_the_path(&mut self) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let mut again = Vec::new();
        for p in &self.persons {
            let Some(&path) = self.state.followers.get(&p.id) else {
                self.state.held_off.remove(&p.id);
                continue;
            };
            if stays_down(p, &world) || p.arrested_by.is_some() {
                self.state.followers.remove(&p.id);
                self.state.held_off.remove(&p.id);
                continue;
            }
            let on_it = matches!(p.actions.current, Some(Action::UsePath(_)));
            if !p.actions.is_idle() && !on_it {
                self.state.held_off.insert(p.id);
            } else if self.state.held_off.contains(&p.id) && !p.is_moving() {
                self.state.held_off.remove(&p.id);
                let points = world.map.paths.get(path).map(|p| &p.points);
                let end = points.and_then(|p| Some(Vec3::from(*p.last()?).truncate()));
                if end.is_some_and(|e| e.distance(p.position) > 150.0) {
                    again.push((p.id, path));
                }
            }
        }
        for (id, path) in again {
            let speed = self.state.path_speed.get(&id).copied().flatten();
            self.follow_path(id, path, speed);
        }
    }

    /// Whoever moves along a path without legs or wheels.
    pub(super) fn moved_things(&self) -> Vec<u32> {
        self.state.movers.keys().copied().collect()
    }

    /// `SetPausePath`: they wait on their way.
    fn hold_paused(&mut self) {
        for id in &self.state.paused {
            if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == *id) {
                v.held_up = 0.5;
            }
        }
    }

    fn end_of_path(&mut self, id: u32) {
        let Some(path) = self.state.followers.remove(&id) else {
            return;
        };
        let Some(world) = self.world.clone() else {
            return;
        };
        if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == id) {
            v.script_speed = None;
        }
        let name = &world.map.paths[path].name;
        let args = vec![Value::str(name), self.handle(id)];
        let r = self.mission_call(Vec3::ZERO, "OnPathFinished", args);
        if self.state.followers.contains_key(&id) {
            // the script had something else for it to do
            return;
        }
        let gone = match r.map_or(0, |v| v.as_int()) {
            1 => true,
            2 => {
                self.follow_path(id, path, None);
                false
            }
            3 => false,
            _ => {
                // off the map with them, unless the path ends in the middle
                let end = self.place_of(id).map(|m| m.w_axis);
                let inner = world.map.borders.get(1).map(|b| b.bounds);
                let out = end
                    .zip(inner)
                    .is_some_and(|(p, b)| p.x < b[0] || p.x > b[3] || p.y < b[1] || p.y > b[4]);
                out && !self.state.keep_at_end.contains(&path)
            }
        };
        if gone {
            self.mission_left(id);
            self.leaving.push(id as i64);
        }
    }

    pub(super) fn place_of(&self, id: u32) -> Option<glam::Mat4> {
        if let Some(v) = self.vehicles.iter().find(|v| v.id == id) {
            return Some(v.transform);
        }
        if let Some(p) = self.persons.iter().find(|p| p.id == id) {
            return Some(p.transform);
        }
        if let Some(t) = self.things.get(id as i64) {
            return Some(t.transform);
        }
        let d = self.dummies.iter().find(|d| d.id == id)?;
        Some(glam::Mat4::from_translation(d.position))
    }

    pub(super) fn set_place(&mut self, id: u32, to: glam::Mat4) {
        let at = to.w_axis.truncate();
        if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == id) {
            let ahead = to.transform_vector3(Vec3::X);
            v.position = at.truncate();
            v.heading = ahead.y.atan2(ahead.x);
            v.transform = to;
            if let (true, Some(w)) = (v.flies, &self.world) {
                v.altitude = (at.z - w.map.height_at(at.x, at.y)).max(0.0);
            }
            return;
        }
        let before = self.things.get(id as i64).map(|t| t.transform);
        if let Some(before) = before {
            self.things.swing(id as i64, to);
            self.fires.carry(id as i64, to * before.inverse());
        }
        self.fires.map_effect(id as i64, |e| e.at = at);
        if let Some(d) = self.dummies.iter_mut().find(|d| d.id == id) {
            d.position = at;
        }
    }

    /// Take what scripts removed off the map.
    pub(super) fn take_away(&mut self) {
        for id in std::mem::take(&mut self.leaving) {
            let Ok(gone) = u32::try_from(id) else {
                continue;
            };
            self.vehicles.retain(|v| v.id != gone);
            self.persons
                .retain(|p| p.id != gone && p.in_vehicle != Some(gone));
            if self.things.get(id).is_some() {
                self.things.remove(id);
            } else {
                self.things.show(id, false);
            }
            self.fires.douse(id);
            self.fires.map_effect(id, |e| e.hidden = true);
            self.dummies.retain(|d| d.id != gone);
            self.state.followers.remove(&gone);
            self.state.bodies.retain(|b| b.id != gone);
            self.deselect(gone);
            self.state.owners.remove(&gone);
        }
    }

    // ---- actions and commands ----------------------------------------------

    /// Who is shut in there, or was until a moment ago.
    fn enclosed_in(&self, thing: i64) -> Option<i64> {
        let inside = |p: &&Person| p.trapped_in.map(i64::from) == Some(thing);
        let who = self.persons.iter().find(inside).map(|p| p.id);
        let freed = self.freed.filter(|f| f.0 == thing).map(|f| f.1);
        who.or(freed).map(i64::from)
    }

    /// What the script gets to know about an action.
    fn callback(&self, id: u32, a: &Action) -> Value {
        let thing = |i: u32| Value::Int(i as i64);
        let house = |h: usize| {
            let o = self.world.as_ref().map(|w| w.houses[h].object);
            Value::Int(o.map_or(-1, |o| crate::fire::OBJECT_ID_BASE as i64 + o as i64))
        };
        let me = self.persons.iter().find(|p| p.id == id);
        let mut p: Vec<Value> = match a {
            Action::MoveToObject(t)
            | Action::MoveToShoot(t)
            | Action::EnterCar(t)
            | Action::TurnToObject(t)
            | Action::Lift(t)
            | Action::Heal(t)
            | Action::PutInCar(t)
            | Action::PickUp(t)
            | Action::Pull(t)
            | Action::Repair(t)
            | Action::Shoot(t)
            | Action::CheckVictim(t)
            | Action::HeliFollow(t)
            | Action::LiftWithRope(t)
            | Action::LoadUp(t)
            | Action::Negotiate(t)
            | Action::Ask(t)
            | Action::EnterBasket(t)
            | Action::CraneLift(t)
            | Action::Flatten(t) => vec![thing(*t)],
            Action::Arrest(t) => vec![thing(*t), Value::Bool(true)],
            // how much it hurts themselves, and a weapon they draw after it
            Action::Fight(t, _) => vec![thing(*t), Value::Float(1.0), Value::Int(0)],
            Action::LeaveCar => vec![Value::Int(
                me.and_then(|p| p.in_vehicle).map_or(-1, |v| v as i64),
            )],
            Action::GetEquipment(v, e) => vec![thing(*v), Value::Int(*e)],
            Action::Use(t) => vec![
                Value::Int(*t),
                Value::Int(0),
                Value::Float(crate::actions::USE_TIME as f64),
            ],
            Action::Evacuate(t) | Action::Cool(t) | Action::TurnBase(t) => {
                vec![Value::Int(*t)]
            }
            Action::Extinguish(t, e) | Action::CannonExtinguish(t, e) => {
                vec![Value::Int(*t), Value::Float(*e as f64)]
            }
            Action::UseEquipment(t, child, _) => vec![
                Value::Int(*t),
                Value::Int(*child),
                Value::Int(me.map_or(0, |p| p.equipment)),
                Value::Int(self.enclosed_in(*t).unwrap_or(*t)),
            ],
            Action::EnterHouse(h) | Action::ScoutHouse(h) | Action::InstallAt(h) => {
                vec![house(*h)]
            }
            Action::Dive(_) => {
                let at = me.map(|p| p.position);
                let areas = self.world.iter().flat_map(|w| w.map.areas.iter());
                let here = areas.enumerate().find(|(_, a)| {
                    let n = a.name.to_lowercase();
                    n.contains("dive") && at.is_some_and(|p| crate::audio::inside(&a.points, p))
                });
                let area = here.map_or(-1, |h| script_host::VIRTUAL_ID_BASE + h.0 as i64);
                vec![Value::Int(-1), Value::Int(0), Value::Int(area)]
            }
            Action::Glide { speed, .. } => vec![Value::Float(*speed as f64)],
            Action::Tag(t) => vec![Value::str(t)],
            // -2 stands for the ground around, instead of a house
            Action::ScoutArea => vec![Value::Int(-2)],
            _ => Vec::new(),
        };
        p.resize(5, Value::Int(0));
        let p = p.into_iter().map(|v| {
            let f = Value::Float(v.as_float());
            // scripts write their own values there
            let place = std::cell::RefCell::new(vec![v.clone()]);
            Value::new_struct(
                "ActionParameter",
                vec![
                    ("iValue", Value::Int(v.as_int())),
                    ("fValue", f),
                    ("bValue", Value::Bool(v.truthy())),
                    ("pValue", Value::Array(place.into())),
                    ("sValue", Value::str(&v.as_str())),
                ],
            )
        });
        let list = std::rc::Rc::new(std::cell::RefCell::new(p.collect()));
        Value::new_struct(
            "ActionCallback",
            vec![
                ("Owner", self.handle(id)),
                ("NumParameters", Value::Int(5)),
                ("Parameters", Value::Array(list)),
            ],
        )
    }

    /// `OnPreAction`: may this action start?
    pub(super) fn may_start(&mut self, id: u32, a: &Action) -> Verdict {
        if let Action::Tag(t) = a {
            self.state.events.push(Event::Tag(t.clone()));
        }
        // finding a way is something of its own in the original
        if matches!(a, Action::Move(_) | Action::MoveToObject(_)) {
            match self.may_begin(id, "EActionFindPath", a) {
                Verdict::Go => self.has_done(id, "EActionFindPath", a),
                no => return no,
            }
        }
        self.may_begin(id, a.name(), a)
    }

    pub(super) fn may_begin(&mut self, id: u32, name: &str, a: &Action) -> Verdict {
        if !self.hears("OnPreAction") {
            return Verdict::Go;
        }
        let data = self.callback(id, a);
        let args = vec![Value::str(name), data.clone()];
        let verdict = self.mission_call(Vec3::ZERO, "OnPreAction", args);
        if let Some(p) = self.person_mut(id) {
            let set = |n| parameter(&data, n);
            match a {
                Action::Use(_) => p.actions.takes = set(2).map(|t| t.as_float() as f32),
                Action::Fight(..) => p.actions.takes = set(1).map(|t| t.as_float() as f32),
                Action::ThrowStone(_) => p.actions.reports = set(4).is_some_and(|r| r.truthy()),
                _ => {}
            }
        }
        match verdict {
            Some(Value::Int(1)) => Verdict::Skip,
            Some(Value::Int(2)) => Verdict::Clear,
            _ => Verdict::Go,
        }
    }

    /// `OnPostAction`: this action is done.
    pub(super) fn has_ended(&mut self, id: u32, a: &Action) {
        let carries = |t: &u32| {
            let aboard = self.persons.iter().find(|p| p.id == *t);
            aboard.is_some_and(|p| p.in_vehicle.is_some() || p.carried_by.is_some())
                || self.load_on(id) == Some(*t)
        };
        // it did not work: too far away, too heavy, somebody else was faster
        let vehicle = self.vehicles.iter().find(|v| v.id == id);
        let failed = match a {
            Action::PickUp(t) | Action::CraneLift(t) => vehicle.is_some() && !carries(t),
            Action::LoadUp(t) => vehicle.is_some_and(|v| !v.boat_transporter()) && !carries(t),
            _ => false,
        };
        if !failed {
            self.has_done(id, a.name(), a);
        }
    }

    pub(super) fn has_done(&mut self, id: u32, name: &str, a: &Action) {
        if self.hears("OnPostAction") {
            let args = vec![Value::str(name), self.callback(id, a)];
            self.mission_call(Vec3::ZERO, "OnPostAction", args);
        }
    }

    /// `OnAbortAction`: actions that something else came in the way of.
    pub(super) fn broken_off(
        &mut self,
        id: u32,
        list: impl Fn(&mut App) -> &mut crate::actions::ActionList,
    ) {
        for a in std::mem::take(&mut list(self).aborted) {
            if self.hears("OnAbortAction") {
                let args = vec![Value::str(a.name()), self.callback(id, &a)];
                self.mission_call(Vec3::ZERO, "OnAbortAction", args);
            }
        }
    }

    /// `OnCheckCommand`: may this command be given? And `OnPreCommand`: it is.
    pub(super) fn may_command(&mut self, cmd: &str, caller: i64, target: i64, at: Vec3) -> bool {
        ["OnCheckCommand", "OnPreCommand"]
            .into_iter()
            .all(|method| {
                if !self.hears(method) {
                    return true;
                }
                let args = self.command_args(cmd, caller, target);
                self.mission_call(at, method, args)
                    .is_none_or(|v| v.truthy() || matches!(v, Value::Void))
            })
    }

    pub(super) fn after_command(&mut self, cmd: &str, caller: i64, target: i64, at: Vec3) {
        if self.hears("OnPostCommand") {
            let args = self.command_args(cmd, caller, target);
            self.mission_call(at, "OnPostCommand", args);
        }
    }

    fn command_args(&self, cmd: &str, caller: i64, target: i64) -> Vec<Value> {
        vec![
            Value::str(cmd),
            self.handle(caller.max(0) as u32),
            Value::handle("Actor", target),
        ]
    }

    // ---- won or lost --------------------------------------------------------

    fn judge(&mut self) {
        self.state.recount();
        self.spread_poison();
        let state = if self.hears("GetMissionState") {
            let r = self.mission_call(Vec3::ZERO, "GetMissionState", Vec::new());
            r.map_or(0, |v| v.as_int())
        } else {
            0
        };
        match state {
            1 => self.finish(true),
            2 => self.finish(false),
            _ => {}
        }
    }

    /// How well it went, by what the map says counts.
    fn score(&self) -> awards::Result {
        let count = |name: &str| self.state.counter(name) as f32;
        let burnt = |fits: &dyn Fn(&crate::fire::FireObject) -> bool| {
            let all = self.fires.objects.iter().filter(|o| fits(o));
            all.filter(|o| self.fires.destroyed(o.id() as i64)).count() as f32
        };
        let costs = awards::Costs {
            injured: count("person injuries") + count("lying there"),
            dead: count("person deaths") + count("dead there"),
            houses: burnt(&|o| o.house),
            vehicles: burnt(&|o| o.vehicle),
            objects: burnt(&|o| !o.house && !o.vehicle),
            time: self.state.time / 60.0,
            budget: self.spent() as f32,
        };
        if let Some(s) = self.world.as_ref().and_then(|w| w.map.scoring) {
            println!("{costs:?}");
            return awards::result(&s, &costs);
        }
        // the map doesn't say: people first
        let died = costs.dead;
        let people = (self.rescued as f32 + died).max(1.0);
        let persons = 1.0 - (died / people).min(1.0);
        let things = (1.0 - 0.05 * (costs.houses + costs.vehicles + costs.objects)).max(0.0);
        awards::Result {
            persons: Some(persons),
            things: Some(things),
            total: 0.65 * persons + 0.35 * things,
            ..Default::default()
        }
    }

    /// What the mission has cost so far.
    fn spent(&self) -> i64 {
        let budget = self.run.as_ref().map_or(0, |r| r.info.budget);
        (budget - self.hud.money).max(0)
    }

    pub(super) fn finish(&mut self, won: bool) {
        let mut result = self.score();
        let rating = match self.hears("GetRating") {
            true => self.mission_call(Vec3::ZERO, "GetRating", Vec::new()),
            false => None,
        };
        let rating = rating.map_or(1.0, |v| v.as_float()) as f32;
        result.total = if won {
            (result.total * rating).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let efficiency = result.total;
        self.supervisor.silence();
        let (mut reason, mut comment) = (String::new(), String::new());
        let say = |app: &mut App, method: &str, args| {
            let id = app.mission_call(Vec3::ZERO, method, args)?.as_str();
            // scripts answer UNKNOWN when they don't know either
            let text = app.texts.get(&id).cloned()?;
            if app.clip_of(&id).is_some() {
                app.comment(&id, text.clone());
            }
            Some(text)
        };
        if won {
            let part = |k: Option<f32>| Value::Float(k.unwrap_or(1.0) as f64);
            let scoring = Value::new_struct(
                "MissionScoring",
                vec![
                    ("Efficiency", Value::Float(efficiency as f64)),
                    ("PersonResult", part(result.persons)),
                    ("ThingsResult", part(result.things)),
                ],
            );
            comment = say(self, "GetSuccessComment", vec![scoring]).unwrap_or_default();
        } else {
            reason = say(self, "GetFailReason", Vec::new()).unwrap_or_default();
            comment = say(self, "GetFailComment", Vec::new()).unwrap_or(comment);
        }
        println!(
            "mission {} after {:.0} s: {}% {reason} {comment}",
            if won { "won" } else { "lost" },
            self.state.time,
            (efficiency * 100.0) as i32
        );
        self.state.view = None;
        self.state.pursuit = Default::default();
        let spent = self.spent();
        let Some(run) = &mut self.run else { return };
        let mission = run.info.name.clone();
        run.outcome = Some(Outcome {
            won,
            reason,
            comment,
            result,
            time: self.state.time,
            spent,
            awards: Vec::new(),
        });
        if won {
            self.missions_done.insert(mission.clone());
            let new = self.keep_result(&mission, efficiency);
            if let Some(o) = self.run.as_mut().and_then(|r| r.outcome.as_mut()) {
                o.awards = new;
            }
        }
        self.audio.music_level(if won { 0.7 } else { 0.6 });
    }

    /// Where the player looks from, for scripts.
    pub(super) fn view(&self) -> View {
        View::of(&self.camera)
    }

    /// Injured persons, those in the water, the dead and so on as the map has them.
    pub(super) fn person_as_placed(p: &mut Person, start: &oe_formats::e4m::PersonStart) {
        const INJUREREASON_DROWN: u8 = 4;
        p.health.drain = start.drain;
        p.health.gain = start.gain;
        p.health.poison = start.poison;
        p.equipment = start.equipment as i64;
        match start.state {
            1 | 2 => p.health.injure(start.life.clamp(MAX_LIFE * 0.05, MAX_LIFE)),
            3 => {
                p.health.injured = true;
                p.health.life = 0.0;
            }
            _ => {}
        }
        // INJUREREASON_CONTAM_…: hurt by something they still carry along
        p.drowning = start.reason == INJUREREASON_DROWN;
        p.health.contaminated |= start.state != 0 && (5..=7).contains(&start.reason);
    }

    // ---- on screen ----------------------------------------------------------

    /// The bars of a cut scene; true when the HUD should stay away.
    pub(super) fn cut_scene_bars(&self, ui: &egui::Ui, rect: Rect) -> bool {
        if !self.state.bars && !self.state.cut_scene {
            return false;
        }
        let h = rect.height() * 0.11;
        let p = ui.painter();
        for y in [rect.top(), rect.bottom() - h] {
            let bar = Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), h));
            p.rect_filled(bar, 0.0, Color32::BLACK);
        }
        true
    }

    /// The order before the mission, and the result after it.
    pub(super) fn mission_windows(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let Some(run) = &self.run else { return };
        if run.outcome.is_none() && !run.briefing {
            if let Some(t) = self.state.count_down {
                ui.painter().text(
                    rect.center_top() + Vec2::new(0.0, 64.0),
                    Align2::CENTER_TOP,
                    format!("{:02}:{:02}", t as u32 / 60, t as u32 % 60),
                    FontId::proportional(34.0),
                    Color32::from_rgb(255, 90, 70),
                );
            }
            return;
        }
        let (info, outcome) = (run.info.clone(), run.outcome.clone());
        let title = self.mission_title(&info);
        let map = info.map.clone();
        let next = self
            .campaign
            .iter()
            .position(|m| m.name == info.name)
            .and_then(|i| self.campaign.get(i + 1))
            .map(|m| m.index);
        let order = self.text(&format!("ID_{:02}", info.index));
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_black_alpha(130));
        let ctx = ui.ctx().clone();
        let (mut begin, mut again, mut onward, mut menu) = (false, false, false, false);
        egui::Area::new(egui::Id::unique("mission"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(8.0)
                    .inner_margin(24.0)
                    .show(ui, |ui| {
                        ui.set_width(560.0);
                        let Some(o) = &outcome else {
                            ui.label(RichText::new(&title).size(26.0).strong());
                            ui.add_space(10.0);
                            ui.label(RichText::new(&order).size(16.0));
                            ui.add_space(8.0);
                            let money = hud_game::format_money(info.budget);
                            ui.label(RichText::new(format!("Budget: {money}")).color(WARN));
                            ui.add_space(14.0);
                            begin = Self::big_button(ui, "Start", true).clicked();
                            return;
                        };
                        let (head, color) = if o.won {
                            ("ID_MISSION_SUCCEEDED", Color32::from_rgb(120, 220, 130))
                        } else {
                            ("ID_MISSION_FAILED", Color32::from_rgb(255, 100, 80))
                        };
                        let head = self.text(head);
                        ui.label(RichText::new(head).size(28.0).strong().color(color));
                        ui.label(RichText::new(&title).size(16.0).color(Color32::GRAY));
                        ui.add_space(10.0);
                        if !o.reason.is_empty() {
                            ui.label(RichText::new(&o.reason).size(17.0).strong());
                        }
                        if !o.comment.is_empty() && o.comment != o.reason {
                            ui.label(RichText::new(&o.comment).size(15.0));
                        }
                        ui.add_space(10.0);
                        let (m, s) = (o.time as u32 / 60, o.time as u32 % 60);
                        let time = format!("{m}:{s:02}");
                        let money = hud_game::format_money(o.spent);
                        if o.won {
                            let percent = |k: f32| format!("{:.0}%", k * 100.0);
                            let r = o.result;
                            let id = "ID_MISSIONRESULT_";
                            let person = r.persons.map(percent).unwrap_or_default();
                            let thing = r.things.map(percent).unwrap_or_default();
                            for (what, name, shown, k) in [
                                ("TIME", "Time", time, r.time),
                                ("BUDGET", "Budget", money, r.budget),
                                ("PREVENTEDPERSONDAMAGE", "People", person, r.persons),
                                ("PREVENTEDPROPERTYDAMAGE", "Property", thing, r.things),
                                ("TOTALEFFICIENCY", "Total", percent(r.total), Some(r.total)),
                            ] {
                                if let Some(k) = k {
                                    let what = format!("{id}{what}");
                                    self.result_row(ui, (&what, name), &shown, k);
                                }
                            }
                            for a in &o.awards {
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    if let Some(t) = self.award_picture(ui.ctx(), a, 90.0) {
                                        ui.add(t);
                                    }
                                    let text = RichText::new(self.text(&a.text)).size(18.0);
                                    ui.label(text.strong().color(WARN));
                                });
                            }
                        } else {
                            ui.label(format!("{time} · {money}"));
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            let b = |t: &str| egui::Button::new(RichText::new(t).size(17.0));
                            menu = ui.add(b("Missions")).clicked();
                            again = ui.add(b("Play again")).clicked();
                            if o.won && next.is_some() {
                                onward = ui.add(b("Next mission")).clicked();
                            }
                        });
                    });
            });
        if begin {
            if let Some(r) = &mut self.run {
                r.briefing = false;
            }
        } else if again {
            self.again = true;
            self.start_loading(&ctx, &map, &title);
        } else if let (true, Some(next)) = (onward, next) {
            self.start_round(&ctx, next);
        } else if menu {
            if info.last && outcome.is_some_and(|o| o.won) {
                self.show_film("Video/outro.mpg");
            }
            self.run = None;
            self.screen = Screen::Campaign;
        }
    }

    /// Is the mission waiting for the player to read something?
    pub(super) fn mission_waits(&self) -> bool {
        let run = self.run.as_ref();
        run.is_some_and(|r| r.briefing || r.outcome.is_some()) || self.round_waits()
    }

    pub(super) fn campaign_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let rounds = self.missions_with_rounds();
        let missions: Vec<_> = self
            .campaign
            .iter()
            .map(|m| {
                let order = self.text(&format!("ID_{:02}", m.index));
                let order = order.split('\n').next().unwrap_or_default().to_string();
                let done = self.missions_done.contains(&m.name);
                let round = rounds.contains(&m.index).then_some(m.index);
                let best = self.best.get(&m.name).copied();
                (
                    self.mission_title(m),
                    order,
                    m.map.clone(),
                    (done, best),
                    round,
                )
            })
            .collect();
        let message = self.message.clone();
        let have = self
            .awards_earned()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let have: Vec<_> = have
            .iter()
            .filter_map(|a| Some((self.award_picture(&ctx, a, 60.0)?, self.text(&a.text))))
            .collect();
        let (back, choice) = Self::page(ui, "Campaign", |ui| {
            if !have.is_empty() {
                ui.horizontal(|ui| {
                    for (t, text) in &have {
                        ui.add(t.clone()).on_hover_text(text);
                    }
                });
            }
            if missions.is_empty() {
                ui.label("This game or mod has no missions.");
            }
            if let Some((m, c)) = &message {
                ui.label(RichText::new(m).color(*c));
            }
            let (mut choice, mut town) = (None, None);
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.set_width(760.0);
                for (n, (title, order, map, done, round)) in missions.iter().enumerate() {
                    let r = egui::Frame::new()
                        .fill(Color32::from_rgba_premultiplied(30, 34, 44, 200))
                        .corner_radius(6.0)
                        .inner_margin(10.0)
                        .show(ui, |ui| {
                            ui.set_width(720.0);
                            ui.horizontal(|ui| {
                                let nr = RichText::new(format!("{n:>2}")).size(18.0).color(ACCENT);
                                ui.label(nr);
                                ui.label(RichText::new(title).size(18.0).strong());
                                if done.0 {
                                    let green = Color32::from_rgb(120, 220, 130);
                                    let how = match done.1 {
                                        Some(k) => format!("done · {:.0}%", k * 100.0),
                                        None => "done".into(),
                                    };
                                    ui.label(RichText::new(how).color(green));
                                }
                                let right = egui::Layout::right_to_left(egui::Align::Center);
                                ui.with_layout(right, |ui| {
                                    let b = egui::Button::new("In town first");
                                    let tip = "Free play with tasks, before this mission";
                                    if round.is_some() && ui.add(b).on_hover_text(tip).clicked() {
                                        town = *round;
                                    }
                                });
                            });
                            ui.label(RichText::new(order).small().color(Color32::GRAY));
                        })
                        .response
                        .interact(egui::Sense::click());
                    if r.clicked() {
                        choice = Some((map.clone(), title.clone()));
                    }
                    ui.add_space(5.0);
                }
            });
            (choice, town)
        });
        if back {
            self.screen = Screen::Menu;
        }
        let (choice, town) = choice;
        if let Some(n) = town {
            self.start_round(&ctx, n);
        } else if let Some((path, label)) = choice {
            self.start_loading(&ctx, &path, &label);
        }
    }

    /// (test) let every mission run for a while and report what its script
    /// could not do; `map` alone when one is loaded already.
    /// `OE_ORDERS=Pull:Plank,…`: everybody who can carries out the command
    /// on the thing (or person) of that name.
    fn test_orders(&mut self) {
        let Ok(orders) = std::env::var("OE_ORDERS") else {
            return;
        };
        let ours = self.vehicles.iter().filter(|v| v.selectable);
        for v in ours.map(|v| v.id).collect::<Vec<_>>() {
            self.unload(v);
        }
        for _ in 0..90 {
            self.simulate(1.0 / 30.0);
        }
        for order in orders.split(',') {
            let (command, name) = order.split_once(':').unwrap_or((order, ""));
            let objects = self.world.as_ref().map(|w| w.map.objects.clone());
            let place = objects
                .unwrap_or_default()
                .iter()
                .enumerate()
                .find_map(|(i, o)| {
                    let id = crate::fire::OBJECT_ID_BASE as i64 + i as i64;
                    let hit = o.name.eq_ignore_ascii_case(name);
                    hit.then(|| (id, Vec3::from(o.position)))
                });
            let person = self
                .persons
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(name));
            let person = person.map(|p| (p.id as i64, p.position.extend(0.0)));
            let Some((id, at)) = person.or(place) else {
                println!("{order}: nothing with that name");
                continue;
            };
            let on_foot = self.persons.iter().filter(|p| p.on_foot() && p.selectable);
            let crew: Vec<u32> = on_foot.map(|p| p.id).collect();
            let able = crew.into_iter().find(|&p| {
                let all = self.unit_commands(p);
                all.iter().any(|c| c.eq_ignore_ascii_case(command))
            });
            self.selected_persons = able.into_iter().collect();
            // no time for the walk
            let nav = self.world.as_ref().map(|w| w.nav_person.clone());
            let near = nav.map(|n| n.near_road(at.truncate() + glam::Vec2::new(150.0, 150.0)));
            if let (Some(p), Some(near)) =
                (self.persons.iter_mut().find(|p| Some(p.id) == able), near)
            {
                p.position = near;
            }
            let ok = self.run_command(command, Some(id), at);
            println!("{order}: {ok}");
            for _ in 0..8 * 30 {
                self.simulate(1.0 / 30.0);
            }
        }
    }

    pub(super) fn test_mission(&mut self) {
        let secs: f32 = std::env::var("OE_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(60.0);
        self.test_orders();
        let solved = std::env::var("OE_SOLVED").is_ok_and(|v| v == "1");
        for n in 0..(secs * 30.0) as usize {
            self.simulate(1.0 / 30.0);
            // as if the units did all the work: does the mission end well?
            if solved && n > 300 && n % 30 == 0 {
                for id in self
                    .fires
                    .objects
                    .iter()
                    .map(|o| o.id())
                    .collect::<Vec<_>>()
                {
                    self.fires.quench(id as i64);
                }
                let hurt = self
                    .persons
                    .iter()
                    .filter(|p| p.health.injured || p.drowning);
                let ids: Vec<i64> = hurt.map(|p| p.id as i64).collect();
                self.leaving.extend(ids);
                for p in &mut self.persons {
                    p.health.contaminated = false;
                }
            }
        }
        let texts: Vec<String> = self
            .objectives
            .iter()
            .map(|o| format!("[{}] {}", if o.1 { "x" } else { " " }, self.text(&o.0)))
            .collect();
        println!("objectives: {}", texts.join(" | "));
        let count = |n: &str| crate::mission::count_persons(n, &self.persons).unwrap_or(0);
        let burning = self.fires.objects.iter();
        println!(
            "after {:.0} s: {} injured, {} dead, {} burning, {} follow a path, timers {:?}",
            self.state.time,
            count("injured persons"),
            count("dead persons"),
            burning
                .filter(|o| self.fires.is_burning(o.id() as i64))
                .count(),
            self.state.followers.len(),
            self.state
                .timers
                .iter()
                .map(|t| &t.name)
                .collect::<HashSet<_>>(),
        );
        println!("not known: {:?}", self.unknown);
    }
}

/// What is at a place of the parameters of an `ActionCallback`.
fn parameter(data: &Value, n: usize) -> Option<Value> {
    let field = |v: &Value, name: &str| match v {
        Value::Struct(_, map) => map.borrow().get(name).cloned(),
        _ => None,
    };
    let at = |v: Value, i: usize| match v {
        Value::Array(items) => items.borrow().get(i).cloned(),
        _ => None,
    };
    at(field(&at(field(data, "Parameters")?, n)?, "pValue")?, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_campaign_in_order() {
        let all = read_campaign(
            r#"<campaign>
            <mission name="B" index="5" order="8" budget="40000" map="mod:Maps/m05.e4m" script="mod:Scripts/5.script"/>
            <mission name="A" index="17" order="2" budget="0" transevac="1" transevacBudget="25000" map="mod:Maps/m17.e4m" script="mod:Scripts/17.script"/>
            <mission name="T" index="21" order="99999" tutorial="1" budget="1" map="mod:Maps/tutorial.e4m" script="x"/>
            </campaign>"#,
        );
        let names: Vec<&str> = all.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["T", "A", "B"]);
        assert_eq!(all[1].budget, 25000);
        assert_eq!(all[2].map, "maps/m05.e4m");
    }

    #[test]
    fn reads_texts() {
        let mut t = Texts::new();
        read_strings(
            "<strings>\n<string name=\"A\">One\\ntwo &amp; three</string>\n<string  name = \"B\"></string></strings>",
            &mut t,
        );
        assert_eq!(t["A"], "One\ntwo & three");
        assert_eq!(t["B"], "");
    }
}
