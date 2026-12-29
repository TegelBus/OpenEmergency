//! (test) Play the game from the command line: `--scenario play` with the
//! steps in `OE_DO`, separated by semicolons. (Part of `App`.)
//!
//! - `sel <what>` selects a unit, `add <what>` one more, `out` lets a crew
//!   get out, `crew` selects everybody on foot nearby;
//! - `cam <x>,<y>,<far>,<turn>` moves the camera by that much; the picture
//!   at the end is taken from there,
//! - `cmd <command> [<what>]` gives an order, `click <what>` is a right
//!   click there, `ground <x>,<y>` one on the ground, from the selection;
//! - `wait <seconds>`, `list` shows the orders there are, `state [<what>]`
//!   how things are, `look <what>` points the camera there;
//! - `trial <n> <of>` tries every order of the units on many targets (one
//!   part of the units), to find what scripts need and do not get;
//! - `alarms <n> <of>` gives (one part of) the alarms of a mod, one after
//!   the other, and sends whoever came back to the station;
//! - `nav <what>` draws where vehicles (`#`: not) and persons (`+`: only
//!   they) can go there;
//! - `press <x>,<y>` is a real click on the screen, `rpress` a right one,
//!   `hover` only points, `rest <n>` lets so many pictures pass; what comes after waits for it;
//! - `timer <name>` lets a timer of the mission go off, or lists them
//! - `event <tag>` lets something happen (free play), `burn <what>` sets
//!   something on fire, `hurt <what>` injures somebody, `time <hh:mm>`.
//!
//! `<what>` is an id, `me`, or a part of the name or the prototype of the
//! nearest vehicle, person or object.

use super::*;

impl App {
    /// Goals, and where there is still work.
    fn mission_so_far(&self) -> String {
        let goals = self.objectives.iter();
        let goals = goals.map(|o| {
            let done = if o.1 { "x" } else { " " };
            format!("[{done}] {} ({})", self.text(&o.0), o.0)
        });
        let goals: Vec<String> = goals.collect();
        let place = |id: i64, at: Vec3| format!("{id} ({:.0},{:.0})", at.x, at.y);
        let who = |fits: &dyn Fn(&&Person) -> bool| {
            let all = self.persons.iter().filter(|p| fits(p));
            let all: Vec<String> = all.map(|p| place(p.id as i64, p.center())).collect();
            format!("{}: {}", all.len(), all.join(" "))
        };
        let fires = self.fires.objects.iter();
        let fires = fires.filter(|o| self.fires.is_burning(o.id() as i64));
        let fires: Vec<String> = fires.map(|o| place(o.id() as i64, o.center)).collect();
        format!(
            "after {:.0} s, over {:?}\n    goals {}\n    hurt {}\n    dead {}\n    contaminated {}\n    gangsters {}\n    fires {}: {}",
            self.state.time,
            self.run.as_ref().and_then(|r| r.outcome.as_ref()).map(|o| o.won),
            goals.join(" | "),
            who(&|p| p.health.injured && !p.health.dead()),
            who(&|p| p.health.dead()),
            who(&|p| p.health.contaminated),
            who(&|p| p.role == 3),
            fires.len(),
            fires.join(" "),
        )
    }

    fn play_step(&mut self, secs: f32) {
        if self.is_guest() {
            // there time passes at the host's
            self.play_one("watch", &secs.to_string());
            return;
        }
        for _ in 0..(secs * 30.0) as usize {
            self.simulate(1.0 / 30.0);
        }
    }

    /// Where the selection is, or the camera looks.
    fn play_from(&self) -> V2 {
        let id = self.selected_ids().first().copied();
        id.and_then(|id| self.place_of(id))
            .map_or(self.camera.target, |m| m.w_axis.truncate())
            .truncate()
    }

    /// Id and place of what is meant.
    fn play_find(&self, what: &str) -> Option<(i64, Vec3)> {
        let from = self.play_from();
        let mut found: Vec<(i64, Vec3, bool)> = Vec::new();
        if let Ok(id) = what.parse::<i64>() {
            let at = self.place_of(id as u32)?;
            return Some((id, at.w_axis.truncate()));
        }
        // a spot on the ground
        if let Some((x, y)) = what.strip_prefix('@').and_then(|w| w.split_once(',')) {
            let (x, y) = (x.trim().parse().ok()?, y.trim().parse().ok()?);
            let z = self.world.as_ref()?.map.top_at(x, y);
            return Some((FLOOR_ID, Vec3::new(x, y, z)));
        }
        if what == "me" {
            let id = *self.selected_ids().first()?;
            return Some((id as i64, self.place_of(id)?.w_axis.truncate()));
        }
        // the car somebody stole
        if what == "stolen" {
            let v = self.vehicles.iter().find(|v| v.stolen)?;
            return Some((v.id as i64, v.position.extend(v.transform.w_axis.z)));
        }
        // and where it will be in a moment
        if what == "ahead" {
            let v = self.vehicles.iter().find(|v| v.stolen)?;
            let at = v.path.get(v.next + 7).or(v.path.last())?;
            return Some((FLOOR_ID, at.extend(0.0)));
        }
        // what the first event is about
        if what == "event" {
            let i = self.street.incidents.first()?;
            let id = i.object.or(i.repairs.first().copied());
            let [x, y] = i.at;
            return Some((id.map_or(FLOOR_ID, i64::from), Vec3::new(x, y, 0.0)));
        }
        // what burns in the first event that is a fire, and beside it
        if matches!(what, "fire" | "kerb") {
            let all = self.street.incidents.iter();
            let id = all.flat_map(|i| &i.fires).next().copied()? as i64;
            let at = self.fires.nearest_fire(id, from.extend(0.0))?;
            if what == "fire" {
                return Some((id, at));
            }
            let nav = &self.world.as_ref()?.nav;
            let far = |p: V2| p.distance(at.truncate()) > 1100.0;
            return Some((
                FLOOR_ID,
                nav.nearest_where(at.truncate(), far)?.extend(at.z),
            ));
        }
        // who the first event is about, and the car they are stuck in
        if matches!(what, "victim" | "culprit" | "crash") {
            let i = self.street.incidents.first()?;
            let id = *match what {
                "culprit" => i.culprits.first()?,
                // or whose body it is
                _ => i.patients.first().or(i.repairs.first())?,
            };
            let p = self.persons.iter().find(|p| p.id == id)?;
            if what == "crash" {
                let v = p.trapped_in?;
                return Some((v as i64, self.place_of(v)?.w_axis.truncate()));
            }
            return Some((id as i64, p.center()));
        }
        // the house the first event's person may jump from
        if what == "house" {
            let at = self.street.incidents.first()?.at;
            let world = self.world.as_ref()?;
            let far =
                |h: &&oe_assets::house::House| h.jump.map_or(f32::MAX, |j| j.distance(at.into()));
            let h = world
                .houses
                .iter()
                .min_by(|a, b| far(a).total_cmp(&far(b)))?;
            let id = crate::fire::OBJECT_ID_BASE as i64 + h.object as i64;
            return Some((id, h.jump?.extend(0.0)));
        }
        // whoever needs a doctor most nearby
        if what == "patient" {
            let hurt = self.persons.iter().filter(|p| p.is_down() && p.role != 2);
            let far = |p: &&Person| p.position.distance(from);
            let p = hurt.min_by(|a, b| far(a).total_cmp(&far(b)))?;
            return Some((p.id as i64, p.center()));
        }
        let what = what.to_lowercase();
        let named = |n: &str| n.eq_ignore_ascii_case(&what);
        let is = |p: &str| p.to_lowercase().contains(&what);
        for v in &self.vehicles {
            if named(&v.name) || is(&v.asset.prototype) || is(&v.unit) {
                let at = v.position.extend(v.transform.w_axis.z);
                found.push((v.id as i64, at, named(&v.name)));
            }
        }
        for p in self.persons.iter().filter(|p| p.on_foot()) {
            if named(&p.name) || is(&p.asset.prototype) || is(&p.unit) {
                let at = p.position.extend(p.transform.w_axis.z);
                found.push((p.id as i64, at, named(&p.name)));
            }
        }
        for t in self.things.list.iter().filter(|t| !t.gone) {
            if is(&t.prototype) {
                found.push((t.id as i64, t.transform.w_axis.truncate(), false));
            }
        }
        for d in &self.dummies {
            if named(&d.name) || is(&d.name) {
                found.push((d.id as i64, d.position, named(&d.name)));
            }
        }
        if let Some(w) = &self.world {
            for h in &w.houses {
                let o = &w.map.objects[h.object];
                if named(&o.name) || is(&o.prototype) {
                    let id = crate::fire::OBJECT_ID_BASE as i64 + h.object as i64;
                    found.push((id, Vec3::from(o.position), named(&o.name)));
                }
            }
        }
        if what == "fire" {
            for o in &self.fires.objects {
                if self.fires.is_burning(o.id() as i64) {
                    found.push((o.id() as i64, o.center, true));
                }
            }
        }
        let far = |p: &Vec3| p.truncate().distance(from);
        found
            .into_iter()
            .min_by(|a, b| (!a.2, far(&a.1)).partial_cmp(&(!b.2, far(&b.1))).unwrap())
            .map(|f| (f.0, f.1))
    }

