//! What goes on in the street during free play: passers-by, traffic, and the
//! events the player has to deal with. (Part of `App`.)

use super::*;
use crate::events::{EventDef, Mode};
use crate::persons::Stroll;
use incidents::Incident;
use oe_formats::e4m::WaitingPoint;

/// Passers-by and cars around at the same time.
const WALKERS: usize = 30;
const CARS: usize = 16;
/// The same, on maps that don't say where they come from.
const FEW_WALKERS: usize = 14;
const FEW_CARS: usize = 7;
/// A crew notices a suspect, and the other way round, from this far.
const SIGHT: f32 = 700.0;
/// Below this a vehicle needs an engineer; below `BROKEN` even that fails
/// (the game's repair command wants more than a tenth).
const DAMAGED: f32 = 40.0;
const BROKEN: f32 = 10.0;
/// How far a fire hose reaches.
pub const HOSE_LENGTH: f32 = 4500.0;
/// Hoses that fit on one pump vehicle.
pub const CONNECTORS: usize = 4;

/// Somebody at a waiting point, or a bus at its stop.
struct Linger {
    point: usize,
    /// Where one goes to stand, until one is there.
    to: Option<V2>,
    left: f32,
}

/// A spawner of the map with its route.
struct Source {
    cars: bool,
    /// Just the spot itself for those who come out of a door and go where
    /// they like.
    route: Vec<V2>,
    prototypes: Vec<(String, f32)>,
    interval: f32,
    variation: f32,
    /// Seconds until the next one.
    wait: f32,
}

#[derive(Default)]
pub struct Street {
    pub params: crate::events::Params,
    pub signals: crossings::Signals,
    pub climate: super::sky::Changing,
    /// Can be walked to from the road.
    reachable: Vec<bool>,
    gates: Vec<V2>,
    /// The map's own traffic.
    sources: Vec<Source>,
    /// As many cars as the map began with.
    busy: usize,
    /// Who last stopped at which one, and for how many seconds yet.
    lingering: HashMap<u32, Linger>,
    /// Walkers to put halfway along their routes, so that the streets are
    /// not empty at the start.
    head_start: usize,
    /// Civilian car prototypes, once looked up.
    cars: Vec<String>,
    /// The crashed cars this map uses for its accidents.
    wrecks: Vec<String>,
    /// Broken glass and skid marks, as in the map's own crashes.
    litter: Vec<String>,
    next_car: f32,
    /// Until somebody looks whether there is a traffic jam.
    next_look: f32,
    next_walker: f32,
    /// The dead, and the seconds until they are taken away.
    bodies: HashMap<u32, f32>,
    /// Id and position of every hydrant of the map.
    pub hydrants: Vec<(u32, Vec3)>,
    /// Points earned.
    pub score: i64,
    pub arrests: usize,
    /// Crashes the makers of the map laid out in advance, out of sight.
    staged: Vec<Crash>,
    /// The ones that have happened, by name.
    pub crashes: Vec<String>,
    /// What is going on, and how much was solved.
    pub incidents: Vec<Incident>,
    pub solved: usize,
    /// Seconds the earth goes on shaking.
    pub quake: f32,
    /// Seconds hail goes on falling.
    pub hail: f32,
}

/// Ways to have more time between incidents: name, what it does, and how
/// many times longer it takes.
pub const PACES: [(&str, &str, f32); 3] = [
    (
        "As the game",
        "As often as the game or the mod has it.",
        1.0,
    ),
    ("Calmer", "One and a half times as long.", 1.5),
    ("Much calmer", "Two and a half times as long.", 2.5),
];

/// A crash on the free play map: wrecks and debris (`ccar_3`, `ccard_3`)
/// and the victims next to them (`ccarp_3a`).
struct Crash {
    name: String,
    at: V2,
    things: Vec<i64>,
    people: Vec<Person>,
}

/// Can a car stand here, clear of walls, trees and lamp posts; and, if so
/// wanted, wholly on the road?
fn has_room(world: &WorldAsset, car: &VehicleAsset, at: V2, turn: f32, road: bool) -> bool {
    let (c, half) = (car.center.truncate(), car.size.truncate() * 0.5);
    let steps = [-1.0, -0.5, 0.0, 0.5, 1.0];
    steps.iter().all(|x| {
        [-1.0, 0.0, 1.0].iter().all(|y| {
            let p = at + V2::from_angle(turn).rotate(c + half * V2::new(*x, *y));
            world.nav_person.is_free(p) && (!road || world.nav.is_road(p))
        })
    })
}

/// The number in `ccar_3`, `ccard_3` or `ccarp_3a`.
fn crash_of(name: &str) -> Option<String> {
    let name = name.to_lowercase();
    let rest = ["ccar_", "ccard_", "ccarp_"]
        .iter()
        .find_map(|p| name.strip_prefix(p))?;
    let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    (!n.is_empty()).then_some(n)
}

impl Street {
    pub fn new(vfs: &Vfs, world: &WorldAsset, mode: Mode) -> Street {
        let gates = units::road_gates(&world.map, &world.nav);
        // the largest area that can be walked to from a road: some gates
        // lie in a corner that is fenced off
        let mut reachable: Vec<bool> = Vec::new();
        let mut most = 0;
        for g in &gates {
            let Some(from) = world.nav_person.nearest_free(*g) else {
                continue;
            };
            let known = world
                .nav_person
                .cell_of(from)
                .map(|(x, y)| y * world.nav_person.width + x);
            if known.is_some_and(|i| reachable.get(i) == Some(&true)) {
                continue;
            }
            let area = world.nav_person.reachable(from);
            let size = area.iter().filter(|r| **r).count();
            if size > most {
                (most, reachable) = (size, area);
            }
        }
        // for a look at the traffic without the game's car files
        let cars = match std::env::var("OE_CIVIL_CAR") {
            Ok(p) => vec![p],
            Err(_) => vfs
                .files()
                .into_keys()
                .map(|k| k.to_string())
                .filter(|k| {
                    k.starts_with("prototypes/vehicles/civil - cars/")
                        && k.ends_with(".e4p")
                        && !["door", "wheel", "wreck", "driver", "hood", "trunk"]
                            .iter()
                            .any(|w| k.contains(w))
                })
                .collect(),
        };
        // what the map has in its own crashes; else the usual ones
        let crashed = world.map.objects.iter();
        let crashed = crashed.filter(|o| crash_of(&o.name).is_some());
        let mut wrecks: Vec<String> = crashed
            .map(|o| o.prototype.clone())
            .filter(|p| p.to_lowercase().contains("prototypes/vehicles/wreck"))
            .collect();
        if wrecks.is_empty() {
            let all = vfs.files().into_keys().map(|k| k.to_string());
            wrecks = all
                .filter(|k| k.starts_with("prototypes/vehicles/wrecks_sliceable/carwreck"))
                .filter(|k| k.ends_with(".e4p") && !k.contains("door"))
                .collect();
        }
        wrecks.sort();
        wrecks.dedup();
        let litter: Vec<String> = ["glas01", "skidmarks03", "skidmarks02"]
            .iter()
            .map(|n| format!("prototypes/objects/debris/{n}.e4p"))
            .filter(|p| vfs.exists(p))
            .collect();
        let test_car = std::env::var("OE_CIVIL_CAR").ok();
        let sources: Vec<Source> = world
            .map
            .spawners
            .iter()
            .enumerate()
            .filter_map(|(n, s)| {
                let paths = &world.map.paths;
                let named = |n: &String| paths.iter().find(|p| p.name.eq_ignore_ascii_case(n));
                let cars = s
                    .prototypes
                    .first()?
                    .0
                    .to_lowercase()
                    .contains("/vehicles/");
                let route: Vec<V2> = match s.path.as_ref().and_then(named) {
                    Some(r) => r.points.iter().map(|q| V2::new(q[0], q[1])).collect(),
                    None if cars => return None,
                    None => vec![world
                        .nav_person
                        .nearest_free(V2::new(s.position[0], s.position[1]))?],
                };
                Some(Source {
                    cars,
                    route,
                    prototypes: match &test_car {
                        Some(c) if cars => vec![(c.clone(), 1.0)],
                        _ => s.prototypes.clone(),
                    },
                    interval: s.interval,
                    variation: s.variation,
                    // not all at the same moment
                    wait: 1.0 + (n as f32 * 1.7) % s.interval.max(2.0),
                })
            })
            .collect();
        let hydrants = world
            .map
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| {
                o.prototype
                    .to_lowercase()
                    .rsplit('/')
                    .next()
                    .is_some_and(|f| f.contains("hydrant"))
            })
            .map(|(i, o)| {
                (
                    crate::fire::OBJECT_ID_BASE + i as u32,
                    Vec3::from(o.position),
                )
            })
            .collect();
        Street {
            params: crate::events::Params::load(vfs, mode),
            signals: crossings::Signals::of(&world.map),
            climate: Default::default(),
            reachable,
            gates,
            head_start: sources.iter().filter(|s| !s.cars).count().min(WALKERS / 2),
            sources,
            busy: 0,
            lingering: HashMap::new(),
            cars,
            wrecks,
            litter,
            hydrants,
            next_walker: 1.0,
            next_car: 2.0,
            ..Street::default()
        }
    }

    /// Where roads enter the map.
    pub fn gates(&self) -> &[V2] {
        &self.gates
    }

    /// Waiting for an engineer?
    pub fn broken(&self, object: u32) -> bool {
        self.incidents.iter().any(|i| i.repairs.contains(&object))
    }

    fn can_walk(&self, world: &WorldAsset, p: V2) -> bool {
        world
            .nav_person
            .cell_of(p)
            .is_some_and(|(x, y)| self.reachable.get(y * world.nav_person.width + x) == Some(&true))
    }
}

/// Whom `id` waits for, when that one waits for `id` in the end and nobody in
/// the ring came earlier.
fn ring(first: &HashMap<u32, u32>, id: u32) -> Option<u32> {
    let other = *first.get(&id)?;
    let mut at = other;
    for _ in 0..first.len() {
        if at == id {
            return Some(other);
        }
        if at < id {
            return None;
        }
        at = *first.get(&at)?;
    }
    None
}

/// The road cell closest to `at`, within 25 m.
pub(super) fn nearest_road(world: &WorldAsset, at: V2) -> Option<V2> {
    let nav = &world.nav;
    let (cx, cy) = nav.cell_of(at)?;
    let reach = 16;
    let mut best: Option<(f32, V2)> = None;
    for y in cy.saturating_sub(reach)..(cy + reach + 1).min(nav.height) {
        for x in cx.saturating_sub(reach)..(cx + reach + 1).min(nav.width) {
            let p = nav.center(x, y);
            let d = p.distance(at);
            if nav.is_road(p) && best.is_none_or(|b| d < b.0) {
                best = Some((d, p));
            }
        }
    }
    best.map(|b| b.1)
}

/// Room left in front of a road block for passing traffic. The crews know
/// their way around it.
pub fn barrier_gap(v: &Vehicle, objects: &[script_host::Dummy]) -> Option<f32> {
    if !v.ambient && !v.stolen {
        return None;
    }
    let fwd = V2::from_angle(v.heading);
    objects
        .iter()
        .filter(|d| d.barrier.is_some())
        .filter_map(|d| {
            let to = d.position.truncate() - v.position;
            let along = to.dot(fwd);
            let near = along > 0.0 && along < 300.0 + v.speed && to.perp_dot(fwd).abs() < 280.0;
            near.then(|| along - v.half_length() - 60.0)
        })
        .reduce(f32::min)
}

/// How far a car can go before it hits somebody who works or lies on the
/// road.
pub fn people_gap(v: &Vehicle, people: &[V2]) -> Option<f32> {
    if !v.ambient || v.stolen || v.speed < 1.0 && v.path.is_empty() {
        return None;
    }
    let fwd = V2::from_angle(v.heading);
    let wide = v.asset.size.y * 0.5 + 35.0;
    people
        .iter()
        .filter_map(|p| {
            let to = *p - v.position;
            let along = to.dot(fwd);
            let near = along > 0.0 && along < 400.0 + v.speed && to.perp_dot(fwd).abs() < wide;
            near.then(|| along - v.half_length() - 60.0)
        })
        .reduce(f32::min)
}

/// A car of the map that has a route becomes part of the traffic.
pub fn put_on_route(v: &mut Vehicle, route: Option<&str>, world: &WorldAsset) {
    let paths = &world.map.paths;
    let known = |r: &str| paths.iter().position(|p| p.name.eq_ignore_ascii_case(r));
    // the cars of an accident stay where they are
    let Some(route) = route
        .and_then(known)
        .filter(|_| crash_of(&v.name).is_none())
    else {
        return;
    };
    v.route = Some(route);
    v.ambient = true;
    v.selectable = false;
    v.blue_lights = false;
    drive_route(v, world);
}

/// Somebody of the map who walks (or flies) along a path.
pub fn set_strolling(p: &mut Person, route: Option<&str>, world: &WorldAsset) {
    let mut all = world.map.paths.iter();
    let path = route.and_then(|r| all.position(|q| q.name.eq_ignore_ascii_case(r)));
    let Some(path) = path.filter(|_| !p.is_down()) else {
        return;
    };
    p.stroll = Some(Stroll {
        path,
        back: false,
        heights: Vec::new(),
    });
    stroll_on(p, world);
}

/// Boys and girls, by the name of their prototype.
pub(super) fn is_child(prototype: &str) -> bool {
    let file = prototype.rsplit('/').next().unwrap_or(prototype);
    let file = file.to_lowercase();
    ["boy", "girl", "child"].iter().any(|n| file.contains(n))
}

/// A hose along `way`, up to `end`: with round corners and a little slack.
fn lie_down(way: &[V2], end: V2) -> Vec<V2> {
    let mut line = way.to_vec();
    if let Some(last) = line.last_mut() {
        *last = end;
    }
    // slack where there is room for it: on long stretches
    let mut loose = vec![line[0]];
    for w in line.windows(2) {
        let long = w[0].distance(w[1]);
        let side = (w[1] - w[0]).perp().normalize_or_zero();
        let n = (long / 60.0).ceil().clamp(1.0, 80.0) as usize;
        let wide = (long * 0.07).min(35.0);
        loose.extend((1..=n).map(|i| {
            let k = i as f32 / n as f32;
            let sway = (k * std::f32::consts::TAU * 1.5).sin() * (k * std::f32::consts::PI).sin();
            w[0].lerp(w[1], k) + side * sway * wide
        }));
    }
    // cut the corners, twice
    for _ in 0..2 {
        let mut round = vec![loose[0]];
        for w in loose.windows(2) {
            round.extend([w[0].lerp(w[1], 0.25), w[0].lerp(w[1], 0.75)]);
        }
        round.push(loose[loose.len() - 1]);
        loose = round;
    }
    loose
}

