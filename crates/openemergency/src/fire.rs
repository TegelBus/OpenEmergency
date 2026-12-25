//! Fire: the fire points (`FireChild`) of houses and objects, how they heat
//! up, catch fire, spread, burn out and get put out. Numbers come from the
//! game's `Specs/materials.xml`.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat3, Mat4, Vec3};
use oe_assets::WorldAsset;
use oe_formats::e4p::{Node, Prototype};
use oe_formats::emitter::{parse_materials, Material};
use oe_vfs::Vfs;

use crate::particles::{Effects, Emitter, Rng};
use crate::world_renderer::{ParticleBatch, Pool};

/// Map objects get ids from here on (units count up from 1).
pub const OBJECT_ID_BASE: u32 = 1_000_000;

/// So much water puts out something that smokes: one hose for ten seconds.
const SMOTHERED: f32 = 200.0;
/// How long a burned-out or put-out fire keeps smoking.
const SMOKE_TIME: f32 = 25.0;
/// Longest that cooling something lasts, seconds.
const WET_TIME: f32 = 90.0;
/// Cars burn so many seconds and then go up.
const FUSE: f32 = 90.0;
/// How long it lasts where a fire has just been put out.
const SOAKED: f32 = 45.0;

#[derive(Clone, Debug)]
pub struct FireFx {
    pub effect: String,
    pub local: Vec3,
    /// Turn around the vertical axis, so flames face out of a wall.
    pub rotation: Mat3,
}

/// Particle objects of the map further away than this are not seen.
const EFFECT_RANGE: f32 = 9000.0;

/// A fire point in a saved game.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct SavedPoint {
    pub index: usize,
    heat: f32,
    wet: f32,
    pub temp: f32,
    pub burning: bool,
    burned: f32,
    pub burned_out: bool,
}

pub struct FirePoint {
    /// Map object index.
    pub object: usize,
    /// `Name` and `ID` in the prototype.
    pub name: String,
    pub child: i32,
    pub world: Vec3,
    pub inner: f32,
    pub outer: f32,
    pub material: Material,
    pub small: Vec<FireFx>,
    pub large: Vec<FireFx>,
    /// Heat taken in; catches fire at `material.combustion`.
    pub heat: f32,
    /// Seconds the water on it keeps it from catching fire.
    wet: f32,
    /// 0..1, how fierce the fire is.
    pub temp: f32,
    pub burning: bool,
    /// Seconds burned (weighted by `temp`).
    pub burned: f32,
    pub burned_out: bool,
    /// How long it burns before it is gone or goes up, seconds.
    lasts: f32,
    /// Of a car or person of the map that goes its own way: nothing is here.
    elsewhere: bool,
    emitters: Vec<Emitter>,
    large_on: bool,
    smoke_left: f32,
}

/// See [`FirePoint::lasts`]: a gas bottle goes up at once, a car first burns
/// for a while.
fn lasting(m: &Material, vehicle: bool) -> f32 {
    match (m.explode, vehicle) {
        (true, true) => FUSE,
        (true, false) => m.burn_time,
        _ => m.burn_time.max(30.0),
    }
}

impl FirePoint {
    pub fn active(&self) -> bool {
        self.burning && !self.burned_out
    }

    /// Set it on fire, at least this fierce.
    pub fn light(&mut self, temp: f32) {
        if !self.burned_out {
            self.burning = true;
            self.heat = self.material.combustion;
            self.temp = self.temp.max(temp);
        }
    }
}

/// A map object that can burn.
pub struct FireObject {
    pub index: usize,
    pub prototype: String,
    pub center: Vec3,
    pub radius: f32,
    pub house: bool,
    pub vehicle: bool,
    pub points: Vec<usize>,
    /// Was burning at the last look.
    burns: bool,
}

/// A particle object of the map: smoke, sparks, a fountain.
pub struct MapEffect {
    pub id: u32,
    pub effect: String,
    pub at: Vec3,
    turn: Mat3,
    pub on: bool,
    pub hidden: bool,
    pub strength: f32,
    emitter: Option<Emitter>,
}

impl FireObject {
    pub fn id(&self) -> u32 {
        OBJECT_ID_BASE + self.index as u32
    }
}

pub struct Fires {
    pub points: Vec<FirePoint>,
    pub objects: Vec<FireObject>,
    by_index: HashMap<usize, usize>,
    materials: HashMap<String, Material>,
    pub effects: Effects,
    rng: Rng,
    /// Water/foam from units that are putting out a fire, by unit id.
    sprays: HashMap<u32, Emitter>,
    /// Effects that run on their own (explosions).
    loose: Vec<Emitter>,
    tick: f32,
    pub map_effects: Vec<MapEffect>,
    /// Light that falls off to all sides.
    round: Arc<oe_assets::Texture>,
    /// Smoke scripts ask for, by actor id.
    smoking: HashMap<i64, Emitter>,
    smoke_wanted: HashMap<i64, Vec3>,
    /// The water on what smokes so far.
    soaked: HashMap<i64, f32>,
    /// Map objects that caught fire, for the mission script.
    pub started: Vec<u32>,
    /// Let the mission script decide about explosions; what is about to
    /// explode (point numbers) is in `ready`.
    pub ask: bool,
    pub ready: Vec<usize>,
    /// What went up by itself: where, and how far that reaches.
    pub bangs: Vec<(Vec3, f32)>,
}

fn fire_children(node: &Node, out: &mut Vec<Node>) {
    let Some(children) = node.child("Children") else {
        return;
    };
    for c in &children.children {
        if c.name.eq_ignore_ascii_case("FireChild") {
            out.push(c.clone());
        }
    }
}

