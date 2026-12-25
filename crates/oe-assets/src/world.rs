//! Loads a complete map: terrain, ground texture, minimap and every object
//! with its model and parts (doors, wheels, children) placed in the world.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat3, Mat4, Vec2, Vec3};
use oe_formats::e4m::{Map, MapObject};
use oe_formats::e4p::{Light, Prototype};
use oe_formats::eft::GroundTexture;
use oe_formats::modinfo::decode_text;
use oe_formats::terrain::Terrains;
use oe_vfs::Vfs;

use crate::house::{self, House, Show};
use crate::nav::{Footprint, NavGrid};

use crate::vehicle::Mover;
use crate::{load_model, ModelAsset, Texture, TextureCache};

/// One model placed in the world.
#[derive(Debug, Clone)]
pub struct Instance {
    /// Index into [`WorldAsset::models`].
    pub model: usize,
    /// Column-major model-to-world matrix.
    pub transform: [f32; 16],
    /// Bounding sphere in world space (centre xyz, radius).
    pub sphere: [f32; 4],
    /// Roofs and doors of houses change when somebody goes inside.
    pub show: Show,
}

/// How light falls on a model, by the prototype it belongs to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// Plants: the same light from all sides (`PureAmbient`).
    pub even: bool,
    pub casts_shadow: bool,
    pub gets_shadow: bool,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            even: false,
            casts_shadow: true,
            gets_shadow: true,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct WorldStats {
    pub objects: usize,
    pub instances: usize,
    pub prototypes: usize,
    pub models: usize,
    pub missing_prototypes: usize,
    pub missing_models: usize,
    /// Paths of the prototypes and models that could not be read.
    pub missing: Vec<String>,
    pub skinned_skipped: usize,
    pub invisible: usize,
}

pub struct WorldAsset {
    pub name: String,
    pub map: Map,
    pub ground: Option<GroundTexture>,
    /// Top-down picture of the map (built from the ground texture), covering
    /// the outer border's bounding box.
    pub minimap: Option<Arc<Texture>>,
    /// Water surfaces: interleaved vertices (position, normal, uv) and indices.
    pub water: (Vec<[f32; 8]>, Vec<u32>),
    /// Where vehicles can drive.
    pub nav: NavGrid,
    /// Where persons can walk (finer, all ground the same cost).
    pub nav_person: NavGrid,
    /// Where divers can go: like persons, and into the diving areas.
    pub nav_diver: NavGrid,
    pub nav_boat: NavGrid,
    pub nav_ship: NavGrid,
    /// Outlines of the areas one can dive in.
    pub dive_areas: Vec<Vec<[f32; 3]>>,
    pub stages: Vec<LandingStage>,
    /// DXT1 mip chains of the ground tiles in use (tile index -> levels).
    pub ground_mips: HashMap<usize, Vec<Vec<u8>>>,
    /// Decals by texture: vertices and indices, on the ground.
    pub decals: Vec<DecalBatch>,
    pub models: Vec<Arc<ModelAsset>>,
    /// Of those that are not lit in the usual way.
    pub looks: HashMap<usize, Look>,
    pub instances: Vec<Instance>,
    /// One for every map object that is not a house or an actor.
    /// Who may be in which kind of area.
    pub terrains: Terrains,
    pub scenery: Vec<Scenery>,
    /// Houses: index into `map.objects`, and their models in `instances`.
    pub buildings: Vec<(usize, std::ops::Range<usize>)>,
    /// Parts of houses with a name, which scripts can move.
    pub pieces: Vec<Piece>,
    /// Map objects that are actors in the game (named vehicles, persons):
    /// indices into `map.objects`. They are not part of `instances`.
    pub actors: Vec<usize>,
    /// Houses that can be entered.
    pub houses: Vec<House>,
    pub lamps: Vec<Lamp>,
    /// `Textures/Lightmaps`, by lower case file name.
    pub lightmaps: Arc<HashMap<String, Arc<Texture>>>,
    /// The light by time of day.
    pub gradient: Option<Arc<Texture>>,
    pub stats: WorldStats,
}

/// A light that is part of the map: street lamps, windows.
#[derive(Debug, Clone)]
pub struct Lamp {
    pub light: Arc<Light>,
    pub transform: Mat4,
    /// What it hangs on, in [`WorldAsset::instances`]: no lamp without it.
    pub instance: Option<usize>,
    /// Colour of its glow.
    pub glow: [f32; 3],
    /// Index into `map.objects`.
    pub object: usize,
}

/// Something on the map that a crane or a bulldozer may move.
#[derive(Debug, Clone)]
pub struct Scenery {
    /// Index into `map.objects`.
    pub object: usize,
    /// `Flags` of the prototype.
    pub flags: i32,
    /// Its models in [`WorldAsset::instances`].
    pub instances: std::ops::Range<usize>,
    /// Size of its own model, around its origin.
    pub bounds: [f32; 6],
    /// What it keeps vehicles and persons from walking through.
    pub blocks: Vec<Footprint>,
}

/// A place on the waterside where boats land.
#[derive(Debug, Clone, PartialEq)]
pub struct LandingStage {
    /// Scripts close it by this name.
    pub name: String,
    /// Where the boat lies.
    pub water: Vec2,
    /// Where one gets out of it.
    pub shore: Vec2,
    /// Where a transporter stands to let a boat into the water, if it can
    /// get near.
    pub road: Option<Vec2>,
}

impl WorldAsset {
    /// The house one stands in at `p` (its number and floor), when one can
    /// walk there.
    pub fn house_at(&self, p: glam::Vec2) -> Option<(usize, f32)> {
        let mut all = self.houses.iter().enumerate();
        // or next to a table or against a wall
        let near = |h: &house::House| {
            let free = h.nav.nearest_free(p);
            free.is_some_and(|f| f.distance(p) < 75.0)
        };
        let there = all.find(|(_, h)| h.contains(p) && near(h));
        there.map(|(n, h)| (n, h.floor))
    }

    /// Something was put down here (or picked up): routes change.
    pub fn block(&mut self, footprints: &[Footprint], there: bool) {
        for nav in [&mut self.nav, &mut self.nav_person, &mut self.nav_diver] {
            if there {
                nav.put(footprints);
            } else {
                nav.take(footprints);
            }
        }
    }

    /// Close or open an area for whoever drives or walks.
    pub fn shut_area(&mut self, area: usize, shut: bool) {
        let area = &self.map.areas[area];
        for nav in [&mut self.nav, &mut self.nav_person, &mut self.nav_diver] {
            nav.set_area(area, shut);
        }
    }

