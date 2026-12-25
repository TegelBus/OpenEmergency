//! Houses that can be entered (`Prototypes/OpenHouses`): where the door is
//! and where one can walk inside. The floor model says where there is
//! ground, the walls and the furniture what is in the way.

use glam::{Mat4, Vec2, Vec3};

use crate::nav::{Footprint, NavGrid, BLOCKED};
use crate::ModelAsset;

/// Doors further above the street than this can only be reached by ladder.
const STEP: f32 = 170.0;
const CELL: f32 = 20.0;
/// Half the width of a person, as far as walls are concerned.
const SHOULDERS: f32 = 14.0;

/// When an instance of a house is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Show {
    #[default]
    Always,
    /// Only while nobody of the player's is inside house number …
    Closed(usize),
    /// Only while somebody is.
    Open(usize),
}

#[derive(Debug, Clone)]
pub struct House {
    /// Index of the map object.
    pub object: usize,
    /// Height of the floor.
    pub floor: f32,
    /// Where one can walk inside.
    pub nav: NavGrid,
    pub footprint: Footprint,
    /// Lowest and highest point.
    pub height: [f32; 2],
    /// The entrance: in front of it, the door itself, and behind it.
    pub entrance: Option<Entrance>,
    pub doors: Vec<HouseDoor>,
    /// One has to break the door open first.
    pub locked: bool,
    /// Where a jump pad goes, if people can jump out here.
    pub jump: Option<Vec2>,
    /// Crews may go in.
    pub accessible: bool,
    /// Its walls, for those who go around it; empty once they are in the
    /// route grids.
    pub shell: Vec<Footprint>,
}

#[derive(Debug, Clone)]
pub struct HouseDoor {
    /// What scripts call it by.
    pub child: i64,
    pub entrance: bool,
    pub locked: bool,
    /// Middle of the door.
    pub center: Vec3,
    /// The way one walks through it.
    pub through: Vec2,
    /// What it blocks while it is locked.
    pub wall: Footprint,
    pub height: f32,
    /// Its models in `WorldAsset::instances`.
    pub instances: Vec<usize>,
}

impl HouseDoor {
    /// Distance along a ray to the door.
    pub fn hit(&self, origin: Vec3, dir: Vec3) -> Option<f32> {
        let n = self.through.extend(0.0);
        let along = dir.dot(n);
        if along.abs() < 1e-4 {
            return None;
        }
        let t = (self.center - origin).dot(n) / along;
        let p = origin + dir * t - self.center;
        let half = self.wall.half.max_element() + 15.0;
        (t > 0.0
            && p.z.abs() < self.height * 0.5 + 15.0
            && p.truncate().dot(self.through.perp()).abs() < half)
            .then_some(t)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Entrance {
    pub front: Vec2,
    pub door: Vec3,
    pub back: Vec2,
    /// Can be reached from the street, without a ladder.
    pub ground: bool,
}

impl House {
    /// Is `p` within the walls?
    pub fn contains(&self, p: Vec2) -> bool {
        self.footprint.contains(p, 5.0)
    }

    pub fn ground_entrance(&self) -> Option<Entrance> {
        self.entrance.filter(|e| e.ground)
    }

    /// Distance along a ray to the box around the house.
    pub fn hit(&self, origin: Vec3, dir: Vec3) -> Option<f32> {
        let f = &self.footprint;
        let o = origin.truncate() - f.center;
        let d = dir.truncate();
        let slabs = [
            (o.dot(f.axis_x), d.dot(f.axis_x), -f.half.x, f.half.x),
            (o.dot(f.axis_y), d.dot(f.axis_y), -f.half.y, f.half.y),
            (origin.z, dir.z, self.height[0], self.height[1]),
        ];
        let (mut near, mut far) = (0.0f32, f32::MAX);
        for (o, d, lo, hi) in slabs {
            if d.abs() < 1e-6 {
                if o < lo || o > hi {
                    return None;
                }
                continue;
            }
            let (a, b) = ((lo - o) / d, (hi - o) / d);
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
        (near <= far).then_some(near)
    }

    /// Where a ray meets the floor inside.
    pub fn floor_hit(&self, origin: Vec3, dir: Vec3) -> Option<Vec3> {
        if dir.z > -1e-4 {
            return None;
        }
        let p = origin + dir * ((self.floor - origin.z) / dir.z);
        self.contains(p.truncate()).then_some(p)
    }
}

/// A model of the house and its place in the world.
pub struct Placed<'a> {
    pub model: &'a ModelAsset,
    pub transform: Mat4,
}

fn triangles<'a>(p: &'a Placed) -> impl Iterator<Item = [Vec3; 3]> + 'a {
    p.model.surfaces.iter().flat_map(move |s| {
        s.indices.as_chunks::<3>().0.iter().map(move |t| {
            [0, 1, 2].map(|i| {
                let v = &s.vertices[t[i] as usize];
                p.transform.transform_point3(Vec3::new(v[0], v[1], v[2]))
            })
        })
    })
}

