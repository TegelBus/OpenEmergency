//! Vehicles as movable objects (all parts and lights relative to the body),
//! and the catalogue of units the player can order.

use std::sync::Arc;

use glam::{Mat4, Vec3};
use oe_formats::e4p::{Light, Prototype};
use oe_formats::unit::UnitDef;
use oe_vfs::Vfs;

use crate::person::load_still;
use crate::world::rotation_from_rows;
use crate::{decode_texture, load_model, ModelAsset, Texture, TextureCache};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PartKind {
    Body,
    Wheel {
        steering: bool,
    },
    Door,
    /// Moving equipment on top: ladder, crane, water cannon.
    Super,
    Child,
}

#[derive(Debug, Clone)]
pub struct VehiclePart {
    pub model: Arc<ModelAsset>,
    /// Part-to-vehicle transform.
    pub local: Mat4,
    pub kind: PartKind,
    pub name: String,
    /// The door it is, or hangs on ([`VehicleAsset::doors`]).
    pub door: Option<usize>,
}

/// A door, shutter or mast.
#[derive(Debug, Clone)]
pub struct VehicleDoor {
    pub door: oe_formats::e4p::Door,
    /// Door-to-vehicle transform when closed; it turns around its origin.
    pub hinge: Mat4,
    /// Its middle in vehicle space.
    pub center: Vec3,
    /// Bounds of the model in its own space.
    pub bounds: [f32; 6],
}

#[derive(Debug, Clone)]
pub struct VehicleLight {
    pub light: Light,
    /// Position in vehicle space.
    pub position: Vec3,
    /// The corners of its [`Light::pool`] in vehicle space.
    pub corners: Option<[Vec3; 4]>,
    /// The part it is on, and its door.
    pub part: String,
    pub door: Option<usize>,
    /// Colour of its glow, the strongest channel 1.
    pub glow: [f32; 3],
}

#[derive(Debug, Clone)]
pub struct VehicleAsset {
    pub prototype: String,
    pub name: String,
    pub parts: Vec<VehiclePart>,
    pub lights: Vec<VehicleLight>,
    pub doors: Vec<VehicleDoor>,
    /// Size of the body (x = length, y = width, z = height), cm.
    pub size: Vec3,
    /// Centre of the body's bounds in vehicle space.
    pub center: Vec3,
    /// Commands from the prototype (script object names).
    pub commands: Vec<String>,
    /// `TaskType`: the vehicle type scripts compare with `VT_…`.
    pub task_type: i32,
    /// What it is made of, for `Specs/materials.xml`.
    pub material: String,
    /// `OF_…` bits of the prototype (which equipment is on board).
    pub flags: i32,
    /// Patients or prisoners that fit in, when the prototype says so.
    pub transports: i32,
    /// Seats, when the prototype says so.
    pub seats: i32,
    pub mover: Mover,
}

/// What kind of ground (or water) a vehicle moves on: `TerrainClass`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mover {
    Land,
    Boat,
    /// Needs deep water.
    Ship,
}

impl Mover {
    fn of(terrain_class: i32) -> Mover {
        match terrain_class {
            5 => Mover::Boat,
            6 => Mover::Ship,
            _ => Mover::Land,
        }
    }
}

impl VehicleAsset {
    pub fn radius(&self) -> f32 {
        self.size.length() / 2.0
    }
}

/// The colour of a glow: of the picture where that is bright.
pub fn glow_colour(vfs: &Vfs, textures: &mut TextureCache, light: &Light) -> [f32; 3] {
    if let Some(c) = textures.glows.get(&light.corona_picture) {
        return *c;
    }
    let picture = textures
        .find(vfs, "textures/coronas/x", &light.corona_picture)
        .and_then(|p| textures.load(vfs, &p));
    let mut sum = [0.0f32; 3];
    if let Some(t) = picture {
        for p in t.rgba.as_chunks::<4>().0 {
            for (s, c) in sum.iter_mut().zip(p) {
                *s += *c as f32 * p[3] as f32;
            }
        }
    }
    let known = sum.iter().sum::<f32>() > 0.0;
    if !known {
        sum = [16, 8, 0].map(|s| ((light.color >> s) & 255) as f32);
    }
    let top = sum.iter().cloned().fold(0.0, f32::max);
    let glow = if top > 0.0 {
        sum.map(|c| c / top)
    } else {
        [1.0; 3]
    };
    if known {
        textures.glows.insert(light.corona_picture.clone(), glow);
    }
    glow
}

struct Builder<'a> {
    vfs: &'a Vfs,
    textures: &'a mut TextureCache,
    parts: Vec<VehiclePart>,
    lights: Vec<VehicleLight>,
    doors: Vec<VehicleDoor>,
}

