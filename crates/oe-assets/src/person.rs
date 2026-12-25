//! Persons and animals: skinned models driven by `.vmo` animations.
//!
//! The vertices of a skinned `.v3o` are stored in the space of the bone that
//! moves them, so a pose is drawn by computing every bone's world matrix
//! (parent × local, local from the animation) and putting each vertex
//! through the matrices of its bones, weighted.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::{Mat4, Vec3};
use oe_formats::e4p::Prototype;
use oe_formats::vmo::{Animation, AnimationSet};
use oe_formats::Model;
use oe_vfs::Vfs;

use crate::{build_asset, ModelAsset, TextureCache};

/// Animations shared by many persons.
pub const SHARED_ANIMATIONS: &str = "Models/Persons/adult_anim.vmo";

#[derive(Debug, Clone, Copy)]
struct Influence {
    bone: u16,
    weight: f32,
    position: Vec3,
    normal: Vec3,
}

#[derive(Debug, Clone)]
pub struct PersonAsset {
    pub prototype: String,
    pub name: String,
    /// Surfaces, indices and textures; vertex positions are not usable
    /// before skinning.
    pub model: Arc<ModelAsset>,
    pub bones: Vec<String>,
    parents: Vec<Option<usize>>,
    /// per model vertex
    influences: Vec<Vec<Influence>>,
    /// bind pose, relative to the parent bone
    bind: Vec<Mat4>,
    /// the model's own animations first, then the shared ones
    sets: Vec<Arc<AnimationSet>>,
    /// Animations that play once and stay at their end, lower case.
    once: Arc<HashSet<String>>,
    /// What they do when there is nothing to do (`defanim`).
    pub idle: String,
    /// Height of the bind pose.
    pub height: f32,
    /// Commands from the prototype (script object names).
    pub commands: Vec<String>,
    /// `Role` (1 civilian, 2 squad, …), `Gender`, `SquadType`.
    pub role: i32,
    pub gender: i32,
    pub squad_type: i32,
    /// `Voice`: which of the men it sounds like.
    pub voice: i32,
    /// What it is made of, for `Specs/materials.xml`.
    pub material: String,
    /// What the clothes keep out, by `INJUREREASON_…`.
    pub resistance: [f32; 8],
    /// Things that hang on the person (a mod's stretcher), by name.
    pub children: Vec<PersonChild>,
}

#[derive(Debug, Clone)]
pub struct PersonChild {
    pub name: String,
    pub model: Arc<ModelAsset>,
    /// Relative to the person's feet.
    pub local: Mat4,
}

/// World matrices of every bone, relative to the person's feet.
#[derive(Debug, Clone)]
pub struct Pose {
    pub bones: Vec<Mat4>,
}

/// Animation files loaded so far, by path.
pub type AnimationCache = HashMap<String, Option<Arc<AnimationSet>>>;

fn load_set(vfs: &Vfs, cache: &mut AnimationCache, path: &str) -> Option<Arc<AnimationSet>> {
    cache
        .entry(path.to_lowercase())
        .or_insert_with(|| {
            let data = vfs.read(path).ok()?;
            AnimationSet::parse(&data).ok().map(Arc::new)
        })
        .clone()
}

fn row_major(m: &[f32; 16]) -> Mat4 {
    Mat4::from_cols_array(m).transpose()
}