/// Where the triangle crosses height `z`.
fn slice(t: &[Vec3; 3], z: f32) -> Option<(Vec2, Vec2)> {
    let mut out = [Vec2::ZERO; 2];
    let mut n = 0;
    for i in 0..3 {
        let (a, b) = (t[i], t[(i + 1) % 3]);
        if (a.z < z) != (b.z < z) && n < 2 {
            out[n] = a.lerp(b, (z - a.z) / (b.z - a.z)).truncate();
            n += 1;
        }
    }
    (n == 2).then_some((out[0], out[1]))
}

/// Height of the triangle above `p`, if it is above or below it.
fn height_at(t: &[Vec3; 3], p: Vec2) -> Option<f32> {
    let [a, b, c] = t.map(|v| v.truncate());
    let area = (b - a).perp_dot(c - a);
    if area.abs() < 1.0 {
        return None;
    }
    let u = (b - p).perp_dot(c - p) / area;
    let v = (c - p).perp_dot(a - p) / area;
    let w = 1.0 - u - v;
    (u >= -1e-3 && v >= -1e-3 && w >= -1e-3).then_some(u * t[0].z + v * t[1].z + w * t[2].z)
}

/// The level with the most ground between `lo` and `hi`.
fn floor_level(floor: &Placed, lo: f32, hi: f32) -> Option<f32> {
    let mut levels: Vec<(f32, f32)> = Vec::new();
    for t in triangles(floor) {
        let n = (t[1] - t[0]).cross(t[2] - t[0]) * 0.5;
        let z = (t[0].z + t[1].z + t[2].z) / 3.0;
        if n.z.abs() < 0.9 * n.length() || z < lo || z > hi {
            continue;
        }
        match levels.iter_mut().find(|l| (l.0 - z).abs() < 6.0) {
            Some(l) => l.1 += n.z.abs(),
            None => levels.push((z, n.z.abs())),
        }
    }
    levels
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|l| l.0)
}

/// What a model blocks `height` above its foot, as thin strips.
pub fn outline(p: &Placed, height: f32) -> Vec<Footprint> {
    let (lo, hi) = world_bounds(p);
    let z = lo.z + height.min((hi.z - lo.z) * 0.5);
    triangles(p)
        .filter_map(|t| slice(&t, z))
        .filter(|(a, b)| a.distance_squared(*b) > 1.0)
        .map(|(a, b)| {
            let along = (b - a).normalize();
            Footprint {
                center: (a + b) * 0.5,
                axis_x: along,
                axis_y: along.perp(),
                half: Vec2::new(a.distance(b) * 0.5, 2.0),
                span: crate::nav::FULL_HEIGHT,
                ground: 0.0,
            }
        })
        .collect()
}