fn v3(n: &Node, x: &str, y: &str, z: &str) -> Vec3 {
    Vec3::new(
        n.attr_f32(x).unwrap_or(0.0),
        n.attr_f32(y).unwrap_or(0.0),
        n.attr_f32(z).unwrap_or(0.0),
    )
}

fn effects_of(node: &Node, kind: &str) -> Vec<FireFx> {
    node.children
        .iter()
        .filter(|c| c.name.eq_ignore_ascii_case(kind))
        .filter_map(|c| {
            Some(FireFx {
                effect: c.attr_str("Effect")?.to_string(),
                local: v3(c, "PosX", "PosY", "PosZ"),
                rotation: Mat3::from_rotation_z(c.attr_f32("RotX").unwrap_or(0.0).to_radians()),
            })
        })
        .collect()
}

/// The part of a prototype the fire system needs.
struct ProtoFire {
    material: Option<String>,
    children: Vec<Node>,
    parts: Vec<(String, Mat4)>,
    vehicle: bool,
    /// The effect, for particle objects.
    effect: Option<String>,
}

/// A round spot of light, brightest in the middle.
fn round_light() -> Arc<oe_assets::Texture> {
    let n = 64;
    let mut rgba = Vec::with_capacity(n * n * 4);
    for i in 0..n * n {
        let at = |k: usize| (k as f32 + 0.5) / n as f32 * 2.0 - 1.0;
        let far = at(i % n).hypot(at(i / n)).min(1.0);
        let v = ((1.0 - far * far).powi(2) * 255.0) as u8;
        rgba.extend([v, v, v, 255]);
    }
    Arc::new(oe_assets::Texture {
        width: n as u32,
        height: n as u32,
        rgba,
        has_alpha: false,
    })
}

/// One of `all`. When `spread`, first a part of the map is drawn and then
/// something in there: else a wood of a thousand trees has every event.
fn pick_spread(
    all: &[(u32, glam::Vec2)],
    spread: bool,
    mut dice: impl FnMut() -> u32,
) -> Option<(u32, glam::Vec2)> {
    const PART: f32 = 2000.0;
    let part = |c: &(u32, glam::Vec2)| {
        let p = (c.1 / PART).floor();
        (p.x as i32, p.y as i32)
    };
    let mut any = |n: usize| dice() as usize % n.max(1);
    if !spread {
        return all.get(any(all.len())).copied();
    }
    let parts: Vec<_> = all
        .iter()
        .map(part)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let here = parts.get(any(parts.len()))?;
    let there: Vec<_> = all.iter().filter(|c| part(c) == *here).collect();
    there.get(any(there.len())).map(|c| **c)
}

impl Fires {
    /// No map loaded: nothing can burn.
    pub fn empty() -> Fires {
        Fires {
            points: Vec::new(),
            objects: Vec::new(),
            by_index: HashMap::new(),
            materials: HashMap::new(),
            effects: Effects::default(),
            rng: Rng::new(1),
            sprays: HashMap::new(),
            loose: Vec::new(),
            tick: 0.0,
            map_effects: Vec::new(),
            round: round_light(),
            smoking: HashMap::new(),
            smoke_wanted: HashMap::new(),
            soaked: HashMap::new(),
            started: Vec::new(),
            ask: false,
            ready: Vec::new(),
            bangs: Vec::new(),
        }
    }

