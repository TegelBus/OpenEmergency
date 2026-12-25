//! Prototypes (`.e4p`): what an object *is*: its model, parts (wheels,
//! doors, children), lights, commands and many properties.
//!
//! The file is a tree:
//!
//! ```text
//! file  := wstr own_path, u32 version (1), node
//! node  := u32 kind (1), wstr name, u32 n_children, node * n_children,
//!          u32 n_attrs, attr * n_attrs
//! attr  := wstr name, u32 type, value
//!          type 1 = i32, 2 = f32, 4 = wstr
//! wstr  := u32 length (UTF-16 code units), UTF-16LE text (no terminator)
//! ```

use thiserror::Error;

#[derive(Debug, Error)]
pub enum E4pError {
    #[error("unexpected end of file at {0:#x}")]
    Eof(usize),
    #[error("unknown attribute type {kind} for {name:?} at {offset:#x}")]
    AttrType {
        kind: u32,
        name: String,
        offset: usize,
    },
    #[error("string too long at {0:#x}")]
    BadString(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i32),
    Float(f32),
    Str(String),
}

impl Value {
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Value::Int(i) => Some(*i as f32),
            Value::Float(f) => Some(*f),
            Value::Str(s) => s.trim().parse().ok(),
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub kind: u32,
    pub name: String,
    pub children: Vec<Node>,
    pub attrs: Vec<(String, Value)>,
}

impl Node {
    pub fn attr(&self, name: &str) -> Option<&Value> {
        self.attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    }
    pub fn attr_str(&self, name: &str) -> Option<&str> {
        self.attr(name)?.as_str()
    }
    pub fn attr_f32(&self, name: &str) -> Option<f32> {
        self.attr(name)?.as_f32()
    }
    pub fn attr_i32(&self, name: &str) -> Option<i32> {
        self.attr_f32(name).map(|v| v as i32)
    }
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }
}

/// A part attached to an object: wheel, door or generic child.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub group: String,
    /// Name the engine knows it by ("cannon", "l1", …); often empty.
    pub name: String,
    pub prototype: String,
    pub position: [f32; 3],
    /// Row-major 3x3 rotation as written in the file.
    pub rotation: [f32; 9],
    /// Wheels only: this wheel steers.
    pub steering: bool,
    pub door: Option<Door>,
    /// `ID`: what scripts call the child by.
    pub id: i32,
}

/// One of the animations a prototype lists (`animations/animation`).
#[derive(Debug, Clone, PartialEq)]
pub struct Way {
    /// Lower case.
    pub name: String,
    /// `mode` 1: over and over.
    pub looping: bool,
    pub speed: f32,
}

/// How a door swings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Door {
    pub axis: [f32; 3],
    /// Degrees.
    pub angle: f32,
    /// The way into the house.
    pub entrance: bool,
    /// `ActionType`: 1 to 3 on vehicles (equipment, crew, patients), 16 to 18
    /// in houses; 17 is a locked door.
    pub action: i32,
    /// `Type` 1: rolls up instead of swinging.
    pub shutter: bool,
}

impl Door {
    pub fn locked(&self) -> bool {
        self.action == 17
    }
}

/// A solid shape of an object, as its physics has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Solid {
    /// Middle, relative to the object (as its model).
    pub center: [f32; 3],
    /// Half the size along its own axes.
    pub half: [f32; 3],
    /// Turned around x, y and z, in radians; z last.
    pub turn: [f32; 3],
    pub round: bool,
}

/// How a light flashes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flash {
    /// It swells and fades this many half periods a second; 0 = steady.
    pub frequency: f32,
    /// Half periods it is ahead: 1 is opposite to 0.
    pub offset: f32,
    /// It is on while brighter than this (0..1); without a limit it does not
    /// flash visibly.
    pub limit: Option<f32>,
}

impl Flash {
    /// Is it lit at this moment?
    pub fn is_lit(&self, time: f32) -> bool {
        let Some(limit) = self.limit.filter(|_| self.frequency > 0.0) else {
            return true;
        };
        let turn = time * self.frequency + self.offset;
        (1.0 + (turn * std::f32::consts::PI).sin()) * 0.5 >= limit.min(0.98)
    }
}

