//! The rounds between the missions of the campaign: free play in a part of
//! the town, with tasks of `Specs/campaign_params.xml`. Vehicles and training
//! to buy, or a number of events to solve; then the next mission is there.
//! (Part of `App`.)

use super::*;
use crate::events::Params;
use oe_formats::emitter::xml_tags;
use oe_formats::modinfo::decode_text;
use serde::{Deserialize, Serialize};

const MAP: &str = "Maps/campaign.e4m";
const FILE: &str = "Specs/campaign_params.xml";

#[derive(Debug, Clone, PartialEq)]
enum Goal {
    /// Buy a vehicle, by the id of its unit.
    Vehicle(String),
    /// Train a department or a kind of crew member up to a level.
    Training(String, i32),
    /// Solve this many events of a kind.
    Events(String, u32),
}

#[derive(Debug, Clone, PartialEq)]
struct Task {
    text: String,
    goal: Goal,
    price: i64,
    /// With this much money the supervisor has something to say.
    enough: i64,
    message: String,
}

/// The round before a mission, as the file has it.
#[derive(Debug, Clone, PartialEq, Default)]
struct Definition {
    /// Number of the mission that follows.
    mission: i32,
    intro: String,
    solved: String,
    tasks: Vec<Task>,
    /// Names of the areas of the map where things happen; none: everywhere.
    areas: Vec<String>,
    /// So many events at the same time once the first task is done.
    more: Option<usize>,
    /// All of its text, for the numbers of the events.
    text: String,
}

/// What the player did so far; this is saved.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Progress {
    pub mission: i32,
    done: Vec<bool>,
    solved: Vec<u32>,
    told: Vec<bool>,
    /// The player chose to go on in town for a while.
    stays: bool,
}

#[derive(Debug, Clone)]
pub struct Round {
    definition: Definition,
    pub(super) progress: Progress,
    /// The supervisor explains what to do.
    intro: bool,
    /// Whether the supervisor has said the first and the last text.
    said: [bool; 2],
    areas: Vec<Vec<[f32; 3]>>,
    general: String,
}

/// The general part of the file, and every round.
fn read_rounds(text: &str) -> (String, Vec<Definition>) {
    let mut parts = text.split("<Mission ");
    let general = parts.next().unwrap_or_default().to_string();
    let mut all = Vec::new();
    for part in parts {
        let end = part.find("</Mission>").unwrap_or(part.len());
        let text = format!("<Mission {}", &part[..end]);
        let mut d = Definition::default();
        let mut kind = 0;
        for t in xml_tags(&text) {
            let get = |a: &str| t.get(a).unwrap_or("").trim().to_string();
            let number = |a: &str| get(a).parse::<f32>().unwrap_or(0.0) as i64;
            let name = t.name.to_lowercase();
            if t.closing {
                continue;
            }
            match name.as_str() {
                "mission" => d.mission = number("index") as i32,
                "introtext" => d.intro = get("id"),
                "solvedtext" => d.solved = get("id"),
                "area" => d.areas.push(get("name")),
                "finalmaxconcurrentlyevents" => d.more = Some(number("value").max(0) as usize),
                "task" => {
                    kind = 0;
                    d.tasks.push(Task {
                        text: String::new(),
                        goal: Goal::Events(String::new(), 0),
                        price: 0,
                        enough: 0,
                        message: String::new(),
                    });
                }
                "type" => kind = number("value"),
                _ => {}
            }
            let Some(task) = d.tasks.last_mut() else {
                continue;
            };
            match (name.as_str(), kind) {
                ("text", _) => task.text = get("id"),
                ("vehicle", 1) => {
                    task.goal = Goal::Vehicle(get("id"));
                    task.price = number("price");
                }
                ("upgrade", 2) => {
                    task.goal = Goal::Training(get("id"), number("level") as i32);
                    task.price = number("price");
                }
                ("event", 3) => {
                    task.goal = Goal::Events(get("id"), number("number").max(1) as u32);
                }
                ("checkbudget", _) => task.enough = number("value"),
                ("specialmessage", _) => task.message = get("id"),
                _ => {}
            }
        }
        // one that was only half filled in
        d.tasks
            .retain(|t| !matches!(&t.goal, Goal::Events(tag, _) if tag.is_empty()));
        d.text = text;
        if !d.tasks.is_empty() {
            all.push(d);
        }
    }
    (general, all)
}