    pub fn new(vfs: &Vfs, world: &WorldAsset) -> Fires {
        let materials = vfs
            .read("Specs/materials.xml")
            .map(|d| parse_materials(&d))
            .unwrap_or_default();
        let mut fires = Fires {
            points: Vec::new(),
            objects: Vec::new(),
            by_index: HashMap::new(),
            materials,
            effects: Effects::default(),
            rng: Rng::from_clock(),
            sprays: HashMap::new(),
            loose: Vec::new(),
            tick: 0.0,
            map_effects: Vec::new(),
            round: round_light(),
            smoking: HashMap::new(),
            smoke_wanted: HashMap::new(),
            soaked: HashMap::new(),
            started: Vec::new(),
            ask: false,
            ready: Vec::new(),
            bangs: Vec::new(),
        };
        if fires.materials.is_empty() {
            return fires;
        }
        let mut cache: HashMap<String, Option<Arc<ProtoFire>>> = HashMap::new();
        let mut load = |path: &str| -> Option<Arc<ProtoFire>> {
            let key = oe_vfs::normalize(path);
            if let Some(p) = cache.get(&key) {
                return p.clone();
            }
            let p = vfs
                .read(path)
                .ok()
                .and_then(|d| Prototype::parse(&d).ok())
                .map(|p| {
                    let mut children = Vec::new();
                    fire_children(&p.root, &mut children);
                    let parts = p
                        .parts()
                        .into_iter()
                        .map(|part| {
                            let rot = oe_assets::world::rotation_from_rows(&part.rotation);
                            (
                                part.prototype,
                                Mat4::from_translation(Vec3::from(part.position))
                                    * Mat4::from_mat3(rot),
                            )
                        })
                        .collect();
                    Arc::new(ProtoFire {
                        material: p.root.attr_str("Material").map(str::to_lowercase),
                        children,
                        parts,
                        vehicle: path.to_lowercase().contains("vehicles/"),
                        effect: p
                            .root
                            .attr_i32("isparticle")
                            .filter(|i| *i != 0)
                            .and_then(|_| p.root.attr_str("ModelName"))
                            .map(str::to_string),
                    })
                });
            cache.insert(key, p.clone());
            p
        };
        for (index, obj) in world.map.objects.iter().enumerate() {
            let elsewhere = oe_assets::world::is_actor(obj);
            let transform = Mat4::from_translation(Vec3::from(obj.position))
                * Mat4::from_mat3(oe_assets::world::rotation_from_rows(&obj.rotation));
            let Some(proto) = load(&obj.prototype) else {
                continue;
            };
            if let Some(e) = &proto.effect {
                fires.map_effects.push(MapEffect {
                    id: OBJECT_ID_BASE + index as u32,
                    effect: e.clone(),
                    at: Vec3::from(obj.position),
                    turn: Mat3::from_mat4(transform),
                    on: true,
                    hidden: false,
                    strength: 1.0,
                    emitter: None,
                });
                continue;
            }
            let mut found: Vec<(Node, Mat4)> = proto
                .children
                .iter()
                .map(|c| (c.clone(), transform))
                .collect();
            for (part, local) in &proto.parts {
                if let Some(pp) = load(part) {
                    for c in &pp.children {
                        found.push((c.clone(), transform * *local));
                    }
                }
            }
            let lower = obj.prototype.to_lowercase();
            let house = lower.contains("houses/");
            let mut points = Vec::new();
            for (node, t) in found {
                let Some(material) = node
                    .attr_str("Material")
                    .and_then(|m| fires.materials.get(&m.to_lowercase()))
                    .cloned()
                else {
                    continue;
                };
                let local = v3(&node, "PosX", "PosY", "PosZ");
                let small = effects_of(&node, "SmallFire")
                    .into_iter()
                    .map(|mut f| {
                        f.local = t.transform_point3(f.local);
                        f.rotation = Mat3::from_mat4(t) * f.rotation;
                        f
                    })
                    .collect();
                let large = effects_of(&node, "LargeFire")
                    .into_iter()
                    .map(|mut f| {
                        f.local = t.transform_point3(f.local);
                        f.rotation = Mat3::from_mat4(t) * f.rotation;
                        f
                    })
                    .collect();
                points.push(FirePoint {
                    object: index,
                    name: node.attr_str("Name").unwrap_or_default().to_string(),
                    child: node.attr_i32("ID").unwrap_or(-1),
                    world: t.transform_point3(local),
                    lasts: lasting(&material, proto.vehicle),
                    inner: node.attr_f32("InnerRadius").unwrap_or(150.0),
                    outer: node.attr_f32("OuterRadius").unwrap_or(400.0),
                    material,
                    small,
                    large,
                    heat: 0.0,
                    temp: 0.0,
                    burning: false,
                    burned: 0.0,
                    burned_out: false,
                    emitters: Vec::new(),
                    large_on: false,
                    smoke_left: 0.0,
                    wet: 0.0,
                    elsewhere,
                });
            }
            // a vehicle without fire points burns as a whole
            if points.is_empty() && proto.vehicle {
                if let Some(material) = proto
                    .material
                    .as_ref()
                    .and_then(|m| fires.materials.get(m))
                    .cloned()
                {
                    let c = transform.transform_point3(Vec3::new(0.0, 0.0, 60.0));
                    let fx = FireFx {
                        effect: "carburns01".into(),
                        local: c,
                        rotation: Mat3::from_mat4(transform),
                    };
                    points.push(FirePoint {
                        object: index,
                        name: String::new(),
                        child: -1,
                        world: c,
                        lasts: lasting(&material, true),
                        inner: 200.0,
                        outer: 500.0,
                        material,
                        small: vec![fx.clone()],
                        large: vec![fx],
                        heat: 0.0,
                        temp: 0.0,
                        burning: false,
                        burned: 0.0,
                        burned_out: false,
                        emitters: Vec::new(),
                        large_on: false,
                        smoke_left: 0.0,
                        wet: 0.0,
                        elsewhere,
                    });
                }
            }
            if points.is_empty() {
                continue;
            }
            let first = fires.points.len();
            fires.points.extend(points);
            let ids: Vec<usize> = (first..fires.points.len()).collect();
            let center = ids
                .iter()
                .map(|&i| fires.points[i].world)
                .fold(Vec3::ZERO, |a, b| a + b)
                / ids.len() as f32;
            let radius = ids
                .iter()
                .map(|&i| {
                    let p = &fires.points[i];
                    p.world.distance(center) + p.inner * 0.5
                })
                .fold(150.0f32, f32::max);
            fires.by_index.insert(index, fires.objects.len());
            fires.objects.push(FireObject {
                index,
                prototype: obj.prototype.clone(),
                center,
                radius,
                house,
                vehicle: proto.vehicle,
                points: ids,
                burns: false,
            });
            // what the map has burning from the start
            for &i in &fires.objects[fires.objects.len() - 1].points {
                let p = &mut fires.points[i];
                if obj.burning.contains(&p.child) {
                    p.light(0.6);
                }
            }
        }
        // pools of oil and the like: numbered on behind the objects of the map
        for (n, spot) in world.map.fire_spots.iter().enumerate() {
            let Some(material) = fires.materials.get(&spot.material.to_lowercase()) else {
                continue;
            };
            let at = Vec3::from(spot.position);
            let effects = |all: &[oe_formats::e4m::SpotEffect]| {
                let made = all.iter().map(|e| FireFx {
                    effect: e.effect.clone(),
                    local: at + Vec3::from(e.offset),
                    rotation: Mat3::from_rotation_z(e.turn.to_radians()),
                });
                made.collect()
            };
            let index = world.map.objects.len() + n;
            let point = FirePoint {
                object: index,
                name: spot.name.clone(),
                child: -1,
                world: at,
                lasts: lasting(material, false),
                inner: spot.inner,
                outer: spot.outer,
                material: material.clone(),
                small: effects(&spot.small),
                large: effects(&spot.large),
                heat: 0.0,
                temp: 0.0,
                burning: false,
                burned: 0.0,
                burned_out: false,
                emitters: Vec::new(),
                large_on: false,
                smoke_left: 0.0,
                wet: 0.0,
                elsewhere: false,
            };
            fires.by_index.insert(index, fires.objects.len());
            fires.objects.push(FireObject {
                index,
                prototype: String::new(),
                center: at,
                radius: spot.inner.max(100.0),
                house: false,
                vehicle: false,
                points: vec![fires.points.len()],
                burns: false,
            });
            fires.points.push(point);
        }
        fires
    }