    /// A pontoon bridge lies here now.
    pub fn lay_bridge(&mut self, site: usize) {
        /// How far it reaches onto the banks, cm.
        const RAMP: f32 = 170.0;
        let Some(site) = self.map.bridge_sites.get(site).cloned() else {
            return;
        };
        let along = Vec2::from(site.along());
        let [a, b] = site.ends().map(Vec2::from);
        let c = oe_formats::e4m::DECK_CELL;
        let r = (site.half[0] + site.half[1] + c) / c;
        let (x, y) = (site.position[0] / c, site.position[1] / c);
        for i in (x - r) as i32..=(x + r) as i32 {
            for j in (y - r) as i32..=(y + r) as i32 {
                let p = Vec2::new(i as f32 + 0.5, j as f32 + 0.5) * c;
                let d = p - Vec2::new(site.position[0], site.position[1]);
                if d.dot(along).abs() < site.half[0] && d.perp_dot(along).abs() < site.half[1] + c {
                    let z = site.surface(&self.map, p.x, p.y);
                    self.map.decks.insert((i, j), z);
                }
            }
        }
        // wide enough for the grid of the vehicles to have no gaps
        for nav in [&mut self.nav, &mut self.nav_person, &mut self.nav_diver] {
            let half = site.half[1].min(nav.cell * 1.1);
            nav.set_strip(a - along * RAMP, b + along * RAMP, half, true);
        }
        for nav in [&mut self.nav_boat, &mut self.nav_ship] {
            nav.set_strip(a, b, site.half[1] + 90.0, false);
        }
    }

    /// The grid for this kind of vehicle.
    pub fn nav_for(&self, mover: Mover) -> &NavGrid {
        match mover {
            Mover::Land => &self.nav,
            Mover::Boat => &self.nav_boat,
            Mover::Ship => &self.nav_ship,
        }
    }

    /// A spot in every diving area that a diver on the street or a boat can
    /// get to.
    pub fn dive_spots(&self) -> Vec<Vec2> {
        self.dive_areas
            .iter()
            .filter_map(|a| {
                let sum: Vec2 = a.iter().map(|p| Vec2::new(p[0], p[1])).sum();
                let middle = sum / a.len().max(1) as f32;
                let good = |p: &Vec2| self.can_dive(*p) && self.map.water_at(p.x, p.y).is_some();
                Some(self.nav_diver.near_road(middle))
                    .filter(good)
                    .or_else(|| self.nav_boat.nearest_free(middle).filter(good))
            })
            .collect()
    }

    /// Can one dive at `p`?
    pub fn can_dive(&self, p: Vec2) -> bool {
        self.dive_areas
            .iter()
            .any(|a| oe_formats::e4m::inside(a, p.x, p.y))
    }
}

pub struct DecalBatch {
    pub texture: Arc<Texture>,
    pub vertices: Vec<[f32; 8]>,
    pub indices: Vec<u32>,
}

/// One mesh for all decals with the same picture.
fn decal_batches(vfs: &Vfs, textures: &mut TextureCache, map: &Map) -> Vec<DecalBatch> {
    let mut by_name: HashMap<String, Option<usize>> = HashMap::new();
    let mut out: Vec<DecalBatch> = Vec::new();
    for d in &map.decals {
        let path = d.texture.replace("mod:/", "mod:");
        let batch = *by_name.entry(path.to_lowercase()).or_insert_with(|| {
            let file = textures.find(vfs, "", &path)?;
            let texture = textures.load(vfs, &file)?;
            out.push(DecalBatch {
                texture,
                vertices: Vec::new(),
                indices: Vec::new(),
            });
            Some(out.len() - 1)
        });
        let Some(batch) = batch.map(|b| &mut out[b]) else {
            continue;
        };
        let base = batch.vertices.len() as u32;
        batch.vertices.extend(d.vertices.iter().map(|v| {
            // just above the ground the renderer draws
            let mut v = *v;
            v[2] = v[2].max(map.height_at(v[0], v[1]) + 2.0);
            v
        }));
        batch
            .indices
            .extend(d.indices.iter().map(|i| base + *i as u32));
    }
    out
}

/// Is this map object an actor (a vehicle or person the game moves),
/// rather than scenery?
pub fn is_actor(obj: &oe_formats::e4m::MapObject) -> bool {
    let p = obj.prototype.to_lowercase();
    if p.contains("prototypes/persons/") {
        return true;
    }
    let named = !obj.name.eq_ignore_ascii_case("unnamed") && !obj.name.is_empty();
    p.contains("prototypes/vehicles/") && !p.contains("wreck") && (named || obj.route.is_some())
}

/// A 3x3 rotation of the game files, stored row by row: its first column
/// is where the object's own x axis points.
pub fn rotation_from_rows(m: &[f32; 9]) -> Mat3 {
    Mat3::from_cols_array(m).transpose()
}

struct ProtoInfo {
    /// `TerrainNameN`: who may go where it is.
    terrain: String,
    jump: Option<[f32; 3]>,
    flags: i32,
    model: Option<usize>,
    parts: Vec<PartInfo>,
    lights: Vec<Arc<Light>>,
    /// Its solid shapes, if the file has them.
    solids: Option<Vec<oe_formats::e4p::Solid>>,
}

struct PartInfo {
    name: String,
    prototype: String,
    local: Mat4,
    group: String,
    door: Option<oe_formats::e4p::Door>,
    id: i32,
}

/// A part of a house that has a name of its own.
#[derive(Debug, Clone)]
pub struct Piece {
    pub name: String,
    pub prototype: String,
    pub transform: Mat4,
    /// Its models in `WorldAsset::instances`.
    pub instances: std::ops::Range<usize>,
}

struct Loader<'a> {
    pieces: Vec<Piece>,
    vfs: &'a Vfs,
    textures: TextureCache,
    protos: HashMap<String, Option<Arc<ProtoInfo>>>,
    model_index: HashMap<String, Option<usize>>,
    models: Vec<Arc<ModelAsset>>,
    looks: HashMap<usize, Look>,
    lamps: Vec<Lamp>,
    /// The object of the map being placed.
    object: usize,
    stats: WorldStats,
}