/// The next round of somebody on a path: on along it, from the beginning, or
/// back again.
fn stroll_on(p: &mut Person, world: &WorldAsset) {
    let Some(s) = &mut p.stroll else { return };
    let Some(path) = world.map.paths.get(s.path) else {
        return;
    };
    let mut line = path.points.clone();
    if line.len() < 2 {
        p.stroll = None;
        return;
    }
    if s.back {
        line.reverse();
    }
    let flat = |l: &[[f32; 3]]| l.iter().map(|q| V2::new(q[0], q[1])).collect::<Vec<_>>();
    let end = |q: [f32; 3]| V2::new(q[0], q[1]);
    let (first, last) = (end(line[0]), end(line[line.len() - 1]));
    let round = first.distance(last) < 1000.0;
    if !round && last.distance(p.position) < 100.0 {
        // out of sight they start again, elsewhere they turn round
        let inner = world.map.borders.get(1).map(|b| b.bounds);
        let out =
            |q: V2| inner.is_some_and(|b| q.x < b[0] || q.x > b[3] || q.y < b[1] || q.y > b[4]);
        if out(first) && out(last) {
            p.position = first;
        } else {
            s.back = !s.back;
            line.reverse();
        }
        let q = end(line[1]) - p.position;
        p.heading = q.y.atan2(q.x);
    }
    let way = rest_of_route(&flat(&line), p.position, V2::from_angle(p.heading)).0;
    let ground = |q: &[f32; 3]| world.map.height_at(q[0], q[1]);
    let flies = line.iter().any(|q| q[2] > ground(q) + 300.0);
    s.heights = Vec::new();
    if flies {
        let near = |w: &V2| {
            let far = |q: &&[f32; 3]| end(**q).distance_squared(*w);
            line.iter().min_by(|a, b| far(a).total_cmp(&far(b)))
        };
        s.heights = way.iter().map(|w| near(w).map_or(0.0, |q| q[2])).collect();
        p.pace = 5.0;
    }
    p.path = way;
    p.next = 1;
}

/// On along its route from where it is; one that goes round starts again,
/// from any other it leaves the map at the end.
fn drive_route(v: &mut Vehicle, world: &WorldAsset) {
    let Some(path) = v.route.and_then(|r| world.map.paths.get(r)) else {
        return;
    };
    let mut line: Vec<V2> = path.points.iter().map(|p| V2::new(p[0], p[1])).collect();
    if v.backwards {
        line.reverse();
    }
    let (way, round) = rest_of_route(&line, v.position, V2::from_angle(v.heading));
    v.leaving = !round;
    v.path = way;
    world.nav.keep_right_on_route(&mut v.path, units::LANE);
    v.next = 1;
}

/// The way along `line` for a car at `at` that looks `ahead`, starting there,
/// and whether the line goes round (then the way does, too).
pub fn rest_of_route(line: &[V2], at: V2, ahead: V2) -> (Vec<V2>, bool) {
    if line.len() < 2 {
        return (Vec::new(), false);
    }
    let round = line.len() > 3 && line[0].distance(line[line.len() - 1]) < 1000.0;
    // the nearest stretch, rather one in the direction the car looks
    let off = |i: usize| {
        let (a, b) = (line[i], line[i + 1]);
        let d = b - a;
        let k = ((at - a).dot(d) / d.length_squared().max(1.0)).clamp(0.0, 1.0);
        let against = d.normalize_or_zero().dot(ahead) < 0.3;
        (a + d * k).distance(at) + if against { 1000.0 } else { 0.0 }
    };
    let near = (0..line.len() - 1).min_by(|a, b| off(*a).total_cmp(&off(*b)));
    let from = near.unwrap_or(0) + 1;
    let mut way = vec![at];
    way.extend(&line[from..]);
    if round {
        way.extend(&line[..from]);
    }
    // no turning on the spot for a corner next to the car
    while way.len() > 2 && (way[1] - at).dot(ahead) < 100.0 && way[1].distance(at) < 400.0 {
        way.remove(1);
    }
    (way, round)
}

