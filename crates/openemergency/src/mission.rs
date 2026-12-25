//! What a mission script keeps in the engine: timers, counters, cut scenes,
//! the camera's flights, falling objects and the weather.

use std::collections::{BTreeMap, BTreeSet};

use glam::{Mat4, Quat, Vec3};
use oe_formats::e4m::{Map, MapCamera};
use serde::{Deserialize, Serialize};

use crate::persons::Person;
use crate::world_renderer::RtsCamera;

/// Triggers of the map have ids from here on …
pub const TRIGGER_ID_BASE: i64 = 2_500_000;
/// … its paths, and all fire points.
pub const PATH_ID_BASE: i64 = 3_000_000;
pub const FIRE_ID_BASE: i64 = 4_000_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Timer {
    pub name: String,
    pub every: f32,
    pub left: f32,
    pub again: bool,
    pub paused: bool,
}

/// Something the script wants to hear about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Event {
    Timer(String, f32),
    CameraDone,
    CountDownEnded,
    Physics(u32),
    Collision(u32, u32),
    Tag(String),
    /// A unit that was ordered is there.
    Arrived(u32),
}

/// Where the camera is: angles in degrees, as scripts give them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub eye: Vec3,
    pub yaw: f32,
    pub pitch: f32,
}

impl From<MapCamera> for View {
    fn from(c: MapCamera) -> View {
        View {
            eye: Vec3::from(c.eye),
            yaw: c.yaw,
            pitch: c.pitch,
        }
    }
}

impl View {
    pub fn of(c: &RtsCamera) -> View {
        View {
            eye: c.eye(),
            yaw: c.yaw.to_degrees() - 180.0,
            pitch: c.pitch.to_degrees(),
        }
    }

    pub fn direction(&self) -> Vec3 {
        let (sy, cy) = self.yaw.to_radians().sin_cos();
        let (sp, cp) = self.pitch.to_radians().sin_cos();
        Vec3::new(cp * cy, cp * sy, -sp)
    }

    /// The same view, turning around a point on the ground.
    pub fn camera(&self, map: &Map) -> RtsCamera {
        let pitch = self.pitch.to_radians();
        let ground = map.height_at(self.eye.x, self.eye.y);
        let far = (self.eye.z - ground) / pitch.sin().max(0.05);
        let distance = far.clamp(200.0, RtsCamera::MAX_DISTANCE);
        RtsCamera {
            target: self.eye + self.direction() * distance,
            yaw: (self.yaw + 180.0).to_radians(),
            pitch,
            distance,
        }
    }

    fn between(&self, to: &View, k: f32) -> View {
        let turn = (to.yaw - self.yaw + 180.0).rem_euclid(360.0) - 180.0;
        View {
            eye: self.eye.lerp(to.eye, k),
            yaw: self.yaw + turn * k,
            pitch: self.pitch + (to.pitch - self.pitch) * k,
        }
    }
}

impl Flight {
    pub fn goal(&self) -> View {
        self.to
    }
}

/// The camera on its way.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Flight {
    from: View,
    to: View,
    time: f32,
    takes: f32,
}

/// Something without wheels or legs of its own that follows a path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mover {
    pub points: Vec<Vec3>,
    pub next: usize,
    pub speed: f32,
}

/// The camera goes along with something, or keeps looking at it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Pursuit {
    pub follow: Option<i64>,
    pub look: Option<i64>,
    /// From what it follows to the camera, once that is known.
    pub offset: Option<Vec3>,
    /// The view it was on its way to; it ends up seeing the target like
    /// that.
    pub goal: Option<View>,
    /// Degrees still to turn around it, and how many per second.
    pub turn: f32,
    pub speed: f32,
}

/// The camera shakes: seconds left, of how many, and how far.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Shake {
    pub left: f32,
    pub takes: f32,
    pub strength: f32,
}