impl Loader<'_> {
    fn model(&mut self, path: &str) -> Option<usize> {
        let key = oe_vfs::normalize(path);
        if let Some(m) = self.model_index.get(&key) {
            return *m;
        }
        let result = match load_model(self.vfs, &mut self.textures, path) {
            Ok(asset) if asset.skinned => {
                match crate::person::load_still(self.vfs, &mut self.textures, path) {
                    Ok(still) => {
                        self.models.push(Arc::new(still));
                        Some(self.models.len() - 1)
                    }
                    Err(_) => {
                        self.stats.skinned_skipped += 1;
                        None
                    }
                }
            }
            Ok(asset) => {
                self.models.push(Arc::new(asset));
                Some(self.models.len() - 1)
            }
            Err(_) => {
                self.stats.missing_models += 1;
                self.stats.missing.push(path.to_string());
                None
            }
        };
        self.model_index.insert(key, result);
        result
    }

    fn prototype(&mut self, path: &str) -> Option<Arc<ProtoInfo>> {
        let key = oe_vfs::normalize(path);
        if let Some(p) = self.protos.get(&key) {
            return p.clone();
        }
        // insert a placeholder first so self-referencing prototypes can't loop
        self.protos.insert(key.clone(), None);
        let info = match self
            .vfs
            .read(path)
            .ok()
            .and_then(|d| Prototype::parse(&d).ok())
        {
            Some(proto) => {
                let model = proto
                    .model_name()
                    .map(str::to_string)
                    .and_then(|m| self.model(&m));
                if let Some(m) = model.filter(|m| self.models[*m].ways.is_empty()) {
                    Arc::make_mut(&mut self.models[m]).learn(&proto);
                }
                let set = |name| proto.int(name).map(|v| v != 0);
                let even = set("PureAmbient") == Some(true);
                let look = Look {
                    even,
                    casts_shadow: set("CastShadow") != Some(false),
                    gets_shadow: !even || set("ReceiveShadow") != Some(false),
                };
                if let Some(m) = model.filter(|_| look != Look::default()) {
                    self.looks.entry(m).or_insert(look);
                }
                let parts = proto
                    .parts()
                    .into_iter()
                    .map(|p| {
                        // prototype parts store the matrix the other way
                        // round from map objects
                        let rot = rotation_from_rows(&p.rotation);
                        let m =
                            Mat4::from_translation(Vec3::from(p.position)) * Mat4::from_mat3(rot);
                        PartInfo {
                            name: p.name,
                            prototype: p.prototype,
                            local: m,
                            group: p.group,
                            door: p.door,
                            id: p.id,
                        }
                    })
                    .collect();
                Some(Arc::new(ProtoInfo {
                    terrain: proto
                        .root
                        .attr_str("TerrainNameN")
                        .unwrap_or_default()
                        .to_string(),
                    jump: proto.jump_target(),
                    flags: proto.int("Flags").unwrap_or(0),
                    model,
                    parts,
                    solids: proto.solids(),
                    lights: proto.lights().into_iter().map(Arc::new).collect(),
                }))
            }
            None => {
                self.stats.missing_prototypes += 1;
                self.stats.missing.push(path.to_string());
                None
            }
        };
        self.protos.insert(key, info.clone());
        info
    }

    fn place(
        &mut self,
        proto: &str,
        transform: Mat4,
        depth: usize,
        out: &mut Vec<Instance>,
        blockers: &mut Vec<Footprint>,
    ) {
        if depth > 4 {
            return;
        }
        let Some(info) = self.prototype(proto) else {
            if depth == 0 && std::env::var_os("OE_STAND_INS").is_some() {
                blockers.extend(stand_in(proto, &transform));
            }
            return;
        };
        if let Some(mi) = info.model {
            let asset = &self.models[mi];
            let kind = proto.to_lowercase();
            // open houses have walls and doors of their own
            let solids = info
                .solids
                .as_ref()
                .filter(|_| !kind.contains("/openhouses/"));
            if let Some(solids) = solids.filter(|_| depth == 0) {
                let foot = |s| Footprint::from_solid(s, &transform);
                blockers.extend(solids.iter().map(foot));
            } else if depth == 0 && blocks_vehicles(proto, asset.bounds) {
                let f = Footprint::from_bounds(asset.bounds, &transform);
                if kind.contains("/trees/") {
                    // only the trunk is in the way, not the crown
                    let half = (f.half * 0.2).max(glam::Vec2::splat(12.0));
                    blockers.push(Footprint { half, ..f });
                } else if kind.contains("/walls/")
                    || (kind.contains("/debris/") && f.half.max_element() > 200.0)
                {
                    // they come with corners and gateways, and big ruins
                    // are not solid blocks
                    blockers.extend(house::outline(
                        &house::Placed {
                            model: asset,
                            transform,
                        },
                        60.0,
                    ));
                } else {
                    blockers.push(f);
                }
            }
            let c = transform.transform_point3(Vec3::from(asset.center()));
            out.push(Instance {
                model: mi,
                transform: transform.to_cols_array(),
                sphere: [c.x, c.y, c.z, asset.radius()],
                show: Show::Always,
            });
        } else if depth == 0 {
            self.stats.invisible += 1;
        }
        let instance = info.model.map(|_| out.len() - 1);
        for light in &info.lights {
            let glow = crate::vehicle::glow_colour(self.vfs, &mut self.textures, light);
            self.lamps.push(Lamp {
                light: light.clone(),
                transform,
                instance,
                glow,
                object: self.object,
            });
        }
        for part in &info.parts {
            self.place(
                &part.prototype,
                transform * part.local,
                depth + 1,
                out,
                blockers,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    /// Turn what was placed for map object `object` into a house one can
    /// enter: `first` is where its instances start in `out`.
    fn house(
        &mut self,
        object: usize,
        proto: &str,
        transform: Mat4,
        map: &Map,
        number: usize,
        out: &mut Vec<Instance>,
        first: usize,
    ) -> Option<House> {
        let info = self.prototype(proto)?;
        // some have their walls in the model of the floor, but a door
        let door = |p: &PartInfo| p.door.is_some_and(|d| d.entrance);
        let open = proto.to_lowercase().contains("openhouses/");
        let walls = |p: &PartInfo| p.group == "Walls";
        if !info.parts.iter().any(|p| walls(p) || open && door(p)) {
            return None;
        }
        let floor = self.models[info.model?].clone();
        let old = out.split_off(first);
        // the parts are placed anew
        self.lamps.retain(|l| l.instance.is_none_or(|i| i <= first));
        let mut blockers = Vec::new();
        // the floor and what stands on it
        let mut furniture = Vec::new();
        let mut walls = Vec::new();
        let mut doors = Vec::new();
        out.push(old.first()?.clone());
        for part in &info.parts {
            let from = out.len();
            let t = transform * part.local;
            self.place(&part.prototype, t, 1, out, &mut blockers);
            if !part.name.is_empty() && part.door.is_none() {
                self.pieces.push(Piece {
                    name: part.name.clone(),
                    prototype: part.prototype.clone(),
                    transform: t,
                    instances: from..out.len(),
                });
            }
            match part.group.as_str() {
                "Walls" => walls.extend(from..out.len()),
                "Ceiling" => out[from..]
                    .iter_mut()
                    .for_each(|i| i.show = Show::Closed(number)),
                "Doors" => {
                    if let Some(d) = part.door {
                        doors.extend((from..out.len()).map(|i| (i, d, t, part.id)));
                    }
                }
                _ => furniture.extend(from..out.len()),
            }
        }
        let placed = |i: &usize| house::Placed {
            model: &self.models[out[*i].model],
            transform: Mat4::from_cols_array(&out[*i].transform),
        };
        let walls: Vec<_> = walls.iter().map(placed).collect();
        let furniture: Vec<_> = furniture.iter().map(placed).collect();
        let entrance = doors
            .iter()
            .find(|(_, d, ..)| d.entrance)
            .map(|(i, ..)| placed(i));
        let known: Vec<_> = doors
            .iter()
            .map(|(i, d, _, id)| house::door(*id as i64, d.entrance, d.locked(), &placed(i), *i))
            .collect();
        let mut found = house::build(
            object,
            &house::Placed {
                model: &floor,
                transform,
            },
            &walls,
            &furniture,
            entrance.as_ref(),
            |p| map.height_at(p.x, p.y),
        );
        let flags = map.objects[object].flags.unwrap_or(info.flags);
        if let Some(h) = &mut found {
            h.doors = known;
            h.jump = info
                .jump
                .map(|j| transform.transform_point3(Vec3::from(j)).truncate());
            h.locked = flags & 2 != 0;
            h.accessible = flags & 64 != 0;
            for d in h.doors.iter_mut().filter(|d| d.entrance) {
                d.locked = h.locked;
            }
            let shut = h.doors.iter().filter(|d| d.locked && !d.entrance);
            h.nav.put(&shut.map(|d| d.wall).collect::<Vec<_>>());
        }
        // every door once closed and once open; a locked one stays closed
        for (n, (i, d, t, _)) in doors.into_iter().enumerate() {
            if found.as_ref().is_some_and(|h| h.doors[n].locked) {
                continue;
            }
            let axis = Vec3::from(d.axis).normalize_or(Vec3::Z);
            let swing = t * Mat4::from_axis_angle(axis, d.angle.to_radians()) * t.inverse();
            let mut open = out[i].clone();
            open.transform = (swing * Mat4::from_cols_array(&open.transform)).to_cols_array();
            open.show = Show::Open(number);
            out[i].show = Show::Closed(number);
            out.push(open);
        }
        if found.is_none() {
            // just scenery then
            out.retain(|i| i.show != Show::Open(number));
            out[first..].iter_mut().for_each(|i| i.show = Show::Always);
        }
        found
    }
}

/// Load a map through the virtual file system. `progress` gets a value in
/// 0..=1 and a short description; it is called often, keep it cheap.
pub fn load_world(
    vfs: &Vfs,
    map_path: &str,
    progress: &dyn Fn(f32, &str),
) -> Result<WorldAsset, String> {
    progress(0.0, "Reading map");
    let data = vfs.read(map_path).map_err(|e| e.to_string())?;
    let mut map = Map::parse(&data).map_err(|e| format!("{map_path}: {e}"))?;
    drop(data);

    progress(0.05, "Reading ground texture");
    let ground = vfs
        .read(&map.ground_texture)
        .ok()
        .and_then(|d| GroundTexture::parse(d).ok());
    let minimap = ground
        .as_ref()
        .map(|g| Arc::new(build_minimap(&map, g, 320)));
    let water = water_mesh(&map);

    let mut textures = TextureCache::new(vfs);
    // A whole map can use hundreds of textures; keep memory in check.
    textures.max_size = 1024;
    let mut loader = Loader {
        pieces: Vec::new(),
        vfs,
        textures,
        protos: HashMap::new(),
        model_index: HashMap::new(),
        models: Vec::new(),
        looks: HashMap::new(),
        lamps: Vec::new(),
        object: 0,
        stats: WorldStats::default(),
    };
    let mut instances = Vec::new();
    let mut blockers = Vec::new();
    let mut scenery = Vec::new();
    let mut buildings = Vec::new();
    let total = map.objects.len().max(1);
    let mut actors = Vec::new();
    let mut houses = Vec::new();
    // bridges first: what stands on them is measured from there
    let spans: Vec<_> = map
        .objects
        .iter()
        .filter(|o| is_bridge(&o.prototype))
        .filter_map(|o| {
            let model = loader.prototype(&o.prototype)?.model?;
            let t = Mat4::from_translation(Vec3::from(o.position))
                * Mat4::from_mat3(rotation_from_rows(&o.rotation));
            Some((loader.models[model].clone(), t))
        })
        .collect();
    for (model, transform) in &spans {
        let deck = house::deck(&house::Placed {
            model,
            transform: *transform,
        });
        // a platform on the ground is not a bridge
        let c = oe_formats::e4m::DECK_CELL;
        let spans_something = deck.iter().any(|(k, z)| {
            let (x, y) = ((k.0 as f32 + 0.5) * c, (k.1 as f32 + 0.5) * c);
            z - map.terrain_at(x, y) > 100.0
        });
        if spans_something {
            for (k, z) in deck {
                // the ends of a bridge often lie buried in the banks
                let (x, y) = ((k.0 as f32 + 0.5) * c, (k.1 as f32 + 0.5) * c);
                if z < map.terrain_at(x, y) {
                    continue;
                }
                let e = map.decks.entry(k).or_insert(z);
                *e = e.max(z);
            }
        }
    }

    lay_floors(&mut map, &mut loader);
    join_banks(&mut map);

    for (i, obj) in map.objects.iter().enumerate() {
        if i % 64 == 0 {
            progress(0.1 + 0.75 * i as f32 / total as f32, "Loading objects");
        }
        if is_actor(obj) {
            actors.push(i);
            continue;
        }
        let t = Mat4::from_translation(Vec3::from(obj.position))
            * Mat4::from_mat3(rotation_from_rows(&obj.rotation));
        loader.object = i;
        let first = instances.len();
        let kind = obj.prototype.to_lowercase();
        if kind.contains("houses/") {
            let mut blocks = Vec::new();
            loader.place(&obj.prototype, t, 0, &mut instances, &mut blocks);
            settle(&map, &mut blocks);
            blockers.extend(blocks);
            if kind.contains("/openhouses/") {
                let n = houses.len();
                houses.extend(loader.house(i, &obj.prototype, t, &map, n, &mut instances, first));
                for h in &mut houses[n..] {
                    let mut walls = std::mem::take(&mut h.shell);
                    settle(&map, &mut walls);
                    blockers.extend(walls);
                }
            }
            buildings.push((i, first..instances.len()));
            continue;
        }
        let mut blocks = Vec::new();
        loader.place(&obj.prototype, t, 0, &mut instances, &mut blocks);
        settle(&map, &mut blocks);
        let Some(info) = loader.prototype(&obj.prototype) else {
            blockers.extend(blocks);
            continue;
        };
        scenery.push(Scenery {
            object: i,
            flags: obj.flags.unwrap_or(info.flags),
            instances: first..instances.len(),
            bounds: info.model.map_or([0.0; 6], |m| loader.models[m].bounds),
            blocks,
        });
    }

    progress(0.86, "Planning roads");
    let terrains = vfs
        .read("Specs/terrain.xml")
        .map(|d| Terrains::parse(&decode_text(&d)))
        .ok()
        .filter(|t| !t.is_empty())
        .unwrap_or_default();
    let shut = |who: &'static [&'static str]| {
        let terrains = &terrains;
        move |class: &str| {
            who.iter().any(|w| terrains.allows(class, w) == Some(false))
                || class.to_lowercase().contains("barricade")
        }
    };
    let cars = shut(&["car", "squadcar"]);
    // the crew of a helicopter has to get to and from where it stands
    let on_foot = shut(&["squad"]);
    let walkers = |class: &str| !class.eq_ignore_ascii_case("helilanding") && on_foot(class);
    let mut nav = NavGrid::build(&map, &blockers, 75.0, 115.0, 300.0, &cars);
    let mut nav_person = NavGrid::build(&map, &blockers, 50.0, 18.0, 170.0, &walkers);
    for c in &mut nav_person.cost {
        if *c != crate::nav::BLOCKED && *c != crate::nav::OUTSIDE {
            *c = 10;
        }
    }

    // boats don't sail through the quays either
    let places = stage_places(vfs, &map);
    blockers.extend(places.iter().filter_map(|o| {
        let model = loader.prototype(&o.prototype)?.model?;
        let t = Mat4::from_translation(Vec3::from(o.position))
            * Mat4::from_mat3(rotation_from_rows(&o.rotation));
        Some(Footprint::from_bounds(loader.models[model].bounds, &t))
    }));
    blockers.extend(scenery.iter().flat_map(|s| s.blocks.iter().copied()));
    let nav_boat = NavGrid::water(&map, &terrains, "boat", &blockers, 80.0, 90.0);
    let nav_ship = NavGrid::water(&map, &terrains, "ship", &blockers, 80.0, 190.0);
    let dive_areas: Vec<_> = map
        .areas
        .iter()
        .filter(|a| terrains.allows(&a.class, "diver") == Some(true))
        .map(|a| a.points.clone())
        .collect();
    let mut nav_diver = nav_person.with_diving(&map, &dive_areas);
    for g in [&mut nav, &mut nav_person, &mut nav_diver] {
        let all: Vec<_> = scenery
            .iter()
            .flat_map(|s| s.blocks.iter().copied())
            .collect();
        g.put(&all);
    }
    let mut stages = marked_stages(&map, &nav, &nav_person, &nav_boat);
    if stages.is_empty() {
        stages = landing_stages(&places, &nav, &nav_person, &nav_boat);
    }

    progress(0.92, "Preparing ground");
    let mut ground_mips = HashMap::new();
    if let Some(g) = &ground {
        let b = map.shown();
        for row in 0..oe_formats::eft::GRID {
            for col in 0..oe_formats::eft::GRID {
                let cb = GroundTexture::cell_bounds(col, row);
                if cb[2] < b[0] || cb[0] > b[2] || cb[3] < b[1] || cb[1] > b[3] {
                    continue;
                }
                if let Some(t) = g.tile_at(col, row) {
                    ground_mips.entry(t).or_insert_with(|| {
                        crate::dxt1_mip_chain(g.tile(t), oe_formats::eft::TILE_PIXELS as u32)
                    });
                }
            }
        }
    }
    let decals = decal_batches(vfs, &mut loader.textures, &map);
    let mut lightmaps = HashMap::new();
    let files = vfs.files();
    for f in files.keys().filter(|f| f.contains("textures/lightmaps/")) {
        let name = f.rsplit('/').next().unwrap_or(f);
        if let Some(t) = loader.textures.load(vfs, f) {
            lightmaps.insert(name.to_lowercase(), t);
        }
    }
    let gradient = map.atmosphere.as_ref().and_then(|a| {
        let any = "Textures/Timegradients/timegradient.tga";
        let mut load = |p: &str| loader.textures.load(vfs, p);
        load(&a.gradient).or_else(|| load(any))
    });
    progress(1.0, "Done");

    let mut stats = loader.stats;
    stats.objects = map.objects.len();
    stats.instances = instances.len();
    stats.prototypes = loader.protos.len();
    stats.models = loader.models.len();
    let name = oe_vfs::normalize(map_path)
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .trim_end_matches(".e4m")
        .to_string();
    Ok(WorldAsset {
        name,
        map,
        ground,
        minimap,
        water,
        nav,
        nav_person,
        nav_diver,
        nav_boat,
        nav_ship,
        dive_areas,
        terrains,
        stages,
        ground_mips,
        decals,
        models: loader.models,
        looks: loader.looks,
        instances,
        scenery,
        buildings,
        pieces: loader.pieces,
        actors,
        houses,
        lamps: loader.lamps,
        lightmaps: Arc::new(lightmaps),
        gradient,
        stats,
    })
}

/// `Flags` bit of the objects boats can land at.
const LANDING_STAGE: i32 = 1 << 14;

fn stage_places<'a>(vfs: &Vfs, map: &'a Map) -> Vec<&'a MapObject> {
    let mut known: HashMap<&str, bool> = HashMap::new();
    let is_stage = |p: &str| {
        let proto = vfs.read(p).ok().and_then(|d| Prototype::parse(&d).ok());
        proto
            .and_then(|p| p.int("Flags"))
            .is_some_and(|f| f & LANDING_STAGE != 0)
    };
    map.objects
        .iter()
        .filter(|o| {
            *known
                .entry(&o.prototype)
                .or_insert_with(|| is_stage(&o.prototype))
        })
        .collect()
}