/// A light on an object (`lights/light`): headlights, blue lights, indicators…
#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    /// Position relative to the object.
    pub offset: [f32; 3],
    /// ARGB colour.
    pub color: u32,
    pub flash: Flash,
    pub corona_size: f32,
    /// Light type as used by the game (e.g. 2 = blue light, 3 = headlight,
    /// 1 = rear light, 8/9 = indicators). Not fully mapped yet.
    pub kind: i32,
    pub corona: bool,
    /// The picture of its glow, which gives the colour.
    pub corona_picture: String,
    pub shines: Shines,
    /// Light that falls on what is below: the picture in
    /// `Textures/Lightmaps` and the corners it is stretched between.
    pub pool: Option<(String, [[f32; 3]; 4])>,
    /// Faces that light up (windows), each with an ARGB colour.
    pub panes: Vec<(u32, Vec<[f32; 3]>)>,
}

/// `lightvis`: when a light is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shines {
    Always,
    AtNight,
    /// On some nights, some of the time.
    SomeNights,
}

fn points(n: &Node) -> Vec<[f32; 3]> {
    n.children
        .iter()
        .filter(|p| p.name.eq_ignore_ascii_case("point"))
        .map(|p| ["x", "y", "z"].map(|a| p.attr_f32(a).unwrap_or(0.0)))
        .collect()
}

impl Light {
    /// Part of the emergency lights ("Blaulicht").
    pub fn is_emergency(&self) -> bool {
        self.kind == 2
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Prototype {
    pub path: String,
    pub version: u32,
    pub root: Node,
}

struct Reader<'a> {
    b: &'a [u8],
    o: usize,
}

impl Reader<'_> {
    fn u32(&mut self) -> Result<u32, E4pError> {
        let s = self
            .b
            .get(self.o..self.o + 4)
            .ok_or(E4pError::Eof(self.o))?;
        self.o += 4;
        Ok(u32::from_le_bytes(s.try_into().unwrap()))
    }
    fn wstr(&mut self) -> Result<String, E4pError> {
        let n = self.u32()? as usize;
        if n > 1 << 20 {
            return Err(E4pError::BadString(self.o));
        }
        let s = self
            .b
            .get(self.o..self.o + 2 * n)
            .ok_or(E4pError::Eof(self.o))?;
        self.o += 2 * n;
        let units: Vec<u16> = s
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        Ok(String::from_utf16_lossy(&units))
    }
    fn node(&mut self, depth: usize) -> Result<Node, E4pError> {
        let kind = self.u32()?;
        let name = self.wstr()?;
        let nc = self.u32()? as usize;
        if nc > 100_000 || depth > 64 {
            return Err(E4pError::Eof(self.o));
        }
        let mut children = Vec::with_capacity(nc.min(256));
        for _ in 0..nc {
            children.push(self.node(depth + 1)?);
        }
        let na = self.u32()? as usize;
        let mut attrs = Vec::with_capacity(na.min(256));
        for _ in 0..na {
            let an = self.wstr()?;
            let offset = self.o;
            let value = match self.u32()? {
                1 => Value::Int(self.u32()? as i32),
                2 => Value::Float(f32::from_bits(self.u32()?)),
                4 => Value::Str(self.wstr()?),
                kind => {
                    return Err(E4pError::AttrType {
                        kind,
                        name: an,
                        offset,
                    })
                }
            };
            attrs.push((an, value));
        }
        Ok(Node {
            kind,
            name,
            children,
            attrs,
        })
    }
}

impl Prototype {
    pub fn parse(data: &[u8]) -> Result<Prototype, E4pError> {
        let mut r = Reader { b: data, o: 0 };
        let path = r.wstr()?;
        let version = r.u32()?;
        let root = r.node(0)?;
        Ok(Prototype {
            path,
            version,
            root,
        })
    }