impl Builder<'_> {
    fn add(
        &mut self,
        proto_path: &str,
        transform: Mat4,
        kind: PartKind,
        name: &str,
        door: Option<usize>,
        depth: usize,
    ) {
        if depth > 4 {
            return;
        }
        let Some(proto) = self
            .vfs
            .read(proto_path)
            .ok()
            .and_then(|d| Prototype::parse(&d).ok())
        else {
            return;
        };
        if let Some(model_path) = proto.model_name() {
            let model = load_model(self.vfs, self.textures, model_path).ok();
            let model = match model {
                Some(m) if m.skinned => load_still(self.vfs, self.textures, model_path).ok(),
                m => m,
            };
            if let Some(mut model) = model {
                model.learn(&proto);
                if !model.skinned {
                    if let Some(d) = door.filter(|_| kind == PartKind::Door) {
                        let b = model.bounds;
                        self.doors[d].bounds = b;
                        let mid = Vec3::new(b[0] + b[3], b[1] + b[4], b[2] + b[5]) * 0.5;
                        self.doors[d].center = transform.transform_point3(mid);
                    }
                    self.parts.push(VehiclePart {
                        model: Arc::new(model),
                        local: transform,
                        kind,
                        name: name.to_string(),
                        door,
                    });
                }
            }
        }
        for light in proto.lights() {
            let position = transform.transform_point3(Vec3::from(light.offset));
            let corners = light.pool.as_ref();
            let corners = corners.map(|p| p.1.map(|c| transform.transform_point3(Vec3::from(c))));
            let glow = glow_colour(self.vfs, self.textures, &light);
            self.lights.push(VehicleLight {
                light,
                position,
                corners,
                part: name.to_string(),
                door,
                glow,
            });
        }
        for part in proto.parts() {
            let local = Mat4::from_translation(Vec3::from(part.position))
                * Mat4::from_mat3(rotation_from_rows(&part.rotation));
            let above_kind = kind;
            let kind = match part.group.as_str() {
                "Wheels" => PartKind::Wheel {
                    steering: part.steering,
                },
                "Doors" => PartKind::Door,
                "Superstructures" => PartKind::Super,
                _ => PartKind::Child,
            };
            // what hangs on moving equipment moves along
            let (kind, name) = if above_kind == PartKind::Super {
                (PartKind::Super, name.to_string())
            } else {
                (kind, part.name.clone())
            };
            let door = match (part.door, door) {
                (Some(d), None) if kind == PartKind::Door => {
                    let hinge = transform * local;
                    self.doors.push(VehicleDoor {
                        door: d,
                        hinge,
                        center: hinge.w_axis.truncate(),
                        bounds: [0.0; 6],
                    });
                    Some(self.doors.len() - 1)
                }
                _ => door,
            };
            self.add(
                &part.prototype,
                transform * local,
                kind,
                &name,
                door,
                depth + 1,
            );
        }
    }
}

/// Load a vehicle prototype with all its parts.
pub fn load_vehicle(
    vfs: &Vfs,
    textures: &mut TextureCache,
    prototype: &str,
) -> Result<VehicleAsset, String> {
    let data = vfs.read(prototype).map_err(|e| e.to_string())?;
    let proto = Prototype::parse(&data).map_err(|e| format!("{prototype}: {e}"))?;
    let name = proto
        .root
        .attr_str("Name")
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut b = Builder {
        vfs,
        textures,
        parts: Vec::new(),
        lights: Vec::new(),
        doors: Vec::new(),
    };
    b.add(prototype, Mat4::IDENTITY, PartKind::Body, "", None, 0);
    if b.parts.is_empty() {
        return Err(format!("{prototype}: no visible model"));
    }
    let body = b
        .parts
        .iter()
        .find(|p| p.kind == PartKind::Body)
        .unwrap_or(&b.parts[0]);
    let bb = body.model.bounds;
    let size = Vec3::new(bb[3] - bb[0], bb[4] - bb[1], bb[5] - bb[2]);
    let center = Vec3::from(body.model.center());
    Ok(VehicleAsset {
        prototype: prototype.to_string(),
        commands: proto.commands(),
        task_type: proto.int("TaskType").unwrap_or(0),
        material: proto
            .root
            .attr_str("Material")
            .unwrap_or_default()
            .to_lowercase(),
        flags: proto.int("Flags").unwrap_or(0),
        transports: proto.int("NumTransports").unwrap_or(0),
        seats: proto.int("NumPassengers").unwrap_or(0),
        mover: Mover::of(proto.int("TerrainClass").unwrap_or(0)),
        name,
        parts: b.parts,
        lights: b.lights,
        doors: b.doors,
        size,
        center,
    })
}