/// Those of them that lie between water and land.
fn landing_stages(
    places: &[&MapObject],
    nav: &NavGrid,
    person: &NavGrid,
    boat: &NavGrid,
) -> Vec<LandingStage> {
    places
        .iter()
        .filter_map(|o| {
            let at = Vec2::new(o.position[0], o.position[1]);
            let near = |g: &NavGrid, reach| g.nearest_free(at).filter(|p| p.distance(at) < reach);
            let water = near(boat, 900.0)?;
            let shore = near(person, 500.0)?;
            // on the road, not in a fenced-in corner
            let road = Some(nav.near_road(at)).filter(|p| p.distance(at) < 900.0);
            Some(LandingStage {
                name: String::new(),
                water,
                shore,
                road,
            })
        })
        .collect()
}

/// The landing stages the map itself points out, looking at the water.
fn marked_stages(map: &Map, nav: &NavGrid, person: &NavGrid, boat: &NavGrid) -> Vec<LandingStage> {
    use oe_formats::e4m::WaitingPoint;
    map.waiting
        .iter()
        .filter(|w| [WaitingPoint::LAUNCH, WaitingPoint::LANDING].contains(&w.kind))
        .filter_map(|w| {
            let at = Vec2::new(w.position[0], w.position[1]);
            let out = Vec2::from(w.direction).normalize_or_zero() * w.radius;
            let near = |g: &NavGrid, p: Vec2| g.nearest_free(p).filter(|q| q.distance(p) < 1500.0);
            let water = near(boat, at + out)?;
            let shore = near(person, at - out * 0.5)?;
            let road = near(nav, at - out * 0.5).filter(|_| w.kind == WaitingPoint::LAUNCH);
            Some(LandingStage {
                name: w.name.to_lowercase(),
                water,
                shore,
                road,
            })
        })
        .collect()
}

