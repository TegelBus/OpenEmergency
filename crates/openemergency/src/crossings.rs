//! Traffic lights, level crossings and the trains of free play. What belongs
//! together the makers of the maps say with names: the lights `traffic_3_1_1`
//! and the stretch of road `traffic_3_1` where cars wait for them, the gates
//! `railgate_a2_1`, the lamps `railgatelight_a2_1` and the stretch
//! `railgatearea_a2_1`, the switch box `trafficobj_3`, and the wagons and the
//! line called `train1`. (Part of `App`.)

use super::*;
use crate::fire::OBJECT_ID_BASE;
use oe_formats::e4m::{inside, Area, Map};

/// Seconds of green, of yellow and of red for everybody.
const GREEN: f32 = 12.0;
const YELLOW: f32 = 3.0;
const CLEAR: f32 = 2.0;
const TURN: f32 = GREEN + YELLOW + CLEAR;

/// Speed of a train, cm/s, and how fast it slows down.
const TRAIN_SPEED: f32 = 1500.0;
const TRAIN_BRAKES: f32 = 420.0;
/// The gates close so many seconds before the train is there.
const WARNING: f32 = 9.0;
/// Half the width of what a train needs.
const TRACK: f32 = 190.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Green,
    Yellow,
    Red,
    RedYellow,
    /// Out of order.
    Dark,
}

impl Shown {
    /// What lights up of a traffic light, by `lighttype`.
    fn lamp(self, kind: i32) -> bool {
        match kind {
            5 => self == Shown::Green,
            6 => matches!(self, Shown::Yellow | Shown::RedYellow),
            7 => matches!(self, Shown::Red | Shown::RedYellow),
            _ => false,
        }
    }
}

/// A stretch of road where the traffic waits.
#[derive(Debug, Clone)]
struct Zone {
    points: Vec<[f32; 3]>,
    middle: V2,
    /// The direction the road runs in there, one way or the other.
    along: V2,
    radius: f32,
}

impl Zone {
    fn of(area: &Area) -> Option<Zone> {
        let p: Vec<V2> = area.points.iter().map(|p| V2::new(p[0], p[1])).collect();
        if p.len() < 3 {
            return None;
        }
        let middle = p.iter().sum::<V2>() / p.len() as f32;
        // it lies across the lane: the longest side is the stop line
        let side = |i: usize| p[(i + 1) % p.len()] - p[i];
        let long = (0..p.len())
            .map(side)
            .max_by(|a, b| a.length().total_cmp(&b.length()))?;
        Some(Zone {
            points: area.points.clone(),
            middle,
            along: long.normalize_or_zero().perp(),
            radius: p.iter().map(|q| q.distance(middle)).fold(0.0, f32::max),
        })
    }

    /// How far it is for somebody at `front` who drives towards `ahead`.
    fn distance(&self, front: V2, ahead: V2, look: f32) -> Option<f32> {
        if self.middle.distance(front) > look + self.radius || self.along.dot(ahead).abs() < 0.7 {
            return None;
        }
        let steps = (look / 30.0) as usize;
        (0..=steps).map(|k| k as f32 * 30.0).find(|s| {
            let p = front + ahead * *s;
            inside(&self.points, p.x, p.y)
        })
    }
}

/// Those who come from one side.
struct Approach {
    number: u32,
    zones: Vec<Zone>,
    /// Which of the two get green together.
    group: usize,
}

struct Crossing {
    number: u32,
    middle: V2,
    approaches: Vec<Approach>,
    clock: f32,
    dark: bool,
}

/// What a group of lights shows `clock` seconds into the programme.
fn shown(clock: f32, group: usize) -> Shown {
    let t = (clock - group as f32 * TURN).rem_euclid(2.0 * TURN);
    match t {
        t if t < GREEN => Shown::Green,
        t if t < GREEN + YELLOW => Shown::Yellow,
        t if t > 2.0 * TURN - 1.0 => Shown::RedYellow,
        _ => Shown::Red,
    }
}