    fn play_state(&self, id: i64) -> String {
        let lit = |m: &std::collections::HashMap<String, bool>| {
            let mut on: Vec<_> = m.iter().map(|(k, v)| format!("{k}={}", *v as u8)).collect();
            on.sort();
            on.join(" ")
        };
        if let Some(v) = self.vehicles.iter().find(|v| v.id as i64 == id) {
            let inside: Vec<&str> = self
                .persons
                .iter()
                .filter(|p| p.in_vehicle == Some(v.id))
                .map(|p| p.unit.as_str())
                .collect();
            return format!(
                "vehicle {} \"{}\" {} at ({:.0}, {:.0}) turned {:.0}, speed {:.0}/{:.0}, blue {} light {} blink {} siren {} hidden {} doing {} (+{}), inside [{}], parts [{}], energy {:.0}, wreck {}, corner {}/{} at {:?}, held {:.1}, squeeze {:.1}, installed {}",
                v.id, v.name, v.asset.prototype.rsplit('/').next().unwrap_or(""),
                v.position.x, v.position.y, v.heading.to_degrees(), v.speed, v.max_speed,
                v.blue_lights as u8, v.light_on as u8, v.blinker, v.siren as u8, v.hidden as u8,
                v.actions.current_name(), v.actions.queue.len(),
                inside.join(","), lit(&v.script.children), v.energy, v.wreck,
                v.next, v.path.len(), v.path.get(v.next).map(|p| p.round()), v.held, v.squeeze, v.installed
            );
        }
        let object = usize::try_from(id - crate::fire::OBJECT_ID_BASE as i64);
        let houses = self.world.as_ref().map_or(&[][..], |w| &w.houses[..]);
        let at = houses.iter().position(|h| object == Ok(h.object));
        if let Some((n, h)) = at.map(|n| (n, &houses[n])) {
            let door = |d: &oe_assets::house::HouseDoor| (d.child, d.entrance, d.center.round());
            return format!(
                "house {id} open {} locked {} accessible {} entrance {:?} doors {:?}",
                self.open_houses.contains(&n),
                self.locks.houses.contains(&n),
                h.accessible,
                h.entrance,
                h.doors.iter().map(door).collect::<Vec<_>>()
            );
        }
        if let Some(p) = self.persons.iter().find(|p| p.id as i64 == id) {
            return format!(
                "person {} \"{}\" {} at ({:.0}, {:.0}, {:.0}) anim {}, holds {}, hose {:?}, in {:?}, house {:?}, doing {} (+{}), life {:.0} hurt {} held by {:?}/{:?}, role {}, hidden {}, parts [{}]",
                p.id, p.name, p.asset.prototype.rsplit('/').next().unwrap_or(""),
                p.position.x, p.position.y, p.transform.w_axis.z, p.anim,
                p.equipment, p.hose, p.in_vehicle, p.house, p.actions.current_name(),
                p.actions.queue.len(), p.health.life, p.health.injured as u8,
                p.carried_by, p.arrested_by, p.role, p.hidden as u8,
                lit(&p.script.children)
            );
        }
        if let Some(t) = self.things.get(id) {
            let at = t.transform.w_axis;
            return format!(
                "thing {id} {} at ({:.0}, {:.0}, {:.0}) gone {} hidden {} burning {}",
                t.prototype,
                at.x,
                at.y,
                at.z,
                t.gone,
                t.hidden,
                self.fires.is_burning(id)
            );
        }
        match self.place_of(id as u32) {
            Some(at) => format!("{id} at {}", at.w_axis.truncate().round()),
            None => format!("{id}: nothing"),
        }
    }

    /// The nearest targets of many kinds.
    fn trial_targets(&self) -> Vec<(i64, Vec3)> {
        let from = self.play_from();
        let far = |p: &Vec3| p.truncate().distance(from);
        let nearest = |all: Vec<(i64, Vec3)>| {
            all.into_iter()
                .min_by(|a, b| far(&a.1).total_cmp(&far(&b.1)))
        };
        let mut found: Vec<Option<(i64, Vec3)>> = Vec::new();
        for ours in [true, false] {
            let all = self.vehicles.iter().filter(|v| v.selectable == ours);
            found.push(nearest(all.map(|v| (v.id as i64, v.center())).collect()));
        }
        for role in 0..8 {
            for hurt in [true, false] {
                let all = self.persons.iter().filter(|p| p.on_foot() && !p.hidden);
                let all = all.filter(|p| p.role == role && p.health.injured == hurt);
                let at = |p: &Person| (p.id as i64, p.transform.w_axis.truncate());
                found.push(nearest(all.map(at).collect()));
            }
        }
        found.push(self.play_find("fire"));
        found.push(self.play_find("hydrant"));
        found.push(self.play_find("tree"));
        let ground = (from + V2::new(300.0, 200.0)).extend(0.0);
        found.push(Some((FLOOR_ID, ground)));
        let mut found: Vec<_> = found.into_iter().flatten().collect();
        found.dedup_by_key(|f| f.0);
        found
    }