/// (test) roughly what an object that isn't on this computer would block, to
/// try out routes on a mod's map without having all of the mod.
fn stand_in(proto: &str, transform: &Mat4) -> Option<Footprint> {
    let p = proto.to_lowercase();
    let half = [
        ("houses/", [600.0, 500.0]),
        ("/garages/", [180.0, 300.0]),
        ("/fences/", [150.0, 8.0]),
        ("/walls/", [150.0, 15.0]),
        ("/hedges/", [100.0, 40.0]),
        ("/trees/", [15.0, 15.0]),
        ("/vehicles/", [220.0, 90.0]),
        ("/industry/", [150.0, 150.0]),
        ("/construction/", [60.0, 60.0]),
        ("/lanterns/", [20.0, 20.0]),
        ("/park/", [40.0, 40.0]),
    ]
    .iter()
    .find(|(k, _)| p.contains(k))?
    .1;
    let b = [-half[0], -half[1], 0.0, half[0], half[1], 300.0];
    Some(Footprint::from_bounds(b, transform))
}

/// Heights from the ground, for those that have their own.
fn settle(map: &Map, blocks: &mut [Footprint]) {
    for f in blocks {
        if f.span != crate::nav::FULL_HEIGHT {
            f.settle(map);
        }
    }
}

/// Things one walks on far above the ground: an oil rig, a landing stage.
fn lay_floors(map: &mut Map, loader: &mut Loader) {
    /// Flag of prototypes whose upper side is a floor.
    const FLOOR: i32 = 0x4000;
    const HIGH: f32 = 100.0;
    /// A floor of its own is at least so many cells.
    const LARGE: usize = 400;
    /// And stands start with so many cells near the ground.
    const STEPS: usize = 100;
    /// Widest crack in the stands, in cells.
    const CRACK: i32 = 5;
    type Deck = HashMap<(i32, i32), f32>;
    let c = oe_formats::e4m::DECK_CELL;
    let mut found: Vec<(String, Deck)> = Vec::new();
    let mut stands: Vec<Deck> = Vec::new();
    for o in &map.objects {
        let low = o.prototype.to_lowercase();
        if is_bridge(&low) || !low.contains("/objects/") {
            continue;
        }
        let ground = map.terrain_at(o.position[0], o.position[1]);
        let wet = map.water_at(o.position[0], o.position[1]).is_some();
        // it stands on the ground: only stands one climbs from there count
        let grounded = !wet && o.position[2] < ground + HIGH;
        let Some(info) = loader.prototype(&o.prototype) else {
            continue;
        };
        let flags = info.flags | o.flags.unwrap_or(0);
        let Some(model) = info.model.filter(|_| flags & FLOOR != 0) else {
            continue;
        };
        let transform = Mat4::from_translation(Vec3::from(o.position))
            * Mat4::from_mat3(rotation_from_rows(&o.rotation));
        let model = &loader.models[model];
        let mut deck = house::deck(&house::Placed { model, transform });
        let over = |k: &(i32, i32), z: &f32| {
            z - map.terrain_at((k.0 as f32 + 0.5) * c, (k.1 as f32 + 0.5) * c)
        };
        if grounded {
            let high = deck.iter().filter(|(k, z)| over(k, z) > HIGH).count();
            let low = deck.iter().filter(|(k, z)| over(k, z) < HIGH * 0.5).count();
            if high >= LARGE && low >= STEPS {
                // cracks in it are no wider than a step
                let mut filled = Vec::new();
                for (&(x, y), &z) in &deck {
                    for (dx, dy) in [(1, 0), (0, 1)] {
                        let at = |n: i32| (x + dx * n, y + dy * n);
                        let far = (2..=CRACK).find(|n| deck.contains_key(&at(*n)));
                        let Some(n) = far.filter(|_| !deck.contains_key(&at(1))) else {
                            continue;
                        };
                        let z = z.min(deck[&at(n)]);
                        filled.extend((1..n).map(|i| (at(i), z)));
                    }
                }
                deck.extend(filled);
                deck.retain(|k, z| over(k, z) > 5.0);
                stands.push(deck);
            }
            continue;
        }
        // glass or dirt on a bridge is no floor of its own
        let lies = |k: &(i32, i32), z: &f32| map.decks.get(k).is_some_and(|d| z - d < 60.0);
        deck.retain(|k, z| over(k, z) > HIGH && !lies(k, z));
        found.push((info.terrain.to_lowercase(), deck));
    }
    let mut floors: Deck = HashMap::new();
    let (own, mut rest): (Vec<_>, Vec<_>) = found
        .into_iter()
        .partition(|(t, d)| t != "barricade" && d.len() >= LARGE);
    // a pier: from its end one steps onto the quay
    let quay = |deck: &Deck| {
        let edge = |(k, z): (&(i32, i32), &f32)| {
            [(3, 0), (-3, 0), (0, 3), (0, -3)].iter().any(|d| {
                let (x, y) = (k.0 + d.0, k.1 + d.1);
                let (x, y) = ((x as f32 + 0.5) * c, (y as f32 + 0.5) * c);
                (map.terrain_at(x, y) - z).abs() < 40.0
            })
        };
        // level all over, unlike what came down somewhere
        let mut all: Vec<f32> = deck.values().copied().collect();
        all.sort_by(f32::total_cmp);
        let mid = all.get(all.len() / 2).copied().unwrap_or(0.0);
        let level = all.iter().filter(|z| (*z - mid).abs() < 10.0).count();
        deck.len() >= STEPS
            && level * 10 > deck.len() * 9
            && deck.iter().filter(|e| edge(*e)).count() >= 4
    };
    let mut piers = Vec::new();
    rest.retain(|(_, deck)| {
        let is = quay(deck);
        if is {
            piers.push(deck.clone());
        }
        !is
    });
    if own.is_empty() && stands.is_empty() && piers.is_empty() {
        return;
    }
    let mut lay = |terrain: &str, deck: Deck, floors: &mut Deck| {
        let terrain: std::sync::Arc<str> = terrain.into();
        for (k, z) in deck {
            if floors.get(&k).is_none_or(|f| *f < z) {
                floors.insert(k, z);
                map.deck_terrain.insert(k, terrain.clone());
            }
        }
    };
    for deck in stands.into_iter().chain(piers) {
        lay("person only", deck, &mut floors);
    }
    for (terrain, deck) in own {
        lay(&terrain, deck, &mut floors);
    }
    // what leads up to them
    loop {
        let touches = |(_, d): &(String, Deck)| {
            d.iter().any(|(k, z)| {
                (-2..=2).any(|x| {
                    (-2..=2).any(|y| {
                        let there = floors.get(&(k.0 + x, k.1 + y));
                        there.is_some_and(|f| (f - z).abs() < 60.0)
                    })
                })
            })
        };
        let Some(i) = rest.iter().position(touches) else {
            break;
        };
        let (_, deck) = rest.swap_remove(i);
        lay("person only", deck, &mut floors);
    }
    for (k, z) in floors {
        let e = map.decks.entry(k).or_insert(z);
        *e = e.max(z);
    }
}