/// Does training of `group` count for this member of the crew?
fn trains(group: &str, unit: &UnitEntry) -> bool {
    let department = unit.department.to_uppercase();
    match group.to_uppercase().as_str() {
        // the German name, as in the texts
        "THW" => department == "TEC" || department == "THW",
        "FIRE DEPT" => department.starts_with("FIRE"),
        g => department == g || unit.id.eq_ignore_ascii_case(g),
    }
}

/// How much `unit` has learned from this training.
fn level(unit: &UnitEntry, bought: &[(String, i32)]) -> i32 {
    let own = bought.iter().filter(|b| trains(&b.0, unit));
    own.map(|b| b.1).max().unwrap_or(0)
}

/// Without a round, or areas for it, everywhere is fine.
pub(super) fn covers(round: &Option<Round>, at: V2) -> bool {
    let areas = round.as_ref().map(|r| &r.areas);
    areas.is_none_or(|a| a.is_empty() || a.iter().any(|a| crate::audio::inside(a, at)))
}

impl Round {
    fn params(&self) -> Params {
        let mut p = Params::parse(&self.general, &self.definition.text);
        // the number of events is what counts here
        p.limits = [f32::MAX; 3];
        if let (Some(n), true) = (
            self.definition.more,
            self.progress.done.iter().any(|done| *done),
        ) {
            p.together = n;
        }
        p
    }

    fn all_done(&self) -> bool {
        self.progress.done.iter().all(|d| *d)
    }
}

impl App {
    fn rounds(&self) -> (String, Vec<Definition>) {
        let Some(vfs) = self.vfs.as_ref().filter(|v| v.exists(MAP)) else {
            return Default::default();
        };
        let text = vfs.read(FILE).map(|d| decode_text(&d));
        read_rounds(&text.unwrap_or_default())
    }

    /// The missions that have a round before them.
    pub(super) fn missions_with_rounds(&self) -> Vec<i32> {
        self.rounds().1.iter().map(|d| d.mission).collect()
    }

    /// Everything the crews have learned when the mission with this number
    /// comes, or its round.
    fn training_before(&self, mission: i32, round: bool) -> Vec<(String, i32)> {
        let order = |n: i32| {
            let m = self.campaign.iter().find(|m| m.index == n);
            m.filter(|m| !m.tutorial).map(|m| m.order)
        };
        let Some(now) = order(mission) else {
            return Vec::new();
        };
        let (_, all) = self.rounds();
        let before = |d: &&Definition| match order(d.mission) {
            Some(o) if round => o < now,
            Some(o) => o <= now,
            None => false,
        };
        let tasks = all.iter().filter(before).flat_map(|d| &d.tasks);
        tasks
            .filter_map(|t| match &t.goal {
                Goal::Training(who, level) => Some((who.clone(), *level)),
                _ => None,
            })
            .collect()
    }

    /// Dress the crews by what they have learned.
    pub(super) fn train_crews(&mut self, mission: Option<i32>) {
        let mut bought = match (&self.round, mission) {
            (Some(r), _) => self.training_before(r.definition.mission, true),
            (None, Some(m)) => self.training_before(m, false),
            // whoever plays freely has a crew that has learned everything
            _ if self.freeplay => {
                for u in &mut self.personnel {
                    u.prototype = u.at_level(i32::MAX);
                }
                return;
            }
            _ => return,
        };
        if let Some(r) = &self.round {
            for (t, done) in r.definition.tasks.iter().zip(&r.progress.done) {
                if let (Goal::Training(who, level), true) = (&t.goal, done) {
                    bought.push((who.clone(), *level));
                }
            }
        }
        for u in &mut self.personnel {
            u.prototype = u.at_level(level(u, &bought));
        }
    }

    /// Get ready for the round before `mission`: true when there is one.
    fn prepare_round(&mut self, progress: Progress) -> bool {
        let (general, all) = self.rounds();
        let found = all.into_iter().find(|d| d.mission == progress.mission);
        let Some(definition) = found else {
            return false;
        };
        let n = definition.tasks.len();
        let mut progress = progress;
        progress.done.resize(n, false);
        progress.solved.resize(n, 0);
        progress.told.resize(n, false);
        self.next_round = Some(Round {
            definition,
            progress,
            intro: self.screenshot.is_none() || std::env::var("OE_INTRO").is_ok(),
            said: [false; 2],
            areas: Vec::new(),
            general,
        });
        self.challenge = false;
        true
    }

