//! Turns game files into data a renderer can use directly: a model's
//! triangles grouped per surface, each with its decoded RGBA texture.

pub mod house;
pub mod nav;
pub mod person;
pub mod texture;
pub mod vehicle;
pub mod world;

use std::collections::HashMap;
use std::sync::Arc;

use oe_formats::Model;
use oe_vfs::Vfs;
use thiserror::Error;

pub use person::{load_person, PersonAsset, Pose};
pub use texture::{decode_dxt1, decode_texture, dxt1_mip_chain, encode_dxt1, Texture};
pub use vehicle::{
    glow_colour, load_vehicle, personnel_catalog, unit_catalog, Mover, PartKind, UnitEntry,
    VehicleAsset, VehicleDoor, VehicleLight, VehiclePart,
};
pub use world::{load_world, Instance, Look, WorldAsset};

#[derive(Debug, Error)]
pub enum AssetError {
    #[error(transparent)]
    Vfs(#[from] oe_vfs::VfsError),
    #[error("{path}: {source}")]
    Model {
        path: String,
        source: oe_formats::v3o::V3oError,
    },
}

/// Interleaved vertex: position (3), normal (3), uv (2).
pub type GpuVertex = [f32; 8];

#[derive(Debug, Clone)]
pub struct SurfaceMesh {
    pub name: String,
    /// Texture name as written in the model.
    pub texture_name: String,
    /// `None` if the texture file is missing or could not be decoded.
    pub texture: Option<Arc<Texture>>,
    /// The alpha channel of the texture makes holes.
    pub see_through: bool,
    pub vertices: Vec<GpuVertex>,
    pub indices: Vec<u32>,
    /// For each entry of `vertices`, the vertex of the model it came from.
    pub source: Vec<u32>,
}

impl SurfaceMesh {
    /// Leave out what is transparent in the texture?
    pub fn has_holes(&self) -> bool {
        self.see_through && self.texture.as_ref().is_some_and(|t| t.has_alpha)
    }

    /// Nowhere more than half there, like skid marks: cut out, nothing would
    /// be left of it.
    pub fn is_thin(&self) -> bool {
        self.has_holes()
            && self.texture.as_ref().is_some_and(|t| {
                let most = t.rgba.as_chunks::<4>().0.iter().map(|p| p[3]).max();
                most.is_some_and(|a| (16..128).contains(&a))
            })
    }
}

#[derive(Debug, Clone, Default)]
pub struct ModelAsset {
    pub path: String,
    pub surfaces: Vec<SurfaceMesh>,
    /// min xyz, max xyz of all vertices
    pub bounds: [f32; 6],
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub missing_textures: Vec<String>,
    /// Skinned (animated) model: vertices are stored relative to bones whose
    /// rest pose lives in the animation files, so it can't be shown as-is yet.
    pub skinned: bool,
    /// Vertex animations: rotors, support legs, …
    pub animations: Vec<oe_formats::muscle::MuscleAnimation>,
    /// The bones of a thing that moves with those (a radar, a dead cow).
    pub body: Option<Arc<person::PersonAsset>>,
    /// How its prototype has the animations played, and which one goes on
    /// all the time.
    pub ways: Vec<oe_formats::e4p::Way>,
    pub always: Option<String>,
}

impl ModelAsset {
    /// Take over what the prototype says about the animations.
    pub fn learn(&mut self, proto: &oe_formats::e4p::Prototype) {
        self.ways = proto.ways();
        self.always = proto.default_animation().filter(|n| self.can(n));
    }

    pub fn can(&self, name: &str) -> bool {
        self.animations.iter().any(|a| a.name == name)
            || self.body.as_ref().is_some_and(|b| b.has_animation(name))
    }

    /// Does this animation go round, and how fast?
    pub fn way(&self, name: &str) -> (bool, f32) {
        let way = self.ways.iter().find(|w| w.name == name);
        way.map_or((false, 1.0), |w| (w.looping, w.speed))
    }

    /// Seconds one round of an animation takes.
    pub fn length(&self, name: &str) -> Option<f32> {
        let own = self.animations.iter().find(|a| a.name == name);
        let long = own.map(|a| a.duration() / 1000.0);
        long.or_else(|| self.body.as_ref()?.length(name))
            .map(|l| l / self.way(name).1)
    }

    /// The vertices of every surface at `time` (ms) into animation `name`.
    pub fn posed(&self, name: &str, time: f32, looping: bool) -> Option<Vec<Vec<[f32; 8]>>> {
        use oe_formats::muscle::MuscleAnimation;
        if let Some(b) = self.body.as_ref().filter(|b| b.has_animation(name)) {
            return Some(b.skin(&b.pose(b.animation(name), time, looping)));
        }
        let anim = self.animations.iter().find(|a| a.name == name)?;
        let (a, b, k) = anim.at(time, looping)?;
        let surface = |s: &SurfaceMesh| {
            let mut out = s.vertices.clone();
            for (v, &src) in out.iter_mut().zip(&s.source) {
                let Some((d, n)) = MuscleAnimation::offset(a, b, k, src) else {
                    continue;
                };
                for i in 0..3 {
                    v[i] += d[i];
                    if let Some(n) = n {
                        v[3 + i] = n[i];
                    }
                }
            }
            out
        };
        Some(self.surfaces.iter().map(surface).collect())
    }