impl Crossing {
    fn shows(&self, group: usize) -> Shown {
        if self.dark {
            Shown::Dark
        } else {
            shown(self.clock, group)
        }
    }
}

struct LevelCrossing {
    number: u32,
    middle: V2,
    gates: Vec<u32>,
    zones: Vec<Zone>,
    shut: bool,
    broken: bool,
    /// Seconds since the gates began to move.
    moved: f32,
    /// The bell.
    sound: Option<i64>,
}

/// What a lamp of the map belongs to.
#[derive(Clone, Copy)]
enum Post {
    /// Index of the crossing, and the group.
    Light(usize, usize),
    Rail(usize),
}

struct Train {
    /// The wagons, and how far each is behind the first.
    cars: Vec<(u32, f32, f32)>,
    line: Vec<V2>,
    /// Where the first one is, along the line; before the start it is not
    /// there yet.
    at: f32,
    speed: f32,
    /// Seconds until the next one.
    wait: f32,
    sound: Option<i64>,
}

#[derive(Default)]
pub struct Signals {
    crossings: Vec<Crossing>,
    rails: Vec<LevelCrossing>,
    /// By index into `map.objects`.
    posts: HashMap<usize, Post>,
    train: Option<Train>,
    coupled: Vec<Coupled>,
    pub lamps: crate::daylight::Lamps,
    state: Vec<Shown>,
    /// The boxes that wait for an engineer, and the bell of each.
    alarms: Vec<(u32, i64)>,
}

/// The numbers after `kind` in the name of an object or area: 3 and 1 for
/// `traffic_3_1_4`.
fn numbers(name: &str, kind: &str) -> Option<Vec<u32>> {
    let name = name.to_lowercase();
    let rest = name.strip_prefix(kind)?.trim_start_matches('_');
    rest.split('_')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| n.parse().ok())
        .collect::<Option<Vec<u32>>>()
        .filter(|n| !n.is_empty())
}

/// The same for the names with a side: 2 for `railgate_a2_1`.
fn side_number(name: &str, kind: &str) -> Option<u32> {
    let name = name.to_lowercase();
    let rest = name.strip_prefix(kind)?.strip_prefix('_')?;
    let rest = rest.strip_prefix(['a', 'b'])?;
    let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    n.parse().ok()
}

fn flat(p: [f32; 3]) -> V2 {
    V2::new(p[0], p[1])
}

impl Signals {
    pub fn of(map: &Map) -> Signals {
        let mut s = Signals::default();
        // crossing, approach, and the way the road runs there
        let mut lights: Vec<(usize, u32, u32, V2, V2)> = Vec::new();
        for (i, o) in map.objects.iter().enumerate() {
            let Some(n) = numbers(&o.name, "traffic_").filter(|n| n.len() > 1) else {
                continue;
            };
            let facing = V2::new(o.rotation[1], o.rotation[4]);
            lights.push((i, n[0], n[1], flat(o.position), facing));
        }
        let mut waits: Vec<(u32, u32, Zone)> = Vec::new();
        for a in &map.areas {
            let n = numbers(&a.name, "traffic_").filter(|n| n.len() > 1);
            if let (Some(n), Some(z)) = (n, Zone::of(a)) {
                waits.push((n[0], n[1], z));
            }
        }
        let mut all: Vec<u32> = lights.iter().map(|l| l.1).collect();
        all.extend(waits.iter().map(|w| w.0));
        all.sort_unstable();
        all.dedup();
        for number in all {
            let mut sides: Vec<(u32, V2)> = Vec::new();
            for w in waits.iter().filter(|w| w.0 == number) {
                sides.push((w.1, w.2.along));
            }
            for l in lights.iter().filter(|l| l.1 == number) {
                sides.push((l.2, l.4));
            }
            sides.sort_by_key(|s| s.0);
            sides.dedup_by_key(|s| s.0);
            let Some(first) = sides.first().map(|s| s.1) else {
                continue;
            };
            let approaches: Vec<Approach> = sides
                .iter()
                .map(|(n, along)| Approach {
                    number: *n,
                    zones: waits
                        .iter()
                        .filter(|w| w.0 == number && w.1 == *n)
                        .map(|w| w.2.clone())
                        .collect(),
                    group: usize::from(along.dot(first).abs() < 0.707),
                })
                .collect();
            let places: Vec<V2> = lights
                .iter()
                .filter(|l| l.1 == number)
                .map(|l| l.3)
                .chain(waits.iter().filter(|w| w.0 == number).map(|w| w.2.middle))
                .collect();
            for l in lights.iter().filter(|l| l.1 == number) {
                let group = approaches.iter().find(|a| a.number == l.2);
                let group = group.map_or(0, |a| a.group);
                s.posts.insert(l.0, Post::Light(s.crossings.len(), group));
            }
            s.crossings.push(Crossing {
                number,
                middle: places.iter().sum::<V2>() / places.len().max(1) as f32,
                approaches,
                // not all at the same time
                clock: number as f32 * 7.3,
                dark: false,
            });
        }
        s.level_crossings(map);
        s
    }