/// Load a person or animal prototype (`Prototypes/Persons/…e4p`).
pub fn load_person(
    vfs: &Vfs,
    textures: &mut TextureCache,
    animations: &mut AnimationCache,
    prototype: &str,
) -> Result<PersonAsset, String> {
    let data = vfs.read(prototype).map_err(|e| e.to_string())?;
    let proto = Prototype::parse(&data).map_err(|e| format!("{prototype}: {e}"))?;
    let name = proto.root.attr_str("Name").unwrap_or_default().to_string();
    let model_path = proto
        .model_name()
        .ok_or_else(|| format!("{prototype}: no model"))?
        .to_string();
    let mut person = with_bones(vfs, textures, animations, &model_path)?;
    // person textures use their alpha channel as a reflection mask
    // (`AlphaReflection`), not for see-through parts
    if let Some(model) = Arc::get_mut(&mut person.model) {
        for surface in &mut model.surfaces {
            surface.see_through = false;
        }
    }
    for part in proto.parts() {
        let local = Mat4::from_translation(Vec3::from(part.position))
            * Mat4::from_mat3(crate::world::rotation_from_rows(&part.rotation));
        hang_on(
            vfs,
            textures,
            &part.prototype,
            &part.name,
            local,
            0,
            &mut person.children,
        );
    }
    let idle = proto.root.child("defanim");
    let idle = idle.and_then(|d| d.attr_str("name")).unwrap_or_default();
    person.idle = match person.has_animation(idle) {
        true => idle.to_lowercase(),
        false => "idle".into(),
    };
    person.prototype = prototype.to_string();
    person.name = name;
    person.commands = proto.commands();
    person.role = proto.int("Role").unwrap_or(0);
    person.gender = proto.int("Gender").unwrap_or(0);
    person.squad_type = proto.int("SquadType").unwrap_or(0);
    person.voice = proto.int("Voice").unwrap_or(0);
    let material = proto.root.attr_str("Material").unwrap_or_default();
    person.material = material.to_lowercase();
    let suit = proto.root.child("Resistance");
    for t in suit.into_iter().flat_map(|s| s.children.iter()) {
        let n = t.attr_f32("index").unwrap_or(-1.0);
        if let (true, Some(v)) = (n >= 0.0, t.attr_f32("value")) {
            if let Some(r) = person.resistance.get_mut(n as usize) {
                *r = v;
            }
        }
    }
    Ok(person)
}

/// A model with bones, standing still: things that are no persons (boats
/// that rock, flags) are drawn that way.
pub fn load_still(
    vfs: &Vfs,
    textures: &mut TextureCache,
    model_path: &str,
) -> Result<ModelAsset, String> {
    let body = with_bones(vfs, textures, &mut HashMap::new(), model_path)?;
    let surfaces = body.skin(&body.pose(None, 0.0, false));
    let mut model = (*body.model).clone();
    let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
    for (s, vertices) in model.surfaces.iter_mut().zip(surfaces) {
        for v in &vertices {
            let p = Vec3::new(v[0], v[1], v[2]);
            (lo, hi) = (lo.min(p), hi.max(p));
        }
        s.vertices = vertices;
    }
    if lo.x > hi.x {
        return Err(format!("{model_path}: empty"));
    }
    model.bounds = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z];
    model.skinned = false;
    model.body = Some(Arc::new(body));
    Ok(model)
}

fn with_bones(
    vfs: &Vfs,
    textures: &mut TextureCache,
    animations: &mut AnimationCache,
    model_path: &str,
) -> Result<PersonAsset, String> {
    let data = vfs.read(model_path).map_err(|e| e.to_string())?;
    let model = Model::parse(&data).map_err(|e| format!("{model_path}: {e}"))?;
    let bones = model.bones();
    if bones.is_empty() {
        return Err(format!("{model_path}: not a skinned model"));
    }

    // influences per vertex; a vertex shared by two bones has its second
    // position in a BP record
    let blend: HashMap<(u32, usize), (Vec3, Vec3)> = model
        .blend_vertices()
        .into_iter()
        .map(|b| {
            (
                (b.vertex, b.bone),
                (Vec3::from(b.position), Vec3::from(b.normal)),
            )
        })
        .collect();
    let mut influences = vec![Vec::new(); model.vertices.len()];
    for (bi, bone) in bones.iter().enumerate() {
        for &(v, w) in &bone.weights {
            let Some(vertex) = model.vertices.get(v as usize) else {
                continue;
            };
            let (position, normal) = blend
                .get(&(v, bi))
                .copied()
                .unwrap_or((Vec3::from(vertex.position), Vec3::from(vertex.normal)));
            influences[v as usize].push(Influence {
                bone: bi as u16,
                weight: w,
                position,
                normal,
            });
        }
    }
    // a vertex owned by two bones lists the D position for the first and
    // the BP position for the second; when both bones have a BP entry the
    // lookup above already gave the right one
    for inf in &mut influences {
        let total: f32 = inf.iter().map(|i| i.weight).sum();
        if total > 0.0 {
            for i in inf.iter_mut() {
                i.weight /= total;
            }
        }
    }

    let own_path = {
        let stem = model_path.rsplit_once('.').map_or(model_path, |(a, _)| a);
        format!("{stem}.vmo")
    };
    let mut sets = Vec::new();
    if let Some(own) = load_set(vfs, animations, &own_path) {
        sets.push(own);
    }
    if let Some(shared) = load_set(vfs, animations, &format!("mod:{SHARED_ANIMATIONS}")) {
        if shared.bone_count == bones.len() {
            sets.push(shared);
        }
    }
    let bind_anim = sets
        .iter()
        .find_map(|s| s.get("BindPose"))
        // things that are no persons may only have what they do (a radar
        // that turns): that starts at rest
        .or_else(|| sets.first()?.animations.first())
        .ok_or_else(|| format!("{model_path}: no bind pose (.vmo missing)"))?;
    let bind: Vec<Mat4> = bones
        .iter()
        .enumerate()
        .map(|(i, b)| {
            track_index(bind_anim, &b.name, i).map_or(Mat4::IDENTITY, |t| {
                row_major(&bind_anim.bones[t].matrices[0])
            })
        })
        .collect();

    let asset = build_asset(vfs, textures, model_path, &model);
    let mut person = PersonAsset {
        children: Vec::new(),
        prototype: String::new(),
        name: String::new(),
        model: Arc::new(asset),
        bones: bones.iter().map(|b| b.name.clone()).collect(),
        parents: bones.iter().map(|b| b.parent).collect(),
        influences,
        bind,
        sets,
        once: played_once(vfs),
        idle: "idle".into(),
        height: 0.0,
        commands: Vec::new(),
        role: 0,
        gender: 0,
        squad_type: 0,
        voice: 0,
        material: String::new(),
        resistance: [0.0; 8],
    };
    let pose = person.pose(None, 0.0, false);
    let mut top = 0f32;
    for inf in &person.influences {
        let p = skin_point(&pose, inf);
        top = top.max(p.z);
    }
    person.height = top;
    // bounds for culling and picking come from the bind pose
    let mut model = (*person.model).clone();
    let r = (top * 0.5).max(10.0);
    model.bounds = [-r, -r, 0.0, r, r, top];
    person.model = Arc::new(model);
    Ok(person)
}