/// The upper side of a bridge, by cell of the map's [`oe_formats::e4m::DECK_CELL`].
pub fn deck(bridge: &Placed) -> std::collections::HashMap<(i32, i32), f32> {
    let cell = oe_formats::e4m::DECK_CELL;
    let mut out = std::collections::HashMap::new();
    for t in triangles(bridge) {
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        if n.z.abs() < 0.8 * n.length() {
            continue;
        }
        let a = (t[0].min(t[1]).min(t[2]) / cell).floor();
        let b = (t[0].max(t[1]).max(t[2]) / cell).ceil();
        for y in a.y as i32..=b.y as i32 {
            for x in a.x as i32..=b.x as i32 {
                let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * cell;
                if let Some(z) = height_at(&t, p) {
                    let e = out.entry((x, y)).or_insert(z);
                    *e = e.max(z);
                }
            }
        }
    }
    out
}

/// Bounds of a placed model in the world.
fn world_bounds(p: &Placed) -> (Vec3, Vec3) {
    let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
    let b = p.model.bounds;
    for i in 0..8 {
        let c = Vec3::new(b[(i & 1) * 3], b[1 + (i >> 1 & 1) * 3], b[2 + (i >> 2) * 3]);
        let w = p.transform.transform_point3(c);
        lo = lo.min(w);
        hi = hi.max(w);
    }
    (lo, hi)
}

/// Work out a house from its models. `street` gives the height of the
/// ground outside.
pub fn build(
    object: usize,
    floor: &Placed,
    walls: &[Placed],
    furniture: &[Placed],
    door: Option<&Placed>,
    street: impl Fn(Vec2) -> f32,
) -> Option<House> {
    let footprint = Footprint::from_bounds(floor.model.bounds, &floor.transform);
    let (mut lo, mut hi) = world_bounds(floor);
    for w in walls {
        let (a, b) = world_bounds(w);
        lo = lo.min(a);
        hi = hi.max(b);
    }
    let sill = door.map(|d| world_bounds(d).0.z);
    let level = match sill {
        Some(z) => floor_level(floor, z - 130.0, z + 35.0),
        None => None,
    }
    .or_else(|| floor_level(floor, f32::MIN, f32::MAX));
    // one closed block with a door: inside it is just somewhere to be
    let block = walls.is_empty();
    let level = match (block, door) {
        (true, Some(d)) => {
            let at = d.transform.transform_point3(Vec3::from(d.model.center()));
            street(at.truncate()).max(world_bounds(d).0.z.min(at.z))
        }
        _ => level?,
    };

    // the ground inside
    let origin = lo.truncate() - CELL;
    let size = ((hi - lo).truncate() + 2.0 * CELL) / CELL;
    let (w, h) = (size.x.ceil() as usize + 1, size.y.ceil() as usize + 1);
    if w * h > 400_000 {
        return None;
    }
    let mut cost = vec![BLOCKED; w * h];
    let center = |x: usize, y: usize| origin + Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * CELL;
    let cells = |a: Vec2, b: Vec2, r: f32| {
        let c = |v: f32, max: usize| (v / CELL).floor().clamp(0.0, max as f32 - 1.0) as usize;
        let (a, b) = (a.min(b) - r - origin, a.max(b) + r - origin);
        (c(a.x, w)..=c(b.x, w), c(a.y, h)..=c(b.y, h))
    };
    if block {
        for (i, c) in cost.iter_mut().enumerate() {
            if footprint.contains(center(i % w, i / w), -SHOULDERS) {
                *c = 10;
            }
        }
    }
    for t in triangles(floor).filter(|_| !block) {
        if t.iter().all(|v| (v.z - level).abs() > 40.0) {
            continue;
        }
        let a = t[0].min(t[1]).min(t[2]).truncate();
        let b = t[0].max(t[1]).max(t[2]).truncate();
        let (xs, ys) = cells(a, b, 0.0);
        for y in ys {
            for x in xs.clone() {
                if height_at(&t, center(x, y)).is_some_and(|z| (z - level).abs() < 30.0) {
                    cost[y * w + x] = 10;
                }
            }
        }
    }
    // what is in the way, cut at knee and at chest height
    for (group, heights) in [(walls, [60.0, 110.0]), (furniture, [30.0, 80.0])] {
        for t in group.iter().flat_map(triangles) {
            for z in heights {
                let Some((a, b)) = slice(&t, level + z) else {
                    continue;
                };
                let (xs, ys) = cells(a, b, SHOULDERS);
                for y in ys {
                    for x in xs.clone() {
                        let p = center(x, y);
                        let k = ((p - a).dot(b - a) / (b - a).length_squared().max(1e-3))
                            .clamp(0.0, 1.0);
                        if p.distance(a.lerp(b, k)) < SHOULDERS {
                            cost[y * w + x] = BLOCKED;
                        }
                    }
                }
            }
        }
    }
    let nav = NavGrid::from_cost(origin, CELL, w, h, cost);
    let shell = walls.iter().flat_map(|w| outline(w, 60.0)).collect();

    let entrance = door.map(|d| {
        let b = d.model.bounds;
        let mid = d.transform.transform_point3(Vec3::from(d.model.center()));
        // the door is thin in the direction one walks through it
        let thin = if b[3] - b[0] < b[4] - b[1] {
            Vec3::X
        } else {
            Vec3::Y
        };
        let mut out = d
            .transform
            .transform_vector3(thin)
            .truncate()
            .normalize_or(Vec2::X);
        let mid2 = mid.truncate();
        // outside is where the house ends first
        let leaves = |dir: Vec2| {
            (1..200)
                .find(|i| !footprint.contains(mid2 + dir * (*i as f32 * 20.0), 0.0))
                .unwrap_or(200)
        };
        if leaves(-out) < leaves(out) {
            out = -out;
        }
        let front = mid2 + out * (leaves(out) as f32 * 20.0 + 45.0).min(400.0);
        let back = nav.near_road(mid2 - out * 55.0);
        Entrance {
            front,
            door: Vec3::new(mid.x, mid.y, level),
            back,
            ground: level - street(front) < STEP,
        }
    });
    Some(House {
        object,
        floor: level,
        nav,
        footprint,
        height: [lo.z, hi.z],
        entrance,
        doors: Vec::new(),
        locked: false,
        jump: None,
        accessible: true,
        shell,
    })
}