/// The hydrant a ray points at.
pub fn pick_hydrant(hydrants: &[(u32, Vec3)], origin: Vec3, dir: Vec3) -> Option<(f32, u32)> {
    hydrants
        .iter()
        .filter_map(|(id, p)| {
            let to = *p + Vec3::Z * 30.0 - origin;
            let t = to.dot(dir);
            (t > 0.0 && to.length_squared() - t * t < 60.0 * 60.0).then_some((t, *id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// Inside the border of the map that is played on? What stands beyond it
/// is only scenery, where the camera hardly gets.
pub(super) fn in_play(world: &oe_assets::WorldAsset, at: V2) -> bool {
    let all = &world.map.borders;
    all.get(1).or(all.first()).is_none_or(|b| {
        let b = b.bounds;
        at.x > b[0] && at.x < b[3] && at.y > b[1] && at.y < b[4]
    })
}

impl App {
    pub(super) fn random(&mut self) -> f32 {
        self.incident_rng.f()
    }

    /// A spot within `radius` of `at` that can be walked to from the road.
    pub(super) fn walkable_near(&mut self, at: V2, radius: f32) -> Option<V2> {
        let world = self.world.clone()?;
        for _ in 0..12 {
            let a = self.random() * std::f32::consts::TAU;
            let r = radius * self.random().sqrt();
            let p = at + V2::from_angle(a) * r;
            // not over the edge of what is played on
            let over = in_play(&world, at) && !in_play(&world, p);
            if !over && self.street.can_walk(&world, p) {
                return Some(p);
            }
        }
        None
    }

    /// A new civilian from the game's (or mod's) files, standing at `at`.
    pub(super) fn new_civilian(&mut self, at: V2) -> Option<u32> {
        self.new_walker(at, false)
    }

    /// Children do no harm: who does is a grown-up.
    pub(super) fn new_adult(&mut self, at: V2) -> Option<u32> {
        self.new_walker(at, true)
    }

    /// A walker on the map who could be up to no good.
    pub(super) fn some_adult(&mut self) -> Option<u32> {
        for _ in 0..12 {
            let id = self.somebody()?;
            let p = self.persons.iter().find(|p| p.id == id)?;
            if !is_child(&p.asset.prototype) {
                return Some(id);
            }
        }
        let at = self.random_place()?;
        self.new_adult(at)
    }

    fn new_walker(&mut self, at: V2, adult: bool) -> Option<u32> {
        let world = self.world.clone()?;
        if self.civilians.is_none() {
            // the people of this map, if it says who they are
            let walkers = self.street.sources.iter().filter(|s| !s.cars);
            let mut all: Vec<String> = walkers
                .flat_map(|s| s.prototypes.iter().map(|p| p.0.clone()))
                .collect();
            all.sort();
            all.dedup();
            if all.len() < 5 {
                let odd = ["gangster", "alien", "soldier", "refugee", "zombie"];
                let files = self.vfs.as_ref()?.files().into_keys();
                all = files
                    .filter(|k| k.starts_with("prototypes/persons/civil") && k.ends_with(".e4p"))
                    .filter(|k| !odd.iter().any(|o| k.contains(o)))
                    .map(|k| k.to_string())
                    .collect();
            }
            self.civilians = Some(all);
        }
        // some prototypes may not load: try a few
        let asset = (0..12).find_map(|_| {
            let r = self.incident_rng.next_u32() as usize;
            let list = self.civilians.as_ref()?;
            let proto = list.get(r % list.len().max(1))?.clone();
            if adult && is_child(&proto) {
                return None;
            }
            self.person_asset(&proto).filter(|a| a.role == 1)
        })?;
        let title = asset.name.clone();
        let heading = self.random() * std::f32::consts::TAU;
        let id = self.next_id;
        self.next_id += 1;
        let mut p = Person::new(id, "CIVILIAN", &title, asset, at, heading);
        p.selectable = false;
        p.place(&world.map);
        self.persons.push(p);
        Some(id)
    }

    pub(super) fn person_mut(&mut self, id: u32) -> Option<&mut Person> {
        self.persons.iter_mut().find(|p| p.id == id)
    }

    /// Something that can burn, of what is to be seen on the map.
    pub(super) fn burnable(&mut self, near: Option<Vec3>, reach: f32) -> Option<u32> {
        let world = self.world.clone()?;
        let (things, round) = (&self.things, &self.round);
        self.fires.random_object(near, reach, |id, center| {
            let at = center.truncate();
            // some maps keep things under the ground
            if center.z + 150.0 < world.map.terrain_at(at.x, at.y) {
                return true;
            }
            let there = || super::round::covers(round, at) && in_play(&world, at);
            things.is_hidden(id as i64) || (near.is_none() && !there())
        })
    }

    /// Somewhere on the map near a building or a tree, reachable on foot.
    pub(super) fn random_place(&mut self) -> Option<V2> {
        for _ in 0..8 {
            let id = self.burnable(None, 0.0)?;
            let at = self.fires.object(id as i64)?.center.truncate();
            if let Some(p) = self.walkable_near(at, 900.0) {
                return Some(p);
            }
        }
        None
    }

    /// A passer-by, or somebody new when there is none.
    pub(super) fn somebody(&mut self) -> Option<u32> {
        let world = self.world.clone()?;
        let walkers: Vec<u32> = self
            .persons
            .iter()
            .filter(|p| p.ambient && p.role == 1 && p.on_foot() && !p.is_down())
            .filter(|p| self.in_quarter(p.position) && in_play(&world, p.position))
            .map(|p| p.id)
            .collect();
        if walkers.is_empty() {
            let at = self.random_place()?;
            return self.new_civilian(at);
        }
        let i = self.incident_rng.next_u32() as usize % walkers.len();
        Some(walkers[i])
    }

    /// Put an injured civilian near `at`.
    pub(super) fn casualty(&mut self, at: V2) -> Option<u32> {
        let spot = self.walkable_near(at, 700.0)?;
        let id = self.new_civilian(spot)?;
        let life = 450.0 + 350.0 * self.random();
        self.person_mut(id)?.health.injure(life);
        Some(id)
    }

    /// How much is going on, in the game's own measure.
    pub(super) fn pressure(&self) -> f32 {
        let p = &self.street.params;
        let mut sum = self.injured_count() as f32 * p.injured;
        for x in &self.persons {
            sum += if x.health.dead() { p.dead } else { 0.0 };
            sum += if x.health.contaminated {
                p.contaminated
            } else {
                0.0
            };
        }
        sum += self
            .persons
            .iter()
            .filter(|x| x.role == 3 && x.name == "CULPRIT")
            .filter(|x| x.arrested_by.is_none() && x.in_vehicle.is_none())
            .count() as f32
            * p.gangster;
        for o in &self.fires.objects {
            if self.fires.is_burning(o.id() as i64) {
                sum += if o.house {
                    p.burning_house
                } else {
                    p.burning_object
                };
            }
        }
        sum
    }

    /// Free play: time for the next event?
    pub(super) fn street_events(&mut self, dt: f32) {
        // a round has to be as hard as the game made it
        let pace = match self.round {
            None => PACES[self.pace].2,
            Some(_) => 1.0,
        };
        self.next_incident -= dt / pace;
        self.since_incident += dt / pace;
        self.quiet += if self.street.incidents.is_empty() {
            dt
        } else {
            0.0
        };
        self.watch_traffic(dt);
        self.street
            .params
            .want_all(self.everything && self.round.is_none());
        let p = &self.street.params;
        // with nothing to do the next one comes earlier, but never too soon
        let bored = self.quiet > p.max_idle && self.since_incident > p.min_gap;
        if self.next_incident > 0.0 && !bored {
            return;
        }
        let gap = self.random();
        self.next_incident = self.street.params.next_gap(gap);
        self.quiet = 0.0;
        let p = &self.street.params;
        let limit = p.limit(self.difficulty) + p.growth * self.sim_time;
        let together = p.together;
        if together > 0 && self.street.incidents.len() >= together {
            return;
        }
        let pressure = self.pressure();
        // not everything can happen on every map
        for _ in 0..6 {
            let pick = self.random();
            let Some(event) = self.street.params.choose(pick).cloned() else {
                return;
            };
            let duplicate_drowning = event.kind == crate::events::Kind::Drowning
                && self
                    .street
                    .incidents
                    .iter()
                    .any(|i| i.tag.eq_ignore_ascii_case(event.tag));
            if !duplicate_drowning
                && pressure + event.worth <= limit
                && self.announce(&event).is_some()
            {
                self.since_incident = 0.0;
                return;
            }
        }
    }

    /// A jam is an event of its own accord.
    fn watch_traffic(&mut self, dt: f32) {
        self.street.next_look -= dt;
        if self.street.next_look > 0.0 {
            return;
        }
        self.street.next_look = 5.0;
        let Some(e) = self.street.params.wants(crate::events::Kind::TrafficJam) else {
            return;
        };
        let known = self.street.incidents.iter().any(|i| i.tag == e.tag);
        let e = e.clone();
        if !known && self.since_incident > self.street.params.min_gap {
            self.announce(&e);
        }
    }

    /// Let an event begin and tell the player.
    pub(super) fn announce(&mut self, event: &EventDef) -> Option<V2> {
        let before = self.toast.take();
        let Some(at) = self.start_event(event) else {
            self.toast = before;
            return None;
        };
        println!("event: {} at ({:.0}, {:.0})", event.tag, at.x, at.y);
        let more = self.toast.take().map_or(String::new(), |t| t.0);
        let said = match self.texts.get(&event.start) {
            Some(t) if !t.trim().is_empty() => t.clone(),
            _ => format!("{}!", self.event_title(&event.title)),
        };
        if self.clip_of(&event.start).is_some() {
            self.comment(&event.start, said);
            if !more.is_empty() {
                self.toast(more);
            }
        } else {
            self.toast(format!("{said} {more}"));
        }
        self.incident_marker = Some((at, self.sim_time));
        Some(at)
    }

    /// Take the crashes of the map out of sight until they happen.
    pub(super) fn stage_crashes(&mut self) {
        let Some(world) = self.world.clone().filter(|_| self.freeplay) else {
            return;
        };
        let mut staged: Vec<Crash> = Vec::new();
        for (i, o) in world.map.objects.iter().enumerate() {
            let Some(name) = crash_of(&o.name) else {
                continue;
            };
            let k = match staged.iter().position(|c| c.name == name) {
                Some(k) => k,
                None => {
                    staged.push(Crash {
                        name,
                        at: V2::new(o.position[0], o.position[1]),
                        things: Vec::new(),
                        people: Vec::new(),
                    });
                    staged.len() - 1
                }
            };
            if o.name.to_lowercase().starts_with("ccar_") {
                staged[k].at = V2::new(o.position[0], o.position[1]);
            }
            staged[k]
                .things
                .push(crate::fire::OBJECT_ID_BASE as i64 + i as i64);
        }
        for p in std::mem::take(&mut self.persons) {
            let crash = crash_of(&p.name);
            match staged.iter_mut().find(|c| Some(&c.name) == crash.as_ref()) {
                Some(c) => c.people.push(p),
                None => self.persons.push(p),
            }
        }
        self.street.staged = staged;
        self.hide_crashes();
    }

    /// Those that did not happen yet are not to be seen.
    pub(super) fn hide_crashes(&mut self) {
        let done = &self.street.crashes;
        for c in self
            .street
            .staged
            .iter()
            .filter(|c| !done.contains(&c.name))
        {
            for id in &c.things {
                self.things.show(*id, false);
            }
        }
    }

    /// One of the map's own crashes happens.
    fn staged_crash(&mut self, i: &mut Incident) -> Option<V2> {
        let done = &self.street.crashes;
        let left: Vec<usize> = (0..self.street.staged.len())
            .filter(|&i| !done.contains(&self.street.staged[i].name))
            .filter(|&i| !self.street.staged[i].people.is_empty())
            .collect();
        let pick = (self.random() * left.len() as f32) as usize;
        let c = &mut self.street.staged[*left.get(pick)?];
        let (name, at, things) = (c.name.clone(), c.at, c.things.clone());
        let people = std::mem::take(&mut c.people);
        for id in things {
            self.things.show(id, true);
        }
        i.patients.extend(people.iter().map(|p| p.id));
        self.persons.extend(people);
        self.street.crashes.push(name);
        Some(at)
    }

    /// A crashed car on the road with its driver trapped inside.
    pub(super) fn car_accident(&mut self, i: &mut Incident) -> Option<V2> {
        // those the map has come first (OE_LOOSE_CRASH: for a test without)
        if std::env::var("OE_LOOSE_CRASH").is_err() {
            if let Some(at) = self.staged_crash(i) {
                return Some(at);
            }
        }
        let world = self.world.clone()?;
        let (mut found, mut tries) = (None, 0);
        while found.is_none() && tries < 40 {
            tries += 1;
            // on the road with all wheels, unless the map has no such place
            let strict = tries <= 30;
            // it takes two, and room for both
            let one = self.crashed_car().or_else(|| self.civil_car())?;
            let two = self.crashed_car().or_else(|| self.civil_car())?;
            // where there is traffic, if the map says where that is
            let drive = self.on_a_route();
            let Some(road) = drive
                .or_else(|| {
                    let at = self.random_place()?;
                    self.on_street(at).or_else(|| nearest_road(&world, at))
                })
                .filter(|r| in_play(&world, *r) && self.walkable_near(*r, 300.0).is_some())
            else {
                continue;
            };
            let busy = |v: &Vehicle| {
                // time to brake for those who drive
                let near = if v.is_moving() { 1000.0 } else { 700.0 };
                v.position.distance(road) < near
            };
            if self.vehicles.iter().any(busy) {
                continue;
            }
            let along = self.street_direction(road).map_or(0.0, |d| d.to_angle());
            for _ in 0..6 {
                let turn = along + 0.9 * (self.random() - 0.5);
                // head on, or into the side of the other
                let side = self.random() < 0.5;
                let more = match side {
                    true => std::f32::consts::FRAC_PI_2,
                    false => std::f32::consts::PI,
                };
                let other = turn + more + 0.5 * (self.random() - 0.5);
                // how far the other one reaches towards the first
                let (sin, cos) = (other - turn).sin_cos();
                let half = (two.size.x * cos.abs() + two.size.y * sin.abs()) * 0.5;
                let ahead = V2::from_angle(turn);
                let nose = road + ahead * (one.center.x + one.size.x * 0.5);
                // a little sideways, never quite straight
                let off = ahead.perp() * 40.0 * (self.random() - 0.5);
                let middle = nose + ahead * (half + 4.0) + off;
                let at = middle - V2::from_angle(other).rotate(two.center.truncate());
                let across = V2::from_angle(along).perp() * 110.0;
                let wide = [road + across, road - across];
                if strict && !wide.iter().all(|p| world.nav.is_road(*p)) {
                    break;
                }
                let paved = world.nav.is_road(road) && world.nav.is_road(middle);
                if paved
                    && has_room(&world, &one, road, turn, strict)
                    && has_room(&world, &two, at, other, strict)
                {
                    found = Some((one, two, road, turn, at, other, nose));
                    break;
                }
            }
        }
        let (one, two, spot, turn, at, other, nose) = found?;
        let vid = self.place_wreck(one, spot, turn, &world);
        self.place_wreck(two, at, other, &world);
        self.litter(nose, turn, spot, &world);
        let driver = self.new_civilian(spot)?;
        let life = 600.0 + 300.0 * self.random();
        let p = self.person_mut(driver)?;
        p.health.injure(life);
        p.trapped_in = Some(vid);
        p.hidden = true;
        i.patients.push(driver);
        if self.random() < 0.5 {
            // thrown out: beside the cars, not under one
            let places = (0..24).map(|n| {
                let far = 130.0 + (n / 12) as f32 * 80.0;
                spot + V2::from_angle(n as f32 * std::f32::consts::TAU / 12.0 + turn) * far
            });
            let clear = |p: &V2| {
                let car = |v: &Vehicle| v.covers(*p, 60.0);
                world.nav_person.is_free(*p) && !self.vehicles.iter().any(car)
            };
            let place = places.into_iter().find(clear);
            if let Some(id) = place.and_then(|p| self.new_civilian(p)) {
                let life = 450.0 + 350.0 * self.random();
                if let Some(p) = self.person_mut(id) {
                    p.health.injure(life);
                }
                i.patients.push(id);
            }
        }
        Some(spot)
    }

    /// Glass where they hit each other, and the marks of the brakes.
    fn litter(&mut self, hit: V2, turn: f32, from: V2, world: &WorldAsset) {
        for proto in self.street.litter.clone() {
            let marks = proto.contains("skid");
            let Ok(asset) = self.vehicle_asset(&proto) else {
                continue;
            };
            // the marks end under the car that made them
            let half = asset.size.truncate().max_element() * 0.5;
            let behind = V2::from_angle(turn) * half;
            let at = if marks { from - behind } else { hit };
            let ground = |p: V2| world.map.height_at(p.x, p.y);
            let z = ground(at);
            // long marks need a straight road
            let ends = [at, at - behind];
            let on_road = |p: &V2| nearest_road(world, *p).is_some_and(|r| r.distance(*p) < 90.0);
            if marks && !ends.iter().all(on_road) {
                continue;
            }
            // flat things only fit on a flat road
            if [at - behind, at + behind]
                .iter()
                .any(|p| (ground(*p) - z).abs() > 12.0)
            {
                continue;
            }
            // the long side along the road
            let long = asset.size.x >= asset.size.y;
            let turn = turn
                + if long {
                    0.0
                } else {
                    std::f32::consts::FRAC_PI_2
                };
            let place = glam::Mat4::from_translation(at.extend(z + 2.0))
                * glam::Mat4::from_rotation_z(turn)
                * glam::Mat4::from_translation(-asset.center);
            let id = self.next_id;
            self.next_id += 1;
            self.things.add(id, &asset, place);
            if marks {
                break;
            }
        }
    }

    /// Swept up once the wrecks are gone and nobody looks.
    fn sweep(&mut self) {
        let eyes = self.eyes();
        let ours = |t: &&crate::things::Thing| {
            let name = t.prototype.to_lowercase();
            t.id < crate::fire::OBJECT_ID_BASE
                && !t.gone
                && self
                    .street
                    .litter
                    .iter()
                    .any(|l| name.ends_with(l.as_str()))
        };
        let old = self.things.list.iter().filter(ours).filter(|t| {
            let at = t.transform.w_axis.truncate().truncate();
            let wreck = |v: &Vehicle| v.wreck && v.position.distance(at) < 1500.0;
            !self.vehicles.iter().any(wreck)
                && !eyes.iter().any(|(e, far)| at.distance(*e) < far + 1500.0)
        });
        let old: Vec<i64> = old.map(|t| t.id.into()).collect();
        for id in old {
            self.things.remove(id);
        }
    }

    fn place_wreck(&mut self, asset: Arc<VehicleAsset>, at: V2, turn: f32, w: &WorldAsset) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let title = asset.name.clone();
        let mut v = Vehicle::new(id, &title, asset, 50.0, at, turn);
        v.selectable = false;
        v.wreck = true;
        v.blue_lights = false;
        v.update_transform(&w.map);
        self.vehicles.push(v);
        id
    }

    /// A smashed car with a door to cut off.
    fn crashed_car(&mut self) -> Option<Arc<VehicleAsset>> {
        (0..8).find_map(|_| {
            let r = self.incident_rng.next_u32() as usize;
            let all = &self.street.wrecks;
            let proto = all.get(r % all.len().max(1))?.clone();
            let asset = self.vehicle_asset(&proto).ok()?;
            (!asset.doors.is_empty()).then_some(asset)
        })
    }

    /// The door of a wreck gives way to the shears.
    fn cut_door(&mut self, wreck: u32, done: f32) {
        if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == wreck) {
            if v.wreck {
                v.doors.cut = v.doors.cut.max(done);
            }
        } else if let Some(cut) = self.things.get(wreck.into()).map(|t| t.cut) {
            self.things.cut_open(wreck.into(), cut.max(done));
        }
    }

    /// Beside the door of a wreck, out of the way of whoever cuts: the
    /// places to lie, where the seat is and which way the car points.
    fn beside_door(&mut self, wreck: u32, from: V2) -> Option<(Vec<V2>, V2, f32)> {
        let (asset, m) = match self.vehicles.iter().find(|v| v.id == wreck) {
            Some(v) if v.wreck => (v.asset.clone(), v.transform),
            Some(_) => return None,
            None => {
                let t = self.things.get(wreck.into()).filter(|t| t.is_vehicle())?;
                let (proto, m) = (t.prototype.clone(), t.transform);
                (self.vehicle_asset(&proto).ok()?, m)
            }
        };
        let near = m.inverse().transform_point3(from.extend(0.0)).truncate();
        let door = crate::vdoors::cut_spot(&asset, near)?;
        let c = asset.center.truncate();
        let out = (door - c).y.signum();
        let flat = |x: f32, y: f32| m.transform_point3(Vec3::new(x, y, 0.0)).truncate();
        let places = [(-60.0, 10.0), (-35.0, 60.0), (-125.0, 10.0), (0.0, 85.0)];
        let places = places.map(|(x, y)| flat(door.x + x, door.y + out * y));
        let seat = flat(door.x, c.y + out * asset.size.y * 0.25);
        let along = m.x_axis.truncate().truncate();
        Some((places.to_vec(), seat, along.to_angle()))
    }

    fn civil_car(&mut self) -> Option<Arc<VehicleAsset>> {
        (0..5).find_map(|_| {
            let r = self.incident_rng.next_u32() as usize;
            let proto = self
                .street
                .cars
                .get(r % self.street.cars.len().max(1))?
                .clone();
            self.vehicle_asset(&proto).ok()
        })
    }

    /// Everybody and everything that moves without the player.
    pub(super) fn update_street(&mut self, dt: f32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        if self.freeplay || !self.street.sources.is_empty() {
            self.keep_street_busy(dt, &world);
        }
        self.linger(dt, &world);
        for p in self.persons.iter_mut().filter(|p| p.stroll.is_some()) {
            let free = p.on_foot()
                && !p.is_down()
                && p.arrested_by.is_none()
                && p.trapped_in.is_none()
                && p.house.is_none()
                && p.actions.is_idle()
                && !p.ambient;
            if !free {
                // something came in between
                if p.flies() {
                    p.pace = 1.0;
                }
                p.stroll = None;
            } else if !p.is_moving() {
                stroll_on(p, &world);
            }
        }
        self.make_way();
        self.lead_arrested(&world);
        let crews: Vec<V2> = self
            .persons
            .iter()
            .filter(|p| p.role == 2 && p.on_foot())
            .map(|p| p.position)
            .collect();
        let mut done = Vec::new();
        for i in 0..self.persons.len() {
            let p = &self.persons[i];
            let suspect = p.role == 3 && p.name == "CIVILIAN" && p.danger.is_none();
            let free = p.on_foot() && !p.is_down() && p.arrested_by.is_none();
            if p.on_route && p.ambient && free && !p.is_moving() {
                done.push(p.id);
                continue;
            }
            if !(p.ambient || suspect) || !free || p.is_moving() || !p.actions.is_idle() {
                continue;
            }
            self.persons[i].pause -= dt;
            if self.persons[i].pause > 0.0 {
                continue;
            }
            let at = self.persons[i].position;
            let pause = 1.0 + 7.0 * self.random();
            // a suspect who sees the police makes off
            let threat = crews
                .iter()
                .copied()
                .filter(|c| c.distance(at) < SIGHT)
                .min_by(|a, b| a.distance(at).total_cmp(&b.distance(at)));
            let to = match threat {
                Some(c) if suspect => {
                    let away = (at - c).normalize_or_zero();
                    self.walkable_near(at + away * 1100.0, 500.0)
                }
                _ => self.walkable_near(at, 1700.0),
            };
            let p = &mut self.persons[i];
            p.pause = if suspect { 0.5 } else { pause };
            if let Some(to) = to {
                p.walk_to(&world, to);
                p.running = suspect && threat.is_some();
            }
        }
        // at the end of their route pedestrians are off the map
        self.persons.retain(|p| !done.contains(&p.id));
        self.clear_wrecks(dt);
        if self.freeplay {
            self.sweep();
        }
        if self.freeplay {
            self.clear_bodies(dt);
        }
    }

    fn keep_street_busy(&mut self, dt: f32, world: &WorldAsset) {
        if !self.street.sources.is_empty() {
            self.map_traffic(dt, world);
        } else {
            self.street.next_walker -= dt;
            if self.street.next_walker <= 0.0 {
                self.street.next_walker = 2.0;
                if self.persons.iter().filter(|p| p.ambient).count() < FEW_WALKERS {
                    if let Some(id) = self.random_place().and_then(|at| self.new_civilian(at)) {
                        if let Some(p) = self.person_mut(id) {
                            p.ambient = true;
                        }
                    }
                }
            }
        }
        self.untangle();
        // cars that are stuck behind something for too long turn off
        let kept = self.kept_by_accident();
        if !kept.is_empty() {
            // out of sight they find another way
            let eyes = self.eyes();
            self.vehicles.retain(|v| {
                let seen = |(e, far): &(V2, f32)| v.position.distance(*e) < far + 1500.0;
                v.waiting < 90.0 || !kept.contains(&v.id) || eyes.iter().any(seen)
            });
        }
        for v in self.vehicles.iter_mut().filter(|v| v.ambient) {
            v.waiting = if v.speed < 5.0 { v.waiting + dt } else { 0.0 };
            if kept.contains(&v.id) {
                continue;
            }
            if v.waiting > 60.0 && v.route.is_some() {
                // those of the map have nowhere to turn off to
                v.squeeze = 4.0;
                v.waiting = 0.0;
            } else if v.waiting > 60.0 {
                v.stop();
            }
            if v.route.is_some() && !v.leaving && !v.is_moving() {
                drive_route(v, world);
            }
        }
        self.street.next_car -= dt;
        if self.street.next_car > 0.0
            || !self.street.sources.is_empty()
            || self.street.gates.len() < 2
            || self.street.cars.is_empty()
        {
            return;
        }
        self.street.next_car = 4.0 + 6.0 * self.random();
        if self.vehicles.iter().filter(|v| v.ambient).count() >= FEW_CARS {
            return;
        }
        let n = self.street.gates.len();
        let from = self.incident_rng.next_u32() as usize % n;
        let to = (from + 1 + self.incident_rng.next_u32() as usize % (n - 1)) % n;
        let (from, to) = (self.street.gates[from], self.street.gates[to]);
        if self
            .vehicles
            .iter()
            .any(|v| v.position.distance(from) < 700.0)
        {
            return;
        }
        let Some(asset) = self.civil_car() else {
            return;
        };
        let title = asset.name.clone();
        let mut v = Vehicle::new(self.next_id, &title, asset, 55.0, from, 0.0);
        self.next_id += 1;
        v.ambient = true;
        v.selectable = false;
        v.blue_lights = false;
        v.leaving = true;
        if !v.drive_to(&world.nav, to) || v.path.len() < 2 {
            return;
        }
        let d = v.path[(v.next + 1).min(v.path.len() - 1)] - from;
        v.heading = d.y.atan2(d.x);
        v.update_transform(&world.map);
        self.vehicles.push(v);
    }

    /// Traffic that has waited long, in a line behind a wreck or behind
    /// somebody on the road.
    fn kept_by_accident(&self) -> std::collections::HashSet<u32> {
        let long = |v: &&Vehicle| v.ambient && v.waiting > 55.0;
        let mut kept = std::collections::HashSet::new();
        if !self.vehicles.iter().any(|v| long(&v)) {
            return kept;
        }
        let people = self.people_on_road();
        let front = units::in_front(&self.vehicles);
        let all: HashMap<u32, (&Vehicle, Option<u32>)> = self
            .vehicles
            .iter()
            .zip(front)
            .map(|(v, f)| (v.id, (v, f.map(|f| f.1))))
            .collect();
        for v in self.vehicles.iter().filter(long) {
            let mut at = v.id;
            for _ in 0..40 {
                let Some((car, next)) = all.get(&at) else {
                    break;
                };
                if car.wreck || people_gap(car, &people).is_some_and(|g| g < 60.0) {
                    kept.insert(v.id);
                    break;
                }
                let Some(next) = next else { break };
                at = *next;
            }
        }
        kept
    }

    /// Crews at work and those who lie there: traffic waits for them.
    pub(super) fn people_on_road(&self) -> Vec<V2> {
        let all = self.persons.iter().filter(|p| p.on_foot() && !p.hidden);
        let all = all.filter(|p| p.role == 2 || p.is_down());
        all.map(|p| p.position).collect()
    }

    /// Cars that wait for each other in a ring stay there for ever: one of
    /// them goes first.
    fn untangle(&mut self) {
        const PATIENCE: f32 = 20.0;
        if !self
            .vehicles
            .iter()
            .any(|v| v.ambient && v.waiting > PATIENCE)
        {
            return;
        }
        let first = units::in_front(&self.vehicles);
        let first: HashMap<u32, u32> = self
            .vehicles
            .iter()
            .zip(first)
            .filter_map(|(v, f)| Some((v.id, f?.1)))
            .collect();
        for v in self.vehicles.iter_mut() {
            if !v.ambient || v.waiting < PATIENCE || v.passing.is_some() {
                continue;
            }
            if let Some(other) = ring(&first, v.id) {
                v.passing = Some((other, 6.0));
            }
        }
    }

    /// Who stands or stops where (for tests).
    pub(super) fn idlers(&self) -> String {
        let all = self.street.lingering.iter();
        let now = all.filter(|(_, l)| l.left > 0.0).filter_map(|(id, l)| {
            let car = self.vehicles.iter().any(|v| v.id == *id);
            let map = &self.world.as_ref()?.map;
            let name = match car {
                true => &map.halts[l.point].name,
                false => &map.waiting[l.point].name,
            };
            Some(format!("{id} at {name} {:.0}s", l.left))
        });
        now.collect::<Vec<_>>().join(", ")
    }

    /// Who has a way or a pose of their own, `what` in it (for tests).
    pub(super) fn folk(&self, what: &str) -> String {
        let all = self.persons.iter().filter_map(|p| {
            let way = p.stroll.as_ref().map(|s| match p.flies() {
                true => format!("flies {} at {:.0}", s.path, p.transform.w_axis.z),
                false => format!("walks {}", s.path),
            });
            let goal = p.path.last().filter(|_| p.on_route);
            let goal = goal.map(|g| format!("goes to {:.0},{:.0}", g.x, g.y));
            let does = way.or(p.stance.map(str::to_owned)).or(goal)?;
            let at = p.position.round();
            does.contains(what)
                .then(|| format!("{} {does} [{}] @{},{}", p.id, p.anim, at.x, at.y))
        });
        let all: Vec<String> = all.collect();
        format!("{}: {}", all.len(), all.join("; "))
    }

    /// Who runs away, and who is hurt by the heat (for tests).
    pub(super) fn frightened(&self) -> String {
        let all = self.persons.iter().filter_map(|p| {
            let heat = self.fires.heat_at(p.center()).map_or(0.0, |h| h.0);
            let (runs, weak) = (p.nerves.resort > 0.0, p.health.energy < 990.0);
            (runs || weak && !p.is_down()).then(|| {
                let at = p.position.round();
                let energy = p.health.energy;
                format!(
                    "{} runs {runs} heat {heat:.0} energy {energy:.0} @{},{}",
                    p.id, at.x, at.y
                )
            })
        });
        let all: Vec<String> = all.collect();
        let burning = self.fires.points.iter().filter(|p| p.active());
        let burning = burning.map(|p| {
            let near = self.persons.iter().map(|q| q.center().distance(p.world));
            let near = near.fold(f32::MAX, f32::min);
            let (reach, temp) = (p.outer + p.inner * 0.5, p.material.max_temp * p.temp);
            format!("{temp:.0} deg reach {reach:.0} nearest {near:.0}")
        });
        let burning: Vec<String> = burning.collect();
        format!("{}: {} | {}", all.len(), all.join("; "), burning.join(", "))
    }

    /// Passers-by stop at shop windows and sit down on benches, buses and
    /// taxis halt at their stops.
    fn linger(&mut self, dt: f32, world: &WorldAsset) {
        const BUS: i32 = 26;
        const TAXI: i32 = 25;
        let mut all = std::mem::take(&mut self.street.lingering);
        all.retain(|id, _| {
            self.persons.iter().any(|p| p.id == *id) || self.vehicles.iter().any(|v| v.id == *id)
        });
        for i in 0..self.persons.len() {
            let p = &self.persons[i];
            let (id, at) = (p.id, p.position);
            let walks = p.ambient && p.on_route || p.stroll.is_some() && !p.flies();
            let free = walks && !p.is_down() && !p.running;
            if !free || !p.is_moving() {
                continue;
            }
            if let Some(l) = all.get_mut(&id) {
                let p = &mut self.persons[i];
                let point = &world.map.waiting[l.point];
                if let Some(to) = l.to {
                    if to.distance(at) > 25.0 {
                        continue;
                    }
                    l.to = None;
                    p.held = l.left;
                    let d = point.direction;
                    p.heading = d[1].atan2(d[0]);
                    let sits = point.kind == WaitingPoint::BENCH;
                    p.busy_anim = sits.then_some("sit");
                }
                if l.left > 0.0 {
                    l.left -= dt;
                    if l.left <= 0.0 {
                        p.busy_anim = None;
                    }
                    continue;
                }
                // the same one again only after having been somewhere else
                let gone = V2::new(point.position[0], point.position[1]).distance(at);
                if gone > point.radius + 300.0 {
                    all.remove(&id);
                }
                continue;
            }
            let near = world.map.waiting.iter().position(|w| {
                let on = self.state.points.get(&w.name.to_lowercase());
                on.copied().unwrap_or(w.active)
                    && [WaitingPoint::STAND, WaitingPoint::BENCH].contains(&w.kind)
                    && V2::new(w.position[0], w.position[1]).distance(at) < w.radius
            });
            let Some(n) = near else { continue };
            let w = &world.map.waiting[n];
            let stays = self.random() < w.chance;
            let left = w.duration + w.variation * (self.random() * 2.0 - 1.0);
            // not all of them on the same spot
            let spot = V2::new(w.position[0], w.position[1]);
            let taken = self
                .persons
                .iter()
                .any(|p| p.id != id && p.held > 0.0 && p.position.distance(spot) < 45.0);
            let stays = stays && left > 0.5 && !taken;
            if stays {
                let p = &mut self.persons[i];
                p.path.insert(p.next, spot);
            }
            let l = Linger {
                point: n,
                to: stays.then_some(spot),
                left: if stays { left } else { 0.0 },
            };
            all.insert(id, l);
        }
        for v in self.vehicles.iter_mut().filter(|v| v.ambient) {
            if ![BUS, TAXI].contains(&v.asset.task_type) || !v.is_moving() {
                continue;
            }
            let ahead = V2::from_angle(v.heading);
            let here = world.map.halts.iter().position(|h| {
                let (at, way) = (V2::new(h.position[0], h.position[1]), V2::from(h.direction));
                let d = v.position - at;
                ahead.dot(way) > 0.8 && d.dot(way).abs() < 120.0 && d.perp_dot(way).abs() < 250.0
            });
            match (here, all.get_mut(&v.id)) {
                (Some(n), None) => {
                    let l = Linger {
                        point: n,
                        to: None,
                        left: 8.0,
                    };
                    all.insert(v.id, l);
                }
                (_, Some(l)) if l.left > 0.0 => {
                    l.left -= dt;
                    v.held_up = 0.2;
                    v.waiting = 0.0;
                }
                (None, Some(_)) => {
                    all.remove(&v.id);
                }
                _ => {}
            }
        }
        self.street.lingering = all;
    }

    /// Traffic and pedestrians from the map's own spawners.
    fn map_traffic(&mut self, dt: f32, world: &WorldAsset) {
        // those the map begins with drive off it one by one; it stays as busy
        let mut cars = self.vehicles.iter().filter(|v| v.ambient).count();
        // a town twice as wide needs more of them to look as busy
        let wide = world.map.half_size() / 16384.0;
        let many = |n: usize| (n as f32 * wide.clamp(1.0, 2.5)) as usize;
        self.street.busy = self.street.busy.max(cars).max(many(CARS));
        let mut walkers = self.persons.iter().filter(|p| p.ambient).count();
        let mut sources = std::mem::take(&mut self.street.sources);
        let doors: Vec<V2> = sources
            .iter()
            .filter(|s| s.route.len() == 1)
            .map(|s| s.route[0])
            .collect();
        for s in &mut sources {
            let early = !s.cars && self.street.head_start > 0;
            s.wait -= dt;
            if s.wait > 0.0 && !early {
                continue;
            }
            if early {
                self.street.head_start -= 1;
            } else {
                let r = self.random() * 2.0 - 1.0;
                s.wait = (s.interval + s.variation * r).max(2.0);
            }
            if s.cars && cars < self.street.busy {
                cars += self.route_car(world, s) as usize;
            } else if !s.cars && walkers < many(WALKERS) {
                walkers += self.route_walker(s, early, &doors) as usize;
            }
        }
        self.street.sources = sources;
    }

    /// A prototype of the spawner, by weight.
    fn choose_prototype(&mut self, s: &Source) -> Option<String> {
        let total: f32 = s.prototypes.iter().map(|p| p.1).sum();
        let mut left = self.random() * total;
        s.prototypes
            .iter()
            .find(|p| {
                left -= p.1;
                left <= 0.0
            })
            .map(|p| p.0.clone())
    }

    fn route_walker(&mut self, s: &Source, halfway: bool, doors: &[V2]) -> bool {
        let Some(asset) =
            (0..4).find_map(|_| self.choose_prototype(s).and_then(|p| self.person_asset(&p)))
        else {
            return false;
        };
        let Some(world) = self.world.clone() else {
            return false;
        };
        if s.route.len() == 1 {
            return self.door_walker(&world, asset, s.route[0], doors);
        }
        let start = if halfway {
            self.incident_rng.next_u32() as usize % (s.route.len() - 1)
        } else {
            0
        };
        let at = s.route[start];
        let d = s.route[start + 1] - at;
        let title = asset.name.clone();
        let mut p = Person::new(self.next_id, "CIVILIAN", &title, asset, at, d.y.atan2(d.x));
        self.next_id += 1;
        p.selectable = false;
        p.ambient = true;
        // a crook only once an event makes one
        p.role = if p.asset.role == 5 { 5 } else { 1 };
        p.on_route = true;
        p.path = s.route[start..].to_vec();
        p.next = 1;
        p.place(&world.map);
        self.persons.push(p);
        true
    }

    /// Somebody comes out of a door and goes in at another one.
    fn door_walker(
        &mut self,
        world: &WorldAsset,
        asset: std::sync::Arc<oe_assets::PersonAsset>,
        at: V2,
        doors: &[V2],
    ) -> bool {
        let others: Vec<V2> = doors
            .iter()
            .copied()
            .filter(|d| d.distance(at) > 500.0)
            .collect();
        let to = match others.len() {
            0 => self.walkable_near(at, 4000.0),
            n => Some(others[self.incident_rng.next_u32() as usize % n]),
        };
        let Some(to) = to else { return false };
        let title = asset.name.clone();
        let mut p = Person::new(self.next_id, "CIVILIAN", &title, asset, at, 0.0);
        p.selectable = false;
        p.ambient = true;
        p.role = if p.asset.role == 5 { 5 } else { 1 };
        p.on_route = true;
        if !p.walk_to(world, to) || p.path.len() < 2 {
            return false;
        }
        let d = p.path[1] - p.path[0];
        p.heading = d.y.atan2(d.x);
        p.place(&world.map);
        self.next_id += 1;
        self.persons.push(p);
        true
    }

    fn route_car(&mut self, world: &WorldAsset, s: &Source) -> bool {
        let Some(asset) = (0..4).find_map(|_| {
            self.choose_prototype(s)
                .and_then(|p| self.vehicle_asset(&p).ok())
        }) else {
            return false;
        };
        let mut route = s.route.clone();
        world.nav.keep_right_on_route(&mut route, units::LANE);
        // the first point lies on the edge of the map
        let d = (route[1] - route[0]).normalize_or_zero();
        let from = s.route[0] + V2::new(d.y, -d.x) * units::LANE;
        if self
            .vehicles
            .iter()
            .any(|v| v.position.distance(from) < 700.0)
        {
            return false;
        }
        let title = asset.name.clone();
        let mut v = Vehicle::new(self.next_id, &title, asset, 55.0, from, d.y.atan2(d.x));
        self.next_id += 1;
        v.ambient = true;
        v.selectable = false;
        v.blue_lights = false;
        v.leaving = true;
        v.path = route;
        v.next = 1;
        v.update_transform(&world.map);
        self.vehicles.push(v);
        true
    }

    /// Arrested persons walk along with their officer.
    fn lead_arrested(&mut self, world: &WorldAsset) {
        for i in 0..self.persons.len() {
            let Some(officer) = self.persons[i].arrested_by else {
                continue;
            };
            if self.persons[i].in_vehicle.is_some() {
                continue;
            }
            let lead = self
                .persons
                .iter()
                .find(|o| o.id == officer && o.on_foot() && !o.is_down())
                .map(|o| (o.position, V2::from_angle(o.heading), o.running));
            let p = &mut self.persons[i];
            let Some((at, ahead, running)) = lead else {
                p.arrested_by = None;
                continue;
            };
            let dist = p.position.distance(at);
            let behind = p.path.last().is_none_or(|e| e.distance(at) > 130.0);
            if dist > 90.0 && behind {
                p.walk_to(world, at - ahead * 55.0);
                p.running = running || dist > 350.0;
            }
        }
    }

    /// A wreck is for the tow truck. One that nobody comes for goes by
    /// itself: when all is over there, and not before the player's eyes.
    fn clear_wrecks(&mut self, dt: f32) {
        let mut gone = Vec::new();
        let eyes = self.eyes();
        for v in self.vehicles.iter_mut().filter(|v| v.wreck) {
            if self.persons.iter().any(|p| p.trapped_in == Some(v.id)) {
                continue;
            }
            let near = |i: &incidents::Incident| V2::from_array(i.at).distance(v.position) < 2000.0;
            if self.street.incidents.iter().any(near) || v.loaded_on.is_some() {
                v.waiting = 0.0;
                continue;
            }
            v.waiting += dt;
            let seen = eyes
                .iter()
                .any(|(e, far)| v.position.distance(*e) < far + 1500.0);
            if v.waiting > if seen { 600.0 } else { 90.0 } {
                gone.push(v.id);
                // the base has one less
                if let Some(n) = v.from_base.take().and_then(|k| self.fleet.get_mut(&k)) {
                    *n = n.saturating_sub(1);
                }
            }
        }
        self.vehicles
            .retain(|v| !gone.contains(&v.id) || v.loaded_on.is_some());
        // nobody stays trapped in a car that is not there any more
        for p in &mut self.persons {
            if let Some(car) = p.trapped_in {
                let there = self.things.get(car.into()).is_some();
                if !there && !self.vehicles.iter().any(|v| v.id == car) {
                    p.trapped_in = None;
                    p.hidden = false;
                }
            }
        }
    }

    /// The dead are taken away after a while, as the game's files say: once
    /// no unit of the player is near and no incident is about them.
    fn clear_bodies(&mut self, dt: f32) {
        let (least, most, radius) = self.street.params.bodies;
        let dead: Vec<(u32, V2)> = self
            .persons
            .iter()
            .filter(|p| p.health.dead() && p.on_foot())
            .map(|p| (p.id, p.position))
            .collect();
        self.street
            .bodies
            .retain(|id, _| dead.iter().any(|d| d.0 == *id));
        let eyes = self.eyes();
        let mut gone = Vec::new();
        for (id, at) in dead {
            if !self.street.bodies.contains_key(&id) {
                let wait = least + (most - least).max(0.0) * self.random();
                self.street.bodies.insert(id, wait);
            }
            let left = self.street.bodies.entry(id).or_default();
            *left -= dt;
            let left = *left;
            if left > 0.0 {
                continue;
            }
            let near = |q: V2| q.distance(at) < radius * 100.0;
            let crew = |p: &Person| p.role == 2 && p.on_foot() && !p.is_down() && near(p.position);
            // those that rest at their own place at the base don't count
            let rests = |v: &Vehicle| {
                let home = v.garage.is_some_and(|g| g.0.distance(v.position) < 200.0);
                home && !v.is_moving() && !v.blue_lights
            };
            let car = |v: &Vehicle| v.selectable && near(v.position) && !rests(v);
            let about = |i: &incidents::Incident| {
                let all = [&i.patients, &i.culprits, &i.repairs];
                all.iter().any(|l| l.contains(&id))
            };
            // rather not before the player's eyes
            let seen = left > -most && eyes.iter().any(|(e, far)| at.distance(*e) < far + 500.0);
            let busy = self.persons.iter().any(crew)
                || self.vehicles.iter().any(car)
                || self.street.incidents.iter().any(about);
            if !seen && !busy {
                gone.push(id);
            }
        }
        if !gone.is_empty() {
            println!("taken away: {gone:?}");
            self.persons.retain(|p| !gone.contains(&p.id));
        }
    }

    /// An officer after `target`; false when it is over.
    pub(super) fn arrest(&mut self, pi: usize, target: u32, dt: f32) -> bool {
        let Some(world) = self.world.clone() else {
            return false;
        };
        let (pid, me) = (self.persons[pi].id, self.persons[pi].position);
        let there = self
            .persons
            .iter()
            .find(|p| p.id == target && p.on_foot() && !p.is_down() && p.arrested_by.is_none())
            .map(|p| p.position);
        let busy = self.persons.iter().any(|p| p.arrested_by == Some(pid));
        let give_up = self.persons[pi].actions.elapsed > 60.0;
        let (Some(at), false) = (there, busy || give_up) else {
            let p = &mut self.persons[pi];
            p.busy_anim = None;
            p.work = 0.0;
            p.stop();
            return false;
        };
        if at.distance(me) > 110.0 {
            let p = &mut self.persons[pi];
            p.work = 0.0;
            p.busy_anim = None;
            if p.path.last().is_none_or(|e| e.distance(at) > 90.0) {
                if !p.walk_to(&world, at) {
                    return false;
                }
                p.running = true;
            }
            return true;
        }
        if let Some(t) = self.person_mut(target) {
            t.stop();
            t.pause = 2.0;
        }
        let p = &mut self.persons[pi];
        p.stop();
        p.heading = (at - me).y.atan2((at - me).x);
        p.busy_anim = Some("arrest");
        p.work += dt;
        if p.work < 1.5 {
            return true;
        }
        p.busy_anim = None;
        p.work = 0.0;
        // to walk along with somebody is an action of its own in the original
        let link = Action::Arrest(target);
        if self.may_begin(pid, "EActionLinkPerson", &link) != campaign::Verdict::Go {
            return false;
        }
        if let Some(t) = self.person_mut(target) {
            t.arrested_by = Some(pid);
            // on their feet, whatever they were at
            t.stop();
            t.actions.clear();
            t.busy_anim = None;
            t.ambient = false;
            t.pace = 1.0;
            t.danger = None;
            t.equipment = 0;
        }
        self.has_done(pid, "EActionLinkPerson", &link);
        false
    }

    pub(super) fn release(&mut self, officer: u32) {
        for p in &mut self.persons {
            if p.arrested_by == Some(officer) && p.in_vehicle.is_none() {
                p.arrested_by = None;
                if p.dog {
                    p.stop();
                } else if p.role == 3 {
                    p.pace = 0.7;
                } else {
                    p.ambient = true;
                }
            }
        }
    }

    /// Work with the equipment in hand; false when done.
    pub(super) fn use_equipment(&mut self, pi: usize, target: i64, child: i64, time: f32) -> bool {
        let equip = self.persons[pi].equipment;
        let is = |app: &mut App, name: &str| {
            app.consts.as_mut().and_then(|c| c.get(name)) == Some(equip)
        };
        if is(self, "EQUIP_FIREHOSE") {
            let p = &mut self.persons[pi];
            // once connects, again disconnects
            p.hose = match p.hose {
                None if target > 0 => Some(target as u32),
                _ => None,
            };
            return false;
        }
        if is(self, "EQUIP_JUMPPAD") {
            let working = self.persons[pi].actions.elapsed < time;
            self.persons[pi].busy_anim = working.then_some("useobjmidloop");
            if !working {
                self.set_up_pad(pi, target);
            }
            return working;
        }
        let shears = is(self, "EQUIP_SHEARS");
        let saw = is(self, "EQUIP_CHAINSAW");
        if saw || is(self, "EQUIP_FIREAXE") {
            return self.chop(pi, target, child, time, saw);
        }
        let p = &mut self.persons[pi];
        if p.actions.elapsed < time {
            p.busy_anim = Some(if shears { "usescissors" } else { "useaxe" });
            let (at, elapsed) = (p.center(), p.actions.elapsed);
            if shears {
                self.cut_door(target as u32, elapsed / time.max(0.1));
            }
            // the pump of the shears, now and then
            let p = &mut self.persons[pi];
            if shears && (p.work <= elapsed || p.work > elapsed + 3.0) {
                p.work = elapsed + 2.5;
                self.sound_at("mod:Audio/FX/equipment/Shears01.wav", at);
            }
            return true;
        }
        p.busy_anim = None;
        if shears {
            p.work = 0.0;
            let from = self.persons[pi].position;
            self.free_trapped(target as u32, from);
        }
        false
    }

    /// The door is off: the driver lies next to the car.
    fn free_trapped(&mut self, vehicle: u32, from: V2) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let door = self.beside_door(vehicle, from);
        self.cut_door(vehicle, 1.0);
        let spots: Vec<(V2, f32)> = match self.vehicles.iter().find(|v| v.id == vehicle) {
            Some(v) => {
                let beside: Vec<_> = (0..4).map(|n| self.exit_spot(v, n, &world)).collect();
                let c = v.center().truncate();
                let round = (0..24).map(|n| {
                    let far = v.half_length() + 50.0 + (n / 12) as f32 * 120.0;
                    let a = v.heading + n as f32 * std::f32::consts::TAU / 12.0;
                    (c + V2::from_angle(a) * far, a)
                });
                // not under this car, or one that waits next to it
                let clear = |s: &(V2, f32)| {
                    let free = world.nav_person.is_free(s.0);
                    free && !self.vehicles.iter().any(|o| o.covers(s.0, 30.0))
                };
                let open: Vec<_> = beside.iter().copied().chain(round).filter(clear).collect();
                match open.is_empty() {
                    true => beside,
                    false => open,
                }
            }
            None => {
                // a wreck that belongs to the map
                let Some(t) = self.things.get(vehicle.into()) else {
                    return;
                };
                let (c, far) = (t.center().truncate(), t.radius() * 0.6 + 70.0);
                let turns = (0..12).map(|n| n as f32 * std::f32::consts::TAU / 12.0);
                let mut all: Vec<(V2, f32)> = turns
                    .map(|a| (c + V2::from_angle(a) * far, a))
                    .filter(|s| world.nav_person.is_free(s.0))
                    .collect();
                if all.is_empty() {
                    all.push((c, 0.0));
                }
                all
            }
        };
        // past the bent door, if there is room
        let (beside, seat, turned) =
            door.map_or((Vec::new(), None, None), |d| (d.0, Some(d.1), Some(d.2)));
        let lying = self.persons.iter().filter(|p| p.is_down() && p.on_foot());
        let lying: Vec<V2> = lying.map(|p| p.position).collect();
        let beside = beside.into_iter().filter(|s| {
            world.nav_person.is_free(*s)
                // legs and all: not under the fire engine either
                && !self.vehicles.iter().any(|o| o.id != vehicle && o.covers(*s, 60.0))
                && !lying.iter().any(|l| l.distance(*s) < 60.0)
        });
        // along the car, not with the head against it
        let turned = turned.unwrap_or(spots[0].1);
        let mut spots: Vec<(V2, f32)> = beside.map(|s| (s, turned)).chain(spots).collect();
        spots.dedup_by(|a, b| a.0.distance(b.0) < 45.0);
        let mut n = 0;
        for p in &mut self.persons {
            if p.trapped_in == Some(vehicle) {
                p.trapped_in = None;
                p.hidden = false;
                self.freed = Some((vehicle.into(), p.id));
                (p.position, p.heading) = spots[n % spots.len()];
                if let Some(seat) = seat {
                    p.pulled = Some((seat, p.position, 0.0));
                }
                p.place(&world.map);
                n += 1;
            }
        }
        if n > 0 {
            self.toast("The driver is free: now a doctor!");
        }
    }

    /// The streets around `at`: how far away, the nearest point, which way.
    fn streets_near(&self, at: V2) -> Option<(f32, V2, V2)> {
        let world = self.world.as_ref()?;
        world
            .map
            .streets
            .iter()
            .flat_map(|s| s.points.windows(2))
            .map(|w| (V2::new(w[0][0], w[0][1]), V2::new(w[1][0], w[1][1])))
            .map(|(a, b)| {
                let t = ((at - a).dot(b - a) / (b - a).length_squared().max(1.0)).clamp(0.0, 1.0);
                let on = a.lerp(b, t);
                (on.distance(at), on, (b - a).normalize_or_zero())
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Which way the street runs at `at`.
    fn street_direction(&self, at: V2) -> Option<V2> {
        self.streets_near(at).filter(|s| s.0 < 500.0).map(|s| s.2)
    }

    /// Somewhere along the ways cars take over this map.
    fn on_a_route(&mut self) -> Option<V2> {
        let legs = |s: &Street| -> Vec<(V2, V2)> {
            let cars = s.sources.iter().filter(|s| s.cars);
            let legs = cars.flat_map(|s| s.route.windows(2).map(|w| (w[0], w[1])));
            legs.collect()
        };
        let legs = legs(&self.street);
        let total: f32 = legs.iter().map(|l| l.0.distance(l.1)).sum();
        let mut left = self.random() * total;
        for (a, b) in legs {
            let long = a.distance(b);
            if left < long {
                return Some(a.lerp(b, left / long));
            }
            left -= long;
        }
        None
    }

    /// The nearest place in the middle of a street.
    fn on_street(&self, at: V2) -> Option<V2> {
        self.streets_near(at).filter(|s| s.0 < 2500.0).map(|s| s.1)
    }

    /// Walk to `at` and set the road block up there; false when done.
    pub(super) fn place_barrier(&mut self, pi: usize, at: V2, dt: f32) -> bool {
        let Some(world) = self.world.clone() else {
            return false;
        };
        let along = self.street_direction(at);
        let p = &mut self.persons[pi];
        if p.position.distance(at) > 130.0 && p.work == 0.0 {
            return p.is_moving() || (p.actions.elapsed < 1.0 && p.walk_to(&world, at));
        }
        p.stop();
        p.work += dt;
        if p.work < 1.5 {
            return true;
        }
        p.work = 0.0;
        p.equipment = 0;
        let across = along.unwrap_or(V2::from_angle(p.heading)).perp();
        let id = self.next_id;
        self.next_id += 1;
        self.dummies.push(script_host::Dummy {
            id,
            name: "roadblock".into(),
            position: Vec3::new(at.x, at.y, world.map.height_at(at.x, at.y)),
            script: Default::default(),
            actions: Default::default(),
            commands: Vec::new(),
            barrier: Some(across.y.atan2(across.x)),
            lamp: None,
        });
        false
    }

    pub(super) fn pick_up(&mut self, pi: usize, id: u32) {
        let near = self.dummies.iter().position(|d| {
            d.id == id
                && d.barrier.is_some()
                && d.position.truncate().distance(self.persons[pi].position) < 350.0
        });
        if let Some(i) = near {
            self.dummies.remove(i);
            let equip = self.consts.as_mut().and_then(|c| c.get("EQUIP_ROADBLOCK"));
            self.persons[pi].equipment = equip.unwrap_or(0);
        }
    }

    /// Passers-by near the officer stand still; goes on until told otherwise.
    pub(super) fn halt_persons(&mut self, pi: usize, radius: f32) -> bool {
        let (officer, me) = (self.persons[pi].id, self.persons[pi].position);
        for i in 0..self.persons.len() {
            let p = &self.persons[i];
            let near = p.role != 2 && p.on_foot() && p.position.distance(me) < radius;
            if near && !self.refuses("OnHalt", officer, p.id) && self.persons[i].ambient {
                self.persons[i].held = 0.5;
            }
        }
        true
    }

    /// Cars that find the road closed, or are sent back, turn around.
    pub(super) fn turn_at_barriers(&mut self) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let mut turning = Vec::new();
        for (i, v) in self.vehicles.iter_mut().enumerate() {
            let told = std::mem::take(&mut v.turn_round) && v.speed < 40.0;
            let blocked = v.waiting >= 3.0 && barrier_gap(v, &self.dummies).is_some();
            if v.is_moving() && v.u_turn.is_none() && (told || blocked) {
                turning.push(i);
            }
        }
        if turning.is_empty() {
            return;
        }
        let gaps = units::gaps(&self.vehicles);
        let people = self.people_on_road();
        // who waits longest goes first, and one at a time
        turning.sort_by(|a, b| {
            let waits = |i: &usize| self.vehicles[*i].waiting;
            waits(b).total_cmp(&waits(a))
        });
        for i in turning {
            let at = self.vehicles[i].position;
            let busy = |v: &Vehicle| v.u_turn.is_some() && v.position.distance(at) < 700.0;
            if self.vehicles.iter().any(busy) {
                continue;
            }
            let Some(turn) = self.room_to_turn(i, gaps[i], &people, &world) else {
                continue;
            };
            let v = &mut self.vehicles[i];
            v.u_turn = Some(turn);
            v.sent_back = 30.0;
            v.held_up = 0.0;
            v.passing = None;
            if v.route.is_some() {
                v.backwards = !v.backwards;
                let (at, heading) = (v.position, v.heading);
                (v.position, v.heading) = (turn.at(1.0), heading + std::f32::consts::PI);
                drive_route(v, &world);
                (v.position, v.heading) = (at, heading);
            } else {
                // all the way back to where it came from
                v.next = v.path.len() - v.next;
                v.path.reverse();
                // the route was on the other lane
                world
                    .nav
                    .keep_right_on_route(&mut v.path, units::LANE * 2.0);
                // no corner it has already gone past when it is round
                let (to, ahead) = (turn.at(1.0), -V2::from_angle(v.heading));
                while v.next + 1 < v.path.len()
                    && (v.path[v.next] - to).dot(ahead) < 100.0
                    && v.path[v.next].distance(to) < 400.0
                {
                    v.next += 1;
                }
            }
        }
    }

    /// How car `i` can turn around without touching anything.
    fn room_to_turn(
        &self,
        i: usize,
        gap: Option<f32>,
        people: &[V2],
        world: &WorldAsset,
    ) -> Option<units::UTurn> {
        let v = &self.vehicles[i];
        let half = v.asset.size.truncate() * 0.5;
        let gap = people_gap(v, people).into_iter().chain(gap);
        let gap = gap.chain(barrier_gap(v, &self.dummies).map(|g| g + 60.0));
        let ahead = gap.reduce(f32::min).unwrap_or(200.0) - 40.0;
        let ahead = ahead.clamp(0.0, units::LANE);
        let turn = |aside: f32, ahead: f32, back: f32| units::UTurn {
            from: v.position,
            heading: v.heading,
            aside,
            ahead,
            back,
            done: 0.0,
        };
        // who is so close that it matters
        let near = |at: V2| at.distance(v.position) < 900.0;
        let others = self.vehicles.iter();
        let others: Vec<&Vehicle> = others
            .filter(|o| o.id != v.id && !o.hidden && near(o.position))
            .collect();
        let clear = |t: &units::UTurn| {
            let to = t.at(1.0);
            let coming = |o: &&Vehicle| {
                let d = to - o.position;
                let fwd = V2::from_angle(o.heading);
                let along = d.dot(fwd);
                o.speed > 20.0
                    && along > 0.0
                    && along < 250.0 + o.speed * 2.0
                    && d.perp_dot(fwd).abs() < half.y * 2.0 + 20.0
            };
            if others.iter().any(coming) {
                return false;
            }
            [0.15, 0.3, 0.5, 0.7, 0.85, 1.0].iter().all(|&done| {
                let (at, angle) = (t.at(done), t.looks(done));
                [-1.0, 0.0, 1.0].iter().all(|k| {
                    let p = at + V2::from_angle(angle) * (half.x - half.y) * *k;
                    world.nav.is_free(at)
                        && !others.iter().any(|o| o.covers(p, half.y + 5.0))
                        && !people.iter().any(|q| q.distance(p) < half.y + 25.0)
                })
            })
        };
        let on_road = |t: &units::UTurn| {
            let to = t.at(1.0);
            world.nav.is_road(to) && world.nav.is_free(to)
        };
        let lanes = |back: f32| [2.0, 1.6, 1.2].map(|k| turn(units::LANE * k, 0.0, back));
        let wide = [2.0, 1.6, 1.2].map(|k| turn(units::LANE * k, ahead, 0.0));
        let found = wide
            .into_iter()
            .chain(lanes(0.0))
            .find(|t| on_road(t) && clear(t));
        if found.is_some() || v.waiting < 6.0 {
            return found;
        }
        // something stands beside it: it backs up first; on a narrow road it
        // turns on the spot
        let backing = [150.0, 300.0, 450.0].into_iter().flat_map(lanes);
        let free = |t: &units::UTurn| world.nav.is_free(t.at(1.0)) && clear(t);
        // one that drove on the left turns to the right
        let right = |back: f32| [-2.0, -1.6, -1.2].map(|k| turn(units::LANE * k, 0.0, back));
        let right = [0.0, 150.0, 300.0, 450.0].into_iter().flat_map(right);
        let mut backing = backing.chain(right);
        let mut tight = [0.5, 0.0]
            .into_iter()
            .map(|k| turn(units::LANE * k, 0.0, 0.0));
        backing
            .find(|t| on_road(t) && clear(t))
            .or_else(|| tight.find(free))
    }

    /// Vehicles too close to a fire suffer.
    pub(super) fn damage_vehicles(&mut self, dt: f32) {
        let mut broken = false;
        // a town has thousands of points that can burn, and few that do
        let all = self.fires.points.iter().filter(|p| p.active());
        let hot: Vec<Vec3> = all.map(|p| p.world).collect();
        if hot.is_empty() {
            return;
        }
        for v in self.vehicles.iter_mut().filter(|v| !v.ambient && !v.wreck) {
            let at = v.center();
            let close = |p: &&Vec3| p.distance(at) < v.half_length() + 90.0;
            let heat = hot.iter().filter(close).count();
            if heat > 0 {
                let before = v.energy;
                v.energy =
                    (v.energy - 2.5 * heat.min(3) as f32 * dt / v.toughness).max(BROKEN + 1.0);
                broken |= before > DAMAGED && v.energy <= DAMAGED;
            }
        }
        if broken {
            self.toast("A vehicle is badly damaged by the fire: have it repaired");
        }
    }

    /// Burning things that went up by themselves: people and vehicles beside
    /// them suffer. In missions the scripts say what happens.
    pub(super) fn bangs(&mut self) {
        for (at, radius) in std::mem::take(&mut self.fires.bangs) {
            if !self.freeplay {
                continue;
            }
            println!("explosion at ({:.0}, {:.0})", at.x, at.y);
            self.sound_at("mod:Audio/FX/destruction/Explosion01.wav", at);
            self.hurt_beside(at, radius);
            for v in self.vehicles.iter_mut().filter(|v| !v.ambient && !v.wreck) {
                let gap = (v.center().distance(at) - v.half_length()).max(0.0);
                let near = 1.0 - gap / radius;
                if near > 0.0 {
                    v.energy = (v.energy - 60.0 * near / v.toughness).max(BROKEN + 1.0);
                }
            }
        }
    }

    /// Vehicles that smoke get worse, unless somebody does something about it
    /// or they are taken away; in the end they explode.
    pub(super) fn smoulder(&mut self, dt: f32) {
        for (id, at) in self.fires.smoking_things() {
            if let Some(t) = self.things.get(*id) {
                *at = t.center();
            }
        }
        for v in self.vehicles.iter_mut() {
            let Some(s) = v.smoke.filter(|s| s.on) else {
                continue;
            };
            let id = v.id;
            let cooled = self.persons.iter().any(|p| {
                !p.is_moving()
                    && match p.actions.current {
                        Some(Action::Cool(t) | Action::Extinguish(t, _)) => t == id as i64,
                        _ => false,
                    }
            });
            let mut s = s;
            // water is quicker than the smoke
            let dt = if cooled {
                dt * (s.every * 0.5).max(1.0)
            } else {
                dt
            };
            if s.pass(dt, cooled || v.loaded_on.is_some()) {
                s.on = false;
                v.stop();
                v.energy = 0.0;
                v.wreck = true;
                self.doomed.push(id);
            }
            v.smoke = Some(s);
            self.fires.smoke(id as i64, s.on.then(|| v.center()));
        }
    }

    /// An engineer at work on a vehicle; false when it is as new.
    pub(super) fn repair(&mut self, pi: usize, vehicle: u32, dt: f32) -> bool {
        let me = self.persons[pi].position;
        let v = self.vehicles.iter_mut().find(|v| v.id == vehicle);
        let going = v.is_some_and(|v| {
            let ok =
                v.energy < units::MAX_ENERGY && v.position.distance(me) < v.half_length() + 250.0;
            if ok {
                v.energy = (v.energy + 6.0 * dt).min(units::MAX_ENERGY);
                // as good as new, and new tyres too
                v.wreck &= v.energy < units::MAX_ENERGY;
            }
            ok
        });
        self.persons[pi].busy_anim = going.then_some("useobjmidloop");
        going
    }

    /// Road blocks: a red and white bar on two legs.
    pub(super) fn draw_barriers(&self, scene: &mut FrameScene) {
        for d in &self.dummies {
            let Some(heading) = d.barrier else { continue };
            let across = Vec3::new(heading.cos(), heading.sin(), 0.0);
            let along = Vec3::new(-across.y, across.x, 0.0);
            for k in 0..8 {
                let a = d.position + across * (k as f32 * 55.0 - 220.0) + Vec3::Z * 60.0;
                scene.ribbons.push(crate::world_renderer::Ribbon {
                    points: vec![a, a + across * 55.0],
                    width: 24.0,
                    color: if k % 2 == 0 {
                        [0.85, 0.1, 0.08]
                    } else {
                        [0.95, 0.95, 0.95]
                    },
                });
            }
            for side in [-150.0, 150.0] {
                let foot = d.position + across * side;
                scene.ribbons.push(crate::world_renderer::Ribbon {
                    points: vec![foot - along * 45.0, foot + along * 45.0],
                    width: 14.0,
                    color: [0.25, 0.25, 0.27],
                });
            }
        }
    }

    /// Whoever carries a hose that is not connected yet sees where that can
    /// be done.
    pub(super) fn show_hydrants(&self, scene: &mut FrameScene) {
        let hose = self.consts.as_ref().and_then(|c| c.known("EQUIP_FIREHOSE"));
        let loose = self.persons.iter().any(|p| {
            self.selected_persons.contains(&p.id) && p.hose.is_none() && Some(p.equipment) == hose
        });
        if !loose {
            return;
        }
        for (id, at) in &self.street.hydrants {
            if self.persons.iter().all(|p| p.hose != Some(*id)) {
                scene.rings.push(crate::world_renderer::Ring {
                    center: *at,
                    radius: 60.0 + 8.0 * (self.sim_time * 4.0).sin(),
                    color: [0.3, 0.7, 1.0, 0.9],
                });
            }
        }
    }

    /// The hoses in use, as lines on the ground.
    pub(super) fn hose_lines(&self) -> Vec<crate::world_renderer::Ribbon> {
        let Some(world) = &self.world else {
            return Vec::new();
        };
        let mut out = Vec::new();
        // also of those who are hidden: a mod does that with whoever became
        // a branch piece on the ground
        for p in self.persons.iter().filter(|p| p.in_vehicle.is_none()) {
            let Some(from) = p.hose.and_then(|h| self.hose_source(h)) else {
                continue;
            };
            let to = p.position;
            let way = match self.hose_ways.get(&p.id) {
                Some(w) => &w[..],
                None => &[from, to],
            };
            out.push(crate::world_renderer::Ribbon {
                width: 10.0,
                color: [0.85, 0.8, 0.65],
                points: lie_down(way, to)
                    .into_iter()
                    .map(|q| Vec3::new(q.x, q.y, world.map.height_at(q.x, q.y)))
                    .collect(),
            });
        }
        out
    }

    pub(super) fn hose_source(&self, id: u32) -> Option<V2> {
        self.street
            .hydrants
            .iter()
            .find(|h| h.0 == id)
            .map(|h| h.1.truncate())
            .or_else(|| {
                self.vehicles
                    .iter()
                    .find(|v| v.id == id)
                    .map(|v| v.position)
            })
    }

    /// Whoever stands there with a loose hose and has to put out `target`
    /// connects it first, to the nearest hydrant or pump the scripts allow.
    /// `None` when this is not about a loose hose, `false` when there is
    /// nothing near to connect it to.
    pub(super) fn hose_first(&mut self, id: u32, target: i64, at: Vec3) -> Option<bool> {
        const NEEDED: i64 = 1;
        const FAIL: i64 = 2;
        let hose = self.consts.as_ref()?.known("EQUIP_FIREHOSE")?;
        let p = self.persons.iter().find(|p| p.id == id)?;
        let loose = p.equipment == hose && p.hose.is_none() && p.basket.is_none() && p.on_foot();
        if !loose || !self.fires.is_burning(target) {
            return None;
        }
        let from = p.position;
        let known = self.unit_commands(id);
        let commands = self.commands.as_ref()?;
        let with = |needs: i64| {
            let is = |n: &&String| commands.get(n).is_some_and(|c| c.connected_hose() == needs);
            known.iter().filter(is).cloned().collect::<Vec<_>>()
        };
        let connect = with(FAIL).into_iter().next()?;
        let mut fight = with(NEEDED);
        let consts = self.consts.as_mut()?;
        fight.retain(|n| commands.get(n).is_some_and(|c| c.for_fires(consts)));
        let fight = fight.into_iter().next()?;
        // where others are already on their way to with theirs
        let taken: Vec<i64> = self
            .persons
            .iter()
            .filter(|p| p.id != id)
            .flat_map(|p| p.actions.current.iter().chain(&p.actions.queue))
            .filter_map(|a| match a {
                Action::UseEquipment(t, ..) => Some(*t),
                _ => None,
            })
            .collect();
        let fire = at.truncate();
        let hydrants = self.street.hydrants.iter();
        let hydrants = hydrants.map(|h| (h.0 as i64, h.1.truncate()));
        // a pump has room for a few
        let used = |v: u32| {
            let there = self.persons.iter().filter(|p| p.hose == Some(v)).count();
            there + taken.iter().filter(|t| **t == v as i64).count()
        };
        let pumps = self.vehicles.iter();
        let pumps = pumps.filter(|v| v.selectable && !v.hidden && used(v.id) < CONNECTORS);
        let mut sources: Vec<(i64, V2)> = pumps
            .map(|v| (v.id as i64, v.position))
            .chain(hydrants.filter(|h| !taken.contains(&h.0)))
            // the last metres are for walking around things
            .filter(|s| s.1.distance(fire) < HOSE_LENGTH - 500.0)
            .collect();
        let way = |s: &(i64, V2)| s.1.distance(from) + s.1.distance(fire);
        sources.sort_by(|a, b| way(a).total_cmp(&way(b)));
        let caller = id as i64;
        let source = self.with_scripts(at, |c, w| {
            sources.into_iter().map(|s| s.0).find(|s| {
                let rules = c.get(&connect);
                rules.is_some_and(|d| d.engine_allows(caller, w) && d.engine_target(*s, w))
                    && c.check_possible(&connect, caller, w)
                    && c.check_target(&connect, caller, *s, 0, w)
            })
        });
        let Some(source) = source.flatten() else {
            let text = "No free hydrant or pump near enough for this hose";
            self.toast = Some((text.to_string(), 6.0));
            return Some(false);
        };
        if !self.may_command(&connect, caller, source, at) {
            return Some(false);
        }
        self.with_scripts(at, |c, w| c.push_actions(&connect, caller, source, 0, w));
        self.after_command(&connect, caller, source, at);
        let list = &mut self.person_mut(id)?.actions;
        let next = Action::ExecuteCommand(fight, target, 0);
        list.push(crate::actions::Push::Append, next);
        Some(true)
    }

    /// Hoses lie around what stands in the way.
    fn lay_hoses(&mut self) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let nav = &world.nav_person;
        let mut ways = std::mem::take(&mut self.hose_ways);
        ways.retain(|id, _| self.persons.iter().any(|p| p.id == *id && p.hose.is_some()));
        for p in self.persons.iter().filter(|p| p.house.is_none()) {
            let Some(from) = p.hose.and_then(|h| self.hose_source(h)) else {
                continue;
            };
            let to = p.position;
            let known = ways.get(&p.id).is_some_and(|w: &Vec<V2>| {
                w[0].distance(from) < 1.0 && w[w.len() - 1].distance(to) < 40.0
            });
            if known {
                continue;
            }
            let around = (!nav.line_free(from, to))
                .then(|| nav.find_path(from, to))
                .flatten()
                .filter(|w| w.last().is_some_and(|e| e.distance(to) < 100.0));
            let mut way = vec![from];
            if let Some(w) = around {
                let inner = w.len().saturating_sub(1).max(1);
                way.extend(&w[1..inner]);
            }
            way.push(to);
            ways.insert(p.id, way);
        }
        self.hose_ways = ways;
    }

    /// Hoses only reach so far, and come off when the pump drives away.
    pub(super) fn check_hoses(&mut self) {
        self.lay_hoses();
        for i in 0..self.persons.len() {
            let Some(h) = self.persons[i].hose else {
                continue;
            };
            let source = self.hose_source(h);
            let p = &mut self.persons[i];
            let Some(at) = source.filter(|_| p.equipment != 0) else {
                p.hose = None;
                continue;
            };
            if p.position.distance(at) > HOSE_LENGTH && p.is_moving() {
                let end = p.path.last().copied().unwrap_or(p.position);
                // walking back is fine
                if end.distance(at) > p.position.distance(at) {
                    p.stop();
                }
            }
        }
    }

    /// (test) whole chains the way a player does them.
    pub(super) fn test_scenario_run(&mut self, name: &str) {
        if name == "mission" {
            return self.test_mission();
        }
        if name == "play" {
            return self.test_play();
        }
        let step = |app: &mut App, secs: f32| {
            for _ in 0..(secs * 30.0) as usize {
                app.simulate(1.0 / 30.0);
            }
        };
        let vehicles: Vec<u32> = self
            .vehicles
            .iter()
            .filter(|v| v.selectable)
            .map(|v| v.id)
            .collect();
        let Some(&vid) = vehicles.last() else {
            println!("order something first (--spawn)");
            return;
        };
        for v in vehicles {
            self.unload(v);
        }
        step(self, 3.0);
        let at = self
            .vehicles
            .iter()
            .find(|v| v.id == vid)
            .map_or(V2::ZERO, |v| v.position);
        let crew: Vec<u32> = self
            .persons
            .iter()
            .filter(|p| p.on_foot() && p.selectable && p.role == 2)
            .filter(|p| p.position.distance(at) < 1500.0)
            .map(|p| p.id)
            .collect();
        self.selected = None;
        self.selected_persons = crew.clone();
        let commands: Vec<String> = self.available_commands().into_iter().map(|c| c.0).collect();
        println!("{} on foot: {}", crew.len(), commands.join(" "));
        let flat = |p: V2| Vec3::new(p.x, p.y, 0.0);
        match name {
            "crane" => self.test_crane(vid),
            "dozer" => self.test_dozer(vid),
            "house" => self.test_house(&crew),
            "rope" => self.test_rope(vid),
            "dog" => self.test_dog(&crew),
            "jump" => self.test_jump(vid, &crew),
            "pull" => self.test_pull(&crew),
            "doors" => self.test_doors(&crew),
            "window" => self.test_window(vid, &crew),
            "diver" => self.test_water(false, vid, &crew),
            "boat" => self.test_water(true, vid, &crew),
            "fireboat" => self.test_fire_boat(vid),
            "police" => {
                let Some(id) = self
                    .walkable_near(at, 900.0)
                    .and_then(|p| self.new_civilian(p))
                else {
                    println!("no suspect");
                    return;
                };
                let p = self.person_mut(id).expect("just made");
                p.role = 3;
                p.pace = 0.7;
                step(self, 2.0);
                let ok = self.run_command("Arrest", Some(id as i64), Vec3::ZERO);
                println!("Arrest -> {ok}");
                let mut t = 0;
                while t < 40
                    && self
                        .persons
                        .iter()
                        .any(|p| p.id == id && p.arrested_by.is_none())
                {
                    step(self, 1.0);
                    t += 1;
                }
                let report = |app: &App, what: &str| match app.persons.iter().find(|p| p.id == id) {
                    Some(p) => println!(
                        "{what}: arrested {}, in car {}",
                        p.arrested_by.is_some(),
                        p.patient
                    ),
                    None => println!("{what}: gone, {} arrests", app.street.arrests),
                };
                report(self, &format!("after {t}s"));
                self.test_look = self.persons.iter().find(|p| p.id == id).map(|p| p.position);
                let commands: Vec<String> =
                    self.available_commands().into_iter().map(|c| c.0).collect();
                println!("now: {}", commands.join(" "));
                let ok = self.run_command("PutInCar", Some(vid as i64), Vec3::ZERO);
                println!("PutInCar -> {ok}");
                step(self, 4.0);
                self.test_look = self.persons.iter().find(|p| p.id == id).map(|p| p.position);
                if std::env::var("OE_STOP").is_ok() {
                    return;
                }
                step(self, 16.0);
                report(self, "loaded");
                self.selected = Some(vid);
                self.selected_persons.clear();
                println!("GoHome -> {}", self.run_command("GoHome", None, Vec3::ZERO));
                step(self, 90.0);
                report(self, "home");
            }
            "hose" => {
                let Some(&(hid, hpos)) = self.street.hydrants.iter().min_by(|a, b| {
                    let d = |h: &(u32, Vec3)| h.1.truncate().distance(at);
                    d(a).total_cmp(&d(b))
                }) else {
                    println!("no hydrants");
                    return;
                };
                println!("hydrant {:.0} away", hpos.truncate().distance(at));
                let fire = self
                    .fires
                    .objects
                    .iter()
                    .min_by(|a, b| {
                        let d = |c: Vec3| c.distance(hpos);
                        d(a.center).total_cmp(&d(b.center))
                    })
                    .map(|o| (o.id(), o.center));
                let Some((fid, fpos)) = fire else { return };
                self.fires.ignite(fid as i64, false);
                for (cmd, target, pos, wait) in [
                    ("GetFirehose", vid as i64, flat(at), 8.0),
                    ("AttachFireHose", hid as i64, hpos, 40.0),
                    ("Extinguish", fid as i64, fpos, 25.0),
                ] {
                    let ok = self.run_command(cmd, Some(target), pos);
                    println!("{cmd} -> {ok}");
                    step(self, wait);
                    println!(
                        "  carrying {}, connected {}, fire burning {}",
                        self.persons.iter().filter(|p| p.equipment != 0).count(),
                        self.persons.iter().filter(|p| p.hose.is_some()).count(),
                        self.fires.is_burning(fid as i64)
                    );
                }
                self.test_look = self
                    .persons
                    .iter()
                    .find(|p| p.hose.is_some())
                    .map(|p| p.position);
                if std::env::var("OE_STOP").is_ok() {
                    return;
                }
                println!(
                    "RemoveFirehose -> {}",
                    self.run_command("RemoveFirehose", None, Vec3::ZERO)
                );
                if std::env::var("OE_STOP").is_err() {
                    step(self, 30.0);
                }
                println!(
                    "  connected {}",
                    self.persons.iter().filter(|p| p.hose.is_some()).count()
                );
            }
            "housefire" => {
                // a whole house on fire: one hose on a hydrant, the rest on
                // the pump, all given with the right mouse button
                let house = self
                    .fires
                    .objects
                    .iter()
                    .filter(|o| o.house && o.points.len() > 3)
                    .min_by(|a, b| {
                        let d = |c: Vec3| c.truncate().distance(at);
                        d(a.center).total_cmp(&d(b.center))
                    })
                    .map(|o| (o.id() as i64, o.center));
                let Some((house, center)) = house else { return };
                let c = center.truncate();
                let near = |h: &&(u32, Vec3)| (h.1.truncate().distance(c) * 10.0) as i64;
                let Some(&(hydrant, hpos)) = self.street.hydrants.iter().min_by_key(near) else {
                    return;
                };
                println!(
                    "house {:.0} away, hydrant {:.0} from it",
                    c.distance(at),
                    hpos.truncate().distance(c)
                );
                self.fires.ignite(house, true);
                for (n, id) in crew.iter().enumerate() {
                    self.selected_persons = vec![*id];
                    let take = self.run_command("GetFirehose", Some(vid as i64), flat(at));
                    step(self, 8.0);
                    let source = if n == 0 { hydrant } else { vid };
                    if n == 0 {
                        // what a click on it finds, from two sides
                        let eyes = [
                            Vec3::new(0.0, -1500.0, 1500.0),
                            Vec3::new(1500.0, 0.0, 900.0),
                        ];
                        let hits = eyes.map(|e| self.pick_actor(hpos + e, -e.normalize()));
                        println!("a click on hydrant {hydrant}: {hits:?}");
                        if std::env::var("OE_STOP").is_ok_and(|v| v == "2") {
                            self.test_look = Some(hpos.truncate());
                            return;
                        }
                    }
                    let on = self.default_command(source as i64, hpos);
                    println!("{id}: hose {take}, connect {on}");
                }
                step(self, 40.0);
                self.selected_persons = crew.clone();
                println!(
                    "{} connected, extinguish {}",
                    self.persons.iter().filter(|p| p.hose.is_some()).count(),
                    self.default_command(house, center)
                );
                for t in 0..12 {
                    let who: Vec<String> = self
                        .persons
                        .iter()
                        .filter(|p| crew.contains(&p.id))
                        .map(|p| {
                            let what = format!("{:?}", p.actions.current);
                            let what = what.split('(').nth(1).unwrap_or("-").to_string();
                            format!("{what} {:.0}", p.position.distance(c))
                        })
                        .collect();
                    let burn = self.fires.objects.iter();
                    let burn = burn.filter(|o| self.fires.is_burning(o.id() as i64));
                    println!(
                        "  {:3} s: {} burning, {} things; {}",
                        t * 10,
                        self.fires.active_points(house),
                        burn.count(),
                        who.join(", ")
                    );
                    if t == 3 && std::env::var("OE_STOP").is_ok() {
                        break;
                    }
                    step(self, 10.0);
                }
                let who = self.persons.iter().find(|p| p.hose.is_some());
                self.test_look = who.map(|p| p.position).or(Some(c));
            }
            "crash" => {
                let at = self.staged_crash(&mut Incident::new("", V2::ZERO));
                println!(
                    "crash at {at:?}, {} staged, {} injured",
                    self.street.staged.len(),
                    self.persons.iter().filter(|p| p.health.injured).count()
                );
                self.test_look = at;
            }
            "accident" => {
                self.street.staged.clear();
                let Some(spot) = self
                    .street
                    .params
                    .any_event("EFPEventCarAccident")
                    .and_then(|e| self.start_event(&e))
                else {
                    println!("no accident possible");
                    return;
                };
                let car = self.vehicles.iter().rev().find(|v| v.wreck).map(|v| v.id);
                let Some(car) = car else { return };
                // bring everybody there
                let place = self.walkable_near(spot, 500.0).unwrap_or(spot);
                for p in &mut self.persons {
                    if crew.contains(&p.id) {
                        p.position = place;
                    }
                }
                if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == vid) {
                    v.position = place;
                    if let Some(w) = &self.world {
                        v.update_transform(&w.map);
                    }
                }
                for (cmd, target, wait) in [("GetShears", vid, 16.0), ("UseShears", car, 18.0)] {
                    let ok = self.run_command(cmd, Some(target as i64), Vec3::ZERO);
                    println!("{cmd} -> {ok}");
                    if !ok && cmd == "GetShears" {
                        // this vehicle has none: hand them out
                        let shears = self.consts.as_mut().and_then(|c| c.get("EQUIP_SHEARS"));
                        for p in &mut self.persons {
                            if crew.contains(&p.id) {
                                p.equipment = shears.unwrap_or(0);
                            }
                        }
                    }
                    step(self, wait);
                    println!(
                        "  trapped {}, injured outside {}",
                        self.persons
                            .iter()
                            .filter(|p| p.trapped_in.is_some())
                            .count(),
                        self.persons
                            .iter()
                            .filter(|p| p.on_foot() && p.health.injured)
                            .count()
                    );
                }
                self.test_look = Some(spot);
            }
            "roadblock" => {
                let spot = nearest_road(&self.world.clone().expect("in game"), at).unwrap_or(at);
                for (cmd, target, pos, wait) in [
                    ("GetRoadBlock", vid as i64, flat(at), 8.0),
                    ("UseRoadBlock", FLOOR_ID, flat(spot), 20.0),
                ] {
                    let ok = self.run_command(cmd, Some(target), pos);
                    println!("{cmd} -> {ok}");
                    if !ok && cmd == "GetRoadBlock" {
                        // this car has none: hand one out
                        let block = self.consts.as_mut().and_then(|c| c.get("EQUIP_ROADBLOCK"));
                        for p in self.persons.iter_mut().filter(|p| crew.contains(&p.id)) {
                            p.equipment = block.unwrap_or(0);
                            for c in ["GetRoadBlock", "UseRoadBlock", "PickUp"] {
                                p.commands.push(c.into());
                            }
                        }
                    }
                    step(self, wait);
                }
                let up = |app: &App| app.dummies.iter().filter(|d| d.barrier.is_some()).count();
                println!("road blocks: {}", up(self));
                self.test_look = Some(spot);
                for _ in 0..12 {
                    step(self, 5.0);
                    for v in self.vehicles.iter().filter(|v| v.ambient) {
                        if v.position.distance(spot) < 900.0 {
                            println!(
                                "  car {} {:.0} from the block, speed {:.0}, waiting {:.1}",
                                v.id,
                                v.position.distance(spot),
                                v.speed,
                                v.waiting
                            );
                        }
                    }
                }
                if std::env::var("OE_STOP").is_ok() {
                    return;
                }
                let id = self
                    .dummies
                    .iter()
                    .find(|d| d.barrier.is_some())
                    .map(|d| d.id);
                let ok = self.run_command("PickUp", id.map(|i| i as i64), Vec3::ZERO);
                step(self, 15.0);
                println!("PickUp -> {ok}, road blocks: {}", up(self));
            }
            "save" => self.test_save_run(),
            "tools" => {
                // one of everything, side by side
                let tools = [
                    "EQUIP_FIRE_EXTINGUISHER",
                    "EQUIP_FIREAXE",
                    "EQUIP_CHAINSAW",
                    "EQUIP_SHEARS",
                ];
                let mut n = 0;
                for (i, t) in tools.iter().enumerate() {
                    let e = self.consts.as_mut().and_then(|c| c.get(t)).unwrap_or(0);
                    if let Some(p) = crew.get(i).and_then(|id| self.person_mut(*id)) {
                        p.equipment = e;
                        p.position = at + V2::new(-60.0 * n as f32, 170.0);
                        p.heading = 1.6;
                        n += 1;
                        println!("{} holds {t}", p.asset.name);
                    }
                }
                step(self, 1.0);
                if let Some(p) = crew.first().and_then(|id| self.person_mut(*id)) {
                    self.camera.target = p.center() - Vec3::X * 90.0;
                    self.camera.distance = 330.0;
                }
            }
            "ladder" => {
                // the last vehicle is the ladder truck
                if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == vid) {
                    println!("ladder: {}", v.ladder.is_some());
                }
                self.selected_persons.retain(|id| {
                    self.persons
                        .iter()
                        .any(|p| p.id == *id && p.commands.iter().any(|c| c == "EnterBasket"))
                });
                self.selected_persons.truncate(1);
                let Some(&me) = self.selected_persons.first() else {
                    println!("nobody got out");
                    return;
                };
                let state = |app: &App| {
                    let v = app.vehicles.iter().find(|v| v.id == vid);
                    let p = app.persons.iter().find(|p| p.id == me);
                    let l = v.and_then(|v| v.ladder.as_ref()).map(|l| l.now);
                    (
                        l,
                        p.map(|p| (p.basket, p.transform.w_axis.truncate().round())),
                    )
                };
                let ok = self.run_command("EnterBasket", Some(vid as i64), Vec3::ZERO);
                step(self, 35.0);
                println!("EnterBasket -> {ok}: {:?}", state(self));
                if let Some(p) = self.persons.iter().find(|p| p.id == me) {
                    println!("{} can {}", p.asset.prototype, p.commands.join(" "));
                }
                if std::env::var_os("OE_STOP").is_some() {
                    self.camera.target = Vec3::new(at.x, at.y, self.camera.target.z + 250.0);
                    self.camera.distance = 1900.0;
                    return;
                }
                let from = state(self).1.map_or(Vec3::ZERO, |p| p.1);
                let near = self
                    .fires
                    .objects
                    .iter()
                    .filter(|o| o.center.z > from.z - 700.0)
                    .min_by(|a, b| a.center.distance(from).total_cmp(&b.center.distance(from)))
                    .map(|o| (o.id() as i64, o.center.distance(from)));
                if let Some((o, far)) = near {
                    self.fires.ignite(o, true);
                    let ok = self.run_command("Extinguish", Some(o), Vec3::ZERO);
                    step(self, 5.0);
                    println!("Extinguish at {far:.0} -> {ok}: {:?}", state(self).0);
                    step(self, 60.0);
                    println!("burning: {}", self.fires.is_burning(o));
                }
                let ok = self.run_command("BasketDown", Some(0), flat(at + V2::new(300.0, 300.0)));
                step(self, 30.0);
                println!("BasketDown -> {ok}: {:?}", state(self));
            }
            "menu" => {
                // everybody walks up to the vehicle; a real mouse does the rest
                self.camera.target = Vec3::new(at.x, at.y, self.camera.target.z);
                self.camera.distance = 1500.0;
                let list = self.commands_for(vid as i64, flat(at));
                let list: Vec<String> = list.into_iter().map(|c| c.0).collect();
                println!("on the vehicle: {}", list.join(" "));
            }
            "tactics" => {
                for p in self.persons.iter_mut().filter(|p| crew.contains(&p.id)) {
                    for c in [
                        "DrawWeapon",
                        "HolsterWeapon",
                        "Shoot",
                        "SendPeople",
                        "HaltVehicle",
                    ] {
                        p.commands.push(c.into());
                    }
                }
                let near = crew
                    .first()
                    .and_then(|c| self.persons.iter().find(|p| p.id == *c))
                    .map_or(at, |p| p.position);
                let civilian = |app: &mut App| {
                    app.walkable_near(near, 200.0)
                        .and_then(|p| app.new_civilian(p))
                };
                let (Some(bad), Some(passer)) = (civilian(self), civilian(self)) else {
                    println!("nobody around");
                    return;
                };
                self.person_mut(bad).expect("just made").role = 3;
                self.selected_persons.truncate(1);
                let me = self.selected_persons[0];
                let place = |app: &App, id: u32| {
                    app.persons
                        .iter()
                        .find(|p| p.id == id)
                        .map(|p| p.position)
                        .unwrap_or_default()
                };
                let before = place(self, passer);
                let away = self.walkable_near(place(self, me), 600.0).unwrap_or(at);
                let ok = self.run_command("SendPeople", Some(-1), flat(away));
                step(self, 6.0);
                let moved = place(self, passer).distance(before);
                println!("SendPeople -> {ok}, walked {moved:.0}");
                let ok = self.run_command("DrawWeapon", Some(me as i64), Vec3::ZERO);
                step(self, 2.0);
                let e = self.person_mut(me).map(|p| p.equipment);
                println!("DrawWeapon -> {ok}, equipment {e:?}");
                let ok = self.run_command("Shoot", Some(bad as i64), Vec3::ZERO);
                for _ in 0..4 {
                    let a = self
                        .person_mut(me)
                        .map(|p| p.actions.current_name().to_string());
                    println!(
                        "  {a:?} {:.0} away",
                        place(self, bad).distance(place(self, me))
                    );
                    step(self, 2.0);
                }
                let down = self.person_mut(bad).map(|p| p.is_down());
                println!("Shoot -> {ok}, down {down:?}");
                let ok = self.run_command("HolsterWeapon", Some(me as i64), Vec3::ZERO);
                step(self, 2.0);
                let e = self.person_mut(me).map(|p| p.equipment);
                println!("HolsterWeapon -> {ok}, equipment {e:?}");

                // the first vehicle tows the last, then becomes a helicopter
                let other = self
                    .vehicles
                    .iter()
                    .filter(|v| v.selectable && v.id != vid)
                    .min_by(|a, b| a.position.distance(at).total_cmp(&b.position.distance(at)))
                    .map(|v| v.id);
                let find = |app: &App, id: u32| {
                    app.vehicles
                        .iter()
                        .find(|v| v.id == id)
                        .map(|v| (v.position.round(), v.altitude, v.loaded_on, v.is_moving()))
                };
                let Some(other) = other else { return };
                if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == other) {
                    v.wreck = true;
                }
                if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == vid) {
                    v.commands.extend(["Loadup".into(), "UnloadVehicle".into()]);
                    v.commands.extend(["FlyTo".into(), "FlyToLanding".into()]);
                }
                self.selected = Some(vid);
                self.selected_persons.clear();
                let ok = self.run_command("Loadup", Some(other as i64), Vec3::ZERO);
                step(self, 40.0);
                println!("Loadup -> {ok}: {:?}", find(self, other));
                let ok = self.run_command("UnloadVehicle", Some(vid as i64), Vec3::ZERO);
                step(self, 5.0);
                println!("UnloadVehicle -> {ok}: {:?}", find(self, other));
                if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == vid) {
                    v.flies = true;
                }
                let to = at + V2::new(2500.0, 1500.0);
                let ok = self.run_command("FlyTo", Some(-1), flat(to));
                step(self, 3.0);
                println!("FlyTo -> {ok}: {:?}", find(self, vid));
                step(self, 20.0);
                println!("there: {:?}, wanted {to}", find(self, vid));
                let ok = self.run_command("FlyToLanding", Some(-1), flat(at));
                step(self, 25.0);
                println!("FlyToLanding -> {ok}: {:?}, wanted {at}", find(self, vid));
            }
            "repair" => {
                if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == vid) {
                    v.energy = 30.0;
                }
                for p in self.persons.iter_mut().filter(|p| crew.contains(&p.id)) {
                    p.commands.push("Repair".into());
                }
                let ok = self.run_command("Repair", Some(vid as i64), Vec3::ZERO);
                step(self, 20.0);
                let e = self.vehicles.iter().find(|v| v.id == vid).map(|v| v.energy);
                println!("Repair -> {ok}, energy {e:?}");
            }
            "overtake" => {
                let Some(v) = self.vehicles.iter().find(|v| v.id == vid) else {
                    return;
                };
                let (from, asset, heading) = (v.position, v.asset.clone(), v.heading);
                let Some(world) = self.world.clone() else {
                    return;
                };
                let to = from - V2::from_angle(heading) * 4000.0;
                let Some(v) = self.vehicles.iter_mut().find(|v| v.id == vid) else {
                    return;
                };
                println!("sent {}", v.drive_to(&world.nav, to));
                // somebody parked right on the route
                let k = (v.path.len() / 2).max(1);
                let (a, b) = (v.path[k - 1], v.path[k]);
                let spot = a.lerp(b, 0.5);
                let mut parked = Vehicle::new(
                    self.next_id,
                    "parked",
                    asset,
                    50.0,
                    spot,
                    (b - a).y.atan2((b - a).x),
                );
                self.next_id += 1;
                parked.update_transform(&world.map);
                self.vehicles.push(parked);
                for _ in 0..6 {
                    step(self, 5.0);
                    if let Some(v) = self.vehicles.iter().find(|v| v.id == vid) {
                        println!(
                            "  {:.0} to go, speed {:.0}, {:.0} from the parked one",
                            v.position.distance(to),
                            v.speed,
                            v.position.distance(spot)
                        );
                    }
                }
            }
            other => println!("unknown scenario {other}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_of_a_ring_goes() {
        // 7 waits for the ring as well but is not in it
        let first = HashMap::from([(3, 5), (5, 9), (9, 3), (7, 3)]);
        assert_eq!(ring(&first, 3), Some(5));
        assert_eq!(ring(&first, 5), None);
        assert_eq!(ring(&first, 9), None);
        assert_eq!(ring(&first, 7), None);
        assert_eq!(ring(&first, 4), None);
    }
}
