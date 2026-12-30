//! The player's vehicles: driving along paths over the terrain, wheels,
//! blue lights, and what the renderer needs to draw them.

use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use oe_assets::nav::NavGrid;
use oe_assets::{Mover, PartKind, VehicleAsset, WorldAsset};
use oe_formats::e4m::Map;

use crate::world_renderer::{Corona, DynamicModel, FrameScene, Ring, SkinnedModel};

/// How fast a unit's "speed" value from unit.xml is in world units per second.
pub const SPEED_SCALE: f32 = 8.0;
const ACCELERATION: f32 = 420.0;
const BRAKING: f32 = 800.0;
/// Points where roads leave the playable area, for the other traffic.
pub fn road_gates(map: &Map, nav: &NavGrid) -> Vec<Vec2> {
    let Some(inner) = map.borders.get(1).or(map.borders.first()).map(|b| b.bounds) else {
        return Vec::new();
    };
    let mut gates: Vec<Vec2> = Vec::new();
    for y in 0..nav.height {
        for x in 0..nav.width {
            let p = nav.center(x, y);
            let e = (p.x - inner[0])
                .min(inner[3] - p.x)
                .min(p.y - inner[1])
                .min(inner[4] - p.y);
            let road = nav.is_road(p);
            if road && (0.0..450.0).contains(&e) && gates.iter().all(|g| g.distance(p) > 900.0) {
                gates.push(p);
            }
        }
    }
    gates
}

/// `VT_THW_FGRT_BH`, `VT_POLICE_PHC`, `VT_AMBULANCE_RHC` and `VT_TV_HELI`.
const HELICOPTERS: [i32; 4] = [102, 16, 22, 29];

/// A vehicle in perfect order.
pub const MAX_ENERGY: f32 = 100.0;

/// A vehicle that smokes: with ten levels it goes up in flames.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Smoke {
    pub on: bool,
    pub level: f32,
    /// Seconds from one level to the next.
    pub every: f32,
}

impl Default for Smoke {
    fn default() -> Smoke {
        Smoke {
            on: false,
            level: 1.0,
            every: 60.0,
        }
    }
}

impl Smoke {
    /// It gets worse, or better when somebody does something about it.
    /// True: this was the last level.
    pub fn pass(&mut self, dt: f32, better: bool) -> bool {
        if !self.on {
            return false;
        }
        let step = dt / self.every.max(0.01);
        self.level += if better { -step } else { step };
        if self.level <= 0.0 {
            *self = Smoke {
                every: self.every,
                ..Default::default()
            };
        }
        self.level >= 10.0
    }
}
/// How far right of the middle of a street vehicles keep.
pub const LANE: f32 = 130.0;
const MAX_STEER: f32 = 0.6;

/// The bucket of a bulldozer.
#[derive(Debug, Clone)]
pub struct Bucket {
    pub down: bool,
    /// Seconds since it was told to go up or down.
    pub time: f32,
    /// Pushing something flat.
    pub working: bool,
}

pub struct Vehicle {
    /// Name scripts know it by (the map's name for placed vehicles).
    pub name: String,
    /// The player can select and command it (not civilian traffic).
    pub selectable: bool,
    pub id: u32,
    /// Unit name from the order menu, e.g. "RTW".
    pub unit: String,
    pub asset: Arc<VehicleAsset>,
    pub position: Vec2,
    pub heading: f32,
    pub speed: f32,
    pub max_speed: f32,
    pub steer: f32,
    pub wheel_spin: f32,
    pub path: Vec<Vec2>,
    pub next: usize,
    pub blue_lights: bool,
    /// Driving off the map; removed when it gets there.
    pub leaving: bool,
    /// Personnel ids of crew not created yet (when their person asset
    /// could not be loaded they stay here).
    pub crew: Vec<String>,
    pub capacity: usize,
    /// Places for patients (`loadspace` in unit.xml).
    pub transports: usize,
    pub script: crate::persons::ScriptState,
    /// Other traffic, moved by the game.
    pub ambient: bool,
    /// The path of the map (its number) it drives along.
    pub route: Option<usize>,
    /// Taken out of sight by a script.
    pub hidden: bool,
    /// How fast a script wants it to go.
    pub script_speed: Option<f32>,
    /// Crashed: does not drive any more.
    pub wreck: bool,
    /// Belongs to the base of the player: the key of its unit.
    pub from_base: Option<String>,
    /// Belongs to the map: where it stands when it is not needed, and the
    /// seconds it has been back there without a crew.
    pub garage: Option<(Vec2, f32)>,
    /// A thief drives it.
    pub stolen: bool,
    /// Part of a train: it goes where the line goes.
    pub on_rails: bool,
    /// Seconds spent waiting (traffic) or cleared (wreck).
    pub waiting: f32,
    /// Seconds held up by a vehicle in front.
    pub held: f32,
    /// Stopped by an officer, for so many more seconds.
    pub held_up: f32,
    /// Seconds it has stood waiting for crew that is about to get in.
    pub for_crew: f32,
    /// The last bit into its place, often backwards, and what it keeps
    /// facing meanwhile.
    pub shunts: Option<(Vec2, Vec2)>,
    /// What it was told to face, until it drives on.
    pub faces: Option<Vec2>,
    /// Told to turn around.
    pub turn_round: bool,
    /// Turning around right now.
    pub u_turn: Option<UTurn>,
    /// Sent back a moment ago: it is not sent back again for so many seconds.
    pub sent_back: f32,
    /// Drives its route from the end to the beginning.
    pub backwards: bool,
    /// A helicopter.
    pub flies: bool,
    pub altitude: f32,
    /// It is below a bridge, not on it.
    pub below: bool,
    /// Flying to this point; land there?
    pub flight: Option<(Vec2, bool)>,
    /// A fire plane on its way over.
    pub raid: Option<crate::app::fire_plane::Raid>,
    pub follow: Option<u32>,
    /// On the back of this truck.
    pub loaded_on: Option<u32>,
    /// Hanging on a crane, turned this far from its arm.
    pub hangs: Option<f32>,
    /// A transporter whose boat is in the water, or whose bulldozer is at
    /// work.
    pub boat_gone: bool,
    /// Legs or ramp out (`Install`).
    pub installed: bool,
    /// The house whose window the ladder goes to.
    pub install_target: Option<usize>,
    /// The water cannon is on.
    pub cannon: bool,
    /// Animation of its parts (rotor, support legs) and the time into it, ms.
    pub part_anim: Option<(String, f32)>,
    /// The same for a helicopter's door and winch.
    pub hatch: Option<(bool, f32)>,
    pub rope: Option<crate::app::rope::Rope>,
    pub ladder: Option<crate::ladder::Ladder>,
    pub crane: Option<crate::app::crane::Crane>,
    pub bucket: Option<Bucket>,
    /// Condition, up to `MAX_ENERGY`; below a tenth it does not drive.
    pub energy: f32,
    /// Damage counts so many times less.
    pub toughness: f32,
    pub smoke: Option<Smoke>,
    /// Driving around this parked vehicle, for so many more seconds.
    pub passing: Option<(u32, f32)>,
    /// Seconds left in which parked vehicles are no obstacle.
    pub squeeze: f32,
    pub actions: crate::actions::ActionList,
    /// Commands from the prototype, changed by scripts.
    pub commands: Vec<String>,
    /// Searchlights / scene lighting on.
    pub light_on: bool,
    pub siren: bool,
    /// `BLT_…` as a script set it: 1 left, 2 right.
    pub blinker: i64,
    /// The side it is about to turn to, the same way.
    turning: i64,
    pub doors: crate::vdoors::Doors,
    /// A door just fell shut (for the sound).
    pub door_shut: bool,
    braking: bool,
    wheelbase: f32,
    wheel_radius: f32,
    /// Body transform from the last update.
    pub transform: Mat4,
}