/// Close the narrow gaps between the end of a bridge and its bank.
fn join_banks(map: &mut Map) {
    const LEVEL: f32 = 60.0;
    const REACH: i32 = 4;
    let c = oe_formats::e4m::DECK_CELL;
    let mut fill = Vec::new();
    for (&(x, y), &z) in &map.decks {
        for (dx, dy) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (-1, -1),
            (1, -1),
            (-1, 1),
        ] {
            let at = |n: i32| (x + dx * n, y + dy * n);
            if map.decks.contains_key(&at(1)) {
                continue;
            }
            let bank = |n: i32| {
                let k = at(n);
                map.terrain_at((k.0 as f32 + 0.5) * c, (k.1 as f32 + 0.5) * c)
            };
            // the first spot on the other side that is as high as the bridge
            let Some(n) = (1..=REACH).find(|n| (bank(*n) - z).abs() < LEVEL) else {
                continue;
            };
            let end = bank(n);
            fill.extend((1..n).map(|i| (at(i), z + (end - z) * i as f32 / n as f32)));
        }
    }
    for (k, z) in fill {
        map.decks.entry(k).or_insert(z);
    }
}

/// A bridge for the road (nobody drives over the railway).
fn is_bridge(proto: &str) -> bool {
    let p = proto.to_lowercase();
    p.contains("/bridges/") && !p.contains("railway") && !p.contains("collapsed")
}

