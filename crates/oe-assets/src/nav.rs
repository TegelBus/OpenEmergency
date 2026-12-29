//! Navigation grid and path finding for vehicles.
//!
//! The map is divided into square cells. Buildings, walls, fences, trees,
//! parked vehicles, water, barricade areas and steep slopes block cells;
//! road areas are cheaper. Paths are found with A* and then straightened.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

use glam::{Mat4, Vec2, Vec3};
use oe_formats::e4m::Map;
use oe_formats::terrain::Terrains;

pub const BLOCKED: u8 = 0;

/// Oriented rectangle on the ground.
#[derive(Debug, Clone, Copy)]
pub struct Footprint {
    pub center: Vec2,
    pub axis_x: Vec2,
    pub axis_y: Vec2,
    pub half: Vec2,
    /// Lower and upper side above the ground there.
    pub span: (f32, f32),
    /// Height of that ground.
    pub ground: f32,
}

/// From the ground to the sky.
pub const FULL_HEIGHT: (f32, f32) = (0.0, f32::MAX);

impl Footprint {
    /// Footprint of a model's bounds placed with `transform`.
    pub fn from_bounds(bounds: [f32; 6], transform: &Mat4) -> Footprint {
        let c = Vec3::new(
            (bounds[0] + bounds[3]) / 2.0,
            (bounds[1] + bounds[4]) / 2.0,
            bounds[2],
        );
        let center = transform.transform_point3(c);
        let ax = transform.transform_vector3(Vec3::X);
        let ay = transform.transform_vector3(Vec3::Y);
        Footprint {
            center: Vec2::new(center.x, center.y),
            axis_x: Vec2::new(ax.x, ax.y).normalize_or_zero(),
            axis_y: Vec2::new(ay.x, ay.y).normalize_or_zero(),
            half: Vec2::new((bounds[3] - bounds[0]) / 2.0, (bounds[4] - bounds[1]) / 2.0),
            span: FULL_HEIGHT,
            ground: 0.0,
        }
    }

    /// What a solid shape of an object placed with `transform` covers;
    /// `span` is in world heights until [`Footprint::settle`].
    pub fn from_solid(s: &oe_formats::e4p::Solid, transform: &Mat4) -> Footprint {
        let m = *transform
            * Mat4::from_translation(Vec3::from(s.center))
            * Mat4::from_rotation_z(s.turn[2])
            * Mat4::from_rotation_y(s.turn[1])
            * Mat4::from_rotation_x(s.turn[0]);
        let half = Vec3::from(s.half)
            * if s.round {
                Vec3::new(0.9, 0.9, 1.0)
            } else {
                Vec3::ONE
            };
        // along its longest side as seen from above
        let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| m.transform_vector3(a).truncate());
        let long = (0..3)
            .max_by(|a, b| {
                let l = |i: usize| axes[i].length() * half[i];
                l(*a).total_cmp(&l(*b))
            })
            .unwrap_or(0);
        let axis_x = axes[long].normalize_or(Vec2::X);
        let axis_y = axis_x.perp();
        let c = m.w_axis.truncate();
        let reach = |a: Vec2| {
            (0..3)
                .map(|i| (axes[i].dot(a) * half[i]).abs())
                .sum::<f32>()
        };
        let up: f32 = [Vec3::X, Vec3::Y, Vec3::Z]
            .iter()
            .enumerate()
            .map(|(i, a)| (m.transform_vector3(*a).z * half[i]).abs())
            .sum();
        Footprint {
            center: c.truncate(),
            axis_x,
            axis_y,
            half: Vec2::new(reach(axis_x), reach(axis_y)),
            span: (c.z - up, c.z + up),
            ground: 0.0,
        }
    }

    /// Measure its height from the ground.
    pub fn settle(&mut self, map: &Map) {
        let z = map.height_at(self.center.x, self.center.y);
        self.span = (self.span.0 - z, self.span.1 - z);
        self.ground = z;
    }

    /// Does it stand in the way of somebody `tall` where the ground is at
    /// `z`? Not a wall that holds up the road, for one.
    fn stands_above(&self, z: f32, tall: f32) -> bool {
        self.span == FULL_HEIGHT || {
            let up = self.ground - z;
            self.span.1 + up >= STEP && self.span.0 + up <= tall
        }
    }

    pub fn contains(&self, p: Vec2, margin: f32) -> bool {
        let d = p - self.center;
        d.dot(self.axis_x).abs() <= self.half.x + margin
            && d.dot(self.axis_y).abs() <= self.half.y + margin
    }

    fn radius(&self) -> f32 {
        self.half.length()
    }
}

#[derive(Debug, Clone)]
pub struct NavGrid {
    /// World position of the corner of cell (0, 0) (min x, min y).
    pub origin: Vec2,
    pub cell: f32,
    pub width: usize,
    pub height: usize,
    /// Per cell: 0 = blocked, otherwise the cost of entering (10 = normal).
    /// Where the map has bridges a second level follows, for the ground
    /// below them.
    pub cost: Vec<u8>,
    /// Cells that cost at most this are road.
    pub road_cost: u8,
    /// Which cells are connected; see `find_path`.
    regions: RegionCache,
    /// The cost of each cell without the things that can be moved away, and
    /// how many of those cover it.
    bare: Vec<(u8, u8)>,
    /// How far around a thing the units of this grid keep.
    clearance: f32,
    /// How high they are: they pass below what hangs higher.
    tall: f32,
    /// Height of the ground in every cell, if known.
    ground: std::sync::Arc<Vec<f32>>,
    /// The outer border of the map (min x, min y, max x, max y). Mods park
    /// what waits for a call behind it, so the grid goes on there.
    border: [f32; 4],
}

/// What one steps or drives over.
const STEP: f32 = 25.0;

/// Which cells are connected, and how many each area has.
type Regions = (Vec<u32>, Vec<usize>);

#[derive(Debug, Default)]
struct RegionCache(std::sync::OnceLock<Regions>);

impl Clone for RegionCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Cost of a cell behind the border: no way through, only a place to be.
pub const OUTSIDE: u8 = 40;

/// Around what is parked behind the border one can drive this far there, cm.
const PARKING: f32 = 1200.0;

/// Cost of a cell on one of the map's streets.
const STREET: u8 = 4;