    fn level_crossings(&mut self, map: &Map) {
        let mut at: Vec<(u32, u32, V2)> = Vec::new();
        for (i, o) in map.objects.iter().enumerate() {
            if let Some(n) = side_number(&o.name, "railgate") {
                at.push((n, OBJECT_ID_BASE + i as u32, flat(o.position)));
            }
        }
        let mut all: Vec<u32> = at.iter().map(|a| a.0).collect();
        all.sort_unstable();
        all.dedup();
        for number in all {
            let mine: Vec<_> = at.iter().filter(|a| a.0 == number).collect();
            let sum: V2 = mine.iter().map(|a| a.2).sum();
            let areas = map.areas.iter();
            self.rails.push(LevelCrossing {
                number,
                middle: sum / mine.len() as f32,
                gates: mine.iter().map(|a| a.1).collect(),
                zones: areas
                    .filter(|a| side_number(&a.name, "railgatearea") == Some(number))
                    .filter_map(Zone::of)
                    .collect(),
                shut: false,
                broken: false,
                moved: 1e6,
                sound: None,
            });
        }
        for (i, o) in map.objects.iter().enumerate() {
            let Some(n) = side_number(&o.name, "railgatelight") else {
                continue;
            };
            if let Some(k) = self.rails.iter().position(|r| r.number == n) {
                self.posts.insert(i, Post::Rail(k));
            }
        }
    }

    /// Room for `v` before a light that is red or a gate that is closed.
    pub fn gap(&self, v: &Vehicle) -> Option<f32> {
        if !v.ambient || v.stolen || !v.is_moving() {
            return None;
        }
        let ahead = V2::from_angle(v.heading);
        let front = v.position + ahead * v.half_length();
        let look = 200.0 + v.speed * 1.2;
        let mut gap: Option<f32> = None;
        // 60 is what they keep to whatever is in front of them
        let mut stop = |d: f32| gap = Some(gap.map_or(d + 60.0, |g| g.min(d + 60.0)));
        for c in &self.crossings {
            if c.dark || c.middle.distance(front) > 2500.0 {
                continue;
            }
            let alone = c.approaches.len() < 2;
            for a in &c.approaches {
                let light = c.shows(a.group);
                if light == Shown::Green {
                    continue;
                }
                for z in &a.zones {
                    // only those who drive to it, not away from it
                    if !alone && (c.middle - z.middle).dot(ahead) < 0.0 {
                        continue;
                    }
                    let Some(d) = z.distance(front, ahead, look) else {
                        continue;
                    };
                    // too late to stop
                    if light == Shown::Yellow && d < v.speed * 0.4 {
                        continue;
                    }
                    stop(d);
                }
            }
        }
        for r in self.rails.iter().filter(|r| r.shut) {
            for z in &r.zones {
                if (r.middle - z.middle).dot(ahead) < 0.0 {
                    continue;
                }
                if let Some(d) = z.distance(front, ahead, look) {
                    stop(d);
                }
            }
        }
        gap
    }