/// Objects vehicles have to drive around.
fn blocks_vehicles(proto: &str, bounds: [f32; 6]) -> bool {
    let p = proto.to_lowercase();
    let solid = [
        "/houses/",
        "/openhouses/",
        "/walls/",
        "/fences/",
        "/hedges/",
        "/trees/",
        "/industry/",
        "/construction/",
        "/vehicles/",
        "/lanterns/",
        "/garages/",
        "/park/",
        "/debris/",
        "/wrecks/",
    ];
    let tall = bounds[5] - bounds[2] > 60.0;
    let big = (bounds[3] - bounds[0]).max(bounds[4] - bounds[1]) > 30.0;
    solid.iter().any(|s| p.contains(s)) && tall && big
}

/// Average colour of each DXT1 block is plenty for a minimap.
fn dxt1_block_color(block: &[u8]) -> [u8; 3] {
    let c = |lo: u8, hi: u8| {
        let v = u16::from_le_bytes([lo, hi]) as u32;
        [
            ((v >> 11) & 31) * 255 / 31,
            ((v >> 5) & 63) * 255 / 63,
            (v & 31) * 255 / 31,
        ]
    };
    let (a, b) = (c(block[0], block[1]), c(block[2], block[3]));
    [
        ((a[0] + b[0]) / 2) as u8,
        ((a[1] + b[1]) / 2) as u8,
        ((a[2] + b[2]) / 2) as u8,
    ]
}

/// Build a top-down minimap from the ground texture, `size` pixels on the
/// longest side, covering the map's outer border.
pub fn build_minimap(map: &Map, ground: &GroundTexture, size: u32) -> Texture {
    use oe_formats::eft::{GRID, TILE_PIXELS};
    let b = map.bounds();
    let (w_world, h_world) = ((b[3] - b[0]).max(1.0), (b[4] - b[1]).max(1.0));
    let (w, h) = if w_world >= h_world {
        (
            size,
            ((size as f32 * h_world / w_world).round() as u32).max(1),
        )
    } else {
        (
            ((size as f32 * w_world / h_world).round() as u32).max(1),
            size,
        )
    };
    let half = oe_formats::e4m::WORLD_HALF_SIZE;
    let cell = 2.0 * half / GRID as f32;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for py in 0..h {
        for px in 0..w {
            let x = b[0] + (px as f32 + 0.5) / w as f32 * w_world;
            let y = b[4] - (py as f32 + 0.5) / h as f32 * h_world;
            let gx = ((x + half) / cell).clamp(0.0, GRID as f32 - 0.001);
            let gy = ((half - y) / cell).clamp(0.0, GRID as f32 - 0.001);
            let color = ground
                .tile_at(gx as usize, gy as usize)
                .map(|t| {
                    let tx = ((gx.fract()) * TILE_PIXELS as f32) as usize / 4;
                    let ty = ((gy.fract()) * TILE_PIXELS as f32) as usize / 4;
                    let blocks_per_row = TILE_PIXELS / 4;
                    let o = (ty * blocks_per_row + tx) * 8;
                    dxt1_block_color(&ground.tile(t)[o..o + 8])
                })
                .unwrap_or([40, 44, 52]);
            rgba.extend_from_slice(&[color[0], color[1], color[2], 255]);
        }
    }
    // tint water areas so rivers read clearly on the map
    Texture {
        width: w,
        height: h,
        rgba,
        has_alpha: false,
    }
}