    pub fn object(&self, id: i64) -> Option<&FireObject> {
        if id < OBJECT_ID_BASE as i64 {
            return None;
        }
        let index = (id - OBJECT_ID_BASE as i64) as usize;
        self.by_index.get(&index).map(|&i| &self.objects[i])
    }

    pub fn is_burning(&self, id: i64) -> bool {
        self.object(id)
            .is_some_and(|o| o.points.iter().any(|&p| self.points[p].active()))
    }

    pub fn active_points(&self, id: i64) -> usize {
        self.object(id).map_or(0, |o| {
            o.points
                .iter()
                .filter(|&&p| self.points[p].active())
                .count()
        })
    }

    pub fn destroyed(&self, id: i64) -> bool {
        self.object(id)
            .is_some_and(|o| o.points.iter().all(|&p| self.points[p].burned_out))
    }

    /// Water on something that does not burn yet keeps it from catching fire.
    /// False when it is as cool as it gets.
    pub fn cool(&mut self, id: i64, energy: f32, dt: f32) -> bool {
        let mut hot = false;
        // something that smokes is hot inside
        if self.smoke_wanted.contains_key(&id) {
            let soaked = self.soaked.entry(id).or_default();
            *soaked += energy * dt;
            hot = *soaked < SMOTHERED;
            if !hot {
                self.soaked.remove(&id);
                self.smoke_wanted.remove(&id);
            }
        }
        let Some(o) = self.object(id) else {
            return hot;
        };
        for i in o.points.clone() {
            let p = &mut self.points[i];
            if !p.active() && !p.burned_out && p.wet < WET_TIME {
                p.heat = 0.0;
                p.wet = (p.wet + energy * dt).min(WET_TIME);
                hot = true;
            }
        }
        hot
    }

    /// The flames go out; what did not burn out can catch fire again.
    pub fn quench(&mut self, id: i64) {
        let Some(o) = self.object(id) else {
            return;
        };
        for i in o.points.clone() {
            let p = &mut self.points[i];
            if p.burning {
                p.burning = false;
                p.heat = 0.0;
                p.emitters.iter_mut().for_each(|e| e.stopping = true);
            }
        }
    }

    /// It is out, and can't burn any more (it is taken away).
    pub fn douse(&mut self, id: i64) {
        let Some(o) = self.object(id) else {
            return;
        };
        for i in o.points.clone() {
            let p = &mut self.points[i];
            p.burning = false;
            p.burned_out = true;
            p.smoke_left = 0.0;
            p.emitters.iter_mut().for_each(|e| e.stopping = true);
        }
    }

    /// Every fire point that is not as it was at the start.
    /// Which effects of the map are on, out of sight, and how strong.
    pub fn save_effects(&self) -> Vec<(u32, bool, bool, f32)> {
        let all = self.map_effects.iter();
        all.map(|e| (e.id, e.on, e.hidden, e.strength)).collect()
    }

    pub fn restore_effects(&mut self, saved: &[(u32, bool, bool, f32)]) {
        for (id, on, hidden, strength) in saved {
            self.map_effect(*id as i64, |e| {
                (e.on, e.hidden, e.strength) = (*on, *hidden, *strength);
            });
        }
    }

    pub fn save(&self) -> Vec<SavedPoint> {
        self.points
            .iter()
            .enumerate()
            .filter(|(_, p)| p.burning || p.burned_out || p.heat > 0.0 || p.wet > 0.0)
            .map(|(index, p)| SavedPoint {
                index,
                heat: p.heat,
                wet: p.wet,
                temp: p.temp,
                burning: p.burning,
                burned: p.burned,
                burned_out: p.burned_out,
            })
            .collect()
    }

    /// Back to the start of the map, then as saved.
    pub fn restore(&mut self, vfs: &Vfs, saved: &[SavedPoint]) {
        for p in &mut self.points {
            (p.heat, p.wet, p.temp, p.burned) = (0.0, 0.0, 0.0, 0.0);
            (p.burning, p.burned_out, p.large_on) = (false, false, false);
            p.smoke_left = 0.0;
            p.emitters.clear();
        }
        for s in saved {
            let Some(p) = self.points.get_mut(s.index) else {
                continue;
            };
            (p.heat, p.wet, p.temp, p.burned) = (s.heat, s.wet, s.temp, s.burned);
            (p.burning, p.burned_out) = (s.burning, s.burned_out);
        }
        // light the flames again
        self.update(vfs, 0.0);
    }

    /// Bring fire points in line with the host without clearing running flames.
    pub fn sync(&mut self, saved: &[SavedPoint]) {
        let mut seen = vec![false; self.points.len()];
        for s in saved {
            let Some(p) = self.points.get_mut(s.index) else {
                continue;
            };
            seen[s.index] = true;
            let was_active = p.active();
            (p.heat, p.wet, p.temp, p.burned) = (s.heat, s.wet, s.temp, s.burned);
            (p.burning, p.burned_out) = (s.burning, s.burned_out);
            if was_active && !p.active() {
                p.smoke_left = SMOKE_TIME;
                for e in &mut p.emitters {
                    e.stopping = true;
                }
            }
        }
        for (i, p) in self.points.iter_mut().enumerate() {
            if !seen[i] && (p.burning || p.burned_out || p.heat > 0.0 || p.wet > 0.0) {
                let was_active = p.active();
                (p.heat, p.wet, p.temp, p.burned) = (0.0, 0.0, 0.0, 0.0);
                (p.burning, p.burned_out) = (false, false);
                if was_active {
                    p.smoke_left = SMOKE_TIME;
                }
                for e in &mut p.emitters {
                    e.stopping = true;
                }
            }
        }
    }