/// Add the models of a child prototype and of its own children.
fn hang_on(
    vfs: &Vfs,
    textures: &mut TextureCache,
    prototype: &str,
    name: &str,
    local: Mat4,
    depth: usize,
    out: &mut Vec<PersonChild>,
) {
    let proto = vfs
        .read(prototype)
        .ok()
        .and_then(|d| Prototype::parse(&d).ok());
    let Some(proto) = proto.filter(|_| depth < 4) else {
        return;
    };
    let model = proto
        .model_name()
        .and_then(|m| crate::load_model(vfs, textures, m).ok());
    if let Some(model) = model.filter(|m| !m.skinned) {
        out.push(PersonChild {
            name: name.to_string(),
            model: Arc::new(model),
            local,
        });
    }
    for part in proto.parts() {
        let t = Mat4::from_translation(Vec3::from(part.position))
            * Mat4::from_mat3(crate::world::rotation_from_rows(&part.rotation));
        hang_on(
            vfs,
            textures,
            &part.prototype,
            name,
            local * t,
            depth + 1,
            out,
        );
    }
}

fn track_index(anim: &Animation, name: &str, guess: usize) -> Option<usize> {
    match anim.bones.get(guess) {
        Some(t) if t.name.eq_ignore_ascii_case(name) => Some(guess),
        _ => anim
            .bones
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(name)),
    }
}

fn skin_point(pose: &Pose, inf: &[Influence]) -> Vec3 {
    inf.iter()
        .map(|i| pose.bones[i.bone as usize].transform_point3(i.position) * i.weight)
        .sum()
}

fn blend(a: &Mat4, b: &Mat4, t: f32) -> Mat4 {
    if t <= 0.0 {
        return *a;
    }
    let (sa, ra, ta) = a.to_scale_rotation_translation();
    let (sb, rb, tb) = b.to_scale_rotation_translation();
    Mat4::from_scale_rotation_translation(sa.lerp(sb, t), ra.slerp(rb, t), ta.lerp(tb, t))
}

/// `mode="0"` in the game's list of animations.
fn played_once(vfs: &Vfs) -> Arc<HashSet<String>> {
    let text = vfs.read("Specs/animationinfo.xml").unwrap_or_default();
    let text = oe_formats::modinfo::decode_text(&text);
    let value = |tag: &str, key: &str| {
        let at = tag.find(&format!("{key}=\""))? + key.len() + 2;
        tag[at..].split('"').next().map(str::to_lowercase)
    };
    let all = text.split("<animation ").skip(1);
    let once = all.filter(|t| value(t, "mode").as_deref() == Some("0"));
    Arc::new(once.filter_map(|t| value(t, "name")).collect())
}