/// Triangulate a simple polygon (x, y only) by ear clipping.
pub fn triangulate(points: &[[f32; 3]]) -> Vec<u32> {
    let n = points.len();
    if n < 3 {
        return Vec::new();
    }
    let area: f32 = (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    let mut idx: Vec<usize> = (0..n).collect();
    if area < 0.0 {
        idx.reverse();
    }
    let cross = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let inside = |p: [f32; 3], a: [f32; 3], b: [f32; 3], c: [f32; 3]| {
        cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
    };
    let mut out = Vec::with_capacity((n - 2) * 3);
    let mut guard = 0;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let (a, b, c) = (points[ia], points[ib], points[ic]);
            if cross(a, b, c) <= 0.0 {
                continue; // reflex corner
            }
            let blocked = idx
                .iter()
                .any(|&j| j != ia && j != ib && j != ic && inside(points[j], a, b, c));
            if blocked {
                continue;
            }
            out.extend_from_slice(&[ia as u32, ib as u32, ic as u32]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        out.extend_from_slice(&[idx[0] as u32, idx[1] as u32, idx[2] as u32]);
    } else if idx.len() > 3 {
        // degenerate polygon: fan the rest so nothing disappears
        for k in 1..idx.len() - 1 {
            out.extend_from_slice(&[idx[0] as u32, idx[k] as u32, idx[k + 1] as u32]);
        }
    }
    out
}

/// Corners and triangles of what an outline encloses, also when it crosses
/// itself.
pub fn cover(points: &[[f32; 3]]) -> (Vec<[f32; 3]>, Vec<u32>) {
    let n = points.len();
    let edges: Vec<([f32; 3], [f32; 3])> = (0..n)
        .map(|i| (points[i], points[(i + 1) % n]))
        .map(|(a, b)| if a[1] <= b[1] { (a, b) } else { (b, a) })
        .collect();
    // bands in which no edge begins, ends or crosses another
    let mut levels: Vec<f32> = points.iter().map(|p| p[1]).collect();
    for (i, (a, b)) in edges.iter().enumerate() {
        for (c, d) in &edges[i + 1..] {
            let (r, s) = ([b[0] - a[0], b[1] - a[1]], [d[0] - c[0], d[1] - c[1]]);
            let k = r[0] * s[1] - r[1] * s[0];
            if k.abs() < 1e-3 {
                continue;
            }
            let q = [c[0] - a[0], c[1] - a[1]];
            let t = (q[0] * s[1] - q[1] * s[0]) / k;
            let u = (q[0] * r[1] - q[1] * r[0]) / k;
            if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                levels.push(a[1] + r[1] * t);
            }
        }
    }
    levels.sort_by(f32::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    let at = |(a, b): &([f32; 3], [f32; 3]), y: f32| {
        let t = ((y - a[1]) / (b[1] - a[1]).max(1e-6)).clamp(0.0, 1.0);
        [a[0] + (b[0] - a[0]) * t, y, a[2] + (b[2] - a[2]) * t]
    };
    let mut bands: Vec<[[f32; 3]; 4]> = Vec::new();
    let mut size = 0.0;
    for l in levels.windows(2) {
        let (low, high) = (l[0], l[1]);
        let mid = (low + high) * 0.5;
        let mut across: Vec<_> = edges
            .iter()
            .filter(|(a, b)| a[1] <= mid && b[1] > mid)
            .collect();
        across.sort_by(|a, b| at(a, mid)[0].total_cmp(&at(b, mid)[0]));
        for pair in across.chunks(2) {
            let [l, r] = pair else { continue };
            size += (at(r, mid)[0] - at(l, mid)[0]) * (high - low);
            bands.push([at(l, low), at(r, low), at(r, high), at(l, high)]);
        }
    }
    // fewer and larger triangles do as well for most outlines
    let simple = triangulate(points);
    let covered: f32 = simple
        .chunks(3)
        .map(|t| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| points[i as usize]);
            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() * 0.5
        })
        .sum();
    if (covered - size).abs() <= size * 0.001 {
        return (points.to_vec(), simple);
    }
    let corners = bands.iter().flatten().copied().collect();
    let quads = (0..bands.len() as u32).map(|i| i * 4);
    let triangles = quads.flat_map(|i| [i, i + 1, i + 2, i, i + 2, i + 3]);
    (corners, triangles.collect())
}

fn water_mesh(map: &Map) -> (Vec<[f32; 8]>, Vec<u32>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for area in map.areas.iter().filter(|a| a.is_water()) {
        let base = vertices.len() as u32;
        let (corners, triangles) = cover(&area.points);
        for p in &corners {
            let z = p[2] + area.height;
            vertices.push([p[0], p[1], z, 0.0, 0.0, 1.0, p[0] / 1000.0, p[1] / 1000.0]);
        }
        indices.extend(triangles.into_iter().map(|i| i + base));
    }
    (vertices, indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_turn_the_way_the_editor_turned_them() {
        // a quarter turn to the left, as a map stores it
        let r = rotation_from_rows(&[0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
        assert!((r * Vec3::X - Vec3::Y).length() < 1e-6);
    }

    #[test]
    fn triangulates_concave_polygon() {
        // an L shape: 6 corners, 4 triangles, area 3
        let pts = [
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
        ];
        let tris = triangulate(&pts);
        assert_eq!(tris.len(), 12);
        let area: f32 = tris
            .chunks(3)
            .map(|t| {
                let (a, b, c) = (pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]);
                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.0
            })
            .sum();
        assert!((area - 3.0).abs() < 1e-4);
    }

    #[test]
    fn an_outline_that_crosses_itself_is_covered_once() {
        // an hourglass: two triangles of 1 each
        let pts = [
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [0.0, 2.0, 0.0],
            [2.0, 2.0, 0.0],
        ];
        let (corners, tris) = cover(&pts);
        let area: f32 = tris
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| corners[i as usize]);
                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.0
            })
            .sum();
        assert!((area - 2.0).abs() < 1e-3, "{area}");
    }

    #[test]
    fn clockwise_input_works() {
        let pts = [
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
        ];
        assert_eq!(triangulate(&pts).len(), 6);
    }
}
