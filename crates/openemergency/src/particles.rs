//! Particle effects from the game's `Emitters/*.xml`: fire, smoke, water.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat3, Vec3};
use oe_assets::Texture;
use oe_formats::emitter::{Effect, Layer};
use oe_vfs::Vfs;

use crate::world_renderer::{ParticleBatch, Sprite};

/// Tiny fast random numbers; effects don't need anything better.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    /// Something else every time.
    pub fn from_clock() -> Rng {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        Rng::new(now.map_or(1, |d| d.as_nanos() as u64))
    }
    pub fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
    /// 0..1
    pub fn f(&mut self) -> f32 {
        self.next_u32() as f32 / u32::MAX as f32
    }
    /// -1..1
    pub fn s(&mut self) -> f32 {
        self.f() * 2.0 - 1.0
    }
}

/// A loaded effect: its layers with their textures.
pub struct EffectDef {
    pub layers: Vec<(Layer, Option<Arc<Texture>>)>,
    /// For each layer what its particles take along.
    trails: Vec<Option<Arc<EffectDef>>>,
}

/// So many particles of one layer have an effect of their own; a jet of
/// water has hundreds.
const MOST_TRAILS: usize = 16;

/// Loads effects once and shares them.
#[derive(Default)]
pub struct Effects {
    effects: HashMap<String, Option<Arc<EffectDef>>>,
    textures: HashMap<String, Option<Arc<Texture>>>,
}

impl Effects {
    pub fn get(&mut self, vfs: &Vfs, name: &str) -> Option<Arc<EffectDef>> {
        let key = name.to_lowercase();
        if let Some(e) = self.effects.get(&key) {
            return e.clone();
        }
        let path = if key.ends_with(".xml") {
            key.clone()
        } else {
            format!("Emitters/{key}.xml")
        };
        let def = vfs.read(&path).ok().map(|d| {
            let effect = Effect::parse(&d);
            let layers: Vec<_> = effect
                .layers
                .into_iter()
                .filter(|l| l.enabled && l.birthrate > 0.0)
                .map(|l| {
                    let tex = self.texture(vfs, &l.texture);
                    (l, tex)
                })
                .collect();
            // one that names itself goes no deeper
            self.effects.insert(key.clone(), None);
            let trails = layers.iter().map(|(l, _): &(Layer, _)| {
                let name = l.emitter.trim();
                (!name.is_empty()).then(|| self.get(vfs, name)).flatten()
            });
            let trails = trails.collect();
            Arc::new(EffectDef { layers, trails })
        });
        if def.is_none() {
            eprintln!("effect {name} not found");
        }
        self.effects.insert(key, def.clone());
        def
    }

    fn texture(&mut self, vfs: &Vfs, path: &str) -> Option<Arc<Texture>> {
        let key = path.to_lowercase();
        if let Some(t) = self.textures.get(&key) {
            return t.clone();
        }
        let t = vfs
            .read(path)
            .ok()
            .and_then(|d| oe_assets::decode_texture(&d, path).ok())
            .map(Arc::new);
        self.textures.insert(key, t.clone());
        t
    }
}

struct Particle {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    rot: f32,
    spin: f32,
    size: f32,
    trail: Option<Box<Emitter>>,
}

#[derive(Default)]
struct LayerState {
    carry: f32,
    particles: Vec<Particle>,
    /// What is still to be seen of the trails of those that are gone.
    faded: Vec<Emitter>,
}

/// A running effect somewhere in the world.
pub struct Emitter {
    def: Arc<EffectDef>,
    pub position: Vec3,
    pub rotation: Mat3,
    /// 0..1: how strongly it burns (scales birth rate).
    pub intensity: f32,
    /// Stop making new particles; the emitter is done once they are gone.
    pub stopping: bool,
    age: f32,
    layers: Vec<LayerState>,
}

impl Emitter {
    pub fn new(def: Arc<EffectDef>, position: Vec3, rotation: Mat3) -> Emitter {
        let layers = def.layers.iter().map(|_| LayerState::default()).collect();
        Emitter {
            def,
            position,
            rotation,
            intensity: 1.0,
            stopping: false,
            age: 0.0,
            layers,
        }
    }

    pub fn finished(&self) -> bool {
        let gone = |l: &LayerState| l.particles.is_empty() && l.faded.is_empty();
        self.stopping && self.layers.iter().all(gone)
    }