    /// Nothing of it burned out: somebody was in time.
    pub fn unharmed(&self, id: i64) -> bool {
        self.object(id).is_some_and(|o| {
            let mut all = o.points.iter().map(|&p| &self.points[p]);
            all.all(|p| !p.burned_out && !p.elsewhere)
        })
    }

    pub fn any_burning(&self) -> bool {
        self.points.iter().any(|p| p.active())
    }

    /// What burns nearest to `from`, no further than `reach`.
    pub fn burning_near(&self, from: Vec3, reach: f32) -> Option<i64> {
        let all = self.objects.iter().filter_map(|o| {
            let far = |p: &&FirePoint| p.world.distance(from);
            let near = o.points.iter().map(|&p| &self.points[p]);
            let near = near.filter(|p| p.active()).map(|p| far(&p));
            Some((near.min_by(f32::total_cmp)?, o.id() as i64))
        });
        let near = all.min_by(|a, b| a.0.total_cmp(&b.0));
        near.filter(|n| n.0 < reach).map(|n| n.1)
    }

    /// The burning point of `id` nearest to `from`.
    pub fn nearest_fire(&self, id: i64, from: Vec3) -> Option<Vec3> {
        let o = self.object(id)?;
        o.points
            .iter()
            .map(|&p| &self.points[p])
            .filter(|p| p.active())
            .min_by(|a, b| {
                a.world
                    .distance_squared(from)
                    .total_cmp(&b.world.distance_squared(from))
            })
            .map(|p| p.world)
    }

    /// The burnable object under a ray, nearest first.
    pub fn pick(&self, origin: Vec3, dir: Vec3) -> Option<(f32, u32)> {
        let mut best: Option<(f32, u32)> = None;
        for o in &self.objects {
            let to = o.center - origin;
            let t = to.dot(dir);
            if t <= 0.0 {
                continue;
            }
            let d2 = to.length_squared() - t * t;
            if d2 <= o.radius * o.radius && best.is_none_or(|b| t < b.0) {
                best = Some((t, o.id()));
            }
        }
        best
    }

    /// Set the object on fire (its first point, or all with `all`).
    pub fn ignite(&mut self, id: i64, all: bool) -> bool {
        let Some(o) = self.object(id) else {
            return false;
        };
        let pts = o.points.clone();
        let mut any = false;
        for (n, p) in pts.into_iter().enumerate() {
            if n > 0 && !all {
                break;
            }
            let p = &mut self.points[p];
            if p.burned_out || p.elsewhere {
                continue;
            }
            p.burning = true;
            p.heat = p.material.combustion;
            p.temp = p.temp.max(0.15);
            any = true;
        }
        any
    }

    /// It goes up in about so many seconds.
    pub fn set_fuse(&mut self, id: i64, secs: f32) {
        let Some(o) = self.object(id) else { return };
        for p in o.points.clone() {
            self.points[p].burned = self.points[p].lasts - secs;
        }
    }