    /// Go to the round before a mission, or to the mission when it has none.
    pub(super) fn start_round(&mut self, ctx: &egui::Context, mission: i32) {
        let progress = Progress {
            mission,
            ..Default::default()
        };
        if self.prepare_round(progress) {
            let title = self.text("ID_STATIC_CAMPAIGN");
            let title = match title.starts_with("ID_") {
                true => "In town".to_string(),
                false => title,
            };
            self.start_loading(ctx, MAP, &title);
        } else {
            self.start_mission_nr(ctx, mission);
        }
    }

    /// Go on with a saved one.
    pub(super) fn resume_round(&mut self, progress: Progress) {
        self.prepare_round(progress);
        if let Some(r) = &mut self.next_round {
            r.intro = false;
        }
    }

    fn start_mission_nr(&mut self, ctx: &egui::Context, mission: i32) {
        let found = self.campaign.iter().find(|m| m.index == mission);
        let Some(m) = found.cloned() else { return };
        let title = self.mission_title(&m);
        self.start_loading(ctx, &m.map, &title);
    }

    /// The number of the mission before the one this round leads to: its
    /// vehicles are there already.
    pub(super) fn round_after(&self) -> Option<i32> {
        let next = self.round.as_ref()?.definition.mission;
        let at = self.campaign.iter().position(|m| m.index == next)?;
        let before = self.campaign[..at].iter().rev().find(|m| !m.tutorial);
        before.map(|m| m.index)
    }

    /// What was bought in this round comes into the menu.
    pub(super) fn add_bought(&self, vfs: &Vfs, catalog: &mut Vec<UnitEntry>) {
        let Some(r) = &self.round else { return };
        let tasks = r.definition.tasks.iter().zip(&r.progress.done);
        let bought: Vec<&String> = tasks
            .filter_map(|(t, done)| match &t.goal {
                Goal::Vehicle(id) if *done => Some(id),
                _ => None,
            })
            .collect();
        if bought.is_empty() {
            return;
        }
        for u in unit_catalog(vfs, Some(r.definition.mission)) {
            if bought.iter().any(|b| u.id.eq_ignore_ascii_case(b))
                && !catalog.iter().any(|c| c.id == u.id)
            {
                catalog.push(u);
            }
        }
        // the order of their folders: by department, then by number
        catalog.sort_by(|a, b| (&a.department, &a.key).cmp(&(&b.department, &b.key)));
    }

    /// The numbers of this round take the place of those of free play.
    pub(super) fn set_up_round(&mut self) {
        let Some(r) = &mut self.round else { return };
        if let Some(world) = &self.world {
            let names = &r.definition.areas;
            let all = world.map.areas.iter();
            r.areas = all
                .filter(|a| names.iter().any(|n| a.name.eq_ignore_ascii_case(n)))
                .map(|a| a.points.clone())
                .collect();
        }
        self.street.params = r.params();
        // look at the part of town it is about
        let Some(a) = r.areas.first().filter(|a| !a.is_empty()) else {
            return;
        };
        let sum: V2 = a.iter().map(|p| V2::new(p[0], p[1])).sum();
        let middle = sum / a.len() as f32;
        if let Some(world) = &self.world {
            let up = world.map.height_at(middle.x, middle.y);
            self.camera.target = middle.extend(up);
        }
    }

    /// Is this a place where events may happen?
    pub(super) fn in_quarter(&self, at: V2) -> bool {
        covers(&self.round, at)
    }

    /// An event has been solved.
    pub(super) fn round_event(&mut self, tag: &str) {
        let Some(r) = &mut self.round else { return };
        for (i, t) in r.definition.tasks.iter().enumerate() {
            if let Goal::Events(wanted, n) = &t.goal {
                if wanted.eq_ignore_ascii_case(tag) {
                    r.progress.solved[i] += 1;
                    r.progress.done[i] |= r.progress.solved[i] >= *n;
                }
            }
        }
    }

    /// Pay for a task.
    pub(super) fn buy_task(&mut self, n: usize) -> bool {
        let Some(r) = &mut self.round else {
            return false;
        };
        let Some(t) = r.definition.tasks.get(n) else {
            return false;
        };
        if r.progress.done[n] || matches!(t.goal, Goal::Events(..)) || self.hud.money < t.price {
            return false;
        }
        self.hud.money -= t.price;
        r.progress.done[n] = true;
        self.street.params.together = r.params().together;
        match &t.goal {
            Goal::Vehicle(_) => {
                if let Some(vfs) = self.vfs.clone() {
                    self.fill_catalog(&vfs);
                }
            }
            _ => self.train_crews(None),
        }
        self.radio_call("Spawn");
        true
    }