    /// Model file (`mod:Models/...v3o`), if the prototype has a visible model.
    /// How its animations are played.
    pub fn ways(&self) -> Vec<Way> {
        let list = self.root.child("animations");
        let all = list.into_iter().flat_map(|l| &l.children);
        all.filter_map(|a| {
            Some(Way {
                name: a.attr_str("name")?.to_lowercase(),
                looping: a.attr_i32("mode") == Some(1),
                speed: a.attr_f32("speed").filter(|s| *s > 0.0).unwrap_or(1.0),
            })
        })
        .collect()
    }

    /// What it does when nobody asks for anything else (`defanim`).
    pub fn default_animation(&self) -> Option<String> {
        let name = self.root.child("defanim")?.attr_str("name")?.to_lowercase();
        (!name.is_empty() && name != "none").then_some(name)
    }

    pub fn model_name(&self) -> Option<&str> {
        self.root
            .attr_str("ModelName")
            .filter(|s| !s.trim().is_empty())
    }

    /// Wheels, doors and other attached children.
    pub fn parts(&self) -> Vec<Part> {
        let mut out = Vec::new();
        for group in [
            "Children",
            "Wheels",
            "Doors",
            "Superstructures",
            "Walls",
            "Ceiling",
        ] {
            let Some(g) = self.root.child(group) else {
                continue;
            };
            for c in g
                .children
                .iter()
                .filter(|c| c.name.eq_ignore_ascii_case("Child"))
            {
                let Some(file) = c.attr_str("Filename").filter(|s| !s.is_empty()) else {
                    continue;
                };
                let mut rotation = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
                if let Some(rot) = c.attr_str("Rotation") {
                    let v: Vec<f32> = rot
                        .split_whitespace()
                        .filter_map(|s| s.parse().ok())
                        .collect();
                    if v.len() == 9 {
                        rotation.copy_from_slice(&v);
                    }
                }
                let steering = c
                    .child("VehicleWheel")
                    .and_then(|w| w.attr_f32("Steering"))
                    .is_some_and(|v| v != 0.0);
                let door = c.child("Door").map(|d| Door {
                    axis: ["AxisX", "AxisY", "AxisZ"].map(|a| d.attr_f32(a).unwrap_or(0.0)),
                    angle: d.attr_f32("OpenAngle").unwrap_or(90.0),
                    entrance: d.attr_f32("Entrance").is_some_and(|v| v != 0.0),
                    action: d.attr_f32("ActionType").unwrap_or(0.0) as i32,
                    shutter: d.attr_f32("Type") == Some(1.0),
                });
                out.push(Part {
                    steering,
                    door,
                    id: c.attr_f32("ID").unwrap_or(0.0) as i32,
                    group: group.to_string(),
                    name: c.attr_str("Name").unwrap_or_default().trim().to_lowercase(),
                    prototype: file.to_string(),
                    position: [
                        c.attr_f32("PosX").unwrap_or(0.0),
                        c.attr_f32("PosY").unwrap_or(0.0),
                        c.attr_f32("PosZ").unwrap_or(0.0),
                    ],
                    rotation,
                });
            }
        }
        out
    }

    /// What nobody walks or drives through; `None` when the file does not say.
    pub fn solids(&self) -> Option<Vec<Solid>> {
        let physics = self.root.child("PhysicsObject")?;
        let n = |c: &Node, k: &str| c.attr_f32(k).unwrap_or(0.0);
        let open: Vec<(i32, i32)> = self
            .root
            .child("RouterCollisions")
            .map(|r| {
                r.children
                    .iter()
                    .filter(|c| c.attr_f32("collision") == Some(0.0))
                    .map(|c| (n(c, "body") as i32, n(c, "geom") as i32))
                    .collect()
            })
            .unwrap_or_default();
        let named = |c: &&Node, k: &str| c.name.eq_ignore_ascii_case(k);
        let moved = ["modelTransX", "modelTransY", "modelTransZ"].map(|k| n(physics, k));
        let mut out = Vec::new();
        let bodies = physics.children.iter().filter(|c| named(c, "RigidBody"));
        for (b, body) in bodies.enumerate() {
            let geoms = body.children.iter().filter(|c| named(c, "Geom"));
            for (g, geom) in geoms.enumerate() {
                if open.contains(&(b as i32, g as i32)) {
                    continue;
                }
                let r = n(geom, "radius");
                let half = if r > 0.0 {
                    [r, r, n(geom, "length") / 2.0]
                } else {
                    ["width", "height", "length"].map(|k| n(geom, k) / 2.0)
                };
                let at = |i: usize, k: &str| moved[i] + n(body, k) + n(geom, k);
                out.push(Solid {
                    center: [at(0, "x"), at(1, "y"), at(2, "z")],
                    half,
                    // the names are those of an aeroplane standing on its tail
                    turn: ["Yaw", "Pitch", "Roll"].map(|k| n(geom, k)),
                    round: r > 0.0,
                });
            }
        }
        Some(out)
    }