    pub fn center(&self) -> [f32; 3] {
        let b = self.bounds;
        [
            (b[0] + b[3]) / 2.0,
            (b[1] + b[4]) / 2.0,
            (b[2] + b[5]) / 2.0,
        ]
    }

    pub fn radius(&self) -> f32 {
        let b = self.bounds;
        let d = [b[3] - b[0], b[4] - b[1], b[5] - b[2]];
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / 2.0
    }
}

/// Finds and caches textures. The game looks for a texture next to the model
/// first; mods also rely on the extension being ignored (a model asking for
/// `x.tga` while only `x.dds` exists) and on case-insensitive names.
pub struct TextureCache {
    by_file_name: HashMap<String, Vec<String>>,
    loaded: HashMap<String, Option<Arc<Texture>>>,
    /// Colour of the glow in each corona picture.
    glows: HashMap<String, [f32; 3]>,
    /// Textures larger than this are scaled down when loaded.
    pub max_size: u32,
}

const TEXTURE_EXTENSIONS: [&str; 6] = ["dds", "png", "tga", "bmp", "jpg", "jpeg"];

fn stem(name: &str) -> &str {
    let file = name.rsplit('/').next().unwrap_or(name);
    file.rsplit_once('.').map_or(file, |(s, _)| s)
}

impl TextureCache {
    pub fn new(vfs: &Vfs) -> Self {
        let mut by_file_name: HashMap<String, Vec<String>> = HashMap::new();
        for key in vfs.files().keys() {
            let ext = key.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
            if TEXTURE_EXTENSIONS.contains(&ext) {
                by_file_name
                    .entry(stem(key).to_string())
                    .or_default()
                    .push(key.to_string());
            }
        }
        TextureCache {
            by_file_name,
            loaded: HashMap::new(),
            glows: HashMap::new(),
            max_size: 4096,
        }
    }

    /// Resolve the texture `name` used by the model at `model_path`.
    pub fn find(&self, vfs: &Vfs, model_path: &str, name: &str) -> Option<String> {
        if name.trim().is_empty() {
            return None;
        }
        let model_dir = oe_vfs::normalize(model_path)
            .rsplit_once('/')
            .map(|(d, _)| d.to_string())
            .unwrap_or_default();
        let wanted = oe_vfs::normalize(name);
        let wanted_stem = stem(&wanted);

        // 1. exactly as written, next to the model
        let next_to_model = format!("{model_dir}/{wanted}");
        if vfs.exists(&next_to_model) {
            return Some(next_to_model);
        }
        // 2. as a path from the data root
        if vfs.exists(&wanted) {
            return Some(wanted);
        }
        // 3. same name with any texture extension, preferring the model's folder,
        //    then common texture folders, then anywhere
        let candidates = self.by_file_name.get(wanted_stem)?;
        let score = |c: &String| -> u8 {
            if c.starts_with(&format!("{model_dir}/")) && !c[model_dir.len() + 1..].contains('/') {
                0
            } else if c.starts_with(&model_dir) {
                1
            } else if c.starts_with("textures/") || c.starts_with("models/") {
                2
            } else {
                3
            }
        };
        candidates
            .iter()
            .min_by_key(|c| (score(c), c.len()))
            .cloned()
    }