    /// The supervisor speaks up when there is enough money for something.
    pub(super) fn round_step(&mut self) {
        let money = self.hud.money;
        let Some(r) = &mut self.round else { return };
        let mut said = None;
        for (i, t) in r.definition.tasks.iter().enumerate() {
            let there = t.enough > 0 && money >= t.enough;
            if there && !r.progress.told[i] && !r.progress.done[i] {
                r.progress.told[i] = true;
                said = Some(t.message.clone()).filter(|m| !m.is_empty());
            }
        }
        if let Some(m) = said {
            self.toast(m);
        }
    }

    /// Does the player have something to read?
    pub(super) fn round_waits(&self) -> bool {
        self.round
            .as_ref()
            .is_some_and(|r| r.intro || (r.all_done() && !r.progress.stays))
    }

    /// (test) the tasks and how far they are.
    pub(super) fn round_state(&self) -> String {
        let Some(r) = &self.round else {
            return "no round".into();
        };
        let lines = (0..r.definition.tasks.len()).map(|i| {
            let mark = if r.progress.done[i] { "x" } else { " " };
            format!("[{mark}] {}", self.task_text(r, i))
        });
        lines.collect::<Vec<_>>().join("\n    ")
    }

    fn task_text(&self, r: &Round, n: usize) -> String {
        let t = &r.definition.tasks[n];
        let number = match &t.goal {
            Goal::Events(_, n_all) => n_all.saturating_sub(r.progress.solved[n]).to_string(),
            _ => hud_game::format_money(t.price),
        };
        self.text(&t.text).replace("%d", &number)
    }