    /// Does this lamp of the map burn? `walkers`: it is one for those on
    /// foot, who go when the cars stand still.
    fn burns(&self, object: usize, kind: i32, walkers: bool) -> bool {
        match self.posts.get(&object) {
            Some(Post::Light(c, group)) => {
                let shows = self.crossings[*c].shows(*group);
                let shows = match (walkers, shows) {
                    (true, Shown::Dark) => Shown::Dark,
                    (true, Shown::Red) => Shown::Green,
                    (true, _) => Shown::Red,
                    (false, s) => s,
                };
                shows.lamp(kind)
            }
            Some(Post::Rail(r)) => {
                let r = &self.rails[*r];
                kind == 7 && r.shut && !r.broken
            }
            None => false,
        }
    }

    /// Put the lamps on and off when something changed.
    fn light_up(&mut self, world: &WorldAsset, gone: &std::collections::HashSet<usize>) {
        let state: Vec<Shown> = self
            .crossings
            .iter()
            .flat_map(|c| [c.shows(0), c.shows(1)])
            .chain(self.rails.iter().map(|r| match r.shut && !r.broken {
                true => Shown::Red,
                false => Shown::Dark,
            }))
            .collect();
        if state == self.state {
            return;
        }
        self.state = state;
        // what stands first on a post is the light itself, the rest is for
        // those on foot
        let mut main: HashMap<usize, usize> = HashMap::new();
        for l in &world.lamps {
            if let (true, Some(i)) = (self.posts.contains_key(&l.object), l.instance) {
                let m = main.entry(l.object).or_insert(i);
                *m = (*m).min(i);
            }
        }
        let on = |l: &oe_assets::world::Lamp| {
            if !self.posts.contains_key(&l.object) || l.instance.is_some_and(|i| gone.contains(&i))
            {
                return false;
            }
            let walkers = main.get(&l.object).copied() != l.instance;
            self.burns(l.object, l.light.kind, walkers)
        };
        self.lamps = crate::daylight::Lamps::of(world, on);
    }

    /// Where the train is on the line, front and back.
    fn train_at(&self) -> Option<(f32, f32)> {
        let t = self.train.as_ref()?;
        let long = t.cars.last()?.1 + 700.0;
        (t.wait <= 0.0).then_some((t.at, t.at - long))
    }
}

/// Wagons behind an engine, for scripts.
struct Coupled {
    engine: u32,
    /// How far each is behind the engine, and how it is turned.
    cars: Vec<(u32, f32, f32)>,
    /// Where the engine has been, the oldest first.
    trail: Vec<V2>,
}

/// Where `s` along the line is, and the way it runs there.
fn on_line(line: &[V2], s: f32) -> (V2, V2) {
    let mut left = s;
    for (i, w) in line.windows(2).enumerate() {
        let d = w[1] - w[0];
        let l = d.length().max(1.0);
        if left <= l || i + 2 == line.len() {
            return (w[0] + d / l * left, d / l);
        }
        left -= l;
    }
    (line.first().copied().unwrap_or_default(), V2::X)
}

/// How far along the line the point next to `p` is, and how far off.
fn beside_line(line: &[V2], p: V2) -> (f32, f32) {
    let mut best = (0.0, f32::MAX);
    let mut before = 0.0;
    for w in line.windows(2) {
        let d = w[1] - w[0];
        let l = d.length().max(1.0);
        let k = ((p - w[0]).dot(d) / l).clamp(0.0, l);
        let off = (w[0] + d / l * k).distance(p);
        if off < best.1 {
            best = (before + k, off);
        }
        before += l;
    }
    best
}