    pub fn load(&mut self, vfs: &Vfs, path: &str) -> Option<Arc<Texture>> {
        if let Some(t) = self.loaded.get(path) {
            return t.clone();
        }
        let tex = vfs
            .read(path)
            .ok()
            .and_then(|data| decode_texture(&data, path).ok())
            .map(|t| Arc::new(t.limit_size(self.max_size)));
        self.loaded.insert(path.to_string(), tex.clone());
        tex
    }
}

/// Load a model and its textures through the virtual file system.
pub fn load_model(
    vfs: &Vfs,
    textures: &mut TextureCache,
    path: &str,
) -> Result<ModelAsset, AssetError> {
    let data = vfs.read(path)?;
    let model = Model::parse(&data).map_err(|source| AssetError::Model {
        path: path.to_string(),
        source,
    })?;
    Ok(build_asset(vfs, textures, path, &model))
}

pub(crate) fn build_asset(
    vfs: &Vfs,
    textures: &mut TextureCache,
    path: &str,
    model: &Model,
) -> ModelAsset {
    let surface_count = model.surfaces.len().max(1);
    // Vertices are shared between polygons, but a vertex may in theory be
    // used by several surfaces, so remap per surface.
    let mut remap: Vec<HashMap<u32, u32>> = vec![HashMap::new(); surface_count];
    let mut surfaces: Vec<SurfaceMesh> = (0..surface_count)
        .map(|i| {
            let s = model.surfaces.get(i);
            SurfaceMesh {
                name: s.map_or("default".into(), |s| s.name.clone()),
                texture_name: s.map_or(String::new(), |s| s.texture.clone()),
                texture: None,
                see_through: s.is_none_or(|s| s.see_through()),
                vertices: Vec::new(),
                indices: Vec::new(),
                source: Vec::new(),
            }
        })
        .collect();

    let mut triangle_count = 0;
    for poly in &model.polygons {
        let si = (poly.surface as usize).min(surface_count - 1);
        let mut local = Vec::with_capacity(poly.indices.len());
        for &vi in &poly.indices {
            let surf = &mut surfaces[si];
            let id = *remap[si].entry(vi).or_insert_with(|| {
                let v = &model.vertices[vi as usize];
                surf.vertices.push([
                    v.position[0],
                    v.position[1],
                    v.position[2],
                    v.normal[0],
                    v.normal[1],
                    v.normal[2],
                    v.uv[0],
                    v.uv[1],
                ]);
                surf.source.push(vi);
                (surf.vertices.len() - 1) as u32
            });
            local.push(id);
        }
        // triangle fan for polygons with more than 3 corners
        for k in 1..local.len() - 1 {
            surfaces[si]
                .indices
                .extend_from_slice(&[local[0], local[k], local[k + 1]]);
            triangle_count += 1;
        }
    }

    let mut missing_textures = Vec::new();
    for s in &mut surfaces {
        if s.texture_name.is_empty() {
            continue;
        }
        match textures.find(vfs, path, &s.texture_name) {
            Some(tex_path) => {
                s.texture = textures.load(vfs, &tex_path);
                if s.texture.is_none() {
                    missing_textures.push(format!("{} (could not decode)", s.texture_name));
                }
            }
            None => missing_textures.push(s.texture_name.clone()),
        }
    }
    surfaces.retain(|s| !s.indices.is_empty());

    let mut bounds = [f32::MAX, f32::MAX, f32::MAX, f32::MIN, f32::MIN, f32::MIN];
    for v in &model.vertices {
        for a in 0..3 {
            bounds[a] = bounds[a].min(v.position[a]);
            bounds[a + 3] = bounds[a + 3].max(v.position[a]);
        }
    }
    if model.vertices.is_empty() {
        bounds = [0.0; 6];
    }

    ModelAsset {
        path: path.to_string(),
        surfaces,
        bounds,
        vertex_count: model.vertices.len(),
        triangle_count,
        missing_textures,
        skinned: model.header.contains_key("SKELETAL"),
        animations: oe_formats::muscle::animations(model),
        body: None,
        ways: Vec::new(),
        always: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems() {
        assert_eq!(stem("models/vehicles/itw.dds"), "itw");
        assert_eq!(stem("bmw 1550 rt.png"), "bmw 1550 rt");
        assert_eq!(stem("noext"), "noext");
    }

    #[test]
    fn builds_surfaces() {
        let text = "[VNUM=1.43]\n\
SRF, a, 0, 0, 0, missing.dds, 517\n\
SRF, b, 0, 0, 0, , 517\n\
D, 0, 0, 0, 0, 0, 256, 0, 0, 0, 0, 0, 0\n\
D, 100, 0, 0, 0, 0, 256, 1024, 0, 0, 0, 0, 0\n\
D, 100, 100, 0, 0, 0, 256, 1024, 1024, 0, 0, 0, 0\n\
D, 0, 100, 0, 0, 0, 256, 0, 1024, 0, 0, 0, 0\n\
P, 3, 1, 2, 3, 0, 0, 0, 0, 1, 0\n\
P, 3, 1, 3, 4, 0, 0, 0, 0, 2, 0\n";
        let model = Model::parse_str(text).unwrap();
        let dir = std::env::temp_dir().join(format!("oe-assets-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let vfs = Vfs::new(&dir);
        let mut cache = TextureCache::new(&vfs);
        let asset = build_asset(&vfs, &mut cache, "Models/x.v3o", &model);
        assert_eq!(asset.surfaces.len(), 2);
        assert_eq!(asset.surfaces[0].indices, vec![0, 1, 2]);
        assert_eq!(asset.surfaces[1].vertices.len(), 3);
        assert_eq!(asset.triangle_count, 2);
        assert_eq!(asset.missing_textures, vec!["missing.dds".to_string()]);
        assert_eq!(asset.bounds, [0.0, 0.0, 0.0, 1.0, 1.0, 0.0]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