/// An object that falls, or would if it were let go.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Body {
    pub id: u32,
    pub frozen: bool,
    pub velocity: Vec3,
    /// Axis times radians per second.
    pub spin: Vec3,
    pub resting: bool,
    pub hit: BTreeSet<u32>,
    /// How deep it lies in the water, from 0 to 1; more than that and it
    /// sinks.
    #[serde(default)]
    pub floatage: Option<f32>,
    /// It is in the water.
    #[serde(default)]
    pub wet: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Level {
    pub amount: f32,
    pub visible: bool,
}

impl Default for Level {
    fn default() -> Level {
        Level {
            amount: 0.0,
            visible: true,
        }
    }
}

impl Level {
    /// How much of it there is to see.
    pub fn shown(&self) -> f32 {
        if self.visible {
            self.amount.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Weather {
    pub rain: Level,
    pub snow: Level,
    pub fog: Level,
    pub flash: Level,
    pub storm: Level,
    /// 0..255, if a script chose one.
    pub fog_color: Option<[f32; 3]>,
}

/// What the player has open, for scripts that teach how to play.
#[derive(Debug, Clone, Default)]
pub struct Opened {
    /// The department of the vehicle menu.
    pub menu: Option<String>,
    /// The vehicle about to be ordered.
    pub placing: Option<String>,
    /// The command waiting for a target.
    pub command: Option<String>,
    /// The supervisor is speaking.
    pub comment: bool,
    /// How many people sit in the vehicle about to be ordered.
    pub crew: i64,
    /// The commands to take equipment are shown.
    pub equipment: bool,
}

/// What a script that teaches the game shows and forbids.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Lesson {
    pub on: bool,
    /// Id of the text that says what to do.
    pub instruction: Option<String>,
    /// Buttons that draw attention: `fire`, `goals`, `unit:rw`, `cmd:aim`…
    pub blink: BTreeSet<String>,
    /// Departments that can't be opened.
    pub closed: BTreeSet<String>,
    /// The list of goals is folded in, and has to stay as it is.
    pub goals_hidden: bool,
    pub goals_locked: bool,
    /// A question with two answers, and what the answer was.
    pub question: Option<String>,
    pub answer: Option<bool>,
    pub no_moving: bool,
    pub no_zoom: bool,
    pub no_turning: bool,
    /// Nothing can be selected.
    pub hands_off: bool,
    pub one_at_a_time: bool,
    pub no_hud: bool,
    /// The camera may leave the map.
    pub past_borders: bool,
}

impl Lesson {
    /// Draw attention to a button, or stop doing that.
    pub fn blink(&mut self, what: String, on: bool) {
        if on {
            self.blink.insert(what);
        } else {
            self.blink.remove(&what);
        }
    }

    /// Only this one of its kind, or none (`-1` in scripts).
    fn blink_only(&mut self, kind: &str, name: &str) {
        self.blink.retain(|b| !b.starts_with(kind));
        if !matches!(name, "" | "-1") {
            self.blink.insert(format!("{kind}{}", name.to_lowercase()));
        }
    }

    /// `ScriptInterface::…` that changes what is on screen; `None` when it is
    /// not about that.
    pub fn command(&mut self, name: &str, first: &str, on: bool) -> Option<()> {
        let key = |kind: &str| format!("{kind}{}", first.to_lowercase());
        let yes = first != "0";
        match name {
            "EnableTutorialMode" => {
                self.on = true;
                self.goals_hidden = true;
            }
            "DisableTutorialMode" => *self = Lesson::default(),
            "ShowTutorialInstruction" => self.instruction = Some(first.to_string()),
            "CloseTutorialInstruction" => self.instruction = None,
            "BlinkNavigatorObjectivesButton" => self.blink("goals".into(), yes),
            "BlinkNavigatorFireDepartmentButton" => self.blink("fire".into(), yes),
            "BlinkNavigatorAmbulanceButton" => self.blink("ambulance".into(), yes),
            "BlinkNavigatorPoliceButton" => self.blink("police".into(), yes),
            "BlinkNavigatorTechnicalServiceButton" | "BlinkNavigatorTHWButton" => {
                self.blink("tec".into(), yes)
            }
            "BlinkFireDepartmentVehicle" | "BlinkAmbulanceVehicle" | "BlinkPoliceVehicle" => {
                self.blink(key("unit:"), on)
            }
            "BlinkCrewButton" => self.blink(key("crew:"), on),
            "BlinkSendVehicleButton" => self.blink("send".into(), yes),
            "BlinkSendVehicleTargetButton" => self.blink("target".into(), yes),
            "BlinkActionButton" => self.blink_only("cmd:", first),
            "BlinkEquipmentButton" => self.blink_only("equ:", first),
            "EnableNavigatorFireDepartmentButton" => self.close("fire", !yes),
            "EnableNavigatorAmbulanceButton" => self.close("ambulance", !yes),
            "EnableNavigatorPoliceButton" => self.close("police", !yes),
            "EnableNavigatorTechnicalServiceButton" => self.close("tec", !yes),
            "LockObjectivesWindow" => self.goals_locked = true,
            "UnlockObjectivesWindow" => self.goals_locked = false,
            "ShowNotice" => {
                self.question = Some(first.to_string());
                self.answer = None;
            }
            "HideNavigator" | "HideInterface" => self.no_hud = true,
            "ShowNavigator" | "ShowInterface" => self.no_hud = false,
            _ => return None,
        }
        Some(())
    }

    fn close(&mut self, department: &str, closed: bool) {
        if closed {
            self.closed.insert(department.to_string());
        } else {
            self.closed.remove(department);
        }
    }

    /// `Camera::EnableCamera…` and `Camera::DisableCamera…`
    pub fn hold_camera(&mut self, name: &str) {
        let no = name.starts_with("Disable");
        if name.ends_with("XYMovement") {
            self.no_moving = no;
        } else if name.ends_with("ZMovement") {
            self.no_zoom = no;
        } else if name.ends_with("Rotation") {
            self.no_turning = no;
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MissionState {
    /// Until the fire plane has water again, seconds.
    #[serde(default)]
    pub plane_wait: f32,
    /// Whose units are whose; those not in here are the host's.
    #[serde(default)]
    pub owners: BTreeMap<u32, u8>,
    /// More than one player.
    #[serde(default)]
    pub together: bool,
    /// A mission of the campaign, not free play.
    pub running: bool,
    pub timers: Vec<Timer>,
    /// Counters by lower case name: the script's own, and what adds up
    /// during the mission.
    counters: BTreeMap<String, i64>,
    /// Injured or dead already, so nobody counts twice.
    known: BTreeMap<u32, (bool, bool)>,
    counted: bool,
    pub cut_scene: bool,
    pub bars: bool,
    /// Triggers that were switched off.
    pub quiet: BTreeSet<String>,
    /// Waiting points of the map that were switched on or off.
    #[serde(default)]
    pub points: BTreeMap<String, bool>,
    pub view: Option<View>,
    pub flight: Option<Flight>,
    pub pursuit: Pursuit,
    pub shake: Option<Shake>,
    /// Where the camera was before the cut scene.
    pub before: Option<View>,
    /// Comments for when an objective is reached.
    pub praise: BTreeMap<String, String>,
    pub count_down: Option<f32>,
    /// Seconds since midnight, and how fast they go by.
    pub clock: f32,
    pub clock_speed: Option<f32>,
    pub game_speed: Option<f32>,
    pub weather: Weather,
    /// A script wants lightning now.
    pub strike: bool,
    pub talk_group: String,
    pub bodies: Vec<Body>,
    /// Seconds until these physics events.
    pub physics: Vec<(u32, f32)>,
    pub events: Vec<Event>,
    pub highlighted: BTreeSet<i64>,
    /// Paths whose followers stay when they get to the end.
    pub keep_at_end: BTreeSet<usize>,
    /// Who follows which path.
    pub followers: BTreeMap<u32, usize>,
    /// How fast they go, if a script said so.
    #[serde(default)]
    pub path_speed: BTreeMap<u32, Option<f32>>,
    /// Those who do something else before they go on along it.
    #[serde(default)]
    pub held_off: BTreeSet<u32>,
    /// Where things were when the triggers were last looked at.
    #[serde(skip)]
    pub places: BTreeMap<u32, Vec3>,
    /// How far those without wheels or legs are.
    pub movers: BTreeMap<u32, Mover>,
    /// Those told to wait on it.
    #[serde(default)]
    pub paused: BTreeSet<u32>,
    /// Paths to run away along.
    pub escape: BTreeMap<u32, usize>,
    pub fleeing: BTreeSet<u32>,
    pub lesson: Lesson,
    #[serde(skip)]
    pub opened: Opened,
    /// Units that were just ordered.
    pub coming: Vec<u32>,
    /// Things that contaminate whoever comes this near.
    pub poison: BTreeMap<i64, f32>,
    /// Areas that got another terrain class: number and class.
    pub areas: Vec<(usize, String)>,
    /// All that did so far.
    pub changed_areas: BTreeMap<usize, String>,
    /// Sound zones that were turned down, and how far.
    pub quiet_zones: BTreeMap<String, f32>,
    pub time: f32,
}

impl MissionState {
    pub fn new(running: bool) -> MissionState {
        MissionState {
            running,
            clock: 12.0 * 3600.0,
            ..Default::default()
        }
    }

    pub fn start_timer(&mut self, name: &str, time: f32, again: bool) {
        self.stop_timer(name);
        self.timers.push(Timer {
            name: name.to_string(),
            every: time,
            left: time,
            again,
            paused: false,
        });
    }

    pub fn stop_timer(&mut self, name: &str) {
        self.timers.retain(|t| t.name != name);
    }

    pub fn timer(&mut self, name: &str) -> Option<&mut Timer> {
        self.timers.iter_mut().find(|t| t.name == name)
    }

    pub fn body(&mut self, id: u32) -> &mut Body {
        let i = self.bodies.iter().position(|b| b.id == id);
        let i = i.unwrap_or_else(|| {
            self.bodies.push(Body {
                id,
                frozen: true,
                velocity: Vec3::ZERO,
                spin: Vec3::ZERO,
                resting: false,
                hit: BTreeSet::new(),
                floatage: None,
                wet: false,
            });
            self.bodies.len() - 1
        });
        &mut self.bodies[i]
    }

    /// Go along with what the camera follows; `at` tells where that is.
    pub fn pursue(&mut self, dt: f32, now: View, at: impl Fn(i64) -> Option<Vec3>) {
        if self.flight.is_some() {
            return;
        }
        let p = &mut self.pursuit;
        let (follow, look) = (p.follow.and_then(&at), p.look.and_then(&at));
        if follow.is_none() && look.is_none() && p.turn == 0.0 {
            return;
        }
        let mut v = self.view.unwrap_or(now);
        let step = (p.speed.abs() * dt).min(p.turn.abs()) * p.turn.signum();
        p.turn -= step;
        v.yaw += step;
        if let Some(f) = follow {
            let turn = glam::Quat::from_rotation_z(step.to_radians());
            let first = p.offset.is_none();
            let mut offset = turn * p.offset.unwrap_or(v.eye - f);
            if let Some(g) = &mut p.goal {
                if first {
                    g.eye -= f;
                }
                g.eye = turn * g.eye;
                g.yaw += step;
                let near = View { eye: offset, ..v };
                let near = near.between(g, (dt * 2.0).min(1.0));
                offset = near.eye;
                (v.yaw, v.pitch) = (near.yaw, near.pitch);
            }
            p.offset = Some(offset);
            v.eye = f + offset;
        }
        if let Some(d) = look.map(|l| l - v.eye).filter(|d| d.length() > 1.0) {
            let to = View {
                eye: v.eye,
                yaw: d.y.atan2(d.x).to_degrees(),
                pitch: (-d.z).atan2(d.truncate().length()).to_degrees(),
            };
            v = v.between(&to, (dt * 3.0).min(1.0));
        }
        self.view = Some(v);
    }

    /// How far the camera is from its place because it shakes.
    pub fn shaken(&mut self, dt: f32) -> Vec3 {
        let Some(s) = &mut self.shake else {
            return Vec3::ZERO;
        };
        s.left -= dt;
        let k = (s.left / s.takes).clamp(0.0, 1.0) * s.strength;
        let t = s.left * 40.0;
        if s.left <= 0.0 {
            self.shake = None;
        }
        Vec3::new(t.sin(), (t * 1.3).cos(), (t * 0.7).sin()) * k
    }

    pub fn fly(&mut self, from: View, to: View, takes: f32) {
        self.pursuit = Pursuit::default();
        self.view = Some(from);
        self.flight = Some(Flight {
            from,
            to,
            time: 0.0,
            takes: takes.max(0.01),
        });
    }

    pub fn pass_time(&mut self, dt: f32) {
        self.clock = (self.clock + dt * self.clock_speed.unwrap_or(0.0)).rem_euclid(86400.0);
    }

    /// Let time pass; what happened is in `events`.
    pub fn update(&mut self, dt: f32) {
        self.time += dt;
        self.pass_time(dt);
        for t in self.timers.iter_mut().filter(|t| !t.paused) {
            t.left -= dt;
            if t.left <= 0.0 {
                self.events.push(Event::Timer(t.name.clone(), t.every));
                t.left += t.every.max(0.01);
                // no backlog after a long step
                t.left = t.left.max(0.0);
            }
        }
        let done: Vec<String> = self
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Timer(n, _) => Some(n.clone()),
                _ => None,
            })
            .collect();
        self.timers.retain(|t| t.again || !done.contains(&t.name));
        if let Some(c) = &mut self.count_down {
            *c -= dt;
            if *c <= 0.0 {
                self.count_down = None;
                self.events.push(Event::CountDownEnded);
            }
        }
        for p in &mut self.physics {
            p.1 -= dt;
            if p.1 <= 0.0 {
                self.events.push(Event::Physics(p.0));
            }
        }
        self.physics.retain(|p| p.1 > 0.0);
        if let Some(f) = &mut self.flight {
            f.time += dt;
            let k = (f.time / f.takes).clamp(0.0, 1.0);
            // slowly off, slowly there
            self.view = Some(f.from.between(&f.to, k * k * (3.0 - 2.0 * k)));
            if k >= 1.0 {
                self.flight = None;
                self.events.push(Event::CameraDone);
                if !self.cut_scene {
                    // the player has the camera again
                    self.view = None;
                }
            }
        }
    }

    pub fn add(&mut self, name: &str, n: i64) {
        *self.counters.entry(name.to_lowercase()).or_insert(0) += n;
    }

    pub fn set(&mut self, name: &str, n: i64) {
        self.counters.insert(name.to_lowercase(), n);
    }

    /// Who got hurt or died since the last time?
    pub fn count_people(&mut self, persons: &[Person]) {
        let first = !std::mem::replace(&mut self.counted, true);
        for p in persons {
            let now = (p.health.injured, p.health.dead());
            // whoever the map has lying there did not get hurt during the mission
            let old = self.known.insert(p.id, now).unwrap_or(match first {
                true => now,
                false => (false, false),
            });
            let group = match p.role {
                2 => "squad",
                3 => "gangster",
                _ => "civil",
            };
            if first && now.0 {
                self.add("lying there", 1);
            }
            if first && now.1 {
                self.add("dead there", 1);
            }
            for (what, new) in [("injuries", now.0 && !old.0), ("deaths", now.1 && !old.1)] {
                if new {
                    self.add(&format!("person {what}"), 1);
                    self.add(&format!("{group} {what}"), 1);
                }
            }
        }
    }

    /// What a script adds to a count of what there is (somebody who still
    /// has to be saved) holds until the next count.
    pub fn recount(&mut self) {
        self.counters.retain(|name, _| {
            let count = ["burning ", "burnt ", "drowning"];
            !count.iter().any(|c| name.starts_with(c)) && count_persons(name, &[]).is_none()
        });
    }

    /// A counter that is not simply a count of what there is right now.
    pub fn counter(&self, name: &str) -> i64 {
        self.counters
            .get(&name.to_lowercase())
            .copied()
            .unwrap_or(0)
    }
}

/// How many of these there are at the moment, for the counters the game
/// keeps itself; nothing for other names.
pub fn count_persons(name: &str, persons: &[Person]) -> Option<i64> {
    let name = name.to_lowercase();
    let (state, group) = name.split_once(' ').unwrap_or((&name, "persons"));
    let role = match group {
        "persons" => None,
        "civils" => Some(1),
        "squads" => Some(2),
        "gangsters" => Some(3),
        _ => return None,
    };
    let fits = |p: &&Person| match state {
        "injured" => p.health.injured && !p.health.dead(),
        "dead" => p.health.dead(),
        "contaminated" => p.health.contaminated,
        "drowning" => p.drowning && !p.health.dead(),
        _ => false,
    };
    if !["injured", "dead", "contaminated", "drowning"].contains(&state) {
        return None;
    }
    let group = |p: &&Person| match role {
        None => p.role != 5,
        Some(r) => p.role == r,
    };
    Some(persons.iter().filter(fits).filter(group).count() as i64)
}

/// One step of falling: the new place, and whether it lies on the ground.
/// `low` is how far below its origin the object reaches.
///
/// `water` is how high that stands there, and how tall the body is.
pub fn fall(
    body: &mut Body,
    at: Mat4,
    foot: f32,
    ground: f32,
    water: Option<(f32, f32)>,
    dt: f32,
) -> Mat4 {
    const GRAVITY: f32 = 981.0;
    /// Things float quite deep, unless a script knows better.
    const DEEP: f32 = 0.7;
    body.wet = water.is_some_and(|w| foot < w.0 && w.0 > ground);
    match water.filter(|_| body.wet) {
        Some((level, tall)) => {
            let f = body.floatage.unwrap_or(DEEP);
            let slower = (-2.0 * dt).exp();
            body.velocity.x *= slower;
            body.velocity.y *= slower;
            body.spin *= slower;
            let up = level - tall * f - foot;
            if f >= 1.0 {
                let sinks = -20.0 - 100.0 * (f - 1.0).min(2.0);
                body.velocity.z += (sinks - body.velocity.z) * (4.0 * dt).min(1.0);
            } else if up >= 0.0 {
                body.velocity.z += (up * 4.0 - body.velocity.z * 3.0) * dt;
            } else {
                body.velocity.z -= (GRAVITY * 0.3 + body.velocity.z * 3.0) * dt;
            }
            if f < 1.0 && up.abs() < 6.0 && body.velocity.length() < 12.0 {
                body.resting = true;
                body.velocity = Vec3::ZERO;
                body.spin = Vec3::ZERO;
                return at;
            }
        }
        None => body.velocity.z -= GRAVITY * dt,
    }
    let step = body.velocity * dt;
    let turn = body.spin * dt;
    let (_, rotation, place) = at.to_scale_rotation_translation();
    let spun = if turn.length() > 1e-5 {
        Quat::from_axis_angle(turn.normalize(), turn.length()) * rotation
    } else {
        rotation
    };
    let mut place = place + step;
    if foot + step.z <= ground {
        place.z += ground - (foot + step.z);
        if body.velocity.z.abs() < 150.0 {
            body.resting = true;
            body.velocity = Vec3::ZERO;
            body.spin = Vec3::ZERO;
        } else {
            body.velocity *= Vec3::new(0.5, 0.5, -0.25);
            body.spin *= 0.4;
        }
    }
    Mat4::from_rotation_translation(spun.normalize(), place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timers_fire_once_or_again() {
        let mut m = MissionState::new(true);
        m.start_timer("once", 1.0, false);
        m.start_timer("often", 0.5, true);
        let mut fired = Vec::new();
        for _ in 0..21 {
            m.update(0.1);
            fired.append(&mut m.events);
        }
        let n = |x: &str| {
            fired
                .iter()
                .filter(|e| matches!(e, Event::Timer(n, _) if n == x))
                .count()
        };
        assert_eq!(n("once"), 1);
        assert_eq!(n("often"), 4);
        assert!(m.timer("once").is_none());
        assert!(m.timer("often").is_some());
    }

    #[test]
    fn a_paused_timer_waits() {
        let mut m = MissionState::new(true);
        m.start_timer("t", 1.0, false);
        m.timer("t").unwrap().paused = true;
        m.update(5.0);
        assert!(m.events.is_empty());
        m.timer("t").unwrap().paused = false;
        m.update(1.1);
        assert_eq!(m.events.len(), 1);
    }

    #[test]
    fn the_camera_gets_there_and_says_so() {
        let mut m = MissionState::new(true);
        let a = View {
            eye: Vec3::ZERO,
            yaw: 170.0,
            pitch: 30.0,
        };
        let b = View {
            eye: Vec3::new(100.0, 0.0, 50.0),
            yaw: -170.0,
            pitch: 50.0,
        };
        m.cut_scene = true;
        m.fly(a, b, 2.0);
        m.update(1.0);
        let half = m.view.unwrap();
        // the short way around
        assert!((half.yaw - 180.0).abs() < 0.1, "{half:?}");
        assert!((half.eye.x - 50.0).abs() < 0.1);
        m.update(1.1);
        assert_eq!(m.events, vec![Event::CameraDone]);
        assert_eq!(m.view.unwrap().eye, b.eye);
    }

    #[test]
    fn what_falls_comes_to_rest_on_the_ground() {
        let mut m = MissionState::new(true);
        let b = m.body(5);
        b.velocity = Vec3::new(100.0, 0.0, 0.0);
        let mut at = Mat4::from_translation(Vec3::new(0.0, 0.0, 500.0));
        for _ in 0..200 {
            if b.resting {
                break;
            }
            let foot = at.w_axis.z - 20.0;
            at = fall(b, at, foot, 0.0, None, 1.0 / 30.0);
        }
        assert!(b.resting);
        assert!((at.w_axis.z - 20.0).abs() < 0.5);
        assert!(at.w_axis.x > 50.0);
    }

    #[test]
    fn things_float_unless_they_are_too_heavy() {
        let mut m = MissionState::new(true);
        let mut end = |floatage: Option<f32>| {
            let b = m.body(floatage.is_some() as u32);
            b.floatage = floatage;
            // a box of a meter that falls into water of ten meters deep
            let mut at = Mat4::from_translation(Vec3::new(0.0, 0.0, 1100.0));
            for _ in 0..3000 {
                if !b.resting {
                    let foot = at.w_axis.z;
                    at = fall(b, at, foot, 0.0, Some((1000.0, 100.0)), 1.0 / 30.0);
                }
            }
            at.w_axis.z
        };
        let z = end(None);
        assert!((900.0..990.0).contains(&z), "{z}");
        assert!(end(Some(1.1)) < 10.0);
    }
}