    /// Try all orders of the selected unit.
    fn trial_of(&mut self, said: &mut Vec<String>) {
        let Some(me) = self.selected_ids().first().copied() else {
            return;
        };
        let names = self.unit_commands(me);
        let mut idle = Vec::new();
        for name in names {
            let mut done = 0;
            for (id, at) in self.trial_targets() {
                self.selected = None;
                self.selected_persons.clear();
                if self.persons.iter().any(|p| p.id == me) {
                    self.selected_persons.push(me);
                } else {
                    self.selected = Some(me);
                }
                if self.run_command(&name, Some(id), at) {
                    done += 1;
                    self.play_step(2.0);
                }
                if done > 2 {
                    break;
                }
            }
            let own = self.place_of(me).map(|m| m.w_axis.truncate());
            if let Some(at) = own {
                self.selected = self.vehicles.iter().any(|v| v.id == me).then_some(me);
                if self.run_command(&name, Some(me as i64), at) {
                    done += 1;
                    self.play_step(3.0);
                }
            }
            if done == 0 {
                idle.push(name);
            }
        }
        said.push(idle.join(" "));
    }

    /// `only`: just this one, and tell how it goes.
    fn alarms(&mut self, n: usize, of: usize, only: Option<&str>) -> String {
        let mut all: Vec<(String, u32)> = Vec::new();
        let ids = self.vehicles.iter().map(|v| v.id);
        let ids: Vec<u32> = ids.chain(self.persons.iter().map(|p| p.id)).collect();
        for id in ids {
            for c in self.unit_commands(id) {
                if c.to_lowercase().starts_with("alarm") && all.iter().all(|a| a.0 != c) {
                    all.push((c, id));
                }
            }
        }
        all.sort();
        if let Some(only) = only {
            all.retain(|a| a.0 == only);
        }
        let to = self.camera.target;
        let mut said = vec![format!("{} alarms", all.len())];
        for (name, who) in all.into_iter().skip(n).step_by(of.max(1)) {
            self.selected = None;
            self.selected_persons.clear();
            if self.persons.iter().any(|p| p.id == who) {
                self.selected_persons.push(who);
            } else {
                self.selected = Some(who);
            }
            let from: Vec<(u32, V2)> = self.vehicles.iter().map(|v| (v.id, v.position)).collect();
            let people = self.persons.len();
            let ok = self.run_command(&name, Some(FLOOR_ID), to);
            let heard = self.toast.take().map(|t| t.0);
            if !ok {
                said.push(format!("{name}: no {}", heard.unwrap_or_default()));
                continue;
            }
            // whoever was sent and not on the way before
            let mut mine: Vec<u32> = Vec::new();
            for _ in 0..16 {
                self.play_step(5.0);
                if !mine.is_empty() {
                    break;
                }
                let moved = |v: &&Vehicle| {
                    let was = from.iter().find(|f| f.0 == v.id);
                    v.selectable && was.is_none_or(|f| f.1.distance(v.position) > 50.0)
                };
                mine = self.vehicles.iter().filter(moved).map(|v| v.id).collect();
            }
            let new = self.persons.len() - people.min(self.persons.len());
            for _ in 0..50 {
                self.play_step(2.0);
                if only.is_some() {
                    let all: Vec<String> =
                        mine.iter().map(|i| self.play_state(*i as i64)).collect();
                    said.extend(all);
                }
                let still = |v: &Vehicle| v.is_moving() || !v.actions.is_idle();
                if !self
                    .vehicles
                    .iter()
                    .any(|v| mine.contains(&v.id) && still(v))
                {
                    break;
                }
            }
            let mut line = format!("{name}: +{new} persons");
            for id in mine {
                let Some(v) = self.vehicles.iter().find(|v| v.id == id) else {
                    continue;
                };
                let left = v.position.distance(to.truncate());
                let inside = self.persons.iter().filter(|p| p.rides_in(id)).count();
                line += &format!(", {} {:.0} m off with {inside}", v.name, left / 100.0);
                let post = from.iter().find(|f| f.0 == id).map(|f| f.1);
                self.selected_persons.clear();
                self.selected = Some(id);
                if self.run_command("ParkAtBase", Some(id as i64), to) {
                    for _ in 0..50 {
                        self.play_step(2.0);
                        if only.is_some() {
                            said.push(format!("back: {}", self.play_state(id as i64)));
                        }
                        let v = self.vehicles.iter().find(|v| v.id == id);
                        if v.is_none_or(|v| !v.is_moving() && v.actions.is_idle()) {
                            break;
                        }
                    }
                    let v = self.vehicles.iter().find(|v| v.id == id);
                    line += &match (v, post) {
                        (Some(v), Some(p)) => {
                            let inside = self.persons.iter().filter(|p| p.rides_in(id)).count();
                            format!(
                                " (back, {:.0} m from its place, {inside} inside)",
                                v.position.distance(p) / 100.0
                            )
                        }
                        (Some(_), None) => " (back)".into(),
                        _ => " (gone)".into(),
                    };
                } else {
                    line += " (no way back)";
                }
            }
            if let Some(h) = heard {
                line += &format!(" [{h}]");
            }
            said.push(line);
        }
        said.join("\n")
    }

    fn trial(&mut self, n: usize, of: usize) -> String {
        let mut said = Vec::new();
        let mut asked: std::collections::BTreeSet<String> = Default::default();
        for i in (0..self.catalog.len()).skip(n).step_by(of.max(1)) {
            let at = self.camera.target;
            self.order_unit(i, at);
            let name = self.catalog[i].name.clone();
            let Some(v) = self.vehicles.last().map(|v| v.id) else {
                continue;
            };
            if self.selected != Some(v) {
                continue;
            }
            self.play_one("place", "");
            let mut said_here = Vec::new();
            let before = self.unknown.clone();
            self.play_one("out", "");
            let mut crew = self.selected_persons.clone();
            crew.dedup_by_key(|id| {
                self.persons
                    .iter()
                    .find(|p| p.id == *id)
                    .map(|p| p.unit.clone())
            });
            for p in crew.into_iter().take(3) {
                self.selected = None;
                self.selected_persons = vec![p];
                self.trial_of(&mut said_here);
            }
            self.selected_persons.clear();
            self.selected = Some(v);
            self.trial_of(&mut said_here);
            asked.extend(self.unknown.difference(&before).cloned());
            said.push(format!("{name}: {}", said_here.join(" | ")));
            let last = self.vehicles.len();
            self.vehicles.retain(|x| x.id != v);
            if last == self.vehicles.len() {
                said.push("  (it is gone)".into());
            }
        }
        said.push(format!("not known: {asked:?}"));
        said.join("\n")
    }