impl App {
    /// The wagons at the edge of the free play map wait for their time.
    pub(super) fn prepare_train(&mut self) {
        let Some(world) = self.world.clone() else {
            return;
        };
        if !self.freeplay {
            return;
        }
        let path = world.map.paths.iter().find(|p| {
            let n = p.name.to_lowercase();
            n.strip_prefix("train")
                .is_some_and(|r| r.chars().all(|c| c.is_ascii_digit() || c == '_'))
        });
        let Some(line) = path.map(|p| p.points.iter().map(|p| flat(*p)).collect::<Vec<_>>()) else {
            return;
        };
        if line.len() < 2 {
            return;
        }
        let wagon = |name: &str| {
            let name = name.to_lowercase();
            let rest = name.strip_prefix("train");
            rest.is_some_and(|r| r.chars().all(|c| c.is_ascii_digit() || c == '_'))
        };
        // as the map has them: after loading a game they may be anywhere
        let mut places = world.map.objects.iter().filter(|o| wagon(&o.name));
        let mut cars = Vec::new();
        for v in self.vehicles.iter_mut().filter(|v| wagon(&v.name)) {
            let Some(o) = places.next() else { break };
            let ahead = V2::new(o.rotation[0], o.rotation[3]);
            let (s, _) = beside_line(&line, flat(o.position));
            let way = on_line(&line, s).1;
            let turned = ahead.y.atan2(ahead.x) - way.y.atan2(way.x);
            v.selectable = false;
            v.ambient = false;
            v.garage = None;
            v.hidden = true;
            v.on_rails = true;
            cars.push((v.id, s, turned));
        }
        // the one that is furthest along the line leads
        let Some(front) = cars.iter().map(|c| c.1).reduce(f32::max) else {
            return;
        };
        cars.sort_by(|a, b| b.1.total_cmp(&a.1));
        for c in &mut cars {
            c.1 = front - c.1;
        }
        println!("a train of {} runs here", cars.len());
        self.street.signals.train = Some(Train {
            cars,
            line,
            at: 0.0,
            speed: 0.0,
            wait: self.street.params.train * 0.4,
            sound: None,
        });
    }

    /// The engine takes the wagon along from now on.
    pub(super) fn couple(&mut self, engine: i64, wagon: i64) {
        let find = |id: i64| self.vehicles.iter().position(|v| v.id as i64 == id);
        let Some(e) = find(engine) else {
            return;
        };
        let (at, ahead) = (self.vehicles[e].position, self.vehicles[e].heading);
        let (id, from, heading) = if let Some(w) = find(wagon) {
            let v = &mut self.vehicles[w];
            v.on_rails = true;
            (v.id, v.position, v.heading)
        } else if let Some(t) = self.things.get(wagon) {
            // a part of the map
            let ahead = t.transform.x_axis;
            let at = t.transform.w_axis.truncate().truncate();
            (t.id, at, ahead.y.atan2(ahead.x))
        } else {
            return;
        };
        let engine = self.vehicles[e].id;
        let all = &mut self.street.signals.coupled;
        if all.iter().any(|c| c.cars.iter().any(|c| c.0 == id)) {
            return;
        }
        let i = match all.iter().position(|c| c.engine == engine) {
            Some(i) => i,
            None => {
                all.push(Coupled {
                    engine,
                    cars: Vec::new(),
                    trail: vec![at],
                });
                all.len() - 1
            }
        };
        let c = &mut all[i];
        let behind = from.distance(at);
        // the way they stand is the way they came
        if behind > c.cars.iter().map(|c| c.1).fold(0.0, f32::max) {
            c.trail.insert(0, from);
        }
        c.cars.push((id, behind, heading - ahead));
    }

    pub(super) fn uncouple(&mut self, wagon: i64) {
        for c in &mut self.street.signals.coupled {
            c.cars.retain(|c| c.0 as i64 != wagon);
        }
    }