/// A unit the player can order in free play.
#[derive(Debug, Clone, Default)]
pub struct UnitEntry {
    /// "Ambulance", "Fire Department", "Police", "TEC" or a mod's own.
    pub department: String,
    /// Folder name, e.g. "040ITW" (sorts the menu).
    pub key: String,
    /// Display name, e.g. "ITW".
    pub name: String,
    pub prototype: String,
    /// Prototypes by how much training somebody had.
    pub levels: Vec<(i32, String)>,
    pub price: Option<i32>,
    pub speed: Option<f32>,
    pub icon: Option<Arc<Texture>>,
    /// Id from unit.xml, e.g. "RTW" or "FIREFIGHTER".
    pub id: String,
    pub space: Option<i32>,
    /// Places for patients or prisoners.
    pub loadspace: Option<i32>,
    /// Crew types: (personnel id, how many come with the vehicle).
    pub personnel: Vec<(String, u32)>,
    /// How many the base has at the start of free play.
    pub count: Option<u32>,
    /// Not in the menu; something else brings it.
    pub hidden: bool,
    /// It only flies over the spot it is sent to.
    pub flies_over: bool,
}

impl UnitEntry {
    /// The prototype of somebody with this much training.
    pub fn at_level(&self, level: i32) -> String {
        let known = self.levels.iter().filter(|l| l.0 <= level);
        let best = known.max_by_key(|l| l.0);
        best.map_or(&self.prototype, |l| &l.1).clone()
    }
}

/// All vehicle units of the game (and active mod) available in free play, or
/// in the mission with this number.
pub fn unit_catalog(vfs: &Vfs, mission: Option<i32>) -> Vec<UnitEntry> {
    let scan = |mission| {
        scan_units(
            vfs,
            "units/vehicles/",
            &["big.dds", "browser_on.dds", "icon_on.dds", "icon.dds"],
            mission,
        )
    };
    let units = scan(mission);
    // a mod may only have thought of free play
    if units.is_empty() && mission.is_some() {
        return scan(None);
    }
    units
}

/// Every kind of crew member (`Units/Personnel`), e.g. FIREFIGHTER, DOCTOR.
pub fn personnel_catalog(vfs: &Vfs) -> Vec<UnitEntry> {
    scan_units(
        vfs,
        "units/personnel/",
        &[
            "portr_norm_on.dds",
            "portr_male_on.dds",
            "big_norm.dds",
            "big_male.dds",
        ],
        None,
    )
}

fn scan_units(vfs: &Vfs, prefix: &str, icons: &[&str], mission: Option<i32>) -> Vec<UnitEntry> {
    let mut out = Vec::new();
    let roots: Vec<_> = vfs
        .layer_roots()
        .into_iter()
        .map(|p| p.to_path_buf())
        .collect();
    for (key, real) in vfs.files() {
        let Some(rest) = key.strip_prefix(prefix) else {
            continue;
        };
        if !rest.ends_with("/unit.xml") {
            continue;
        }
        let Some(def) = std::fs::read(real).ok().and_then(|d| UnitDef::parse(&d)) else {
            continue;
        };
        let params = match mission {
            Some(n) => def.campaign.filter(|c| c.missions.contains(&n)),
            None => def.freeplay.or(def.campaign),
        };
        let Some(params) = params else {
            continue;
        };
        // Display names come from the real (cased) folder names.
        let rel = roots
            .iter()
            .find_map(|r| real.strip_prefix(r).ok())
            .unwrap_or(real);
        let comps: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let (department, key_folder) = match comps.as_slice() {
            // a file that has strayed outside a unit's own folder is no unit
            [_, _, dept, unit, _, ..] => (dept.clone(), unit.clone()),
            _ => continue,
        };
        let name = key_folder
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .trim()
            .to_string();
        let folder = key.trim_end_matches("unit.xml");
        let mut pictures = icons.iter().filter_map(|f| {
            let p = format!("{folder}{f}");
            let data = vfs.read(&p).ok()?;
            decode_texture(&data, &p).ok().map(Arc::new)
        });
        // a mod may have left one of them white
        let first = pictures.next();
        let blank = |t: &Texture| t.rgba.windows(5).all(|w| w[0] == w[4]);
        let icon = match first {
            Some(t) if blank(&t) => pictures.find(|p| !blank(p)).or(Some(t)),
            t => t,
        };
        out.push(UnitEntry {
            department,
            key: key_folder,
            name: if name.is_empty() {
                def.id.clone()
            } else {
                name
            },
            prototype: params.prototype,
            levels: params.levels,
            price: params.price,
            speed: params.speed,
            icon,
            id: def.id,
            space: params.space,
            loadspace: params.loadspace,
            personnel: params.personnel,
            count: params.count.map(|c| c.max(0) as u32),
            hidden: params.hidden,
            flies_over: params.flies_over,
        });
    }
    out.sort_by(|a, b| a.department.cmp(&b.department).then(a.key.cmp(&b.key)));
    out
}