    /// The tasks on the right, and what the supervisor has to say.
    pub(super) fn round_windows(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let Some(r) = &self.round else { return };
        let ctx = ui.ctx().clone();
        let mission = r.definition.mission;
        if self.round_waits() {
            let done = !r.intro;
            let id = if done {
                &r.definition.solved
            } else {
                &r.definition.intro
            };
            let (id, text) = (id.clone(), self.text(id));
            let said = r.said[done as usize];
            if let (false, Some(r)) = (said, &mut self.round) {
                r.said[done as usize] = true;
                if self.clip_of(&id).is_some() {
                    self.comment(&id, text.clone());
                }
            }
            let next = self.campaign.iter().find(|m| m.index == mission);
            let next = next.map_or(String::new(), |m| self.mission_title(m));
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(130));
            let (mut on, mut mission_now) = (false, false);
            egui::Area::new(egui::Id::unique("round"))
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(&ctx, |ui| {
                    egui::Frame::new()
                        .fill(PANEL)
                        .corner_radius(8.0)
                        .inner_margin(24.0)
                        .show(ui, |ui| {
                            ui.set_width(560.0);
                            let head = if done { "A new mission" } else { "In town" };
                            ui.label(RichText::new(head).size(26.0).strong());
                            if done {
                                ui.label(RichText::new(&next).size(16.0).color(Color32::GRAY));
                            }
                            ui.add_space(10.0);
                            ui.label(RichText::new(&text).size(16.0));
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                let b = |t: &str| egui::Button::new(RichText::new(t).size(17.0));
                                let (stay, go) = match done {
                                    true => ("Stay in town", "To the mission"),
                                    false => ("Start", "Skip this, to the mission"),
                                };
                                if done {
                                    mission_now = ui.add(b(go)).clicked();
                                    on = ui.add(b(stay)).clicked();
                                } else {
                                    on = ui.add(b(stay)).clicked();
                                    mission_now = ui.add(b(go)).clicked();
                                }
                            });
                        });
                });
            if mission_now || on {
                self.supervisor.silence();
            }
            if mission_now {
                self.start_mission_nr(&ctx, mission);
            } else if let (true, Some(r)) = (on, &mut self.round) {
                r.intro = false;
                r.progress.stays = done;
            }
            return;
        }
        let tasks: Vec<(String, bool, Option<i64>)> = (0..r.definition.tasks.len())
            .map(|i| {
                let t = &r.definition.tasks[i];
                let price = match t.goal {
                    Goal::Events(..) => None,
                    _ => Some(t.price),
                };
                (self.task_text(r, i), r.progress.done[i], price)
            })
            .collect();
        let (ready, money) = (r.all_done(), self.hud.money);
        let (mut buy, mut go) = (None, false);
        egui::Area::new(egui::Id::unique("tasks"))
            .anchor(Align2::RIGHT_TOP, Vec2::new(-14.0, 40.0))
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(6.0)
                    .inner_margin(10.0)
                    .show(ui, |ui| {
                        ui.set_width(270.0);
                        for (i, (text, done, price)) in tasks.iter().enumerate() {
                            let color = match done {
                                true => Color32::from_rgb(120, 220, 130),
                                false => Color32::WHITE,
                            };
                            ui.label(RichText::new(text).size(14.0).color(color));
                            if let (Some(p), false) = (price, done) {
                                let b = ui.add_enabled(money >= *p, egui::Button::new("Buy"));
                                if b.clicked() {
                                    buy = Some(i);
                                }
                            }
                            ui.add_space(4.0);
                        }
                        go = ready && ui.button("To the mission").clicked();
                    });
            });
        if let Some(n) = buy {
            self.buy_task(n);
        }
        if go {
            self.start_mission_nr(&ctx, mission);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"<freeplayparameters><MinDurationBetweenEvents value = "30.0" />
        <Missions><Mission index = "2">
        <MaxConcurrentlyEvents value = "1" /><FinalMaxConcurrentlyEvents value = "2" />
        <StartBudget value = "12500" /><IntroText id = "IN" /><SolvedText id = "OUT" />
        <Quest><Task><Type value = "1" /><Text id = "T1" /><Vehicle id = "NEF" price = "15000" />
        <CheckBudget value = "20000" /><SpecialMessage id = "HEY" /></Task>
        <Task><Type value = "2" /><Text id = "T2" /><Vehicle id = "" price = "0" />
        <Upgrade id = "FIRE DEPT" level = "2" price = "25000" /></Task>
        <Task><Type value = "3" /><Text id = "T3" /><Event id = "EFPBomber" number = "3" /></Task></Quest>
        <EventAreas><Area name = "camp00" /></EventAreas>
        <events><EFPEventFall><Enabled value = "1" /><AverageFrequency value = "4.0" />
        <ResolveValue value = "11000" /></EFPEventFall></events></Mission></Missions>"#;

    fn round() -> Round {
        let (general, mut all) = read_rounds(TEXT);
        assert_eq!(all.len(), 1);
        Round {
            definition: all.remove(0),
            progress: Progress {
                mission: 2,
                done: vec![false; 3],
                ..Default::default()
            },
            intro: false,
            said: [false; 2],
            areas: Vec::new(),
            general,
        }
    }

    #[test]
    fn reads_the_tasks() {
        let r = round();
        let goals: Vec<Goal> = r.definition.tasks.iter().map(|t| t.goal.clone()).collect();
        assert_eq!(
            goals,
            [
                Goal::Vehicle("NEF".into()),
                Goal::Training("FIRE DEPT".into(), 2),
                Goal::Events("EFPBomber".into(), 3)
            ]
        );
        let first = &r.definition.tasks[0];
        assert_eq!((first.price, first.enough), (15000, 20000));
        assert_eq!(first.message, "HEY");
        assert_eq!(r.definition.areas, ["camp00"]);
    }

    #[test]
    fn more_happens_after_the_first_task() {
        let mut r = round();
        let p = r.params();
        assert_eq!((p.budget, p.min_gap, p.together), (12500, 30.0, 1));
        assert_eq!((p.events.len(), p.events[0].reward), (1, 11000));
        r.progress.done[0] = true;
        assert_eq!(r.params().together, 2);
        assert!(!r.all_done());
    }

    #[test]
    fn who_is_trained() {
        let unit = |department: &str, id: &str| UnitEntry {
            department: department.into(),
            id: id.into(),
            ..Default::default()
        };
        let bought = [
            ("POLICE".to_string(), 1),
            ("SHOOTER".to_string(), 3),
            ("THW".to_string(), 2),
        ];
        assert_eq!(level(&unit("Police", "SCOUT"), &bought), 1);
        assert_eq!(level(&unit("Police", "SHOOTER"), &bought), 3);
        assert_eq!(level(&unit("TEC", "ENGINEER"), &bought), 2);
        assert_eq!(level(&unit("Ambulance", "DOCTOR"), &bought), 0);
    }
}