/// How far units keep from it; `None` if it is not in their way.
fn margin(f: &Footprint, clearance: f32, tall: f32) -> Option<f32> {
    if f.span.1 < STEP || f.span.0 > tall {
        return None;
    }
    // vehicles pass close by posts and low things
    let small = f.half.max_element() < 45.0 || f.span.1 < 70.0;
    Some(if small && clearance > 50.0 {
        clearance * 0.6
    } else {
        clearance
    })
}

fn point_in_polygon(p: Vec2, pts: &[[f32; 3]]) -> bool {
    let mut inside = false;
    let n = pts.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (pts[i], pts[j]);
        if (a[1] > p.y) != (b[1] > p.y) && p.x < (b[0] - a[0]) * (p.y - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[derive(Copy, Clone, PartialEq)]
struct Node {
    f: f32,
    idx: usize,
}
impl Eq for Node {}
impl Ord for Node {
    fn cmp(&self, other: &Self) -> Ordering {
        other.f.partial_cmp(&self.f).unwrap_or(Ordering::Equal)
    }
}
impl PartialOrd for Node {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl NavGrid {
    /// A grid whose cells are known already.
    pub fn from_cost(
        origin: Vec2,
        cell: f32,
        width: usize,
        height: usize,
        cost: Vec<u8>,
    ) -> NavGrid {
        NavGrid {
            origin,
            cell,
            width,
            height,
            cost,
            road_cost: 9,
            regions: Default::default(),
            bare: Vec::new(),
            clearance: 0.0,
            tall: f32::MAX,
            ground: Default::default(),
            border: [
                origin.x,
                origin.y,
                origin.x + width as f32 * cell,
                origin.y + height as f32 * cell,
            ],
        }
    }

    /// How far `p` is from the border of the map; negative behind it.
    pub fn to_border(&self, p: Vec2) -> f32 {
        let b = self.border;
        (p.x - b[0]).min(p.y - b[1]).min(b[2] - p.x).min(b[3] - p.y)
    }

    /// The cells `f` covers.
    fn covered(&self, f: &Footprint) -> Vec<usize> {
        let Some(clearance) = margin(f, self.clearance, self.tall) else {
            return Vec::new();
        };
        let r = f.radius() + clearance;
        let lo = (f.center - r - self.origin) / self.cell;
        let hi = (f.center + r - self.origin) / self.cell;
        let (x0, y0) = (
            lo.x.floor().max(0.0) as usize,
            lo.y.floor().max(0.0) as usize,
        );
        let x1 = (hi.x.ceil().max(0.0) as usize).min(self.width);
        let y1 = (hi.y.ceil().max(0.0) as usize).min(self.height);
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter(|&(x, y)| f.contains(self.center(x, y), clearance))
            .map(|(x, y)| y * self.width + x)
            .flat_map(|i| [i, i + self.cells()])
            .filter(|i| *i < self.cost.len())
            .filter(|i| {
                let z = self.ground.get(*i);
                z.is_none_or(|z| f.stands_above(*z, self.tall))
            })
            .collect()
    }

    /// Something that can be moved stands here now.
    pub fn put(&mut self, footprints: &[Footprint]) {
        self.shift(footprints, true);
    }

    /// It is gone.
    pub fn take(&mut self, footprints: &[Footprint]) {
        self.shift(footprints, false);
    }

    fn shift(&mut self, footprints: &[Footprint], there: bool) {
        if self.bare.is_empty() {
            self.bare = self.cost.iter().map(|c| (*c, 0)).collect();
        }
        for i in footprints
            .iter()
            .flat_map(|f| self.covered(f))
            .collect::<Vec<_>>()
        {
            let (bare, n) = &mut self.bare[i];
            *n = if there {
                n.saturating_add(1)
            } else {
                n.saturating_sub(1)
            };
            self.cost[i] = if *n > 0 { BLOCKED } else { *bare };
        }
        self.regions = Default::default();
    }

    /// An area nobody can enter any more, or everybody can now.
    pub fn set_area(&mut self, area: &oe_formats::e4m::Area, shut: bool) {
        let points = &area.points;
        if self.bare.is_empty() {
            self.bare = self.cost.iter().map(|c| (*c, 0)).collect();
        }
        if points.len() < 3 {
            return;
        }
        for i in 0..self.cost.len() {
            if !point_in_polygon(self.spot(i), points) {
                continue;
            }
            if self.ground.get(i).is_some_and(|z| !area.reaches(*z)) {
                continue;
            }
            let (bare, n) = &mut self.bare[i];
            *bare = match (shut, *bare) {
                (true, _) => BLOCKED,
                (false, BLOCKED) => 10,
                (false, c) => c,
            };
            self.cost[i] = if *n > 0 { BLOCKED } else { *bare };
        }
        self.regions = Default::default();
    }

    /// Open (or close) a strip from `a` to `b`, `half` cm to either side.
    pub fn set_strip(&mut self, a: Vec2, b: Vec2, half: f32, open: bool) {
        if self.bare.is_empty() {
            self.bare = self.cost.iter().map(|c| (*c, 0)).collect();
        }
        for i in 0..self.cells() {
            let p = self.spot(i);
            let t = (p - a).dot(b - a) / (b - a).length_squared().max(1.0);
            if !(0.0..=1.0).contains(&t) || p.distance(a.lerp(b, t)) > half {
                continue;
            }
            let (bare, n) = &mut self.bare[i];
            *bare = match (open, *bare) {
                (false, _) => BLOCKED,
                (true, BLOCKED) => 10,
                (true, c) => c,
            };
            self.cost[i] = if *n > 0 { BLOCKED } else { *bare };
        }
        self.regions = Default::default();
    }

    /// Build the grid for `map`. `blockers` are footprints of solid objects;
    /// `clearance` is half the width of the vehicles that will use the grid.
    pub fn build(
        map: &Map,
        blockers: &[Footprint],
        cell: f32,
        clearance: f32,
        tall: f32,
        shut: &dyn Fn(&str) -> bool,
    ) -> NavGrid {
        /// What a bridge itself takes of the room below it.
        const THICK: f32 = 60.0;
        let mut nav = Self::level(map, blockers, cell, clearance, tall, shut, None);
        let bridge = |p: Vec2| {
            let z = map.deck_at(p.x, p.y)?;
            (z - map.terrain_at(p.x, p.y) > tall + THICK).then_some(z)
        };
        let (w, n) = (nav.width, nav.cells());
        let mut below = vec![false; n];
        if !map.decks.is_empty() {
            for i in (0..n).filter(|i| bridge(nav.spot(*i)).is_some()) {
                let (x, y) = (i % w, i / w);
                for v in y.saturating_sub(2)..=(y + 2).min(nav.height - 1) {
                    for u in x.saturating_sub(2)..=(x + 2).min(w - 1) {
                        below[v * w + u] = true;
                    }
                }
            }
        }
        if !below.contains(&true) {
            return nav;
        }
        let low = Self::level(map, blockers, cell, clearance, tall, shut, Some(&below));
        let mut ground = nav.ground.to_vec();
        ground.resize(n * 2, f32::NAN);
        nav.cost.resize(n * 2, BLOCKED);
        for i in (0..n).filter(|i| below[*i]) {
            let p = nav.spot(i);
            ground[n + i] = low.ground[i];
            if bridge(p).is_some() {
                nav.cost[n + i] = low.cost[i];
            } else if map.deck_at(p.x, p.y).is_none() && nav.cost[i] == BLOCKED {
                // beside a bridge it only looks steep
                nav.cost[i] = low.cost[i];
            }
        }
        nav.ground = ground.into();
        nav
    }

    /// One level of the grid: what one sees from above, or the ground
    /// `below` the bridges.
    fn level(
        map: &Map,
        blockers: &[Footprint],
        cell: f32,
        clearance: f32,
        tall: f32,
        shut: &dyn Fn(&str) -> bool,
        below: Option<&[bool]>,
    ) -> NavGrid {
        let height_at = |x: f32, y: f32| match below {
            Some(_) => map.terrain_at(x, y),
            None => map.height_at(x, y),
        };
        let skip = |i: usize| below.is_some_and(|b| !b[i]);
        let b = map.bounds();
        let border = [b[0], b[1], b[3], b[4]];
        let half = map.half_size();
        // only near what is parked there: nobody drives around a map
        let parked: Vec<Vec2> = map
            .objects
            .iter()
            .filter(|o| o.prototype.to_lowercase().contains("/vehicles/"))
            .map(|o| Vec2::new(o.position[0], o.position[1]))
            .filter(|p| !map.in_sight(p.x, p.y))
            .collect();
        let origin = Vec2::splat(-half);
        let width = ((2.0 * half / cell).ceil() as usize).max(1);
        let height = width;
        let mut cost = vec![10u8; width * height];
        let center = |x: usize, y: usize| {
            origin + Vec2::new((x as f32 + 0.5) * cell, (y as f32 + 0.5) * cell)
        };

        // terrain areas; crossings and roads lead over the rails
        let over_rails =
            |c: &str| c.starts_with("road") && c != "road block" || c == "railcrossing";
        let mut rails = vec![false; width * height];
        let areas = map.areas.iter();
        let (last, first): (Vec<_>, Vec<_>) =
            areas.partition(|a| over_rails(&a.class.to_lowercase()));
        for area in first.into_iter().chain(last) {
            if area.points.len() < 3 {
                continue;
            }
            let class = area.class.to_lowercase();
            let value = if area.is_water() || shut(&area.class) {
                BLOCKED
            } else if class.starts_with("road") {
                6
            } else if over_rails(&class) {
                10
            } else {
                continue;
            };
            let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
            for p in &area.points {
                lo = lo.min(Vec2::new(p[0], p[1]));
                hi = hi.max(Vec2::new(p[0], p[1]));
            }
            let (x0, y0) = (
                ((lo.x - origin.x) / cell).floor().max(0.0) as usize,
                ((lo.y - origin.y) / cell).floor().max(0.0) as usize,
            );
            let (x1, y1) = (
                (((hi.x - origin.x) / cell).ceil() as usize).min(width),
                (((hi.y - origin.y) / cell).ceil() as usize).min(height),
            );
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = center(x, y);
                    if skip(y * width + x) || !point_in_polygon(p, &area.points) {
                        continue;
                    }
                    if area.is_water() || area.reaches(height_at(p.x, p.y)) {
                        let c = &mut cost[y * width + x];
                        let rail = &mut rails[y * width + x];
                        if value == BLOCKED {
                            *rail = class.contains("rails") && (*c != BLOCKED || *rail);
                        }
                        if *c != BLOCKED || *rail && over_rails(&class) {
                            *c = value;
                        }
                    }
                }
            }
        }

        // bridges lead over the water
        if !map.decks.is_empty() && below.is_none() {
            for y in 0..height {
                for x in 0..width {
                    let p = center(x, y);
                    if map.deck_at(p.x, p.y).is_some() {
                        let closed = map.deck_terrain_at(p.x, p.y).is_some_and(shut);
                        cost[y * width + x] = if closed { BLOCKED } else { 10 };
                    }
                }
            }
        }

        // the street network of the map
        for street in &map.streets {
            for (k, w) in street.points.windows(2).enumerate() {
                let (a, b) = (Vec2::new(w[0][0], w[0][1]), Vec2::new(w[1][0], w[1][1]));
                // a lane on either side of the middle
                let half = street.lane_width[k] * 2.0;
                let (lo, hi) = (a.min(b) - half, a.max(b) + half);
                let cell_at = |v: f32, o: f32, max: usize| {
                    (((v - o) / cell).floor().max(0.0) as usize).min(max - 1)
                };
                for y in cell_at(lo.y, origin.y, height)..=cell_at(hi.y, origin.y, height) {
                    for x in cell_at(lo.x, origin.x, width)..=cell_at(hi.x, origin.x, width) {
                        let p = center(x, y);
                        let t = ((p - a).dot(b - a) / (b - a).length_squared().max(1.0))
                            .clamp(0.0, 1.0);
                        let c = &mut cost[y * width + x];
                        // the street over the bridge is none below it
                        let z = w[0][2] + (w[1][2] - w[0][2]) * t;
                        if below.is_some() && (z - map.terrain_at(p.x, p.y)).abs() > 150.0 {
                            continue;
                        }
                        if *c != BLOCKED && p.distance(a.lerp(b, t)) <= half {
                            *c = STREET;
                        }
                    }
                }
            }
        }

        // steep terrain (quay walls, cliffs)
        for y in 0..height {
            for x in 0..width {
                if skip(y * width + x) {
                    continue;
                }
                let p = center(x, y);
                let h = |dx: f32, dy: f32| height_at(p.x + dx, p.y + dy);
                let d = cell * 0.5;
                let slope = ((h(d, 0.0) - h(-d, 0.0))
                    .abs()
                    .max((h(0.0, d) - h(0.0, -d)).abs()))
                    / (2.0 * d);
                // there is a small step where a bridge begins
                let on = |dx: f32, dy: f32| map.deck_at(p.x + dx, p.y + dy).is_some();
                let step = slope > 0.45 && (on(d, 0.0) != on(-d, 0.0) || on(0.0, d) != on(0.0, -d));
                // the floors of an oil rig have ramps and low sills
                let ramp = below.is_none() && map.deck_terrain_at(p.x, p.y).is_some();
                // and edges: up there one can stand at them, below them not
                if ramp {
                    let r = d * 1.1;
                    let around = [h(r, 0.0), h(-r, 0.0), h(0.0, r), h(0.0, -r)];
                    let up = around.into_iter().fold(f32::MIN, f32::max) - h(0.0, 0.0);
                    if up > cell || slope > 0.9 && up > slope * d * 0.6 {
                        cost[y * width + x] = BLOCKED;
                    }
                    continue;
                }
                if slope > if step { 0.9 } else { 0.45 } {
                    cost[y * width + x] = BLOCKED;
                }
            }
        }

        let ground: Vec<f32> = (0..width * height)
            .map(|i| center(i % width, i / width))
            .map(|p| height_at(p.x, p.y))
            .collect();

        // solid objects, grown by the vehicle clearance
        for f in blockers {
            let Some(clearance) = margin(f, clearance, tall) else {
                continue;
            };
            let r = f.radius() + clearance;
            let (x0, y0) = (
                ((f.center.x - r - origin.x) / cell).floor().max(0.0) as usize,
                ((f.center.y - r - origin.y) / cell).floor().max(0.0) as usize,
            );
            let (x1, y1) = (
                (((f.center.x + r - origin.x) / cell).ceil().max(0.0) as usize).min(width),
                (((f.center.y + r - origin.y) / cell).ceil().max(0.0) as usize).min(height),
            );
            for y in y0..y1 {
                for x in x0..x1 {
                    if f.contains(center(x, y), clearance)
                        && f.stands_above(ground[y * width + x], tall)
                    {
                        cost[y * width + x] = BLOCKED;
                    }
                }
            }
        }

        for y in 0..height {
            for x in 0..width {
                let c = &mut cost[y * width + x];
                let p = center(x, y);
                if x == 0 || y == 0 || x == width - 1 || y == height - 1 {
                    *c = BLOCKED;
                } else if *c != BLOCKED
                    && (!(border[0]..=border[2]).contains(&p.x)
                        || !(border[1]..=border[3]).contains(&p.y))
                {
                    let used = parked.iter().any(|q| q.distance(p) < PARKING);
                    *c = if used { OUTSIDE } else { BLOCKED };
                }
            }
        }
        NavGrid {
            origin,
            cell,
            width,
            height,
            cost,
            road_cost: if map.streets.is_empty() { 9 } else { STREET },
            regions: Default::default(),
            bare: Vec::new(),
            clearance,
            tall,
            ground: ground.into(),
            border,
        }
    }

    /// The grid for boats: only water `mover` may be on, also below bridges.
    pub fn water(
        map: &Map,
        terrains: &Terrains,
        mover: &str,
        blockers: &[Footprint],
        cell: f32,
        clearance: f32,
    ) -> NavGrid {
        let b = map.bounds();
        let origin = Vec2::new(b[0], b[1]);
        let width = (((b[3] - b[0]) / cell).ceil() as usize).max(1);
        let height = (((b[4] - b[1]) / cell).ceil() as usize).max(1);
        // areas that keep it out, unless they lie on a bridge
        let forbidden: Vec<_> = map
            .areas
            .iter()
            .filter(|a| terrains.allows(&a.class, mover) == Some(false))
            .collect();
        let free = |p: Vec2| {
            map.water_at(p.x, p.y).is_some()
                && (map.deck_at(p.x, p.y).is_some()
                    || !forbidden
                        .iter()
                        .any(|a| oe_formats::e4m::inside(&a.points, p.x, p.y)))
        };
        let mut cost = vec![BLOCKED; width * height];
        for y in 1..height - 1 {
            for x in 1..width - 1 {
                let p = origin + Vec2::new((x as f32 + 0.5) * cell, (y as f32 + 0.5) * cell);
                let around = (0..8).map(|i| {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4;
                    p + Vec2::from_angle(a) * clearance
                });
                if free(p)
                    && around.into_iter().all(free)
                    && !blockers.iter().any(|f| f.contains(p, clearance))
                {
                    cost[y * width + x] = 10;
                }
            }
        }
        NavGrid {
            road_cost: 0,
            ..NavGrid::from_cost(origin, cell, width, height, cost)
        }
    }

    /// This grid (for persons) with the diving areas added, and the waterside
    /// next to them so that divers can get in and out.
    pub fn with_diving(&self, map: &Map, areas: &[Vec<[f32; 3]>]) -> NavGrid {
        /// How far from the area one still climbs in, cm.
        const EDGE: f32 = 250.0;
        let mut cost = self.cost.clone();
        let near = |p: Vec2| {
            areas.iter().any(|a| {
                oe_formats::e4m::inside(a, p.x, p.y)
                    || (0..a.len()).any(|i| {
                        let (b, c) = (a[i], a[(i + 1) % a.len()]);
                        let (b, c) = (Vec2::new(b[0], b[1]), Vec2::new(c[0], c[1]));
                        let t = (p - b).dot(c - b) / (c - b).length_squared().max(1.0);
                        p.distance(b.lerp(c, t.clamp(0.0, 1.0))) < EDGE
                    })
            })
        };
        if !areas.is_empty() {
            for y in 1..self.height - 1 {
                for x in 1..self.width - 1 {
                    let c = &mut cost[y * self.width + x];
                    let p = self.center(x, y);
                    if *c == BLOCKED && near(p) && map.water_at(p.x, p.y).is_some() {
                        *c = 10;
                    }
                }
            }
        }
        self.open_banks(areas, &mut cost);
        NavGrid {
            clearance: self.clearance,
            border: self.border,
            tall: self.tall,
            ground: self.ground.clone(),
            road_cost: self.road_cost,
            ..NavGrid::from_cost(self.origin, self.cell, self.width, self.height, cost)
        }
    }

    /// Where a bank is too steep to walk on, the shortest way over it into
    /// each diving area is opened.
    fn open_banks(&self, areas: &[Vec<[f32; 3]>], cost: &mut [u8]) {
        /// Longest climb, in cells.
        const LONGEST: usize = 24;
        let w = self.width;
        for a in areas {
            let inside = |i: &usize| {
                let p = self.center(i % w, i / w);
                cost[*i] != BLOCKED && oe_formats::e4m::inside(a, p.x, p.y)
            };
            let start: Vec<usize> = (0..cost.len()).filter(inside).collect();
            let mut from: HashMap<usize, usize> = start.iter().map(|&i| (i, i)).collect();
            let (mut edge, mut steps, mut land) = (start, 0, None);
            // through the water that is open already, then over the bank
            while land.is_none() && !edge.is_empty() && steps <= LONGEST {
                let mut next = Vec::new();
                while let Some(i) = edge.pop() {
                    let (x, y) = (i % w, i / w);
                    if self.cost[i] != BLOCKED {
                        land = Some(i);
                        break;
                    }
                    if x == 0 || y == 0 || x + 1 == w || y + 1 == self.height {
                        continue;
                    }
                    for n in [i - 1, i + 1, i - w, i + w] {
                        if let std::collections::hash_map::Entry::Vacant(e) = from.entry(n) {
                            e.insert(i);
                            if cost[n] == BLOCKED {
                                next.push(n);
                            } else {
                                edge.push(n);
                            }
                        }
                    }
                }
                edge = next;
                steps += 1;
            }
            let Some(mut i) = land else { continue };
            while from[&i] != i {
                i = from[&i];
                if cost[i] == BLOCKED {
                    cost[i] = 10;
                }
            }
        }
    }

    pub fn is_road(&self, p: Vec2) -> bool {
        self.cell_of(p).is_some_and(|(x, y)| {
            let c = self.cost[y * self.width + x];
            c != BLOCKED && c <= self.road_cost
        })
    }

    /// Move the corners of a path onto the right-hand lane where it follows
    /// a street.
    pub fn keep_right(&self, path: &mut [Vec2], offset: f32) {
        self.shift_right(path, offset, false);
    }

    /// The same for a route the map has for its traffic: that is a street
    /// even where the ground does not say so.
    pub fn keep_right_on_route(&self, path: &mut [Vec2], offset: f32) {
        self.shift_right(path, offset, true);
    }

    fn shift_right(&self, path: &mut [Vec2], offset: f32, route: bool) {
        let old = path.to_vec();
        for i in 1..old.len().saturating_sub(1) {
            let street = self.is_road(old[i]);
            if !street && !route {
                continue;
            }
            let d = (old[i] - old[i - 1]).normalize_or_zero()
                + (old[i + 1] - old[i]).normalize_or_zero();
            let right = Vec2::new(d.y, -d.x).normalize_or_zero();
            // a narrow street has narrow lanes: half a car more has to be road too
            let fits = |o: &f32| self.is_road(old[i] + right * (o + 45.0));
            let lanes = [offset, offset * 0.8, offset * 0.6, offset * 0.45];
            let lane = lanes.into_iter().find(fits).filter(|_| street);
            let p = old[i] + right * lane.unwrap_or(offset);
            if (self.is_road(p) || !street) && self.line_free(old[i], p) {
                path[i] = p;
            }
        }
        // a straight stretch has no corners of its own: that is fine, the
        // ones at its ends set the lane
    }

    pub fn cell_of(&self, p: Vec2) -> Option<(usize, usize)> {
        let q = (p - self.origin) / self.cell;
        if q.x < 0.0 || q.y < 0.0 {
            return None;
        }
        let (x, y) = (q.x as usize, q.y as usize);
        (x < self.width && y < self.height).then_some((x, y))
    }

    /// The cells of one level.
    fn cells(&self) -> usize {
        self.width * self.height
    }

    /// Where cell `i` is, on either level.
    fn spot(&self, i: usize) -> Vec2 {
        let i = i % self.cells();
        self.center(i % self.width, i / self.width)
    }

    /// From cell `i` to the one next to it at `n` (counted on the upper
    /// level), on the level one gets to; `None` when one can't.
    fn step(&self, i: usize, n: usize) -> Option<usize> {
        let all = self.cells();
        if self.cost.len() == all {
            return (self.cost[n] != BLOCKED).then_some(n);
        }
        let near = |a: usize, b: usize| {
            // only where there are two levels it matters
            let two = !self.ground[all + a % all].is_nan() || !self.ground[all + b % all].is_nan();
            !two || (self.ground[a] - self.ground[b]).abs() < self.cell * 0.9
        };
        let (same, other) = if i >= all { (n + all, n) } else { (n, n + all) };
        let free = |b: &usize| self.cost[*b] != BLOCKED && near(i, *b);
        [same, other].into_iter().find(free)
    }

    /// The cell at `p`: the one below a bridge for somebody down there.
    fn node(&self, p: Vec2, z: Option<f32>) -> Option<usize> {
        let (x, y) = self.cell_of(p)?;
        let (i, all) = (y * self.width + x, self.cells());
        let low = z.filter(|_| self.cost.len() > all && self.cost[all + i] != BLOCKED);
        let below = low.is_some_and(|z| {
            let far = |i: usize| (self.ground[i] - z).abs();
            far(all + i) < far(i)
        });
        Some(if below { all + i } else { i })
    }

    /// [`Self::line_within`] on the level the line starts at.
    fn line_from(&self, start: usize, end: usize, a: Vec2, b: Vec2, max_cost: u8) -> bool {
        let steps = ((b - a).length() / (self.cell * 0.4)).ceil().max(1.0) as usize;
        let mut at = start;
        for i in 0..=steps {
            let Some((x, y)) = self.cell_of(a.lerp(b, i as f32 / steps as f32)) else {
                return false;
            };
            let n = y * self.width + x;
            if n != at % self.cells() {
                match self.step(at, n) {
                    Some(n) if self.cost[n] <= max_cost => at = n,
                    _ => return false,
                }
            }
        }
        at == end
    }

    pub fn center(&self, x: usize, y: usize) -> Vec2 {
        self.origin + Vec2::new((x as f32 + 0.5) * self.cell, (y as f32 + 0.5) * self.cell)
    }

    pub fn is_free(&self, p: Vec2) -> bool {
        self.cell_of(p)
            .is_some_and(|(x, y)| self.cost[y * self.width + x] != BLOCKED)
    }

    /// Can one be below the bridge at `p`?
    pub fn is_free_below(&self, p: Vec2) -> bool {
        self.cell_of(p).is_some_and(|(x, y)| {
            let i = self.cells() + y * self.width + x;
            self.cost.get(i).is_some_and(|c| *c != BLOCKED)
        })
    }

    /// Nearest free cell centre to `p` (searching outward), if any.
    pub fn nearest_free(&self, p: Vec2) -> Option<Vec2> {
        let clamp = |v: f32, max: usize| v.clamp(0.0, max as f32 - 1.0) as usize;
        let q = (p - self.origin) / self.cell;
        let (cx, cy) = (clamp(q.x, self.width), clamp(q.y, self.height));
        for r in 0..(self.width.max(self.height) as i64) {
            let mut best: Option<(f32, usize, usize)> = None;
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dy.abs() != r {
                        continue;
                    }
                    let (x, y) = (cx as i64 + dx, cy as i64 + dy);
                    if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
                        continue;
                    }
                    let (x, y) = (x as usize, y as usize);
                    if self.cost[y * self.width + x] != BLOCKED {
                        let d = self.center(x, y).distance_squared(p);
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, x, y));
                        }
                    }
                }
            }
            if let Some((_, x, y)) = best {
                return Some(self.center(x, y));
            }
        }
        None
    }

    /// Every cell that can be reached from `from` (flood fill).
    pub fn reachable(&self, from: Vec2) -> Vec<bool> {
        let mut seen = vec![false; self.cost.len()];
        let Some(start) = (if self.is_free(from) {
            Some(from)
        } else {
            self.nearest_free(from)
        }) else {
            return seen;
        };
        let Some((sx, sy)) = self.cell_of(start) else {
            return seen;
        };
        let w = self.width;
        let mut stack = vec![sy * w + sx];
        seen[sy * w + sx] = true;
        while let Some(i) = stack.pop() {
            let c = i % self.cells();
            let (x, y) = ((c % w) as i64, (c / w) as i64);
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as i64 || ny >= self.height as i64 {
                    continue;
                }
                let Some(n) = self.step(i, ny as usize * w + nx as usize) else {
                    continue;
                };
                if !seen[n] {
                    seen[n] = true;
                    stack.push(n);
                }
            }
        }
        seen
    }

    /// True if a straight line from a to b only crosses free cells.
    pub fn line_free(&self, a: Vec2, b: Vec2) -> bool {
        self.line_within(a, b, u8::MAX)
    }

    /// True if a straight line from a to b only crosses free cells that
    /// cost at most `max_cost` (so a shortcut doesn't leave the road).
    pub fn line_within(&self, a: Vec2, b: Vec2, max_cost: u8) -> bool {
        let steps = ((b - a).length() / (self.cell * 0.4)).ceil().max(1.0) as usize;
        (0..=steps).all(|i| {
            self.cell_of(a.lerp(b, i as f32 / steps as f32))
                .map(|(x, y)| self.cost[y * self.width + x])
                .is_some_and(|c| c != BLOCKED && c <= max_cost)
        })
    }

    /// [`Self::count_regions`], worked out once.
    fn regions(&self) -> &(Vec<u32>, Vec<usize>) {
        self.regions.0.get_or_init(|| self.count_regions())
    }

    /// Number the areas of cells that are connected to each other (0 =
    /// blocked) and count the cells of each.
    fn count_regions(&self) -> (Vec<u32>, Vec<usize>) {
        let w = self.width;
        let mut label = vec![0u32; self.cost.len()];
        let mut sizes = vec![0usize];
        let mut stack = Vec::new();
        for i in 0..label.len() {
            if label[i] != 0 || self.cost[i] == BLOCKED {
                continue;
            }
            let id = sizes.len() as u32;
            sizes.push(0);
            label[i] = id;
            stack.push(i);
            while let Some(c) = stack.pop() {
                sizes[id as usize] += 1;
                let from = c;
                let c = from % self.cells();
                let (x, y) = (c % w, c / w);
                let mut visit = |n: usize| {
                    if let Some(n) = self.step(from, n).filter(|n| label[*n] == 0) {
                        label[n] = id;
                        stack.push(n);
                    }
                };
                if x > 0 {
                    visit(c - 1);
                }
                if x + 1 < w {
                    visit(c + 1);
                }
                if y > 0 {
                    visit(c - w);
                }
                if y + 1 < self.height {
                    visit(c + w);
                }
            }
        }
        (label, sizes)
    }

    /// The cell of region `id` nearest to `p`; `off_road` is how much
    /// further away a road may be and still be preferred.
    fn nearest_in(&self, label: &[u32], id: u32, p: Vec2, off_road: f32) -> Option<Vec2> {
        let mut best: Option<(f32, Vec2)> = None;
        for (i, l) in label.iter().take(self.cells()).enumerate() {
            if *l != id {
                continue;
            }
            let c = self.spot(i);
            let road = self.cost[i] <= self.road_cost;
            let d = c.distance(p) + if road { 0.0 } else { off_road };
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, c));
            }
        }
        best.map(|b| b.1)
    }

    /// The spot nearest to `p` that is connected to most of the map.
    pub fn near_road(&self, p: Vec2) -> Vec2 {
        let (label, sizes) = self.regions();
        (1..sizes.len())
            .max_by_key(|&i| sizes[i])
            .and_then(|main| self.nearest_in(label, main as u32, p, 0.0))
            .unwrap_or(p)
    }

    /// A real part of the map (an island) has this many cells; less is just
    /// a yard.
    fn yard(&self) -> usize {
        (5_000_000.0 / (self.cell * self.cell)) as usize
    }

    /// The part of the map `p` is in, or the biggest one if that is only a
    /// yard.
    fn part_of(&self, p: Vec2) -> Option<u32> {
        let (label, sizes) = self.regions();
        let main = (1..sizes.len()).max_by_key(|&i| sizes[i])? as u32;
        let p = Some(p).filter(|p| self.is_free(*p));
        let own = p.and_then(|p| Some(label[self.node(p, None)?]));
        Some(
            own.filter(|&l| sizes[l as usize] > self.yard())
                .unwrap_or(main),
        )
    }

    /// The spot nearest to `to` that one can get to from `from`.
    pub fn nearest_to(&self, from: Vec2, to: Vec2) -> Option<Vec2> {
        let part = self.part_of(from)?;
        self.nearest_in(&self.regions().0, part, to, 0.0)
    }

    /// The spot nearest to `p` in a part of the map that has a road to its
    /// edge: from where one gets there from outside.
    pub fn near_way_in(&self, p: Vec2) -> Vec2 {
        /// Another part has to be this much closer than the biggest one.
        const CLOSER: f32 = 400.0;
        let main = self.near_road(p);
        let (label, sizes) = self.regions();
        let mut open = vec![false; sizes.len()];
        for (i, l) in label.iter().take(self.cells()).enumerate() {
            let road = self.cost[i] != BLOCKED && self.cost[i] <= self.road_cost;
            open[*l as usize] |= road && self.to_border(self.spot(i)) < 450.0;
        }
        (1..sizes.len())
            .filter(|&i| open[i] && sizes[i] > self.yard())
            .filter_map(|i| self.nearest_in(label, i as u32, p, 0.0))
            .filter(|c| c.distance(p) + CLOSER < main.distance(p))
            .min_by(|a, b| a.distance(p).total_cmp(&b.distance(p)))
            .unwrap_or(main)
    }

    /// The nearest cell that `good` accepts and one can get to from `p`.
    pub fn nearest_where(&self, p: Vec2, good: impl Fn(Vec2) -> bool) -> Option<Vec2> {
        let (label, _) = self.regions();
        let part = self.part_of(p)?;
        let mut best: Option<(f32, Vec2)> = None;
        let upper = label.iter().take(self.cells()).enumerate();
        for (i, _) in upper.filter(|(_, l)| **l == part) {
            let c = self.spot(i);
            let d = c.distance_squared(p);
            if best.is_none_or(|b| d < b.0) && good(c) {
                best = Some((d, c));
            }
        }
        best.map(|b| b.1)
    }

    /// Path from `from` to `to`, straightened. If the two are not connected
    /// the path still leads as close as one can get: out of a closed yard or
    /// a garage onto the road first, and to the nearest spot that can be
    /// reached when the target is fenced in (a garden behind a house).
    pub fn find_path(&self, from: Vec2, to: Vec2) -> Option<Vec<Vec2>> {
        self.find_path_at(from, None, to)
    }

    /// The same for somebody at height `z`, who may be below a bridge.
    pub fn find_path_at(&self, from: Vec2, z: Option<f32>, to: Vec2) -> Option<Vec<Vec2>> {
        let (label, sizes) = self.regions();
        let id_at = |p: Vec2, z: Option<f32>| {
            if let Some(n) = self.node(p, z).filter(|n| *n >= self.cells()) {
                return Some(label[n]);
            }
            let p = if self.is_free(p) {
                p
            } else {
                self.nearest_free(p)?
            };
            let (x, y) = self.cell_of(p)?;
            Some(label[y * self.width + x])
        };
        let main = (1..sizes.len()).max_by_key(|&i| sizes[i])? as u32;
        let here = id_at(from, z)?;
        if id_at(to, None)? == here {
            return self.connected_at(from, z, to);
        }
        // a real part of the map (an island), not just a yard?
        let yard = self.yard();
        if here == main || sizes[here as usize] > yard {
            let goal = self.nearest_in(label, here, to, 0.0)?;
            return self.connected_at(from, z, goal);
        }
        let mut part = main;
        let mut exit = self.nearest_in(label, main, from, 400.0)?;
        // not from an oil rig into the sea
        const FAR: f32 = 1500.0;
        const STEEP: f32 = 200.0;
        let height = |p: Vec2| {
            let cell = self.cell_of(p).map(|c| c.1 * self.width + c.0);
            cell.and_then(|i| self.ground.get(i)).map_or(0.0, |z| *z)
        };
        let good = |e: Vec2| e.distance(from) < FAR && (height(e) - height(from)).abs() < STEEP;
        if !good(exit) {
            let other = (1..sizes.len() as u32)
                .filter(|&i| i != main && sizes[i as usize] > yard)
                .filter_map(|i| Some((i, self.nearest_in(label, i, from, 400.0)?)))
                .filter(|(_, e)| good(*e))
                .min_by(|a, b| a.1.distance(from).total_cmp(&b.1.distance(from)));
            match other {
                Some(o) => (part, exit) = o,
                None if (height(exit) - height(from)).abs() >= STEEP => {
                    let goal = self.nearest_in(label, here, to, 0.0)?;
                    return self.connected_at(from, z, goal);
                }
                None => {}
            }
        }
        let goal = self.nearest_in(label, part, to, 0.0)?;
        let mut path = vec![from];
        path.extend(self.connected_path(exit, goal)?);
        Some(path)
    }

    /// Shortest path over free cells. The ends move to the nearest free
    /// spot if they are blocked.
    pub fn connected_path(&self, from: Vec2, to: Vec2) -> Option<Vec<Vec2>> {
        self.connected_at(from, None, to)
    }

    fn connected_at(&self, from: Vec2, z: Option<f32>, to: Vec2) -> Option<Vec<Vec2>> {
        let all = self.cells();
        let low = self.node(from, z).filter(|n| *n >= all);
        let start = if low.is_some() || self.is_free(from) {
            from
        } else {
            self.nearest_free(from)?
        };
        let goal = if self.is_free(to) {
            to
        } else {
            self.nearest_free(to)?
        };
        let (sx, sy) = self.cell_of(start)?;
        let (gx, gy) = self.cell_of(goal)?;
        let (w, h) = (self.width, self.height);
        let s = low.unwrap_or(sy * w + sx);
        let g = gy * w + gx;

        let mut dist = vec![f32::INFINITY; self.cost.len()];
        let mut came = vec![usize::MAX; self.cost.len()];
        let mut open = BinaryHeap::new();
        dist[s] = 0.0;
        let heur = |i: usize| {
            let i = i % all;
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            let (dx, dy) = ((x - gx as f32).abs(), (y - gy as f32).abs());
            // octile distance with the cheapest (road) cost
            STREET as f32 * (dx.max(dy) + 0.414 * dx.min(dy))
        };
        open.push(Node { f: heur(s), idx: s });
        const DIRS: [(i32, i32, f32); 8] = [
            (1, 0, 1.0),
            (-1, 0, 1.0),
            (0, 1, 1.0),
            (0, -1, 1.0),
            (1, 1, 1.414),
            (1, -1, 1.414),
            (-1, 1, 1.414),
            (-1, -1, 1.414),
        ];
        while let Some(Node { idx, .. }) = open.pop() {
            if idx == g {
                break;
            }
            let (x, y) = ((idx % all % w) as i32, (idx % all / w) as i32);
            for (dx, dy, len) in DIRS {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                    continue;
                }
                let Some(n) = self.step(idx, ny as usize * w + nx as usize) else {
                    continue;
                };
                let c = self.cost[n];
                // no cutting corners past blocked cells
                if dx != 0 && dy != 0 {
                    let a = y as usize * w + nx as usize;
                    let b = ny as usize * w + x as usize;
                    if self.step(idx, a).is_none() || self.step(idx, b).is_none() {
                        continue;
                    }
                }
                let nd = dist[idx] + len * c as f32;
                if nd < dist[n] {
                    dist[n] = nd;
                    came[n] = idx;
                    open.push(Node {
                        f: nd + heur(n),
                        idx: n,
                    });
                }
            }
        }
        if came[g] == usize::MAX && g != s {
            return None;
        }
        let mut cells = vec![g];
        let mut cur = g;
        while cur != s {
            cur = came[cur];
            cells.push(cur);
        }
        cells.reverse();
        let mut raw: Vec<Vec2> = cells.iter().map(|&i| self.spot(i)).collect();
        raw[0] = start;
        *raw.last_mut().unwrap() = goal;

        // string pulling: skip points while the straight line stays free
        // (and on ground no worse than the path it replaces)
        let costs: Vec<u8> = cells.iter().map(|&i| self.cost[i]).collect();
        let mut path = vec![raw[0]];
        let mut i = 0;
        while i < raw.len() - 1 {
            let mut j = raw.len() - 1;
            while j > i + 1 {
                let worst = costs[i..=j].iter().copied().max().unwrap_or(u8::MAX);
                let straight = if self.cost.len() == all {
                    self.line_within(raw[i], raw[j], worst)
                } else {
                    self.line_from(cells[i], cells[j], raw[i], raw[j], worst)
                };
                if straight {
                    break;
                }
                j -= 1;
            }
            path.push(raw[j]);
            i = j;
        }
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_grid(w: usize, h: usize) -> NavGrid {
        let mut g = NavGrid::from_cost(Vec2::ZERO, 100.0, w, h, vec![10; w * h]);
        for y in 0..h {
            for x in 0..w {
                if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                    g.cost[y * w + x] = BLOCKED;
                }
            }
        }
        g
    }

    #[test]
    fn straight_path_when_open() {
        let g = open_grid(20, 20);
        let p = g
            .find_path(Vec2::new(250.0, 250.0), Vec2::new(1650.0, 1650.0))
            .unwrap();
        assert_eq!(p.len(), 2);
    }

    #[test]
    fn goes_around_wall() {
        let mut g = open_grid(20, 20);
        // wall across x = 10 except a gap near the top
        for y in 0..17 {
            g.cost[y * 20 + 10] = BLOCKED;
        }
        let p = g
            .find_path(Vec2::new(250.0, 250.0), Vec2::new(1650.0, 250.0))
            .unwrap();
        assert!(p.len() > 2);
        for w in p.windows(2) {
            assert!(g.line_free(w[0], w[1]));
        }
        assert!(p.iter().any(|q| q.y > 1650.0));
    }

    #[test]
    fn a_wall_that_is_taken_away_leaves_a_way_through() {
        let mut g = open_grid(20, 20);
        let wall = Footprint {
            center: Vec2::new(1050.0, 1000.0),
            axis_x: Vec2::X,
            axis_y: Vec2::Y,
            half: Vec2::new(40.0, 1000.0),
            span: FULL_HEIGHT,
            ground: 0.0,
        };
        let (a, b) = (Vec2::new(250.0, 250.0), Vec2::new(1650.0, 250.0));
        g.put(&[wall]);
        // twice: something else stands there too
        g.put(&[wall]);
        assert!(g.connected_path(a, b).is_none());
        g.take(&[wall]);
        assert!(g.connected_path(a, b).is_none());
        g.take(&[wall]);
        assert_eq!(g.connected_path(a, b).unwrap().len(), 2);
        // the border stays closed
        assert!(!g.is_free(Vec2::new(1050.0, 50.0)));
    }

    #[test]
    fn flood_fill_stops_at_walls() {
        let mut g = open_grid(20, 20);
        for y in 0..20 {
            g.cost[y * 20 + 10] = BLOCKED;
        }
        let r = g.reachable(Vec2::new(250.0, 250.0));
        assert!(r[5 * 20 + 5]);
        assert!(!r[5 * 20 + 15]);
    }

    /// A fenced yard of 3 x 3 cells in a big field.
    fn grid_with_yard() -> NavGrid {
        let mut g = open_grid(60, 60);
        for i in 5..10 {
            for (x, y) in [(i, 5), (i, 9), (5, i), (9, i)] {
                g.cost[y * 60 + x] = BLOCKED;
            }
        }
        g
    }

    #[test]
    fn drives_as_close_as_possible_to_a_fenced_target() {
        let g = grid_with_yard();
        let p = g
            .find_path(Vec2::new(4050.0, 4050.0), Vec2::new(750.0, 750.0))
            .unwrap();
        assert!(p.last().unwrap().distance(Vec2::new(750.0, 750.0)) < 500.0);
    }

    #[test]
    fn gets_out_of_a_closed_yard() {
        let g = grid_with_yard();
        let to = Vec2::new(4050.0, 4050.0);
        let p = g.find_path(Vec2::new(750.0, 750.0), to).unwrap();
        assert_eq!(p[0], Vec2::new(750.0, 750.0));
        assert_eq!(*p.last().unwrap(), to);
    }

    #[test]
    fn blocked_goal_moves_to_nearest_free() {
        let mut g = open_grid(20, 20);
        g.cost[5 * 20 + 5] = BLOCKED;
        let p = g
            .find_path(Vec2::new(250.0, 250.0), Vec2::new(550.0, 550.0))
            .unwrap();
        assert!(g.is_free(*p.last().unwrap()));
    }

    #[test]
    fn footprint_rotation() {
        let t = Mat4::from_translation(Vec3::new(1000.0, 0.0, 0.0))
            * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let f = Footprint::from_bounds([-200.0, -50.0, 0.0, 200.0, 50.0, 100.0], &t);
        assert!(f.contains(Vec2::new(1000.0, 190.0), 0.0));
        assert!(!f.contains(Vec2::new(1190.0, 0.0), 0.0));
    }
}