    /// Houses: where a jump pad has to lie, relative to the house.
    pub fn jump_target(&self) -> Option<[f32; 3]> {
        let t = self.root.child("JumppadTarget")?;
        let used = t.attr_f32("IsUsed").is_some_and(|v| v != 0.0);
        used.then(|| ["PosX", "PosY", "PosZ"].map(|a| t.attr_f32(a).unwrap_or(0.0)))
    }

    /// Lights defined directly on this prototype (children have their own).
    /// Names of the commands the unit has (`[commands]/[command] name`),
    /// e.g. "MoveTo", "EmptyCar". They are the names of script objects.
    pub fn commands(&self) -> Vec<String> {
        self.root
            .child("commands")
            .map(|c| {
                c.children
                    .iter()
                    .filter_map(|n| n.attr_str("name").map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// An integer attribute of the prototype itself.
    pub fn int(&self, name: &str) -> Option<i32> {
        match self.root.attr(name)? {
            Value::Int(v) => Some(*v),
            Value::Float(f) => Some(*f as i32),
            _ => None,
        }
    }

    pub fn lights(&self) -> Vec<Light> {
        let Some(group) = self.root.child("lights") else {
            return Vec::new();
        };
        group
            .children
            .iter()
            .filter(|l| l.name.eq_ignore_ascii_case("light"))
            .map(|l| {
                let mut offset = [0.0; 3];
                if let Some(s) = l.attr_str("offset") {
                    for (o, v) in offset
                        .iter_mut()
                        .zip(s.split(',').filter_map(|v| v.trim().parse::<f32>().ok()))
                    {
                        *o = v;
                    }
                }
                let on = |n: &str| l.attr_f32(n).unwrap_or(0.0) != 0.0;
                let corners: Option<[[f32; 3]; 4]> = l
                    .child("points")
                    .and_then(|p| points(p).try_into().ok())
                    .filter(|_| on("radiate"));
                let map = l.attr_str("lightmap").unwrap_or("").to_lowercase();
                let group = l
                    .child("polydata")
                    .filter(|p| p.attr_f32("polygon").unwrap_or(0.0) != 0.0);
                let faces = group.iter().flat_map(|g| &g.children);
                Light {
                    shines: match l.attr_f32("lightvis").unwrap_or(0.0) as i32 {
                        1 => Shines::AtNight,
                        2 => Shines::SomeNights,
                        _ => Shines::Always,
                    },
                    pool: corners.map(|c| (map, c)),
                    panes: faces
                        .filter(|p| p.name.eq_ignore_ascii_case("litpolygon"))
                        .map(|p| {
                            let color = match p.attr("litpolycolor") {
                                Some(Value::Int(c)) => *c as u32,
                                _ => 0xFFFF_FFFF,
                            };
                            (color, points(p))
                        })
                        .filter(|p| p.1.len() >= 3)
                        .collect(),
                    offset,
                    color: match l.attr("color") {
                        Some(Value::Int(c)) => *c as u32,
                        _ => 0xFFFF_FFFF,
                    },
                    flash: Flash {
                        frequency: l.attr_f32("flashfreq").unwrap_or(0.0),
                        offset: l.attr_f32("flashoffs").unwrap_or(0.0),
                        limit: on("capintensity").then(|| l.attr_f32("ilimit").unwrap_or(0.5)),
                    },
                    corona_picture: l.attr_str("coronatex").unwrap_or("").to_string(),
                    corona_size: l.attr_f32("coronasize").unwrap_or(20.0),
                    kind: l.attr_f32("lighttype").unwrap_or(0.0) as i32,
                    corona: l.attr_f32("corona").unwrap_or(1.0) != 0.0,
                }
            })
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn wstr(out: &mut Vec<u8>, s: &str) {
        let u: Vec<u16> = s.encode_utf16().collect();
        out.extend_from_slice(&(u.len() as u32).to_le_bytes());
        for c in u {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    fn u32(out: &mut Vec<u8>, v: u32) {
        out.extend_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn parses_tree() {
        let mut b = Vec::new();
        wstr(&mut b, "mod:Prototypes/Vehicles/x.e4p");
        u32(&mut b, 1);
        // root
        u32(&mut b, 1);
        wstr(&mut b, "Prototype");
        u32(&mut b, 1); // one child: Wheels
        {
            u32(&mut b, 1);
            wstr(&mut b, "Wheels");
            u32(&mut b, 1);
            {
                u32(&mut b, 1);
                wstr(&mut b, "Child");
                u32(&mut b, 0);
                u32(&mut b, 3);
                wstr(&mut b, "Filename");
                u32(&mut b, 4);
                wstr(&mut b, "mod:Prototypes/Vehicles/x_wheel.e4p");
                wstr(&mut b, "PosX");
                u32(&mut b, 2);
                b.extend_from_slice(&76.5f32.to_le_bytes());
                wstr(&mut b, "Rotation");
                u32(&mut b, 4);
                wstr(&mut b, "-1 0 0 0 -1 0 0 0 1");
            }
            u32(&mut b, 0);
        }
        u32(&mut b, 2);
        wstr(&mut b, "ModelName");
        u32(&mut b, 4);
        wstr(&mut b, "mod:Models/Vehicles/x.v3o");
        wstr(&mut b, "NumPassengers");
        u32(&mut b, 1);
        u32(&mut b, 4);

        let p = Prototype::parse(&b).unwrap();
        assert_eq!(p.path, "mod:Prototypes/Vehicles/x.e4p");
        assert_eq!(p.model_name(), Some("mod:Models/Vehicles/x.v3o"));
        assert_eq!(p.root.attr("NumPassengers"), Some(&Value::Int(4)));
        let parts = p.parts();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].prototype, "mod:Prototypes/Vehicles/x_wheel.e4p");
        assert_eq!(parts[0].position, [76.5, 0.0, 0.0]);
        assert_eq!(parts[0].rotation[0], -1.0);
    }

    #[test]
    fn blue_light_detection() {
        let blue = Light {
            offset: [0.0; 3],
            color: (-16112756i32) as u32, // as in itw.e4p
            flash: Flash {
                frequency: 2.0,
                offset: 0.3,
                limit: Some(0.7),
            },
            corona_picture: String::new(),
            corona_size: 70.0,
            kind: 2,
            corona: true,
            shines: Shines::Always,
            pool: None,
            panes: Vec::new(),
        };
        assert!(blue.is_emergency());
        let indicator = Light {
            color: (-9556636i32) as u32,
            kind: 9,
            ..blue.clone()
        };
        assert!(!indicator.is_emergency());
        let at = |f: &Flash, t: i32| f.is_lit(t as f32 / 1000.0);
        let lit = (0..1000).filter(|t| at(&blue.flash, *t)).count();
        assert!((250..450).contains(&lit), "{lit}");
        let other = Flash {
            offset: 1.3,
            ..blue.flash
        };
        assert!((0..3000).all(|t| !(at(&blue.flash, t) && at(&other, t))));
        let steady = Flash {
            frequency: 0.0,
            ..blue.flash
        };
        assert!((0..100).all(|t| at(&steady, t)));
    }

    #[test]
    fn truncated_is_error() {
        let mut b = Vec::new();
        wstr(&mut b, "x");
        assert!(Prototype::parse(&b).is_err());
    }
}