    pub fn update(&mut self, dt: f32, rng: &mut Rng) {
        self.age += dt;
        let all = self.def.layers.iter().zip(&self.def.trails);
        for (((layer, _), trail), state) in all.zip(&mut self.layers) {
            for p in &mut state.particles {
                p.age += dt;
                let t = (p.age / p.life).clamp(0.0, 1.0);
                // speed shrinks from start to end, the gravity pulls
                let k = match (layer.speed.at(t), layer.speed.at(0.0)) {
                    (Some(a), Some(b)) if b.abs() > 1e-3 => (a / b).clamp(0.0, 4.0),
                    _ if layer.speed_start.abs() > 1e-3 => {
                        let s = layer.speed_start + (layer.speed_end - layer.speed_start) * t;
                        (s / layer.speed_start).clamp(0.0, 4.0)
                    }
                    _ => 1.0,
                };
                let g = Vec3::from(layer.gravity);
                p.vel += g * dt;
                p.pos += p.vel * k * dt;
                p.rot += p.spin * dt;
                if let Some(e) = &mut p.trail {
                    e.position = p.pos;
                    e.update(dt, rng);
                }
            }
            for p in state.particles.iter_mut().filter(|p| p.age >= p.life) {
                if let Some(mut e) = p.trail.take() {
                    e.stopping = true;
                    state.faded.push(*e);
                }
            }
            state.particles.retain(|p| p.age < p.life);
            for e in &mut state.faded {
                e.update(dt, rng);
            }
            state.faded.retain(|e| !e.finished());

            if self.stopping || self.age < layer.delay {
                continue;
            }
            let max = if layer.max_particles == 0 {
                200
            } else {
                layer.max_particles
            };
            state.carry += layer.birthrate * self.intensity.clamp(0.0, 1.5) * dt;
            while state.carry >= 1.0 {
                state.carry -= 1.0;
                if state.particles.len() >= max {
                    continue;
                }
                let r = Vec3::from(layer.radius);
                let offset = Vec3::from(layer.center)
                    + Vec3::new(rng.s() * r.x, rng.s() * r.y, rng.s() * r.z);
                let mut dir = Vec3::from(layer.direction)
                    + Vec3::new(
                        rng.s() * layer.spread[0],
                        rng.s() * layer.spread[1],
                        rng.s() * layer.spread[2],
                    );
                if dir.length_squared() < 1e-6 {
                    dir = Vec3::Z;
                }
                // variations are absolute amounts, not fractions
                let speed = (layer.speed_start + rng.s() * layer.speed_variation).max(0.0);
                let (pos, vel) = if layer.worldspace {
                    (
                        self.position + self.rotation * offset,
                        dir.normalize() * speed,
                    )
                } else {
                    (
                        self.position + self.rotation * offset,
                        self.rotation * (dir.normalize() * speed),
                    )
                };
                let trails = state.particles.iter().filter(|p| p.trail.is_some());
                let trail = trail
                    .clone()
                    .filter(|_| trails.count() + state.faded.len() < MOST_TRAILS)
                    .map(|def| Box::new(Emitter::new(def, pos, self.rotation)));
                state.particles.push(Particle {
                    trail,
                    pos,
                    vel,
                    age: 0.0,
                    life: (layer.lifetime + rng.s() * layer.lifetime_variation).max(0.05),
                    rot: rng.f() * std::f32::consts::TAU,
                    spin: layer.rot_speed + rng.s() * layer.rot_var,
                    size: 1.0 + rng.s() * 0.15,
                });
            }
        }
    }

    /// Add this emitter's particles to the frame.
    pub fn draw(&self, out: &mut Vec<ParticleBatch>) {
        for state in &self.layers {
            let trails = state.particles.iter().filter_map(|p| p.trail.as_deref());
            for e in trails.chain(&state.faded) {
                e.draw(out);
            }
        }
        for ((layer, tex), state) in self.def.layers.iter().zip(&self.layers) {
            let Some(tex) = tex else { continue };
            if state.particles.is_empty() {
                continue;
            }
            let additive = layer.blending == 0;
            let batch = match out
                .iter_mut()
                .position(|b| Arc::ptr_eq(&b.texture, tex) && b.additive == additive)
            {
                Some(i) => &mut out[i],
                None => {
                    out.push(ParticleBatch {
                        texture: tex.clone(),
                        additive,
                        sprites: Vec::new(),
                    });
                    out.last_mut().unwrap()
                }
            };
            for p in &state.particles {
                let t = (p.age / p.life).clamp(0.0, 1.0);
                let lerp = |a: f32, b: f32| a + (b - a) * t;
                let col = |c: &oe_formats::emitter::Curve, i: usize| {
                    c.at(t)
                        .map(|v| v / 255.0)
                        .unwrap_or_else(|| lerp(layer.start_color[i], layer.end_color[i]))
                };
                let size = layer
                    .size
                    .at(t)
                    .unwrap_or_else(|| lerp(layer.size_start, layer.size_end))
                    * p.size;
                batch.sprites.push(Sprite {
                    position: p.pos,
                    size: size.max(0.5),
                    rotation: p.rot,
                    color: [
                        col(&layer.red, 0),
                        col(&layer.green, 1),
                        col(&layer.blue, 2),
                        col(&layer.alpha, 3).clamp(0.0, 1.0),
                    ],
                });
            }
        }
    }
}