    pub(super) fn test_play(&mut self) {
        let steps = std::env::var("OE_DO").unwrap_or_default();
        for step in steps.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let (verb, rest) = step.split_once(' ').unwrap_or((step, ""));
            let rest = rest.trim();
            // from the first click on, steps wait for the screen
            let mouse = ["press", "rpress", "hover", "rest"].contains(&verb);
            if mouse || !self.hud.presses.is_empty() {
                self.hud.presses.push_back((step.to_string(), 0));
                continue;
            }
            let answer = self.play_one(verb, rest);
            println!(
                "> {step}{}{answer}",
                if answer.is_empty() { "" } else { ": " }
            );
            if let Some((t, _)) = self.toast.take() {
                println!("  [{t}]");
            }
            for t in self.supervisor.heard() {
                println!("  supervisor: [{t}]");
            }
        }
    }

    /// Move and click the mouse for `press <x>,<y>`, `rpress` (right) and
    /// `hover`, one thing per frame like a hand does.
    pub(super) fn press(&mut self, input: &mut egui::RawInput) {
        if self.screen != Screen::InGame {
            return;
        }
        let Some((step, stage)) = self.hud.presses.front_mut() else {
            return;
        };
        let (verb, rest) = step.split_once(' ').unwrap_or((step, ""));
        let button = match verb {
            "press" => Some(egui::PointerButton::Primary),
            "rpress" => Some(egui::PointerButton::Secondary),
            "hover" => None,
            "rest" => {
                *stage = stage.saturating_add(1);
                return;
            }
            _ => return,
        };
        let at = rest.split_once(',').and_then(|(x, y)| {
            let (x, y) = (x.trim().parse().ok()?, y.trim().parse().ok()?);
            Some(Pos2::new(x, y))
        });
        let pos = at.unwrap_or_default();
        *stage += 1;
        if *stage == 1 {
            input.events.push(egui::Event::PointerMoved(pos));
        }
        if let Some(button) = button.filter(|_| [3, 5].contains(stage)) {
            input.events.push(egui::Event::PointerButton {
                pos,
                button,
                pressed: *stage == 3,
                modifiers: egui::Modifiers::NONE,
            });
        }
    }

    /// Are all clicks done? Says what each did, and takes the steps between.
    pub(super) fn pressed(&mut self) -> bool {
        let Some((step, stage)) = self.hud.presses.front().cloned() else {
            return true;
        };
        let (verb, rest) = step.split_once(' ').unwrap_or((step.as_str(), ""));
        let mouse = ["press", "rpress", "hover", "rest"].contains(&verb);
        // a tooltip takes a moment
        let frames = match verb {
            "hover" => 120,
            "rest" => rest.parse().unwrap_or(60),
            _ => 8,
        };
        if mouse && stage < frames {
            return false;
        }
        // the mouse stays there for the picture
        if verb == "hover" && self.hud.presses.len() == 1 {
            return true;
        }
        self.hud.presses.pop_front();
        let answer = match mouse {
            true if verb == "rest" => {
                let r = self.world_renderer.lock().unwrap();
                r.as_ref().map_or(String::new(), |r| r.finer())
            }
            true => self.hud_so_far(),
            false => self.play_one(verb, rest),
        };
        println!("> {step}: {answer}");
        if let Some((t, _)) = self.toast.as_ref() {
            println!("  [{t}]");
        }
        false
    }

    fn hud_so_far(&self) -> String {
        let h = &self.hud;
        let cam = self.camera.target;
        format!(
            "menu {:?} page {} equipment {} targeting {:?} placing {:?} selected {:?} closed nav {} info {} map {} store {} filters {:?} cams {:?} goals hidden {} speed {} paused {} camera {:.0},{:.0}",
            h.menu,
            h.page,
            h.equipment,
            self.targeting,
            self.placing.map(|i| &self.catalog[i].name),
            self.selected_ids(),
            h.nav_closed,
            h.info_closed,
            h.radar_closed,
            h.group_store,
            h.radar_hide,
            h.cams.map(|c| c.is_some()),
            self.state.lesson.goals_hidden,
            self.game_speed,
            self.paused_by_speed,
            cam.x,
            cam.y,
        )
    }

    fn play_one(&mut self, verb: &str, rest: &str) -> String {
        let me = self.selected_ids().first().copied();
        match verb {
            "wait" => {
                self.play_step(rest.parse().unwrap_or(1.0));
                String::new()
            }
            // until somebody does something, e.g. "until usehose"
            "until" => {
                for n in 0..120 {
                    if self.persons.iter().any(|p| p.busy_anim == Some(rest)) {
                        return format!("after {n} s");
                    }
                    self.play_step(1.0);
                }
                "never".into()
            }
            "sel" | "add" => {
                if rest == "none" {
                    self.selected = None;
                    self.selected_persons.clear();
                    self.group.clear();
                    return String::new();
                }
                let Some((id, _)) = self.play_find(rest) else {
                    return "not found".into();
                };
                let id = id as u32;
                if verb == "sel" {
                    self.selected = None;
                    self.selected_persons.clear();
                    self.group.clear();
                }
                if self.persons.iter().any(|p| p.id == id) {
                    self.selected_persons.push(id);
                } else {
                    self.selected = Some(id);
                }
                self.play_state(id as i64)
            }
            "out" => {
                let Some(v) = me else { return "nobody".into() };
                self.call(players::CallFor::Unload(v));
                self.play_step(3.0);
                self.play_one("crew", "")
            }
            "crew" => {
                let at = self.play_from();
                let on_foot = |p: &&Person| p.on_foot() && p.selectable && p.role == 2;
                let near = self.persons.iter().filter(on_foot);
                self.selected_persons = near
                    .filter(|p| p.position.distance(at) < 1200.0)
                    .map(|p| p.id)
                    .collect();
                self.selected = None;
                let all: Vec<String> = self
                    .selected_persons
                    .iter()
                    .filter_map(|id| self.persons.iter().find(|p| p.id == *id))
                    .map(|p| format!("{} {}", p.id, p.unit))
                    .collect();
                all.join(", ")
            }
            "cmd" => {
                let (name, what) = rest.split_once(' ').unwrap_or((rest, ""));
                let target = match what {
                    "" => None,
                    w => match self.play_find(w) {
                        Some(t) => Some(t),
                        None => return format!("no {w}"),
                    },
                };
                let at = target.map_or(Vec3::ZERO, |t| t.1);
                match target {
                    // the host has to say when it is not possible
                    Some((id, at)) if self.is_guest() || name.starts_with("alarm") => {
                        self.aim_command(name, id, at)
                    }
                    _ => self.run_command(name, target.map(|t| t.0), at),
                }
                .to_string()
            }
            // the same, by the first one that knows this command
            // `as 1 cmd …`: a step by somebody else who plays along
            "as" => {
                let (who, what) = rest.split_once(' ').unwrap_or((rest, "sel"));
                let (verb, rest) = what.split_once(' ').unwrap_or((what, ""));
                let said = self.as_player(who.parse().unwrap_or(1), |a| a.play_one(verb, rest));
                let i = self.seats.iter_mut().find(|s| !s.notes.is_empty());
                let notes = i.map(|s| std::mem::take(&mut s.notes)).unwrap_or_default();
                format!("{said} {notes:?}")
            }
            "owner" => match self.play_find(rest) {
                Some((id, _)) => match self.state.owners.get(&(id as u32)) {
                    Some(n) => format!("player {n}"),
                    None => "free".into(),
                },
                None => "not found".into(),
            },
            "any" => {
                let name = rest.split(' ').next().unwrap_or_default();
                let all = self.vehicles.iter().map(|v| v.id);
                let all: Vec<u32> = all.chain(self.persons.iter().map(|p| p.id)).collect();
                // not the extras of the map
                let extra = |id: u32| self.persons.iter().any(|p| p.id == id && p.role != 2);
                let knows =
                    |id: &&u32| !extra(**id) && self.unit_commands(**id).iter().any(|c| c == name);
                let Some(id) = all.iter().find(knows).copied() else {
                    return "nobody knows that".into();
                };
                let who = self.play_one("sel", &id.to_string());
                format!("{} {who}", self.play_one("cmd", rest))
            }
            "click" => match self.play_find(rest) {
                Some((id, at)) => self.default_command(id, at).to_string(),
                None => "not found".into(),
            },
            "ground" => {
                let mut n = rest.split(',').filter_map(|n| n.trim().parse::<f32>().ok());
                let (Some(x), Some(y)) = (n.next(), n.next()) else {
                    return "where?".into();
                };
                let z = self.world.as_ref().map_or(0.0, |w| w.map.top_at(x, y));
                self.default_command(FLOOR_ID, Vec3::new(x, y, z))
                    .to_string()
            }
            "list" => {
                let all: Vec<String> = self.available_commands().into_iter().map(|c| c.0).collect();
                all.join(" ")
            }
            // how the orders show: name, picture, text
            "icons" => {
                let all = self.available_commands().into_iter().map(|(name, icon)| {
                    let text = self.texts.get(&name).map_or("", |t| t.as_str());
                    format!("\n    {name} | {icon} | {text}")
                });
                all.collect()
            }
            "nav" => {
                let (Some((_, at)), Some(w)) = (self.play_find(rest), self.world.clone()) else {
                    return "not found".into();
                };
                let mut out = String::new();
                for y in (-24..=24).rev() {
                    out.push('\n');
                    for x in -50..=50 {
                        let p = at.truncate() + V2::new(x as f32, y as f32 * 2.0) * 25.0;
                        let v = self.vehicles.iter().any(|v| v.position.distance(p) < 26.0);
                        out.push(match (w.nav.is_free(p), w.nav_person.is_free(p)) {
                            _ if v => 'V',
                            (true, true) => '.',
                            (false, true) => '+',
                            (true, false) => '-',
                            // below a bridge
                            _ if w.nav.is_free_below(p) => 'U',
                            _ if w.nav_person.is_free_below(p) => 'u',
                            _ => '#',
                        });
                    }
                }
                out
            }
            // the height of the ground: one letter or digit for every 60 cm
            "heights" => {
                let (Some((_, at)), Some(w)) = (self.play_find(rest), self.world.clone()) else {
                    return "not found".into();
                };
                let mut out = String::new();
                for y in (-24..=24).rev() {
                    out.push('\n');
                    for x in -50..=50 {
                        let p = at.truncate() + V2::new(x as f32, y as f32 * 2.0) * 25.0;
                        let k = (w.map.height_at(p.x, p.y) + 2000.0) / 60.0;
                        out.push(char::from_digit((k.max(0.0) as u32).min(35), 36).unwrap_or('?'));
                    }
                }
                out
            }
            // units whose crew knows a command
            "who" => {
                let catalog = self.catalog.clone();
                let mut all = Vec::new();
                for u in &catalog {
                    for (c, _) in &u.personnel {
                        let same = |p: &&UnitEntry| p.id.eq_ignore_ascii_case(c);
                        let Some(p) = self.personnel.iter().find(same).cloned() else {
                            continue;
                        };
                        let knows = |a: Arc<PersonAsset>| a.commands.iter().any(|c| c == rest);
                        if self.person_asset(&p.prototype).is_some_and(knows) {
                            all.push(format!("{}: {c}", u.key));
                        }
                    }
                }
                all.dedup();
                all.join(", ")
            }
            // the timers of the mission; one of them goes off now
            "timer" => {
                let all = &mut self.state.timers;
                if let Some(t) = all.iter_mut().find(|t| t.name.eq_ignore_ascii_case(rest)) {
                    t.left = 0.0;
                    return format!("{} goes off", t.name);
                }
                // one that was not started yet: `timer name!`
                if let Some(name) = rest.strip_suffix('!') {
                    self.state
                        .events
                        .push(crate::mission::Event::Timer(name.into(), 0.0));
                    return format!("{name} goes off");
                }
                let all: Vec<_> = all.iter().map(|t| (&t.name, t.left as i32)).collect();
                format!("{all:?}")
            }
            // an event of free play, by its tag
            "event" => {
                let Some(e) = self.street.params.any_event(rest) else {
                    return "no such event".into();
                };
                let at = self.announce(&e);
                self.test_look = at.or(self.test_look);
                match at {
                    Some(at) => format!("at {}", at.round()),
                    None => "not possible here".into(),
                }
            }
            // everything that goes on is over
            "solve" => {
                self.street.incidents.clear();
                format!("at {:.0} s", self.sim_time)
            }
            "round" => self.round_state(),
            "mission" => self.mission_so_far(),
            // send what was chosen with `menu` to the rallying point
            "rally" => match (self.placing.take(), self.rally()) {
                (Some(i), Some(to)) => {
                    let key = self.catalog[i].key.clone();
                    let ok = self.call(players::CallFor::Send {
                        unit: key,
                        crew: None,
                        to,
                    });
                    if ok {
                        format!("{to}")
                    } else {
                        "no".into()
                    }
                }
                _ => "no".into(),
            },
            // … or to a place
            "send" => match (self.play_find(rest), self.placing) {
                (Some((_, to)), Some(i)) if self.may_send(to) => {
                    self.placing = None;
                    let key = self.catalog[i].key.clone();
                    let ok = self.call(players::CallFor::Send {
                        unit: key,
                        crew: None,
                        to,
                    });
                    if ok {
                        String::new()
                    } else {
                        "no".into()
                    }
                }
                _ => "no".into(),
            },
            "buy" => self
                .call(players::CallFor::Buy(rest.to_string()))
                .to_string(),
            "sell" => self
                .call(players::CallFor::Sell(rest.to_string()))
                .to_string(),
            // a unit from the menu: `from_base <unit> <where to>`
            "from_base" => {
                let (unit, to) = rest.rsplit_once(' ').unwrap_or((rest, "@0,0"));
                let Some((_, to)) = self.play_find(to) else {
                    return "where?".into();
                };
                let unit = unit.to_string();
                let crew = None;
                self.call(players::CallFor::Send { unit, crew, to })
                    .to_string()
            }
            // vehicles that stand in each other, or on somebody who lies there
            "overlap" => {
                let there = |v: &&Vehicle| !v.hidden && v.loaded_on.is_none() && v.flight.is_none();
                let all: Vec<&Vehicle> = self.vehicles.iter().filter(there).collect();
                // how deep the box of `v` reaches over `at`, a little inside its edges
                let over = |v: &Vehicle, at: Vec3| {
                    let p = v.transform.inverse().transform_point3(at) - v.asset.center;
                    let half = v.asset.size * 0.5 - Vec3::splat(15.0);
                    (half.x - p.x.abs()).min(half.y - p.y.abs())
                };
                let edge = |v: &Vehicle| -> Vec<Vec3> {
                    let half = v.asset.size * 0.5;
                    let steps = [-1.0f32, -0.5, 0.0, 0.5, 1.0];
                    let all = steps.iter().flat_map(|x| steps.map(|y| (*x, y)));
                    all.map(|(x, y)| {
                        let p = v.asset.center + Vec3::new(half.x * x, half.y * y, 0.0);
                        v.transform.transform_point3(p)
                    })
                    .collect()
                };
                let mut out = Vec::new();
                for (i, a) in all.iter().enumerate() {
                    for b in &all[i + 1..] {
                        if !(a.selectable || b.selectable)
                            || a.position.distance(b.position) > 2000.0
                        {
                            continue;
                        }
                        let one = edge(a).into_iter().map(|p| over(b, p));
                        let deep = one.chain(edge(b).into_iter().map(|p| over(a, p)));
                        let deep = deep.fold(0.0, f32::max);
                        if deep > 0.0 {
                            let still =
                                |v: &Vehicle| if v.is_moving() { "drives" } else { "stands" };
                            out.push(format!(
                                "{} {} {} in {} {} {} by {deep:.0} cm at {}",
                                a.id,
                                a.unit,
                                still(a),
                                b.id,
                                b.unit,
                                still(b),
                                a.position.round()
                            ));
                        }
                    }
                }
                for p in self.persons.iter().filter(|p| p.is_down() && p.on_foot()) {
                    for v in all.iter().filter(|v| p.trapped_in != Some(v.id)) {
                        let deep = over(v, p.position.extend(v.transform.w_axis.z));
                        if deep > 0.0 && p.carried_by.is_none() {
                            out.push(format!("{} {} on {} by {deep:.0} cm", v.id, v.unit, p.id));
                        }
                    }
                }
                let stands = |p: &&Person| p.role == 1 && p.on_foot() && !p.is_down();
                let stands = self.persons.iter().filter(stands);
                for p in stands.filter(|p| !p.is_moving() && p.house.is_none()) {
                    for v in all.iter().filter(|v| v.selectable) {
                        let deep = over(v, p.position.extend(v.transform.w_axis.z));
                        if deep > 0.0 {
                            out.push(format!("{} stands in {} {}", p.id, v.id, v.unit));
                        }
                    }
                }
                format!("{}\n    {}", out.len(), out.join("\n    "))
            }
            "dismiss" => match me {
                Some(id) => self.call(players::CallFor::Home(id)).to_string(),
                None => "nobody".into(),
            },
            // start hosting and wait up to `rest` seconds for a guest to join
            "wait_guest" => {
                let secs: f32 = rest.parse().unwrap_or(25.0);
                let ctx = self.ctx.clone();
                if !self.is_hosting() {
                    self.start_hosting();
                }
                let steps = (secs * 50.0) as usize;
                for _ in 0..steps {
                    self.net_poll(&ctx);
                    if self.net_guest_count() > 0 {
                        return format!("{} joined", self.net_guest_count());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                "timed out".into()
            }
            // run `game_secs` of live simulation at `speed`x while streaming to guests
            "live" => {
                let mut parts = rest.split_whitespace();
                let game_secs: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(60.0);
                let speed: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(4.0);
                let ctx = self.ctx.clone();
                let wall_dt = 1.0 / 30.0;
                let sim_dt = (wall_dt * speed).min(0.1);
                let steps = (game_secs / sim_dt).round() as usize;
                let sleep_dur = std::time::Duration::from_secs_f32(wall_dt);
                let mut next_tick = std::time::Instant::now();
                for _ in 0..steps {
                    self.simulate(sim_dt);
                    self.net_poll(&ctx);
                    self.net_host_step(wall_dt);
                    next_tick += sleep_dur;
                    let now = std::time::Instant::now();
                    if next_tick > now {
                        std::thread::sleep(next_tick - now);
                    } else {
                        next_tick = now;
                    }
                }
                format!("{game_secs:.0}s at {speed:.1}x ({})", self.net_stats_line())
            }
            // a guest plays along for this many seconds
            "watch" => {
                let ctx = self.ctx.clone();
                for _ in 0..(rest.parse().unwrap_or(1.0) * 30.0) as usize {
                    std::thread::sleep(std::time::Duration::from_millis(33));
                    self.net_poll(&ctx);
                    if !self.is_guest() {
                        return "the host is gone".into();
                    }
                    self.net_guest_step(0.033);
                }
                self.toast.as_ref().map_or(String::new(), |t| t.0.clone())
            }
            // let final network packets & guest interpolation settle, dump positions, close
            "settle" => {
                let wall_secs: f32 = rest.parse().unwrap_or(2.0);
                let ctx = self.ctx.clone();
                let steps = (wall_secs * 50.0) as usize;
                for _ in 0..steps {
                    self.net_poll(&ctx);
                    self.net_host_step(0.02);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                let stats = self.net_stats_line();
                println!("NET_STATS: {stats}");
                self.print_net_dump("HOST");
                self.stop_net("test_done");
                stats
            }
            "answer" => {
                self.answer(rest == "yes");
                String::new()
            }
            // the end of the mission: `finish won`
            "finish" => {
                self.finish(rest == "won");
                String::new()
            }
            // everybody selected gets the next one in their hands
            "hold" => {
                let all = self.selected_persons.clone();
                for (id, what) in all.into_iter().zip(rest.split_whitespace().cycle()) {
                    let what = self.consts.as_mut().and_then(|c| c.get(what)).unwrap_or(0);
                    if let Some(p) = self.person_mut(id) {
                        p.equipment = what;
                    }
                }
                String::new()
            }
            "goals" => {
                let l = &mut self.state.lesson;
                l.goals_hidden = !l.goals_hidden && !l.goals_locked;
                String::new()
            }
            "home" => {
                self.look_home();
                String::new()
            }
            // press a button of the bar: `bar cmd:Aim`
            "bar" => {
                self.slot_clicked(rest);
                String::new()
            }
            // move the camera: ground x, y, height, turn
            // `view x,y,far,yaw,pitch`: look from there, whatever happened before
            "view" => {
                let mut n: Vec<f32> = rest.split(',').filter_map(|n| n.parse().ok()).collect();
                if rest.starts_with("traffic,") {
                    // where most cars are near each other
                    let at: Vec<V2> = self
                        .vehicles
                        .iter()
                        .filter(|v| v.ambient)
                        .map(|v| v.position)
                        .collect();
                    let near = |a: &V2| at.iter().filter(|b| b.distance(*a) < 1200.0).count();
                    if let Some(a) = at.iter().max_by_key(|a| near(a)) {
                        n.splice(0..0, [a.x, a.y]);
                    }
                }
                if let [x, y, far, yaw, pitch] = n[..] {
                    let z = self.camera.target.z;
                    self.camera.target = Vec3::new(x, y, z);
                    self.camera.distance = far;
                    self.camera.yaw = yaw.to_radians();
                    self.camera.pitch = pitch.to_radians();
                    self.test_view = Some(self.camera);
                }
                String::new()
            }
            "cam" => {
                let n: Vec<f32> = rest
                    .split(',')
                    .filter_map(|n| n.trim().parse().ok())
                    .collect();
                if let [x, y, far, turn] = n[..] {
                    self.camera.target += Vec3::new(x, y, 0.0);
                    self.camera.distance += far;
                    self.camera.yaw += turn.to_radians();
                    self.test_view = Some(self.camera);
                }
                let c = &self.camera;
                let (far, yaw) = (c.distance, c.yaw.to_degrees());
                format!("at {} from {far:.0} cm, turned {yaw:.0}", c.target.round())
            }
            "save" => {
                self.save_game(rest);
                format!("as {rest}")
            }
            // the first who has something to say, in this group
            "speak" => {
                let all = self.persons.iter();
                let all = all.filter(|p| rest.is_empty() || p.talk.as_deref() == Some(rest));
                let all: Vec<(u32, V2)> = all.map(|p| (p.id, p.position)).collect();
                let said = all
                    .into_iter()
                    .find_map(|(id, at)| Some((self.speak(id)?, at)));
                self.test_look = said.as_ref().map(|s| s.1).or(self.test_look);
                format!("{said:?}")
            }
            "money" => {
                self.hud.money = rest.parse().unwrap_or(self.hud.money);
                format!("{}", self.hud.money)
            }
            "task" => match self.buy_task(rest.parse().unwrap_or(0)) {
                true => format!("done, {} left", self.hud.money),
                false => "no".into(),
            },
            "events" => {
                let all = self.street.incidents.iter();
                let all = all.filter(|i| rest.is_empty() || i.tag == rest).map(|i| {
                    let who = i.patients.iter().chain(&i.culprits);
                    let who: Vec<String> = who.map(|id| self.play_state(*id as i64)).collect();
                    let what = (&i.fires, &i.repairs, i.car, i.object);
                    let how = (i.age.round(), i.step, i.wait.round(), i.lost);
                    format!("{} {how:?} {what:?}\n      {}", i.tag, who.join("\n      "))
                });
                all.collect::<Vec<_>>().join("\n    ")
            }
            "alarms" => {
                let mut n = rest.split(' ').filter_map(|n| n.parse().ok());
                let only = Some(rest).filter(|r| r.starts_with('a'));
                self.alarms(n.next().unwrap_or(0), n.next().unwrap_or(1), only)
            }
            "trial" => {
                let mut n = rest.split(' ').filter_map(|n| n.parse().ok());
                self.trial(n.next().unwrap_or(0), n.next().unwrap_or(1))
            }
            // also those that do not show
            "has" => me.map_or(String::new(), |id| self.unit_commands(id).join(" ")),
            "state" if rest.is_empty() => {
                let all = self.selected_ids();
                let all: Vec<String> = all.iter().map(|i| self.play_state(*i as i64)).collect();
                all.join("\n    ")
            }
            "state" => match self.play_find(rest) {
                Some((id, at)) => match self.play_state(id) {
                    s if s.ends_with("nothing") => format!("{id} at {}", at.round()),
                    s => s,
                },
                None => "not found".into(),
            },
            "weather" => {
                let all = &self.street.params.climate;
                match all.iter().position(|c| c.name == rest) {
                    Some(k) => {
                        self.street.climate = super::sky::Changing::start(k);
                        String::new()
                    }
                    None => format!("no {rest}"),
                }
            }
            "idlers" => self.idlers(),
            "fear" => self.frightened(),
            "folk" => self.folk(rest),
            "traffic" => {
                let cars: Vec<_> = self.vehicles.iter().filter(|v| v.ambient).collect();
                let mut slow: Vec<_> = cars.iter().filter(|v| v.waiting > 10.0).collect();
                slow.sort_by(|a, b| b.waiting.total_cmp(&a.waiting));
                let first = units::in_front(&self.vehicles);
                let first: std::collections::HashMap<u32, _> =
                    self.vehicles.iter().map(|v| v.id).zip(first).collect();
                // those who wait for something else than a car that waits
                let heads = slow.iter().filter(|v| {
                    let f = first.get(&v.id).copied().flatten();
                    f.is_none_or(|f| cars.iter().all(|c| c.id != f.1 || c.id > v.id))
                });
                let heads: Vec<String> = heads
                    .map(|v| {
                        let gap = self.street.signals.gap(v);
                        let block = super::street::barrier_gap(v, &self.dummies);
                        let f = first.get(&v.id).copied().flatten();
                        format!(
                            "\n    {} at {:.0} for {:.0}s: in front {f:?}, light {gap:?}, block {block:?}, held up {:.1}, squeeze {:.1}, corner {:?}",
                            v.id, v.position, v.waiting, v.held_up, v.squeeze, v.path.get(v.next)
                        )
                    })
                    .collect();
                let worst = slow.iter().take(6);
                let worst: Vec<String> = worst
                    .map(|v| format!("{} at {:.0} {:.0}s", v.id, v.position, v.waiting))
                    .collect();
                format!(
                    "{} cars, {} wait: {}{}",
                    cars.len(),
                    slow.len(),
                    worst.join(", "),
                    heads.concat()
                )
            }
            "look" => match self.play_find(rest) {
                Some((_, at)) => {
                    self.test_look = Some(at.truncate());
                    self.camera.target = at;
                    self.camera.distance = 1100.0;
                    String::new()
                }
                None => "not found".into(),
            },
            // how hot it is there, and what makes it so
            "heat" => match self.play_find(rest) {
                Some((_, at)) => {
                    let z = self
                        .world
                        .as_ref()
                        .map_or(at.z, |w| w.map.top_at(at.x, at.y));
                    let all: Vec<_> = self.fires.points.iter().filter(|p| p.active()).collect();
                    let near = all.iter().min_by(|a, b| {
                        let far = |p: &&&crate::fire::FirePoint| p.world.distance(at);
                        far(a).total_cmp(&far(b))
                    });
                    format!(
                        "{:?}, {} points burn, nearest {:?}",
                        self.fires.heat_at(at.truncate().extend(z + 90.0)),
                        all.len(),
                        near.map(|p| (
                            p.world.round(),
                            p.inner,
                            p.outer,
                            p.temp,
                            p.material.max_temp
                        ))
                    )
                }
                None => "not found".into(),
            },
            "burn" => match self.play_find(rest) {
                // whatever is nearest to a spot, all of it
                Some((FLOOR_ID, at)) => {
                    let far = |o: &crate::fire::FireObject| o.center.distance(at) - o.radius;
                    let all = self.fires.objects.iter();
                    let near = all.min_by(|a, b| far(a).total_cmp(&far(b)));
                    let Some((id, what)) = near.map(|o| (o.id() as i64, o.prototype.clone()))
                    else {
                        return "nothing".into();
                    };
                    format!("{what} {}", self.fires.ignite(id, true))
                }
                Some((id, _)) => self.fires.ignite(id, false).to_string(),
                None => "not found".into(),
            },
            "hurt" => match self.play_find(rest) {
                Some((id, _)) => {
                    if let Some(p) = self.person_mut(id as u32) {
                        p.stop();
                        p.ambient = false;
                        p.health.injure(700.0);
                    }
                    self.play_state(id)
                }
                None => "not found".into(),
            },
            "units" => {
                let all: Vec<String> = self
                    .catalog
                    .iter()
                    .map(|u| format!("{}={}", u.key, u.name))
                    .collect();
                all.join(", ")
            }
            // the unit with this key gets somebody else on board
            "along" => {
                let (key, who) = rest.split_once(' ').unwrap_or((rest, ""));
                let same = |u: &&UnitEntry| u.name.eq_ignore_ascii_case(key);
                let unit = self.catalog.iter().find(same).cloned();
                unit.is_some_and(|u| self.take_along(&u, who)).to_string()
            }
            "menu" => {
                self.placing = self.find_unit(rest);
                if rest.starts_with("btn") {
                    self.hud.menu = Some(rest.to_string());
                }
                String::new()
            }
            // what the map calls its objects, lines and people
            "names" => {
                let Some(w) = self.world.clone() else {
                    return String::new();
                };
                let bare = |n: &str| {
                    let n = n.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
                    n.to_lowercase()
                };
                let mut all = std::collections::BTreeMap::new();
                let objects = w.map.objects.iter().map(|o| ("object", bare(&o.name)));
                let lines = w.map.paths.iter().map(|o| ("line", bare(&o.name)));
                for n in objects.chain(lines).filter(|n| !n.1.is_empty()) {
                    *all.entry(n).or_insert(0) += 1;
                }
                let doors = |ground: bool| {
                    let has = |h: &&oe_assets::house::House| {
                        h.entrance.is_some_and(|e| e.ground == ground)
                    };
                    w.houses.iter().filter(has).count()
                };
                let pads = w.houses.iter().filter(|h| h.jump.is_some()).count();
                let list = all.iter().filter(|a| a.0 .1.contains(rest));
                let list: Vec<_> = list.map(|(n, c)| format!("{} {}={c}", n.0, n.1)).collect();
                let (low, high) = (doors(true), doors(false));
                format!(
                    "doors {low}, upstairs {high}, pads {pads}; {}",
                    list.join(", ")
                )
            }
            // who comes along with a unit: `seats 030RHF DOG_LEADER`
            "seats" => {
                let mut words = rest.split_whitespace().map(str::to_uppercase);
                let unit = words.next().unwrap_or_default();
                self.crews
                    .insert(unit, words.map(|w| w.replace('_', " ")).collect());
                String::new()
            }
            "order" => {
                let key = |u: &UnitEntry| {
                    u.key.eq_ignore_ascii_case(rest) || u.name.eq_ignore_ascii_case(rest)
                };
                let Some(i) = self.catalog.iter().position(key) else {
                    return "no such unit".into();
                };
                let at = self.camera.target;
                self.order_unit(i, at);
                match self.vehicles.last() {
                    // no need to wait until it is there
                    Some(v) if Some(v.id) == self.selected => self.play_state(v.id as i64),
                    _ => "not sent".into(),
                }
            }
            // `pause ask`: with the question of the first time
            "pause" => {
                self.paused = true;
                self.sharpen_ask = rest == "ask";
                String::new()
            }
            // `hud off`: a picture of the world alone
            "hud" => {
                self.state.lesson.no_hud = rest == "off";
                String::new()
            }
            // the selected vehicle drops what it does and brakes
            "halt" => {
                let v = self.vehicles.iter_mut().find(|v| Some(v.id) == me);
                if let Some(v) = v {
                    v.actions.clear();
                    v.actions.interrupted = true;
                }
                self.play_one("state", "")
            }
            "place" => {
                // right there, or to where the camera looks
                let at = match self.play_find(rest) {
                    Some((_, at)) if !rest.is_empty() => at.truncate(),
                    _ => self.camera.target.truncate(),
                };
                let world = self.world.clone();
                let taken: Vec<V2> = self.vehicles.iter().map(|v| v.position).collect();
                if let (Some(w), Some(id)) = (world, me) {
                    let free = |p: V2| taken.iter().all(|t| t.distance(p) > 700.0);
                    let spot = w.nav.nearest_where(at, free).unwrap_or(at);
                    if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == id) {
                        v.speed = 0.0;
                        v.stop();
                        v.position = spot;
                        v.update_transform(&w.map);
                    }
                }
                self.play_one("state", "")
            }
            "time" => {
                if let Some(t) = sky::time_of_day(rest) {
                    self.state.clock = t;
                }
                String::new()
            }
            _ => "?".into(),
        }
    }
}