impl PersonAsset {
    pub fn plays_once(&self, name: &str) -> bool {
        self.once.contains(name)
    }

    /// How long an animation takes, in seconds.
    pub fn length(&self, name: &str) -> Option<f32> {
        Some(self.animation(name)?.duration_ms() as f32 / 1000.0)
    }

    pub fn animation(&self, name: &str) -> Option<&Animation> {
        self.sets.iter().find_map(|s| s.get(name))
    }

    pub fn has_animation(&self, name: &str) -> bool {
        self.animation(name).is_some()
    }

    /// The pose at `time_ms` into `anim` (the bind pose without one).
    pub fn pose(&self, anim: Option<&Animation>, time_ms: f32, looping: bool) -> Pose {
        let (i, j, t) = anim.map_or((0, 0, 0.0), |a| a.frame_at(time_ms, looping));
        let mut world: Vec<Mat4> = Vec::with_capacity(self.bind.len());
        for (b, name) in self.bones.iter().enumerate() {
            let local = anim
                .and_then(|a| {
                    let k = track_index(a, name, b)?;
                    let m = &a.bones[k].matrices;
                    let (ma, mb) = (row_major(m.get(i)?), row_major(m.get(j)?));
                    Some(blend(&ma, &mb, t))
                })
                .unwrap_or(self.bind[b]);
            let w = match self.parents[b] {
                Some(p) if p < world.len() => world[p] * local,
                _ => local,
            };
            world.push(w);
        }
        Pose { bones: world }
    }

    /// The right hand in `pose`. Things to carry point along the fingers with
    /// their front; from an arm that hangs down they hang themselves.
    pub fn hand(&self, pose: &Pose, hangs: bool) -> Option<Mat4> {
        let hand = pose.bones.get(self.right_hand()?)?;
        Some(match hangs {
            true => *hand * Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2),
            false => *hand,
        })
    }

    fn right_hand(&self) -> Option<usize> {
        let mut all = self.bones.iter();
        all.position(|b| b.eq_ignore_ascii_case("hand_r"))
    }

    /// Whether the right arm hangs down most of the time in this animation.
    pub fn arm_hangs(&self, anim: Option<&Animation>) -> bool {
        const TIMES: usize = 6;
        let (Some(a), Some(hand)) = (anim, self.right_hand()) else {
            return true;
        };
        let long = self.length(&a.name).unwrap_or(0.0);
        let down = |i: usize| {
            let pose = self.pose(anim, long * i as f32 / TIMES as f32, true);
            pose.bones.get(hand).map_or(-1.0, |b| b.x_axis.z)
        };
        (0..TIMES).map(down).sum::<f32>() / (TIMES as f32) < -0.62
    }

    /// Vertices of every surface in `pose` (same layout as the model).
    pub fn skin(&self, pose: &Pose) -> Vec<Vec<[f32; 8]>> {
        // skin each model vertex once, then copy into the surfaces
        let skinned: Vec<(Vec3, Vec3)> = self
            .influences
            .iter()
            .map(|inf| {
                let mut p = Vec3::ZERO;
                let mut n = Vec3::ZERO;
                for i in inf {
                    let m = &pose.bones[i.bone as usize];
                    p += m.transform_point3(i.position) * i.weight;
                    n += m.transform_vector3(i.normal) * i.weight;
                }
                (p, n.normalize_or(Vec3::Z))
            })
            .collect();
        self.model
            .surfaces
            .iter()
            .map(|s| {
                s.vertices
                    .iter()
                    .zip(&s.source)
                    .map(|(v, &src)| {
                        let (p, n) = skinned
                            .get(src as usize)
                            .copied()
                            .unwrap_or((Vec3::ZERO, Vec3::Z));
                        [p.x, p.y, p.z, n.x, n.y, n.z, v[6], v[7]]
                    })
                    .collect()
            })
            .collect()
    }

    /// Names of all animations this person can play.
    pub fn animation_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for s in &self.sets {
            for a in &s.animations {
                if !names.iter().any(|n| n.eq_ignore_ascii_case(&a.name)) {
                    names.push(a.name.clone());
                }
            }
        }
        names
    }
}