    fn pull_wagons(&mut self, world: &WorldAsset) {
        for c in &mut self.street.signals.coupled {
            let Some(e) = self.vehicles.iter().find(|v| v.id == c.engine) else {
                // it left the map with everything behind it
                for (id, ..) in c.cars.drain(..) {
                    self.things.remove(id as i64);
                    if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == id) {
                        v.stop();
                        v.speed = 0.0;
                        v.leaving = true;
                    }
                }
                continue;
            };
            let (at, speed) = (e.position, e.speed);
            if c.trail.last().is_some_and(|l| l.distance(at) < 20.0) {
                continue;
            }
            c.trail.push(at);
            let back: Vec<V2> = c.trail.iter().rev().copied().collect();
            for (id, behind, turned) in &c.cars {
                let (p, way) = on_line(&back, *behind);
                if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == *id) {
                    v.position = p;
                    v.heading = (-way.y).atan2(-way.x) + turned;
                    v.speed = speed;
                    v.update_transform(&world.map);
                } else if let Some(t) = self.things.get(*id as i64) {
                    let heading = (-way.y).atan2(-way.x) + turned;
                    let was = t.transform;
                    let turn = heading - was.x_axis.y.atan2(was.x_axis.x);
                    // as high above the rails as before
                    let old = was.w_axis.truncate();
                    let high = old.z - world.map.top_at(old.x, old.y);
                    let to = p.extend(world.map.top_at(p.x, p.y) + high);
                    let m = glam::Mat4::from_translation(to)
                        * glam::Mat4::from_rotation_z(turn)
                        * glam::Mat4::from_mat3(glam::Mat3::from_mat4(was));
                    self.things.put(*id as i64, m);
                }
            }
            if c.trail.len() > 3000 {
                c.trail.drain(..1000);
            }
        }
    }

    /// Lights, gates and trains, one step.
    pub(super) fn crossings_step(&mut self, dt: f32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        self.train_step(dt, &world);
        self.pull_wagons(&world);
        self.gates_step(dt);
        self.alarms_ring();
        let mut dark: Vec<u32> = Vec::new();
        for i in &self.street.incidents {
            for r in &i.repairs {
                let o = r.checked_sub(OBJECT_ID_BASE);
                let o = o.and_then(|o| world.map.objects.get(o as usize));
                let n = o.and_then(|o| numbers(&o.name, "trafficobj_"));
                dark.extend(n.and_then(|n| n.first().copied()));
            }
        }
        for c in &mut self.street.signals.crossings {
            c.clock += dt;
            c.dark = dark.contains(&c.number);
        }
        let gone = self.things.gone().clone();
        self.street.signals.light_up(&world, &gone);
    }

    /// Update traffic light lamps on a watching guest without moving trains.
    pub(super) fn lights_only_step(&mut self, dt: f32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        for c in &mut self.street.signals.crossings {
            c.clock += dt;
        }
        let gone = self.things.gone().clone();
        self.street.signals.light_up(&world, &gone);
    }

    /// The box of a crossing out of order rings until it is repaired.
    fn alarms_ring(&mut self) {
        let all = self.street.incidents.iter();
        let all = all.filter(|i| i.tag == "EFPEventRailwayCrossingFailure");
        let out: Vec<u32> = all.flat_map(|i| i.repairs.clone()).collect();
        let mut alarms = std::mem::take(&mut self.street.signals.alarms);
        alarms.retain(|(id, sound)| {
            let still = out.contains(id);
            if !still {
                self.stop_sound(*sound);
            }
            still
        });
        for id in out {
            let known = alarms.iter().any(|a| a.0 == id);
            if let Some(at) = self.place_of(id).filter(|_| !known) {
                let at = at.w_axis.truncate();
                let sound = self.keep_sounding("mod:Audio/FX/misc/railcrossing01.wav", at);
                alarms.push((id, sound));
            }
        }
        self.street.signals.alarms = alarms;
    }

    fn gates_step(&mut self, dt: f32) {
        let train = self.street.signals.train_at();
        let line = self.street.signals.train.as_ref().map(|t| t.line.clone());
        let mut bells = Vec::new();
        for i in 0..self.street.signals.rails.len() {
            let r = &self.street.signals.rails[i];
            let near = train.zip(line.as_ref()).is_some_and(|((front, back), l)| {
                let (s, off) = beside_line(l, r.middle);
                off < 1500.0 && front + TRAIN_SPEED * WARNING > s - 500.0 && back < s + 500.0
            });
            let broken = r.gates.iter().any(|g| self.street.broken(*g));
            let r = &mut self.street.signals.rails[i];
            r.moved += dt;
            r.broken = broken;
            if r.shut != near {
                r.shut = near;
                r.moved = 0.0;
                bells.push((i, near));
            }
            // the map has them closed; one that does not work stays up
            let way = if r.shut && !r.broken { "close" } else { "open" };
            let pose = Some((way, r.moved));
            for g in r.gates.clone() {
                self.things.set_pose(g as i64, pose);
            }
        }
        for (i, on) in bells {
            let r = &self.street.signals.rails[i];
            let (at, old, broken) = (r.middle, r.sound, r.broken);
            if let Some(id) = old {
                self.stop_sound(id);
            }
            let bell = on && !broken;
            let at = at.extend(self.camera.target.z + 200.0);
            let sound =
                bell.then(|| self.keep_sounding("mod:Audio/FX/misc/railcrossing01.wav", at));
            self.street.signals.rails[i].sound = sound;
        }
        self.walkers_wait();
    }

    /// Nobody walks over the rails with a train coming.
    fn walkers_wait(&mut self) {
        let Some((front, back)) = self.street.signals.train_at() else {
            return;
        };
        let Some(t) = &self.street.signals.train else {
            return;
        };
        for p in &mut self.persons {
            let walks = p.ambient || p.stroll.is_some();
            if !walks || !p.is_moving() || p.in_vehicle.is_some() {
                continue;
            }
            let (s, off) = beside_line(&t.line, p.position);
            let coming = front + TRAIN_SPEED * WARNING > s && back < s + 200.0;
            if !coming || !(TRACK + 40.0..TRACK + 160.0).contains(&off) {
                continue;
            }
            let (at, _) = on_line(&t.line, s);
            if (at - p.position).dot(V2::from_angle(p.heading)) > 0.0 {
                p.held = 0.5;
            }
        }
    }

    fn train_step(&mut self, dt: f32, world: &WorldAsset) {
        let every = self.street.params.train.max(60.0);
        let Some(mut t) = self.street.signals.train.take() else {
            return;
        };
        if t.wait > 0.0 {
            t.wait -= dt;
            if t.wait <= 0.0 {
                // on its way already, beyond the edge of the map
                t.at = -TRAIN_SPEED * WARNING;
                t.speed = TRAIN_SPEED;
            }
            self.street.signals.train = Some(t);
            return;
        }
        // whatever stands on the rails: the driver brakes
        let mut free = f32::MAX;
        for v in &self.vehicles {
            if v.on_rails || v.hidden || v.altitude > 200.0 || v.loaded_on.is_some() {
                continue;
            }
            let (s, off) = beside_line(&t.line, v.position);
            if off < TRACK + v.asset.size.y * 0.5 && s > t.at {
                free = free.min(s - t.at - 700.0 - v.half_length());
            }
        }
        let most = match free < 6000.0 {
            true => (2.0 * TRAIN_BRAKES * (free - 150.0).max(0.0)).sqrt(),
            false => TRAIN_SPEED,
        };
        let most = most.min(TRAIN_SPEED);
        t.speed = if t.speed > most {
            (t.speed - TRAIN_BRAKES * dt).max(most)
        } else {
            (t.speed + 200.0 * dt).min(most)
        };
        t.at += t.speed * dt;
        let long: f32 = t.line.windows(2).map(|w| w[0].distance(w[1])).sum();
        for (id, behind, turned) in &t.cars {
            let s = t.at - behind;
            let (p, way) = on_line(&t.line, s);
            if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == *id) {
                v.hidden = !(0.0..=long).contains(&s);
                v.position = p;
                v.heading = way.y.atan2(way.x) + turned;
                v.speed = t.speed;
                v.update_transform(&world.map);
            }
        }
        if t.speed > 100.0 {
            self.run_over(&t);
        }
        let back = t.at - t.cars.last().map_or(0.0, |c| c.1);
        // the sound of the wheels goes with the first wagon
        let there = t.at > -3000.0 && back < long;
        match (t.sound, there) {
            (None, true) => {
                let at = on_line(&t.line, t.at).0.extend(0.0);
                let id = self.keep_sounding("mod:Audio/FX/Vehicles/Train06.wav", at);
                if let Some(c) = t.cars.first() {
                    self.attach_sound(id, c.0);
                }
                t.sound = Some(id);
            }
            (Some(id), false) => {
                self.stop_sound(id);
                t.sound = None;
            }
            _ => {}
        }
        if back > long {
            t.wait = every;
            for c in &t.cars {
                if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == c.0) {
                    v.hidden = true;
                }
            }
        }
        self.street.signals.train = Some(t);
    }

    /// Whoever is right in front of the train.
    fn run_over(&mut self, t: &Train) {
        let hit: Vec<u32> = self
            .persons
            .iter()
            .filter(|p| p.on_foot() && !p.hidden && !p.is_down() && p.aloft.is_none())
            .filter(|p| {
                let (s, off) = beside_line(&t.line, p.position);
                off < 150.0 && (t.at - 400.0..t.at + 750.0).contains(&s)
            })
            .map(|p| p.id)
            .collect();
        for id in hit {
            self.hit_by_train(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_the_maps() {
        assert_eq!(numbers("traffic_2_1_4", "traffic_"), Some(vec![2, 1, 4]));
        assert_eq!(numbers("Traffic_10_3_", "traffic_"), Some(vec![10, 3]));
        assert_eq!(numbers("traffic_car02", "traffic_"), None);
        assert_eq!(side_number("railgate_a2_1", "railgate"), Some(2));
        assert_eq!(side_number("railgatelight_a2_1", "railgate"), None);
        assert_eq!(side_number("Railgatearea_b3_1", "railgatearea"), Some(3));
    }

    #[test]
    fn never_green_for_both() {
        for t in 0..400 {
            let t = t as f32 * 0.1;
            let (a, b) = (shown(t, 0), shown(t, 1));
            let goes = |s| matches!(s, Shown::Green | Shown::Yellow);
            assert!(!(goes(a) && goes(b)), "{t}: {a:?} and {b:?}");
        }
    }

    #[test]
    fn a_stretch_across_the_road() {
        let area = Area {
            name: "traffic_1_1".into(),
            class: "Road".into(),
            height: 100.0,
            points: vec![
                [0.0, 0.0, 0.0],
                [100.0, 0.0, 0.0],
                [100.0, 220.0, 0.0],
                [0.0, 220.0, 0.0],
            ],
        };
        let z = Zone::of(&area).unwrap();
        let d = z.distance(V2::new(-290.0, 100.0), V2::X, 600.0).unwrap();
        assert!((290.0..=320.0).contains(&d), "{d}");
        assert_eq!(z.distance(V2::new(50.0, -290.0), V2::Y, 600.0), None);
        assert_eq!(z.distance(V2::new(120.0, 100.0), V2::X, 600.0), None);
    }

    #[test]
    fn along_a_line() {
        let line = [V2::ZERO, V2::new(1000.0, 0.0), V2::new(1000.0, 500.0)];
        assert_eq!(on_line(&line, -200.0).0, V2::new(-200.0, 0.0));
        assert_eq!(on_line(&line, 1200.0).0, V2::new(1000.0, 200.0));
        let (s, off) = beside_line(&line, V2::new(1050.0, 300.0));
        assert_eq!((s, off), (1300.0, 50.0));
    }
}