fn wrap_angle(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

/// Is `to` (seen from the vehicle) inside the tightest circle it can drive?
/// Then steering towards it only leads around it, for ever.
fn inside_turn(to: Vec2, heading: f32, wheelbase: f32) -> bool {
    let radius = wheelbase / MAX_STEER.tan();
    let left = Vec2::from_angle(heading).perp();
    let side = if to.dot(left) < 0.0 { -left } else { left };
    to.distance(side * radius) < radius * 0.95
}

/// The bulldozer on its truck ("RL"), and on the way off it.
fn is_dozer_part(p: &oe_assets::VehiclePart) -> bool {
    p.kind == PartKind::Super && ["rl", "rl1", "rl2"].contains(&p.name.as_str())
}

fn is_boat_part(p: &oe_assets::VehiclePart) -> bool {
    p.kind == PartKind::Super && p.name.to_uppercase().starts_with("FMB")
}

/// The nearest place around `at` that is `clear`, looked for in rings.
pub fn nearest_place(
    at: Vec2,
    reach: f32,
    step: f32,
    clear: impl Fn(Vec2) -> bool,
) -> Option<Vec2> {
    let rings = (reach.clamp(0.0, 3000.0) / step) as usize;
    (0..=rings).find_map(|r| {
        let n = (r * 6).max(1);
        (0..n)
            .map(|k| {
                let a = k as f32 / n as f32 * std::f32::consts::TAU;
                at + Vec2::from_angle(a) * (r as f32 * step)
            })
            .find(|p| clear(*p))
    })
}

/// Middle, half the size and heading of a box on the ground.
type Footing = (Vec2, Vec2, f32);

/// Do two boxes on the ground overlap?
fn meet(a: Footing, b: Footing) -> bool {
    let axes = |f: Footing| {
        let x = Vec2::from_angle(f.2);
        [x, x.perp()]
    };
    let reach = |f: Footing, along: Vec2| {
        let [x, y] = axes(f);
        f.1.x * x.dot(along).abs() + f.1.y * y.dot(along).abs()
    };
    let d = b.0 - a.0;
    let all = axes(a).into_iter().chain(axes(b));
    all.into_iter()
        .all(|n| d.dot(n).abs() < reach(a, n) + reach(b, n))
}

impl Vehicle {
    /// Of the taxi, bus, press and so on kind (`VT_TAXI` … `VT_TV_HELI`).
    pub fn is_civil(&self) -> bool {
        (25..=29).contains(&self.asset.task_type)
    }

    /// Here, and one of the player's own.
    pub fn is_squad(&self) -> bool {
        self.selectable && !self.hidden && !self.ambient && !self.is_civil()
    }

    pub fn new(
        id: u32,
        unit: &str,
        asset: Arc<VehicleAsset>,
        speed: f32,
        position: Vec2,
        heading: f32,
    ) -> Vehicle {
        let wheels: Vec<&oe_assets::VehiclePart> = asset
            .parts
            .iter()
            .filter(|p| matches!(p.kind, PartKind::Wheel { .. }))
            .collect();
        let xs: Vec<f32> = wheels.iter().map(|w| w.local.w_axis.x).collect();
        let wheelbase = match (
            xs.iter().cloned().reduce(f32::max),
            xs.iter().cloned().reduce(f32::min),
        ) {
            (Some(a), Some(b)) if a - b > 20.0 => a - b,
            _ => asset.size.x * 0.6,
        };
        let wheel_radius = wheels
            .first()
            .map(|w| {
                let b = w.model.bounds;
                (b[5] - b[2]).max(b[3] - b[0]) / 2.0
            })
            .filter(|r| *r > 2.0)
            .unwrap_or(15.0);
        let commands = asset.commands.clone();
        let ladder = crate::ladder::Ladder::of(&asset);
        let crane = crate::app::crane::Crane::of(&asset);
        let dozes = asset
            .parts
            .iter()
            .filter(|p| p.kind == PartKind::Body)
            .any(|p| p.model.animations.iter().any(|a| a.name == "laydown"));
        let bucket = dozes.then_some(Bucket {
            down: false,
            time: 100.0,
            working: false,
        });
        let doors = crate::vdoors::Doors::of(&asset);
        let flies = HELICOPTERS.contains(&asset.task_type);
        let mut v = Vehicle {
            id,
            name: unit.to_string(),
            selectable: true,
            unit: unit.to_string(),
            asset,
            position,
            heading,
            speed: 0.0,
            max_speed: speed.max(20.0) * SPEED_SCALE,
            steer: 0.0,
            wheel_spin: 0.0,
            path: Vec::new(),
            next: 0,
            blue_lights: true,
            leaving: false,
            crew: Vec::new(),
            capacity: 0,
            transports: 0,
            script: Default::default(),
            ambient: false,
            route: None,
            hidden: false,
            script_speed: None,
            wreck: false,
            from_base: None,
            garage: None,
            stolen: false,
            on_rails: false,
            waiting: 0.0,
            held: 0.0,
            held_up: 0.0,
            for_crew: 0.0,
            shunts: None,
            faces: None,
            turn_round: false,
            u_turn: None,
            sent_back: 0.0,
            backwards: false,
            flies,
            altitude: 0.0,
            below: false,
            flight: None,
            raid: None,
            follow: None,
            loaded_on: None,
            hangs: None,
            boat_gone: false,
            installed: false,
            install_target: None,
            cannon: false,
            part_anim: None,
            hatch: None,
            rope: None,
            ladder,
            crane,
            bucket,
            energy: MAX_ENERGY,
            toughness: 1.0,
            smoke: None,
            passing: None,
            squeeze: 0.0,
            actions: Default::default(),
            commands: Vec::new(),
            light_on: false,
            siren: false,
            blinker: 0,
            turning: 0,
            doors,
            door_shut: false,
            braking: false,
            wheelbase,
            wheel_radius,
            transform: Mat4::IDENTITY,
        };
        v.commands = commands;
        v
    }

    pub fn is_boat(&self) -> bool {
        self.asset.mover != Mover::Land
    }

    /// Made to carry a motor boat (`FMB…` among its superstructures)?
    pub fn boat_transporter(&self) -> bool {
        self.asset.parts.iter().any(is_boat_part)
    }

    /// Made to carry a bulldozer?
    /// The truck with a pontoon bridge (VT_THW_FGRB_BLF).
    pub fn bridge_layer(&self) -> bool {
        self.asset.task_type == 2
    }

    pub fn dozer_transporter(&self) -> bool {
        self.asset.parts.iter().any(is_dozer_part)
    }

    pub fn destination(&self) -> Option<Vec2> {
        (self.next < self.path.len()).then(|| *self.path.last().unwrap())
    }

    /// Is `p` closer than `margin` to where this one stands, or will stand
    /// when it gets there?
    pub fn takes_up(&self, p: Vec2, margin: f32) -> bool {
        if self.hidden || self.loaded_on.is_some() {
            return false;
        }
        let (at, heading) = self.will_stand();
        self.reaches(at, heading, p, margin)
    }

    /// Is `p` closer than `margin` to it, or to where it drives in a moment?
    pub fn comes_by(&self, p: Vec2, margin: f32) -> bool {
        if self.hidden || self.loaded_on.is_some() || self.flies {
            return false;
        }
        let far = self.asset.size.x + margin;
        let mut ahead = if self.is_moving() {
            250.0 + self.speed
        } else {
            0.0
        };
        if self.position.distance(p) > far + ahead {
            return false;
        }
        if self.reaches(self.position, self.heading, p, margin) {
            return true;
        }
        let wide = self.asset.size.y * 0.5 + margin;
        let mut from = self.position;
        for &to in &self.path[self.next.min(self.path.len())..] {
            let d = to - from;
            let long = d.length();
            let dir = d.normalize_or_zero();
            let along = (p - from).dot(dir).clamp(0.0, long.min(ahead));
            if (from + dir * along).distance(p) < wide {
                return true;
            }
            ahead -= long;
            if ahead <= 0.0 {
                return false;
            }
            from = to;
        }
        self.is_moving() && self.takes_up(p, margin)
    }

    /// Free distance along its way to `b`, which stands on it: also round a
    /// corner, where it does not look yet. For units on a call.
    fn meets(&self, b: &Vehicle) -> Option<f32> {
        let quiet = |v: &Vehicle| v.ambient || v.hidden || v.flies || v.loaded_on.is_some();
        if !self.blue_lights || self.leaving || !self.is_moving() || b.is_moving() {
            return None;
        }
        let half = self.half_length();
        let look = half + 120.0 + self.speed * 0.8;
        let far = look + b.half_length() + 100.0;
        if quiet(self) || quiet(b) || self.position.distance(b.position) > far {
            return None;
        }
        // one that it stands against already is no matter of the way
        let wide = self.asset.size.y * 0.5 - 5.0;
        if b.covers(self.position, wide) {
            return None;
        }
        let mut from = self.position;
        let mut gone = 0.0;
        for &to in &self.path[self.next.min(self.path.len())..] {
            let long = from.distance(to);
            let dir = (to - from).normalize_or_zero();
            let mut at = 0.0;
            while at < long {
                if gone + at > look {
                    return None;
                }
                if b.covers(from + dir * at, wide) {
                    return Some(gone + at - half);
                }
                at += 30.0;
            }
            gone += long;
            from = to;
        }
        None
    }

    /// Where it stands at the end of its way, and which way it looks then.
    fn will_stand(&self) -> (Vec2, f32) {
        match self.path[self.next.min(self.path.len())..] {
            [] => (self.position, self.heading),
            [to] => (to, (to - self.position).to_angle()),
            [.., before, to] => (to, (to - before).to_angle()),
        }
    }

    /// The box around it when it stands `at` a place: middle, half the size
    /// (`more` on all sides) and heading.
    fn stands_on(&self, at: Vec2, heading: f32, more: f32) -> Footing {
        let middle = at + Vec2::from_angle(heading).rotate(self.asset.center.truncate());
        (middle, self.asset.size.truncate() * 0.5 + more, heading)
    }

    /// Would it stand in one of the others at `at`? In a garage they are
    /// parked side by side, whatever way they came in: next to one that looks
    /// the same way is fine.
    pub fn stands_in(&self, at: Vec2, heading: f32, others: &[Vehicle]) -> bool {
        others.iter().any(|o| {
            if o.id == self.id || o.hidden || o.loaded_on.is_some() || o.flight.is_some() {
                return false;
            }
            let (there, looks) = o.will_stand();
            if there.distance(at) > self.asset.size.x + o.asset.size.x {
                return false;
            }
            let theirs = o.stands_on(there, looks, 0.0);
            let on = |h: &f32| meet(self.stands_on(at, *h, 10.0), theirs);
            // a wreck lies across the road: nobody parks beside it in a row
            match o.wreck {
                true => [heading, looks].iter().any(on),
                false => [heading, looks].iter().all(on),
            }
        })
    }

    /// The way it takes ends inside somebody else: a better end for it.
    pub fn better_end(
        &self,
        nav: &NavGrid,
        others: &[Vehicle],
        wrecks: &[(Vec2, f32)],
    ) -> Option<Vec2> {
        let (at, heading) = self.will_stand();
        if !self.is_moving() || !self.stands_in(at, heading, others) {
            return None;
        }
        let half = self.asset.size.x * 0.5;
        let hits = |p: Vec2| wrecks.iter().any(|(at, r)| at.distance(p) < r + half);
        let clear = |p| nav.is_free(p) && !hits(p) && !self.stands_in(p, heading, others);
        nearest_place(at, 2500.0, 60.0, clear)
    }

    /// Out of a row of parked vehicles: straight ahead first, past the nose of
    /// the one beside it, before it turns that way.
    pub fn pull_out(&self, nav: &NavGrid, others: &[Vehicle]) -> Option<Vec<Vec2>> {
        if self.speed > 5.0 || self.path.len() < 2 || self.flies {
            return None;
        }
        let half = self.asset.size.truncate() * 0.5;
        let fwd = Vec2::from_angle(self.heading);
        let row = others.iter().filter(|b| b.id != self.id && !b.is_moving());
        let row = row.filter(|b| !b.is_flat() && !b.hidden && !b.flies);
        let row = row.map(|b| {
            let d = b.position - self.position;
            let half = b.half_seen(self.heading);
            (Vec2::new(d.dot(fwd), fwd.perp_dot(d)), half)
        });
        let way = |k: usize| {
            let d = self.path[k] - self.position;
            Vec2::new(d.dot(fwd), fwd.perp_dot(d))
        };
        let way: Vec<Vec2> = (1..self.path.len()).map(way).collect();
        let ahead = clear_of_row(half, &way, row)?;
        let out = self.position + fwd * ahead;
        if !nav.line_free(self.position, out) {
            return None;
        }
        let mut rest = nav.find_path(out, *self.path.last()?)?;
        if rest.len() < 2 {
            return None;
        }
        nav.keep_right(&mut rest, LANE);
        rest[0] = out;
        rest.insert(0, self.position);
        Some(rest)
    }

    /// Stop a little earlier when the nose would end in a fence or a wall:
    /// the way is planned for the middle of the vehicle.
    pub fn stop_short(&self, nav: &NavGrid, map: &Map, others: &[Vehicle]) -> Option<Vec<Vec2>> {
        const STEP: f32 = 15.0;
        const MOST: f32 = 240.0;
        let size = self.asset.size;
        // the grid keeps half the width clear already
        let ahead = self.asset.center.x + (size.x - size.y) * 0.5;
        let nose = self.asset.center.x + size.x * 0.5;
        let fits = |p: Vec2, dir: Vec2| {
            let front = p + dir * nose;
            (1..=4).all(|k| nav.is_free(p + dir * (ahead * k as f32 / 4.0)))
                && map.water_at(front.x, front.y).is_none()
        };
        let mut gone = 0.0;
        let mut i = self.path.len().saturating_sub(1);
        while i >= self.next.max(1) {
            let (from, to) = (self.path[i - 1], self.path[i]);
            let long = from.distance(to);
            let dir = (to - from).normalize_or_zero();
            let mut back = 0.0;
            while back < long && gone + back <= MOST {
                let p = to - dir * back;
                if fits(p, dir) {
                    let moved = gone + back > 0.0;
                    let free = moved && !self.stands_in(p, dir.to_angle(), others);
                    return free.then(|| {
                        let mut path = self.path[..i].to_vec();
                        path.push(p);
                        path
                    });
                }
                back += STEP;
            }
            gone += long;
            if gone > MOST {
                return None;
            }
            i -= 1;
        }
        None
    }

    /// The same for where it is right now.
    pub fn covers(&self, p: Vec2, margin: f32) -> bool {
        let there = !self.hidden && self.loaded_on.is_none() && self.altitude < 1.0;
        there && self.reaches(self.position, self.heading, p, margin)
    }

    fn reaches(&self, at: Vec2, heading: f32, p: Vec2, margin: f32) -> bool {
        let q = Vec2::from_angle(-heading).rotate(p - at) - self.asset.center.truncate();
        let gap = q.abs() - self.asset.size.truncate() * 0.5;
        gap.max(Vec2::ZERO).length() <= margin
    }

    /// How far traffic can go on straight ahead before it touches a wreck.
    /// It keeps its distance, until it is on its way around.
    fn way_to_wreck(&self, wreck: &Vehicle) -> Option<f32> {
        const STEP: f32 = 12.0;
        let far = self.half_length() + wreck.half_length() + 500.0 + self.speed;
        if wreck.position.distance(self.position) > far {
            return None;
        }
        let fwd = Vec2::from_angle(self.heading);
        let middle = self.position + fwd * self.half_length();
        let side = fwd.perp() * (self.asset.size.y * 0.5 + 8.0);
        let touches = |n: &usize| {
            let front = middle + fwd * (*n as f32 * STEP);
            let points = [-1.0, -0.5, 0.0, 0.5, 1.0];
            points.iter().any(|k| wreck.covers(front + side * *k, STEP))
        };
        let look = ((300.0 + self.speed * 0.8) / STEP) as usize;
        let free = (0..look).find(touches)? as f32 * STEP;
        let around = self.passing.is_some_and(|p| p.0 == wreck.id);
        // whoever drives stops 60 before what is in the way
        Some(if around { free + 25.0 } else { free - 130.0 })
    }

    /// Mods make oil on the road a vehicle: one drives over it.
    fn is_flat(&self) -> bool {
        self.asset.size.z < 10.0
    }

    /// Half of how long and wide it is, seen along `heading`: a wreck may
    /// stand across the road.
    fn half_seen(&self, heading: f32) -> Vec2 {
        let half = Vec2::new(self.half_length(), self.asset.size.y * 0.5);
        if !self.wreck {
            return half;
        }
        let (sin, cos) = (self.heading - heading).sin_cos();
        let (sin, cos) = (sin.abs(), cos.abs());
        Vec2::new(half.x * cos + half.y * sin, half.x * sin + half.y * cos)
    }

    pub fn is_moving(&self) -> bool {
        self.next < self.path.len() || self.speed > 1.0
    }

    /// Plan a route to `to`. Returns false if there is no way there.
    pub fn drive_to(&mut self, nav: &NavGrid, to: Vec2) -> bool {
        // not on flat tyres
        if self.wreck {
            return false;
        }
        // a spot off the road: drive to the nearest place a vehicle can be
        let to = if nav.is_free(to) {
            to
        } else {
            nav.nearest_free(to).unwrap_or(to)
        };
        let z = self.transform.w_axis.z;
        match nav.find_path_at(self.position, self.below.then_some(z), to) {
            Some(path) if path.len() >= 2 => {
                self.path = path;
                nav.keep_right(&mut self.path, LANE);
                self.next = 1;
                true
            }
            _ => false,
        }
    }

    /// How far to stay from the side of this other one: close side by side
    /// only with the own ones, as in a garage.
    pub fn berth(&self, other: &Vehicle) -> f32 {
        match other.selectable {
            true => self.asset.size.y * 0.5,
            false => self.asset.size.x * 0.5,
        }
    }

    /// Where to go for `to`: next to whoever stands there already or is on
    /// the way to that spot. `wrecks`: places and sizes of others that lie
    /// around.
    pub fn place_beside(
        &self,
        nav: &NavGrid,
        to: Vec2,
        others: &[Vehicle],
        wrecks: &[(Vec2, f32)],
    ) -> Vec2 {
        let spot = if nav.is_free(to) {
            to
        } else {
            nav.nearest_free(to).unwrap_or(to)
        };
        let half = self.asset.size.truncate() * 0.5;
        let others = || others.iter().filter(|v| v.id != self.id);
        let on = |p: Vec2| {
            wrecks
                .iter()
                .any(|(at, r)| at.distance(p) < r * 0.7 + half.y)
        };
        let hits = |p: Vec2| wrecks.iter().any(|(at, r)| at.distance(p) < r + half.x);
        if !others().any(|v| v.takes_up(spot, self.berth(v))) && !on(to) {
            return to;
        }
        let clear =
            |p| nav.is_free(p) && !hits(p) && !others().any(|v| v.takes_up(p, half.x + 20.0));
        nearest_place(spot, 2000.0, 60.0, clear).unwrap_or(to)
    }

    /// Room for crew and patients as the prototype has it; enough of it when
    /// that says nothing.
    pub fn fit_out(&mut self, consts: &mut crate::script_host::Constants) {
        let of = |n: i32, other: usize| if n > 0 { n as usize } else { other };
        self.capacity = of(self.asset.seats, 6);
        let beds = consts.patient_places(self.asset.task_type as i64);
        self.transports = of(self.asset.transports, beds);
    }

    /// One step of the last bit; true once it is there.
    pub fn shunt(&mut self, dt: f32) -> bool {
        const SPEED: f32 = 150.0;
        let Some((to, facing)) = self.shunts else {
            return true;
        };
        let left = to - self.position;
        let step = left.clamp_length_max(SPEED * dt);
        self.position += step;
        self.wheel_spin += Vec2::from_angle(self.heading).dot(step) / 35.0;
        self.turn_on_the_spot(facing, dt);
        if left.length() <= SPEED * dt {
            self.shunts = None;
        }
        self.shunts.is_none()
    }

    /// One step of turning around, over to the lane on the left.
    fn swing_round(&mut self, dt: f32) {
        let Some(turn) = &mut self.u_turn else { return };
        turn.done = (turn.done + dt / turn.time()).min(1.0);
        let turn = *turn;
        let to = turn.at(turn.done);
        let step = to.distance(self.position);
        self.position = to;
        self.heading = turn.looks(turn.done);
        self.speed = 60.0;
        let right = turn.aside < 0.0;
        self.steer = if right { -MAX_STEER } else { MAX_STEER };
        self.turning = if right { 2 } else { 1 };
        self.waiting = 0.0;
        self.wheel_spin = (self.wheel_spin + step / self.wheel_radius) % std::f32::consts::TAU;
        if turn.done >= 1.0 {
            self.u_turn = None;
            self.steer = 0.0;
        }
    }

    /// Brakes along the way it was going: straight on may be a house.
    pub fn stop(&mut self) {
        self.shunts = None;
        self.faces = None;
        let mut left = self.speed * self.speed / (2.0 * BRAKING);
        if self.speed < 60.0 || self.next >= self.path.len() {
            self.path.clear();
            self.next = 0;
            return;
        }
        let mut from = self.position;
        for i in self.next..self.path.len() {
            let to = self.path[i];
            let long = from.distance(to);
            if long >= left {
                self.path[i] = from + (to - from).normalize_or_zero() * left;
                self.path.truncate(i + 1);
                return;
            }
            left -= long;
            from = to;
        }
    }

    /// It turns where it stands; true when it looks at `to`.
    pub fn turn_on_the_spot(&mut self, to: Vec2, dt: f32) -> bool {
        let d = to - self.position;
        let left = wrap_angle(d.y.atan2(d.x) - self.heading);
        let step = 0.7 * dt;
        self.heading = wrap_angle(self.heading + left.clamp(-step, step));
        left.abs() <= step || d.length_squared() < 1.0
    }

    /// Half the length of the body.
    pub fn half_length(&self) -> f32 {
        self.asset.size.x * 0.5
    }

    /// `gap`: free distance to the vehicle in front, if any.
    pub fn update(&mut self, dt: f32, map: &Map, gap: Option<f32>) {
        if self.flies || self.on_rails || self.loaded_on.is_some() {
            // moved by the app
            return;
        }
        self.held_up = (self.held_up - dt).max(0.0);
        self.sent_back = (self.sent_back - dt).max(0.0);
        if self.u_turn.is_some() {
            self.swing_round(dt);
            self.update_transform(map);
            return;
        }
        let gap = if self.held_up > 0.0 { Some(0.0) } else { gap };
        let mut target_speed = 0.0;
        let mut steer_target = 0.0;
        while self.next < self.path.len() {
            let target = self.path[self.next];
            let to = target - self.position;
            let dist = to.length();
            let last = self.next == self.path.len() - 1;
            let reach = if last {
                35.0
            } else {
                (self.speed * 0.45).max(90.0)
            };
            if dist < reach || inside_turn(to, self.heading, self.wheelbase) {
                self.next += 1;
                continue;
            }
            let diff = wrap_angle(to.y.atan2(to.x) - self.heading);
            steer_target = (diff * 1.6).clamp(-MAX_STEER, MAX_STEER);
            target_speed =
                self.script_speed.unwrap_or(self.max_speed) * (1.0 - (diff.abs() / 1.4).min(0.75));
            // slow down before the end of the route
            let remaining = dist
                + self.path[self.next..]
                    .windows(2)
                    .map(|w| w[0].distance(w[1]))
                    .sum::<f32>();
            target_speed = target_speed.min((2.0 * BRAKING * 0.6 * remaining).sqrt() + 20.0);
            if let Some(gap) = gap {
                // keep a safe distance to whoever is in front
                target_speed =
                    target_speed.min(((gap - 60.0).max(0.0) * 2.0 * BRAKING * 0.5).sqrt());
            }
            break;
        }
        if self.next >= self.path.len() {
            self.path.clear();
            self.next = 0;
        }
        self.braking = target_speed < self.speed - 5.0;
        self.turning = self.next_turn();
        if self.speed < target_speed {
            self.speed = (self.speed + ACCELERATION * dt).min(target_speed);
        } else {
            self.speed = (self.speed - BRAKING * dt).max(target_speed);
        }
        self.steer += (steer_target - self.steer) * (dt * 5.0).min(1.0);
        self.heading =
            wrap_angle(self.heading + self.speed / self.wheelbase * self.steer.tan() * dt);
        let was = self.position;
        self.position += Vec2::from_angle(self.heading) * self.speed * dt;
        self.below = goes_below(map, was, self.position, self.below);
        self.wheel_spin =
            (self.wheel_spin + self.speed * dt / self.wheel_radius) % std::f32::consts::TAU;
        self.update_transform(map);
    }

    /// The side the road ahead bends to: 1 left, 2 right, 0 straight on.
    fn next_turn(&self) -> i64 {
        if self.speed < 1.0 {
            return self.turning;
        }
        let mut at = self.position;
        let mut left = 900.0;
        let mut way = Vec2::ZERO;
        for p in self.path.iter().skip(self.next) {
            let step = *p - at;
            if step.length() > 1.0 {
                way = step;
            }
            left -= step.length();
            at = *p;
            if left < 0.0 {
                break;
            }
        }
        if way == Vec2::ZERO {
            return 0;
        }
        let bend = wrap_angle(way.to_angle() - self.heading);
        match bend {
            b if b > 0.7 => 1,
            b if b < -0.7 => 2,
            _ => 0,
        }
    }

    /// Place the body on the terrain, tilted to follow the slope.
    pub fn update_transform(&mut self, map: &Map) {
        let fwd = Vec2::from_angle(self.heading);
        let left = fwd.perp();
        let (l, w) = (self.asset.size.x * 0.4, self.asset.size.y * 0.4);
        let p = self.position;
        let base = match self.below {
            true => map.terrain_at(p.x, p.y),
            false => map.height_at(p.x, p.y),
        };
        // the wheels are where it is itself, not on the bridge above it
        let h = |p: Vec2| map.floor_near(p.x, p.y, base);
        if self.is_boat() {
            // level on the water, also below bridges
            let z = map
                .water_at(p.x, p.y)
                .unwrap_or_else(|| map.terrain_at(p.x, p.y));
            self.transform = Mat4::from_translation(Vec3::new(p.x, p.y, z))
                * Mat4::from_rotation_z(self.heading);
            return;
        }
        let (hf, hb) = (h(p + fwd * l), h(p - fwd * l));
        let (hl, hr) = (h(p + left * w), h(p - left * w));
        let pitch = ((hf - hb) / (2.0 * l)).atan();
        let roll = ((hl - hr) / (2.0 * w)).atan();
        let z = (hf + hb + hl + hr) / 4.0 + self.altitude;
        let (pitch, roll) = if self.altitude > 1.0 {
            (0.0, 0.0)
        } else {
            (pitch, roll)
        };
        self.transform = Mat4::from_translation(Vec3::new(p.x, p.y, z))
            * Mat4::from_rotation_z(self.heading)
            * Mat4::from_rotation_y(-pitch)
            * Mat4::from_rotation_x(roll);
    }

    pub fn center(&self) -> Vec3 {
        self.transform.transform_point3(self.asset.center)
    }

    /// Turn the rotor, put the support legs out or in.
    pub fn animate(&mut self, dt: f32) {
        self.door_shut = self.doors.update(dt);
        let open = self.rope.is_some() || self.bridge_layer() && self.installed;
        match (&mut self.hatch, open) {
            (Some((open, t)), want) if *open == want => *t += dt * 1000.0,
            (None, false) => {}
            (h, want) => *h = Some((want, 0.0)),
        }
        let playing = self.part_anim.as_ref().map_or("", |a| a.0.as_str());
        let legs = |way: &str| {
            let mut all = self.asset.parts.iter().flat_map(|p| &p.model.animations);
            all.find(|a| a.name.contains("support") && a.name.ends_with(way))
                .map(|a| a.name.clone())
        };
        let want = if self.flies {
            match (self.altitude > 0.0 || self.flight.is_some(), playing) {
                (true, _) => Some("fly".to_string()),
                (false, "fly" | "stop") => Some("stop".to_string()),
                _ => None,
            }
        } else if let Some(b) = &mut self.bucket {
            b.time += dt;
            match (b.working, b.down, playing) {
                (true, ..) => Some("bulldoze".to_string()),
                (_, true, _) => Some("laydown".to_string()),
                (_, _, "") => None,
                _ => Some("pickup".to_string()),
            }
        } else if self.installed {
            legs("_out")
        } else if playing.is_empty() {
            None
        } else {
            legs("_in")
        };
        match (want, &mut self.part_anim) {
            (Some(w), Some((name, t))) if *name == w => *t += dt * 1000.0,
            (Some(w), a) => *a = Some((w, 0.0)),
            (None, a) => *a = None,
        }
    }

    /// Is a lamp in use (it may still flash)? `night`: driving in the dark.
    fn switched_on(&self, light: &oe_formats::e4p::Light, night: bool) -> bool {
        let blinks = |side: i64| {
            let on = if self.blinker != 0 {
                self.blinker
            } else {
                self.turning
            };
            !self.wreck && !self.flies && on & side != 0
        };
        match light.kind {
            1 => self.braking || night,
            2 => self.blue_lights,
            3 => night,
            4 => self.light_on,
            8 => blinks(1),
            9 => blinks(2),
            0 => night && light.shines != oe_formats::e4p::Shines::SomeNights,
            _ => false,
        }
    }

    fn door_moved(&self, door: Option<usize>) -> Mat4 {
        door.map_or(Mat4::IDENTITY, |d| self.doors.moved(&self.asset, d))
    }

    /// The light a lamp throws on the road.
    fn shine(&self, scene: &mut FrameScene, l: &oe_assets::VehicleLight, time: f32, night: bool) {
        let (Some(corners), Some((map, _))) = (l.corners, &l.light.pool) else {
            return;
        };
        let light = &l.light;
        let Some(map) = scene.lightmaps.get(map) else {
            return;
        };
        if !self.switched_on(light, night) || !light.flash.is_lit(time) {
            return;
        }
        let map = map.clone();
        let transform = self.transform * self.door_moved(l.door);
        scene.pools.push(crate::world_renderer::Pool {
            corners: corners.map(|c| transform.transform_point3(c)),
            color: crate::daylight::rgb(light.color),
            map,
        });
    }

    /// Where the part with this name is on the map.
    pub fn part_position(&self, name: &str) -> Option<Vec3> {
        let mut all = self.asset.parts.iter();
        let part = all.find(|p| p.name.eq_ignore_ascii_case(name))?;
        Some((self.transform * part.local).w_axis.truncate())
    }

    /// Is this part of it there now?
    pub fn shows(&self, part: &oe_assets::VehiclePart) -> bool {
        // scripts switch named children on and off
        let off = self.script.children.get(&part.name) == Some(&false);
        let boat = is_boat_part(part) || self.bridge_layer() && part.name == "boat";
        let dozer = is_dozer_part(part) && (self.boat_gone || part.name != "rl");
        !(off || self.boat_gone && boat || dozer)
    }

    /// Add the vehicle's models, lights and rings to the frame.
    pub fn draw(&self, scene: &mut FrameScene, time: f32, selected: bool) {
        for part in &self.asset.parts {
            if !self.shows(part) {
                continue;
            }
            let local = match part.kind {
                PartKind::Wheel { steering } => {
                    let t = part.local.w_axis.truncate();
                    let rot = Mat4::from_mat3(glam::Mat3::from_mat4(part.local));
                    let steer = if steering { self.steer } else { 0.0 };
                    Mat4::from_translation(t)
                        * Mat4::from_rotation_z(steer)
                        * Mat4::from_rotation_y(self.wheel_spin)
                        * rot
                }
                PartKind::Super => match (&self.ladder, &self.crane) {
                    (Some(l), _) => l.place(&part.name) * part.local,
                    (_, Some(c)) => c.place(&part.name) * part.local,
                    _ => part.local,
                },
                _ => part.local,
            };
            let transform = self.transform * self.door_moved(part.door) * local;
            let posed = self.part_anim.as_ref().and_then(|(name, t)| {
                let again = matches!(name.as_str(), "fly" | "bulldoze");
                part.model.posed(name, *t, again)
            });
            let posed = posed.or_else(|| {
                let out = self.ladder.as_ref()?.folded_out();
                let name = crate::ladder::basket_way(&part.model).filter(|_| out > 0.0)?;
                let long = part.model.length(name)?;
                part.model.posed(name, out * long * 1000.0, false)
            });
            let posed = posed.or_else(|| {
                let (open, t) = self.hatch?;
                let names = if open {
                    ["open", "out"]
                } else {
                    ["close", "in"]
                };
                let mut all = names.iter();
                all.find_map(|n| part.model.posed(n, t, false))
            });
            let posed = posed.or_else(|| {
                let (name, t) = self.doors.unfolded(&self.asset, part)?;
                part.model.posed(name, t, false)
            });
            let cut = self.doors.cut;
            let posed = posed.or_else(|| {
                let name = crate::vdoors::SLICE;
                let long = part.model.length(name).filter(|_| cut > 0.0)?;
                part.model.posed(name, cut * long * 1000.0, false)
            });
            match posed {
                Some(surfaces) => scene.skinned.push(SkinnedModel {
                    model: part.model.clone(),
                    surfaces,
                    transform,
                }),
                None => scene.dynamic.push(DynamicModel {
                    model: part.model.clone(),
                    transform,
                }),
            }
        }
        if let Some(c) = self.crane.as_ref().filter(|c| !c.at_rest()) {
            let points = c.cable().map(|p| self.transform.transform_point3(p));
            scene.ribbons.push(crate::world_renderer::Ribbon {
                points: points.to_vec(),
                width: 3.0,
                color: [0.08, 0.08, 0.08],
            });
        }
        if let Some(points) = crate::app::rope::line(self) {
            scene.ribbons.push(crate::world_renderer::Ribbon {
                points: points.to_vec(),
                width: 2.5,
                color: [0.08, 0.08, 0.08],
            });
        }
        let dark = scene.sky.lamps_on;
        // somebody is driving it
        let awake = !self.wreck && (self.path.len() > self.next || self.speed.abs() > 1.0)
            || self.selectable && self.blue_lights;
        for l in &self.asset.lights {
            if self.script.children.get(&l.part) == Some(&false) {
                continue;
            }
            self.shine(scene, l, time, dark && awake);
            let on = self.switched_on(&l.light, dark && awake) && l.light.flash.is_lit(time);
            if !on || !l.light.corona || l.position.length_squared() < 1.0 {
                continue;
            }
            // tail lights are brighter for the brakes
            let strong = match l.light.kind {
                1 if !self.braking => 0.45,
                1 => 1.0,
                2 => 1.3,
                3 => 0.62,
                _ => 0.9,
            };
            let size = l.light.corona_size.clamp(4.0, 200.0) * 0.6;
            let moved = self.transform * self.door_moved(l.door);
            scene.coronas.push(Corona {
                position: moved.transform_point3(l.position),
                color: l.glow.map(|c| c * strong),
                size: if l.light.kind == 3 {
                    size.max(18.0)
                } else {
                    size
                },
            });
        }
        if selected {
            // below a helicopter, not around it
            let c = self.transform.transform_point3(Vec3::ZERO) - Vec3::Z * self.altitude;
            scene.rings.push(Ring {
                center: c,
                radius: self.asset.size.x * 0.58,
                color: [0.35, 0.95, 0.45, 1.0],
            });
        }
    }
}

/// For each vehicle, the free distance to a vehicle in its way.
pub fn gaps(vehicles: &[Vehicle]) -> Vec<Option<f32>> {
    in_front(vehicles)
        .into_iter()
        .map(|f| f.map(|f| f.0))
        .collect()
}

/// A car that turns around: where it began, which way it looked, how far to
/// the left it ends (less than nothing: to the right), how far ahead it swings out and how far it backs up
/// before that.
#[derive(Debug, Clone, Copy)]
pub struct UTurn {
    pub from: Vec2,
    pub heading: f32,
    pub aside: f32,
    pub ahead: f32,
    pub back: f32,
    /// From 0 to 1.
    pub done: f32,
}

impl UTurn {
    /// Seconds for turning, and for backing up first.
    const ROUND: f32 = 3.5;

    fn backing(&self) -> f32 {
        self.back / 150.0
    }

    fn time(&self) -> f32 {
        Self::ROUND + self.backing()
    }

    /// How much of the backing up and of the turning is done then.
    fn parts(&self, done: f32) -> (f32, f32) {
        let t = done * self.time();
        let backed = (t / self.backing().max(0.01)).min(1.0);
        (backed, ((t - self.backing()) / Self::ROUND).clamp(0.0, 1.0))
    }

    /// Which way it looks then.
    pub fn looks(&self, done: f32) -> f32 {
        let round = std::f32::consts::PI * self.parts(done).1;
        wrap_angle(self.heading + if self.aside < 0.0 { -round } else { round })
    }

    /// Where the middle of the car is then.
    pub fn at(&self, done: f32) -> Vec2 {
        let fwd = Vec2::from_angle(self.heading);
        let (backed, round) = self.parts(done);
        let (sin, cos) = (std::f32::consts::PI * round).sin_cos();
        self.from
            + fwd.perp() * self.aside * (1.0 - cos) * 0.5
            + fwd * (self.ahead * sin - self.back * backed)
    }
}

/// The free distance to whoever is in the way of each, and who that is.
pub fn in_front(vehicles: &[Vehicle]) -> Vec<Option<(f32, u32)>> {
    let ahead = |a: &Vehicle, b: &Vehicle| -> Option<f32> {
        if a.ambient && b.wreck {
            return a.way_to_wreck(b);
        }
        let d = b.position - a.position;
        let dist = d.length();
        if dist < 1.0 {
            return None;
        }
        let fwd = Vec2::from_angle(a.heading);
        let along = d.dot(fwd);
        let side = d.perp_dot(fwd).abs();
        let other = b.half_seen(a.heading);
        let width = a.asset.size.y * 0.5 + other.y + 20.0;
        let look = a.half_length() + other.x + 120.0 + a.speed * 0.8;
        (along > 0.0 && along < look && side < width).then(|| along - a.half_length() - other.x)
    };
    // only those close by count: a town may have thousands of parked cars
    let size = |v: &Vehicle| v.half_length() + v.asset.size.y * 0.5;
    let largest = vehicles.iter().map(size).fold(0.0, f32::max);
    let mut line: Vec<(f32, usize)> = vehicles
        .iter()
        .enumerate()
        .map(|(i, v)| (v.position.x, i))
        .collect();
    line.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut near: Vec<usize> = vec![];
    vehicles
        .iter()
        .map(|a| {
            let reach = size(a) + largest * 1.5 + 520.0 + a.speed.abs();
            let from = line.partition_point(|l| l.0 < a.position.x - reach);
            let close = line[from..]
                .iter()
                .take_while(|l| l.0 <= a.position.x + reach)
                .map(|l| l.1)
                .filter(|i| (vehicles[*i].position.y - a.position.y).abs() <= reach);
            near.clear();
            near.extend(close);
            near.sort_unstable();
            near.iter()
                .map(|i| &vehicles[*i])
                .filter(|b| !b.is_flat())
                // crews on a call find their way through the traffic
                .filter(|b| b.id != a.id && !a.wreck && !b.hidden && (a.ambient || !b.ambient))
                .filter(|b| b.wreck && a.ambient || a.passing.is_none_or(|p| p.0 != b.id))
                .filter(|b| {
                    let solid = b.wreck && a.ambient;
                    a.squeeze <= 0.0 || solid || b.is_moving() && b.held <= 0.0
                })
                .filter_map(|b| {
                    let gap = ahead(a, b).or_else(|| a.meets(b))?;
                    // two vehicles waiting for each other: the older one goes
                    if !b.wreck && ahead(b, a).is_some() && a.id < b.id {
                        return None;
                    }
                    Some((gap, b.id))
                })
                .min_by(|x, y| x.0.total_cmp(&y.0))
        })
        .collect()
}

/// Vehicles held up by one that is parked in their way drive around it; at
/// the end of their route they just stop behind it.
pub fn overtake(vehicles: &mut [Vehicle], world: &WorldAsset, dt: f32) {
    for i in 0..vehicles.len() {
        let nav = world.nav_for(vehicles[i].asset.mover);
        let a = &vehicles[i];
        let held = a.is_moving() && a.speed < 5.0 && !a.wreck;
        // ambient traffic keeps its own count
        let held_for = if held { a.held + dt } else { 0.0 };
        vehicles[i].held = held_for;
        if let Some((id, left)) = vehicles[i].passing {
            vehicles[i].passing = (left > dt).then_some((id, left - dt));
        }
        vehicles[i].squeeze = (vehicles[i].squeeze - dt).max(0.0);
        // a thief who gets stuck between the police gives up the car first
        let patience = match &vehicles[i] {
            v if v.ambient => 6.0,
            v if v.stolen => 4.0,
            _ => 2.0,
        };
        if held_for < patience {
            continue;
        }
        let a = &vehicles[i];
        // several that wait for each other: the one that waits longest goes
        let longest = |b: &Vehicle| b.held < held_for || b.held == held_for && b.id > a.id;
        if held_for > 8.0 && !a.ambient {
            let near = |b: &&Vehicle| {
                let far = a.half_length() + b.half_length() + 350.0;
                b.id != a.id && b.held > 0.0 && b.position.distance(a.position) < far
            };
            let mut others = vehicles.iter().filter(near).peekable();
            if others.peek().is_some() && others.all(longest) {
                vehicles[i].squeeze = 4.0;
                vehicles[i].held = 0.0;
                continue;
            }
        }
        let fwd = Vec2::from_angle(a.heading);
        let look = a.half_length() + 350.0;
        let Some(b) = vehicles
            .iter()
            .filter(|b| b.id != a.id && !b.is_moving() && !b.is_flat())
            .filter(|b| {
                let d = b.position - a.position;
                let along = d.dot(fwd);
                let seen = along > 0.0
                    && along < look + b.half_seen(a.heading).x
                    && d.perp_dot(fwd).abs()
                        < a.asset.size.y * 0.5 + b.half_seen(a.heading).y + 20.0;
                seen || a.meets(b).is_some()
            })
            .min_by(|x, y| {
                x.position
                    .distance(a.position)
                    .total_cmp(&y.position.distance(a.position))
            })
        else {
            continue;
        };
        let seen = b.half_seen(a.heading);
        let reach = a.half_length() + seen.x;
        let end = a.path.last().copied().unwrap_or(a.position);
        if end.distance(b.position) < reach + 150.0 {
            vehicles[i].stop();
            vehicles[i].held = 0.0;
            continue;
        }
        let gap = a.asset.size.y * 0.5 + seen.y + 45.0;
        // traffic does not pass into another car, or into somebody coming
        let clear = |p: Vec2, q: Vec2| {
            let far = q + fwd * 250.0;
            let steps = (p.distance(far) / 40.0).ceil().max(1.0);
            let others = vehicles.iter().filter(|c| c.id != a.id && c.id != b.id);
            let mut others = others.filter(|c| c.position.distance(p) < 1500.0);
            !others.any(|c| {
                let on = |n: usize| c.covers(p.lerp(far, n as f32 / steps), a.asset.size.y * 0.5);
                (0..=steps as usize).any(on)
            })
        };
        // left first, as on the road; a unit on a call rather where nothing
        // stands, but goes anyway
        let sides = [(1.0f32, true), (-1.0, true), (1.0, false), (-1.0, false)];
        let way = sides.into_iter().find_map(|(side, wants_room)| {
            if a.ambient && !wants_room {
                return None;
            }
            let out = fwd.perp() * gap * side;
            // around a wreck in a wider bend
            let early = if a.ambient && b.wreck {
                a.half_length()
            } else {
                0.0
            };
            let p = b.position + out - fwd * (seen.x + early);
            let q = b.position + out + fwd * reach;
            let free = nav.line_free(p, q) && nav.is_free(p);
            // the bend towards it has to miss the wreck as well
            let bend = a.position + fwd * a.half_length();
            let miss = |n: usize| {
                let at = bend.lerp(p, n as f32 / 10.0);
                !b.covers(at, a.asset.size.y * 0.5 + 10.0)
            };
            let bend_free = !(a.ambient && b.wreck) || (0..=10).all(miss);
            (free && bend_free && (!wants_room || clear(p, q))).then_some((p, q))
        });
        let past = b.position.dot(fwd) + reach;
        let other = b.id;
        let v = &mut vehicles[i];
        // on its way around one and held up again: there are more of them
        let between = v.passing.is_some();
        if (way.is_none() || between) && !v.ambient {
            // boxed in, as in a full station: a unit on a call does not wait
            // there for ever but squeezes past
            if held_for > 4.0 {
                v.squeeze = 4.0;
                v.held = 0.0;
            }
            continue;
        }
        v.held = 0.0;
        if let Some((p, q)) = way {
            // skip the corners beside the obstacle
            while v.next + 1 < v.path.len()
                && v.path[v.next].dot(fwd) < past
                && v.path[v.next].distance(q) < 800.0
            {
                v.next += 1;
            }
            let rest = v.path.split_off(v.next);
            v.path = vec![v.position, p, q];
            v.path.extend(rest);
            v.next = 1;
            v.passing = Some((other, 12.0));
        }
    }
}

/// Units that are ordered come from at least this far away.
const ARRIVAL: f32 = 9000.0;

/// The roads onto the map, as far out as they go, that lead to `towards`.
fn roads_in(nav: &NavGrid, towards: Vec2) -> Vec<Vec2> {
    // boats have no roads: the water nearest to where they go
    let start = if nav.road_cost == 0 {
        nav.nearest_free(towards)
    } else {
        Some(nav.near_way_in(towards))
    };
    let Some(start) = start else {
        return Vec::new();
    };
    let reachable = nav.reachable(start);
    let mut cells: Vec<(usize, Vec2)> = Vec::new();
    for pass in 0..2 {
        for y in 0..nav.height {
            for x in 0..nav.width {
                let p = nav.center(x, y);
                let edge = nav.to_border(p);
                if edge > 0.0 && reachable[y * nav.width + x] && (pass == 1 || nav.is_road(p)) {
                    cells.push(((edge / nav.cell) as usize, p));
                }
            }
        }
        if !cells.is_empty() {
            break;
        }
    }
    // the outermost cell of every road that comes near the edge
    cells.sort_by_key(|c| c.0);
    let first = cells.first().map_or(0, |c| c.0);
    let mut gates: Vec<Vec2> = Vec::new();
    for reach in [450.0, 2400.0] {
        let near = (reach / nav.cell) as usize + first;
        for (e, p) in &cells {
            if *e <= near && gates.iter().all(|g| g.distance(*p) > 2000.0) {
                gates.push(*p);
            }
        }
        if gates.len() > 1 {
            break;
        }
    }
    gates
}

/// Where an ordered unit drives onto the map: the nearest road in, but far
/// enough from `towards` for the unit to really come driving.
pub fn entry_point(nav: &NavGrid, towards: Vec2) -> Option<Vec2> {
    let gates = roads_in(nav, towards);
    let far = |g: &Vec2| g.distance(towards);
    gates
        .iter()
        .copied()
        .filter(|g| far(g) >= ARRIVAL)
        .min_by(|a, b| far(a).total_cmp(&far(b)))
        .or_else(|| gates.into_iter().max_by(|a, b| far(a).total_cmp(&far(b))))
}

/// The nearest way off the map.
pub fn exit_point(nav: &NavGrid, from: Vec2) -> Option<Vec2> {
    roads_in(nav, from)
        .into_iter()
        .min_by(|a, b| a.distance(from).total_cmp(&b.distance(from)))
}

/// The n-th of these places (with a heading) where nobody lies.
pub fn nth_clear(
    places: impl Iterator<Item = (Vec2, f32)>,
    lying: &[Vec2],
    n: usize,
) -> Option<(Vec2, f32)> {
    let clear = |at: Vec2| lying.iter().all(|l| l.distance(at) > 45.0);
    places.filter(|p| clear(p.0)).nth(n)
}

/// Is whoever goes from `was` to `is` below a bridge there? One gets there
/// from the ground beside it.
pub fn goes_below(map: &Map, was: Vec2, is: Vec2, below: bool) -> bool {
    match (map.deck_at(is.x, is.y), map.deck_at(was.x, was.y)) {
        (None, _) => false,
        (Some(_), Some(_)) => below,
        (Some(d), None) => d - map.terrain_at(was.x, was.y) > 150.0,
    }
}

/// Is somebody at height `z` below a bridge there?
pub fn is_below(map: &Map, at: Vec2, z: f32) -> bool {
    let deck = map.deck_at(at.x, at.y);
    deck.is_some_and(|d| d - z > 150.0 && map.floor_near(at.x, at.y, z) != d)
}

/// The point where a ray first hits the terrain.
pub fn pick_ground(map: &Map, origin: Vec3, dir: Vec3) -> Option<Vec3> {
    if dir.z >= -1e-4 {
        return None;
    }
    let above = |p: Vec3| p.z - map.top_at(p.x, p.y);
    let step = 40.0;
    let mut t = 0.0;
    let mut prev = origin;
    while t < 80000.0 {
        t += step;
        let p = origin + dir * t;
        if above(p) <= 0.0 {
            let (mut a, mut b) = (prev, p);
            for _ in 0..16 {
                let m = (a + b) * 0.5;
                if above(m) > 0.0 {
                    a = m;
                } else {
                    b = m;
                }
            }
            return Some(b);
        }
        prev = p;
    }
    None
}

/// How far straight ahead a vehicle has to go before it can turn: `way` is where
/// it wants to go and `row` who stands around it (place and half the size), all
/// seen from the vehicle, x ahead and y to the left. None when nobody is in the
/// way.
fn clear_of_row(half: Vec2, way: &[Vec2], row: impl Iterator<Item = (Vec2, Vec2)>) -> Option<f32> {
    const FAR: f32 = 2200.0;
    let row: Vec<(Vec2, Vec2)> = row
        .filter(|(d, b)| d.x.abs() < b.x + half.x && d.y.abs() < FAR)
        .collect();
    // the first one it would run into
    let mut from = Vec2::ZERO;
    let mut met = None;
    for to in way {
        let steps = (from.distance(*to) / 30.0).ceil().max(1.0);
        for k in 1..=steps as usize {
            let p = from.lerp(*to, k as f32 / steps);
            if p.length() > FAR {
                break;
            }
            let hit = |(d, b): &&(Vec2, Vec2)| {
                let gap = (p - *d).abs() - *b;
                gap.max_element() < half.y + 45.0
            };
            met = met.or(row.iter().find(hit));
        }
        from = *to;
    }
    let side = met?.0.y.signum();
    let nose = row
        .iter()
        .filter(|(d, _)| d.y * side > 0.0)
        .map(|(d, b)| d.x + b.x)
        .max_by(f32::total_cmp)?;
    let ahead = nose + half.y + 60.0;
    (ahead > 60.0).then_some(ahead)
}

/// The vehicle under a ray, if any (closest to the camera).
pub fn pick_vehicle(vehicles: &[Vehicle], origin: Vec3, dir: Vec3) -> Option<u32> {
    let mut best: Option<(f32, u32)> = None;
    for v in vehicles.iter().filter(|v| !v.hidden) {
        let c = v.center();
        let r = v.asset.size.x * 0.45;
        let t = (c - origin).dot(dir);
        if t < 0.0 {
            continue;
        }
        let d2 = (origin + dir * t).distance_squared(c);
        if d2 <= r * r && best.is_none_or(|b| t < b.0) {
            best = Some((t, v.id));
        }
    }
    best.map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_around() {
        let turn = UTurn {
            from: Vec2::ZERO,
            heading: 0.0,
            aside: -200.0,
            ahead: 0.0,
            back: 300.0,
            done: 0.0,
        };
        assert!(turn.at(0.0).length() < 0.1);
        // straight back first
        assert!(turn.at(0.3).y.abs() < 0.1 && turn.looks(0.3).abs() < 0.01);
        assert!(turn.at(1.0).distance(Vec2::new(-300.0, -200.0)) < 0.1);
        assert!((turn.looks(1.0).abs() - std::f32::consts::PI).abs() < 0.01);
    }

    #[test]
    fn boxes_meet_when_they_overlap() {
        let a = (Vec2::ZERO, Vec2::new(400.0, 125.0), 0.0);
        // side by side, behind each other, across
        assert!(!meet(a, (Vec2::new(0.0, 260.0), a.1, 0.0)));
        assert!(meet(a, (Vec2::new(0.0, 240.0), a.1, 0.0)));
        assert!(meet(a, (Vec2::new(700.0, 100.0), a.1, 0.0)));
        assert!(!meet(a, (Vec2::new(810.0, 0.0), a.1, 0.0)));
        let across = std::f32::consts::FRAC_PI_2;
        assert!(meet(a, (Vec2::new(0.0, 500.0), a.1, across)));
        assert!(!meet(a, (Vec2::new(0.0, 540.0), a.1, across)));
    }

    #[test]
    fn points_beside_the_car_cannot_be_reached() {
        let r = 300.0 / MAX_STEER.tan();
        assert!(inside_turn(Vec2::new(0.0, r), 0.0, 300.0));
        assert!(inside_turn(Vec2::new(0.0, -r), 0.0, 300.0));
        // ahead, or far enough to the side to turn to
        assert!(!inside_turn(Vec2::new(400.0, 0.0), 0.0, 300.0));
        assert!(!inside_turn(Vec2::new(0.0, 2.5 * r), 0.0, 300.0));
        assert!(!inside_turn(Vec2::new(-400.0, 0.0), 0.0, 300.0));
    }

    #[test]
    fn nobody_gets_out_on_somebody_lying_there() {
        let places = || (0..6).map(|n| (Vec2::new(n as f32 * 55.0, 0.0), 0.0));
        let mut lying = Vec::new();
        for n in 0..3 {
            let (at, _) = nth_clear(places(), &lying, 0).unwrap();
            assert_eq!(at.x, n as f32 * 55.0);
            lying.push(at);
        }
        // the crew keeps apart as well, and a full row has no place left
        assert_eq!(nth_clear(places(), &lying, 1).unwrap().0.x, 220.0);
        assert!(nth_clear(places(), &lying, 3).is_none());
    }

    #[test]
    fn leaves_a_row_straight_ahead() {
        let half = Vec2::new(200.0, 60.0);
        let beside = [(Vec2::new(0.0, 230.0), half)];
        let left = [Vec2::new(300.0, 500.0)];
        // past the nose of the neighbour, and its own width
        assert_eq!(clear_of_row(half, &left, beside.into_iter()), Some(320.0));
        // to the other side, far ahead, or alone: nothing to do
        let right = [Vec2::new(300.0, -500.0)];
        assert_eq!(clear_of_row(half, &right, beside.into_iter()), None);
        let far = [Vec2::new(900.0, 0.0), Vec2::new(900.0, 500.0)];
        assert_eq!(clear_of_row(half, &far, beside.into_iter()), None);
        assert_eq!(clear_of_row(half, &left, std::iter::empty()), None);
    }

    #[test]
    fn angles_wrap() {
        assert!((wrap_angle(3.5) - (3.5 - std::f32::consts::TAU)).abs() < 1e-5);
        assert!((wrap_angle(-0.2) + 0.2).abs() < 1e-6);
    }
}