    /// How hot it is at `at`, and where that comes from.
    pub fn heat_at(&self, at: Vec3) -> Option<(f32, Vec3)> {
        // some materials burn at a million degrees
        const HOTTEST: f32 = 8000.0;
        // people are not points
        const BODY: f32 = 50.0;
        self.points
            .iter()
            .filter(|p| p.active())
            .filter_map(|p| {
                let far = (p.world.distance(at) - BODY).max(0.0);
                // full in the flames, and soon less outside them
                let core = p.inner * 0.5;
                let near = 1.0 - (far - core).max(0.0) / (p.outer - core).max(1.0);
                let heat = p.material.max_temp.min(HOTTEST) * p.temp * near * near;
                (near > 0.0).then_some((heat, p.world))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// `heatres` of a material.
    pub fn heat_resistance(&self, material: &str) -> f32 {
        // what people without one stand
        const PERSON: f32 = 290.0;
        let known = self.materials.get(material);
        known.map_or(PERSON, |m| m.heat_resistance)
    }

    /// Change the particle object with this id, if it is one.
    pub fn map_effect(&mut self, id: i64, change: impl FnOnce(&mut MapEffect)) {
        let mut all = self.map_effects.iter_mut();
        if let Some(e) = all.find(|e| e.id as i64 == id) {
            change(e);
        }
    }

    /// Smoke above an actor, or no more.
    pub fn smoke(&mut self, id: i64, at: Option<Vec3>) {
        match at {
            Some(p) => {
                self.smoke_wanted.insert(id, p);
            }
            None => {
                self.smoke_wanted.remove(&id);
            }
        }
    }

    /// Everything that smokes and where, to move that along with it.
    pub fn smoking_things(&mut self) -> impl Iterator<Item = (&i64, &mut Vec3)> {
        self.smoke_wanted.iter_mut()
    }

    pub fn smokes(&self, id: i64) -> bool {
        self.smoke_wanted.contains_key(&id)
    }

    /// The effects of the map near `eye`; those far away stand still.
    pub fn update_map_effects(&mut self, vfs: &Vfs, dt: f32, eye: Vec3) {
        for e in &mut self.map_effects {
            if e.at.truncate().distance(eye.truncate()) > EFFECT_RANGE {
                e.emitter = None;
                continue;
            }
            let wanted = e.on && !e.hidden && e.strength > 0.01;
            if wanted && e.emitter.is_none() {
                let def = self.effects.get(vfs, &e.effect);
                e.emitter = def.map(|d| Emitter::new(d, e.at, e.turn));
            }
            let Some(m) = &mut e.emitter else { continue };
            m.stopping = !wanted;
            m.position = e.at;
            m.intensity = e.strength;
            m.update(dt, &mut self.rng);
            if m.finished() {
                e.emitter = None;
            }
        }
        for (id, at) in &self.smoke_wanted {
            if !self.smoking.contains_key(id) {
                if let Some(d) = self.effects.get(vfs, "smokingobj01") {
                    self.smoking
                        .insert(*id, Emitter::new(d, *at, Mat3::IDENTITY));
                }
            }
        }
        for (id, e) in &mut self.smoking {
            let at = self.smoke_wanted.get(id);
            e.stopping = at.is_none();
            if let Some(at) = at {
                e.position = *at;
            }
            e.update(dt, &mut self.rng);
        }
        self.smoking.retain(|_, e| !e.finished());
    }

    /// What caught fire since the last look.
    fn note_new_fires(&mut self) {
        for o in &mut self.objects {
            let now = o.points.iter().any(|&p| self.points[p].active());
            if now && !o.burns {
                self.started.push(o.id());
            }
            o.burns = now;
        }
    }

    /// Everything about `id` that can burn goes up at once.
    pub fn explode_object(&mut self, vfs: &Vfs, id: i64) -> bool {
        let points = self.object(id).map(|o| o.points.clone());
        let Some(points) = points.filter(|p| !p.is_empty()) else {
            return false;
        };
        for &p in &points {
            self.points[p].burned_out = true;
            self.points[p].burning = false;
        }
        self.explode(vfs, points[0]);
        true
    }

    /// The bang, and what it sets on fire.
    fn explode(&mut self, vfs: &Vfs, i: usize) {
        let (at, radius, force) = {
            let p = &self.points[i];
            (
                p.world,
                p.material.force_radius.max(100.0),
                p.material.force,
            )
        };
        self.effect(vfs, "explosioncar01", at);
        self.shock(at, radius, force);
    }

    /// Something without fire points of its own explodes; how far that
    /// reaches.
    pub fn explode_at(&mut self, vfs: &Vfs, at: Vec3, material: &str) -> f32 {
        // like a car of the game
        const CAR: (f32, f32) = (700.0, 3500.0);
        let known = self.materials.get(material).filter(|m| m.explode);
        let (radius, force) = known.map_or(CAR, |m| (m.force_radius.max(100.0), m.force));
        self.effect(vfs, "explosioncar01", at);
        self.shock(at, radius, force);
        radius
    }

    fn shock(&mut self, at: Vec3, radius: f32, force: f32) {
        for q in &mut self.points {
            if q.burned_out || q.burning || q.elsewhere {
                continue;
            }
            if q.world.distance(at) < radius {
                q.heat += force * 50.0;
                if q.heat >= q.material.combustion {
                    q.burning = true;
                    q.temp = 0.3;
                }
            }
        }
    }

    /// The script says whether point `i` may explode.
    pub fn decide(&mut self, vfs: &Vfs, i: usize, go: bool) {
        let p = &mut self.points[i];
        if go {
            p.burned_out = true;
            p.burning = false;
            p.smoke_left = SMOKE_TIME * 2.0;
            for e in &mut p.emitters {
                e.stopping = true;
            }
            self.explode(vfs, i);
        } else {
            // it goes on burning and tries again
            p.burned -= 2.0;
        }
    }

    /// Which object does fire point `i` belong to?
    pub fn owner(&self, i: usize) -> Option<u32> {
        self.points.get(i).map(|p| OBJECT_ID_BASE + p.object as u32)
    }

    /// It did not catch fire after all.
    pub fn calm(&mut self, id: i64) {
        let points = self.object(id).map(|o| o.points.clone());
        for i in points.unwrap_or_default() {
            let p = &mut self.points[i];
            if p.active() {
                (p.burning, p.heat, p.temp) = (false, 0.0, 0.0);
                p.emitters.iter_mut().for_each(|e| e.stopping = true);
            }
        }
        if let Some(i) = self.by_index.get(&((id - OBJECT_ID_BASE as i64) as usize)) {
            self.objects[*i].burns = false;
        }
    }

    /// The object was moved, and its flames with it.
    pub fn carry(&mut self, id: i64, by: Mat4) {
        let Some(o) = self.object(id) else {
            return;
        };
        let index = o.index;
        let turn = Mat3::from_mat4(by);
        for i in o.points.clone() {
            let p = &mut self.points[i];
            p.world = by.transform_point3(p.world);
            for f in p.small.iter_mut().chain(&mut p.large) {
                f.local = by.transform_point3(f.local);
                f.rotation = turn * f.rotation;
            }
            for e in &mut p.emitters {
                e.position = by.transform_point3(e.position);
                e.rotation = turn * e.rotation;
            }
        }
        if let Some(i) = self.by_index.get(&index) {
            let o = &mut self.objects[*i];
            o.center = by.transform_point3(o.center);
        }
    }

    /// Pick something that can burn, for a freeplay event.
    pub fn random_object(
        &mut self,
        near: Option<Vec3>,
        max_dist: f32,
        hidden: impl Fn(u32, Vec3) -> bool,
    ) -> Option<u32> {
        let candidates: Vec<(u32, glam::Vec2)> = self
            .objects
            .iter()
            .filter(|o| {
                // a pool is there for its script
                !o.prototype.is_empty()
                    && !o.points.iter().any(|&p| {
                        let p = &self.points[p];
                        p.burning || p.burned_out || p.elsewhere
                    })
            })
            .filter(|o| near.is_none_or(|n| o.center.truncate().distance(n.truncate()) < max_dist))
            .filter(|o| !hidden(o.id(), o.center))
            .map(|o| (o.id(), o.center.truncate()))
            .collect();
        let some = pick_spread(&candidates, near.is_none(), || self.rng.next_u32());
        some.map(|c| c.0)
    }

    /// Put water on `id`: `energy` per second as the game's scripts give it,
    /// from `from`, reaching `range`. Returns false when there is nothing
    /// left to put out within reach.
    pub fn extinguish(&mut self, id: i64, from: Vec3, range: f32, energy: f32, dt: f32) -> bool {
        let Some(o) = self.object(id) else {
            return false;
        };
        let target = o
            .points
            .iter()
            .copied()
            .filter(|&p| self.points[p].active())
            .min_by(|&a, &b| {
                self.points[a]
                    .world
                    .distance_squared(from)
                    .total_cmp(&self.points[b].world.distance_squared(from))
            });
        let Some(pi) = target else {
            return false;
        };
        let p = &mut self.points[pi];
        if p.world.truncate().distance(from.truncate()) > range + p.inner * 0.5 {
            return false;
        }
        let cooling = p.material.cooling.max(5.0);
        // under water it does not get any fiercer
        p.temp -= (energy / cooling + 1.0 / p.material.charge_time.max(5.0)) * dt;
        if p.temp <= 0.0 {
            p.temp = 0.0;
            p.burning = false;
            p.heat = 0.0;
            // the flames next to it do not light it again right away
            p.wet = SOAKED;
            p.smoke_left = SMOKE_TIME;
            for e in &mut p.emitters {
                e.stopping = true;
            }
        }
        true
    }

    /// A load of water comes down on every place `wet` holds for.
    pub fn drench(&mut self, wet: impl Fn(glam::Vec2) -> bool) {
        for p in &mut self.points {
            if p.burned_out || !wet(p.world.truncate()) {
                continue;
            }
            if p.active() {
                p.smoke_left = SMOKE_TIME;
            }
            p.temp = 0.0;
            p.burning = false;
            p.heat = 0.0;
            p.wet = WET_TIME;
            p.emitters.iter_mut().for_each(|e| e.stopping = true);
        }
    }

    /// Show water/foam coming from a unit at `from` towards `to`.
    pub fn spray(&mut self, vfs: &Vfs, unit: u32, from: Vec3, to: Vec3, effect: &str) {
        let dir = (to - from).normalize_or_zero();
        let Some(def) = self.effects.get(vfs, effect) else {
            return;
        };
        // which way it goes by itself: the game's jets along +X
        let mut own = def.layers.iter().map(|l| Vec3::from(l.0.direction));
        let own = own.find(|d| d.length() > 0.5);
        let own = own.unwrap_or(Vec3::X).normalize_or(Vec3::X);
        let rot = Mat3::from_quat(glam::Quat::from_rotation_arc(own, dir));
        match self.sprays.get_mut(&unit) {
            Some(e) => {
                e.position = from;
                e.rotation = rot;
                e.stopping = false;
            }
            None => {
                self.sprays.insert(unit, Emitter::new(def, from, rot));
            }
        }
    }

    pub fn stop_spray(&mut self, unit: u32) {
        if let Some(e) = self.sprays.get_mut(&unit) {
            e.stopping = true;
        }
    }

    pub fn effect(&mut self, vfs: &Vfs, name: &str, at: Vec3) {
        if let Some(def) = self.effects.get(vfs, name) {
            let mut e = Emitter::new(def, at, Mat3::IDENTITY);
            e.stopping = false;
            self.loose.push(e);
        }
    }

    pub fn update(&mut self, vfs: &Vfs, dt: f32) {
        self.tick += dt;
        // heat goes from burning points to the ones around them
        if self.tick >= 0.5 {
            let step = self.tick;
            self.tick = 0.0;
            let sources: Vec<(Vec3, f32, f32, f32, usize)> = self
                .points
                .iter()
                .filter(|p| p.active())
                .map(|p| (p.world, p.outer, p.material.force, p.temp, p.object))
                .collect();
            for p in &mut self.points {
                if p.burning || p.burned_out || p.elsewhere {
                    continue;
                }
                let mut gain = 0.0;
                for &(w, outer, force, temp, object) in &sources {
                    let reach = outer + p.inner * 0.5;
                    let d = w.distance(p.world);
                    if d >= reach {
                        continue;
                    }
                    let near = 1.0 - d / reach;
                    // inside one object fire moves on faster
                    let same = if object == p.object { 3.0 } else { 1.0 };
                    gain += force.min(60.0) * 60.0 * temp * near * same;
                }
                let resist = 1.0 / (1.0 + p.material.heat_resistance / 100.0);
                if p.wet > 0.0 {
                    p.wet -= step;
                    continue;
                }
                p.heat += gain * resist * step;
                p.heat = (p.heat - p.material.combustion * 0.01 * step).max(0.0);
                if p.heat >= p.material.combustion {
                    p.burning = true;
                    p.temp = p.temp.max(0.1);
                }
            }
        }
        let mut explosions = Vec::new();
        for (i, p) in self.points.iter_mut().enumerate() {
            if p.active() {
                p.temp = (p.temp + dt / p.material.charge_time.max(5.0)).min(1.0);
                let quick = p.material.explode && p.lasts < FUSE;
                p.burned += dt * if quick { 1.0 } else { p.temp };
                if p.burned >= p.lasts && p.material.explode && self.ask {
                    if !self.ready.contains(&i) {
                        self.ready.push(i);
                    }
                } else if p.burned >= p.lasts {
                    p.burned_out = true;
                    p.burning = false;
                    p.smoke_left = SMOKE_TIME * 2.0;
                    for e in &mut p.emitters {
                        e.stopping = true;
                    }
                    if p.material.explode {
                        explosions.push(i);
                    }
                }
            }
        }
        self.update_visuals(vfs, dt);
        for i in explosions {
            self.explode(vfs, i);
            let p = &self.points[i];
            self.bangs
                .push((p.world, p.material.force_radius.max(100.0)));
        }
        self.note_new_fires();
    }

    /// Advance flame, smoke and water particles without spreading fire.
    pub fn update_visuals(&mut self, vfs: &Vfs, dt: f32) {
        for p in &mut self.points {
            // flames
            if p.active() && p.emitters.iter().all(|e| e.stopping) {
                p.emitters.clear();
                p.large_on = false;
                for fx in &p.small {
                    if let Some(def) = self.effects.get(vfs, &fx.effect) {
                        p.emitters.push(Emitter::new(def, fx.local, fx.rotation));
                    }
                }
                if p.emitters.is_empty() {
                    // no effect of its own: a generic one
                    if let Some(def) = self.effects.get(vfs, "burningobject01a") {
                        p.emitters.push(Emitter::new(def, p.world, Mat3::IDENTITY));
                    }
                }
            }
            if p.active() && !p.large_on && p.temp > 0.55 {
                p.large_on = true;
                for fx in &p.large {
                    if let Some(def) = self.effects.get(vfs, &fx.effect) {
                        p.emitters.push(Emitter::new(def, fx.local, fx.rotation));
                    }
                }
            }
            if p.active() {
                for e in &mut p.emitters {
                    e.intensity = 0.35 + p.temp * 0.65;
                }
            }
            // after the fire: smoke for a while
            if !p.active() && p.smoke_left > 0.0 {
                let before = p.smoke_left;
                p.smoke_left -= dt;
                if before == SMOKE_TIME || before == SMOKE_TIME * 2.0 {
                    if let Some(def) = self.effects.get(vfs, "smokingobj01") {
                        let mut e = Emitter::new(def, p.world, Mat3::IDENTITY);
                        e.intensity = 0.8;
                        p.emitters.push(e);
                    }
                }
                if p.smoke_left <= 0.0 {
                    for e in &mut p.emitters {
                        e.stopping = true;
                    }
                }
            }
            for e in &mut p.emitters {
                e.update(dt, &mut self.rng);
            }
            p.emitters.retain(|e| !e.finished());
        }
        for e in self.sprays.values_mut().chain(self.loose.iter_mut()) {
            e.update(dt, &mut self.rng);
        }
        for e in &mut self.loose {
            // one-shot effects: stop making particles after a moment
            if e.intensity > 0.0 {
                e.intensity -= dt * 0.8;
                if e.intensity <= 0.0 {
                    e.stopping = true;
                }
            }
        }
        self.sprays.retain(|_, e| !e.finished());
        self.loose.retain(|e| !e.finished());
    }

    /// The light of the flames on what is around them.
    pub fn glow(&self, time: f32, out: &mut Vec<Pool>) {
        for o in &self.objects {
            let points = o.points.iter().map(|&i| &self.points[i]);
            let (mut at, mut much, mut n) = (Vec3::ZERO, 0.0f32, 0.0f32);
            for p in points.filter(|p| p.active()) {
                at += p.world;
                much += p.temp.clamp(0.0, 1.0);
                n += 1.0;
            }
            if much <= 0.0 {
                continue;
            }
            let at = at / n;
            // flames are never still
            let t = time + o.index as f32 * 1.7;
            let flicker = 0.84 + 0.1 * (t * 11.0).sin() * (t * 7.3).cos() + 0.06 * (t * 23.0).sin();
            let size = 350.0 + o.radius.min(900.0) * 0.9 + 60.0 * much.sqrt();
            let strong = (0.55 + 0.15 * much.sqrt()).min(1.2) * flicker;
            let corner = |x: f32, y: f32| at + Vec3::new(x * size, y * size, 250.0);
            out.push(Pool {
                corners: [
                    corner(-1.0, -1.0),
                    corner(1.0, -1.0),
                    corner(1.0, 1.0),
                    corner(-1.0, 1.0),
                ],
                color: Vec3::new(1.0, 0.56, 0.24) * strong,
                map: self.round.clone(),
            });
        }
    }

    pub fn draw(&self, out: &mut Vec<ParticleBatch>) {
        for p in &self.points {
            for e in &p.emitters {
                e.draw(out);
            }
        }
        let map = self.map_effects.iter().filter_map(|e| e.emitter.as_ref());
        for e in self
            .sprays
            .values()
            .chain(self.loose.iter())
            .chain(self.smoking.values())
            .chain(map)
        {
            e.draw(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    #[test]
    fn a_wood_does_not_get_every_event() {
        // 900 trees together and ten houses, each somewhere else
        let trees = (0..900).map(|n| (n, Vec2::splat(n as f32)));
        let houses = (0..10).map(|n| (1000 + n, Vec2::new(5000.0 * (n + 1) as f32, 0.0)));
        let all: Vec<_> = trees.chain(houses).collect();
        let mut rng = crate::particles::Rng::new(5);
        let picked = (0..1000).filter_map(|_| super::pick_spread(&all, true, || rng.next_u32()));
        let houses = picked.filter(|p| p.0 >= 1000).count();
        assert!(houses > 800, "{houses}");
        assert!(super::pick_spread(&[], true, || 7).is_none());
    }
}