/// What scripts need to know of a door that was placed.
pub fn door(child: i64, entrance: bool, locked: bool, d: &Placed, instance: usize) -> HouseDoor {
    let b = d.model.bounds;
    let thin = if b[3] - b[0] < b[4] - b[1] {
        Vec3::X
    } else {
        Vec3::Y
    };
    let wall = Footprint::from_bounds(b, &d.transform);
    HouseDoor {
        child,
        entrance,
        locked,
        center: d.transform.transform_point3(Vec3::from(d.model.center())),
        through: d
            .transform
            .transform_vector3(thin)
            .truncate()
            .normalize_or(Vec2::X),
        // a little wider: nobody squeezes past
        wall: Footprint {
            half: wall.half + Vec2::splat(SHOULDERS),
            ..wall
        },
        height: b[5] - b[2],
        instances: vec![instance],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_a_wall() {
        let t = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 100.0),
        ];
        let (a, b) = slice(&t, 50.0).unwrap();
        assert!((a.distance(b) - 50.0).abs() < 1e-3);
        assert!(slice(&t, 150.0).is_none());
    }

    #[test]
    fn height_inside_a_triangle_only() {
        let t = [
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::new(100.0, 0.0, 5.0),
            Vec3::new(0.0, 100.0, 5.0),
        ];
        assert_eq!(height_at(&t, Vec2::new(20.0, 20.0)), Some(5.0));
        assert_eq!(height_at(&t, Vec2::new(90.0, 90.0)), None);
    }
}
