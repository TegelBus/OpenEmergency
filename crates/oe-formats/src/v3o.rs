//! V3O models (Trinigy Vision 7 ASCII model export, `[VNUM=1.43]`).
//!
//! After unpacking (see [`crate::packed`]) a model is plain text. Lines
//! starting with `//` are exporter comments, `[KEY=VALUE]` lines form a header,
//! and every other line is a comma-separated record whose first field is a tag:
//!
//! | tag    | meaning                                                         |
//! |--------|-----------------------------------------------------------------|
//! | `SRF`  | surface/material: name, texture file, render flags              |
//! | `D`    | vertex: position (×100), normal (×256), UV (×1024), 4 extra ints|
//! | `BP`   | blended (skinned) vertex                                        |
//! | `P`    | polygon: vertex count, 1-based indices, …, 1-based surface (#9) |
//! | `BOX`  | bounding box (integers)                                         |
//! | `N`    | bounding sphere: center xyz + radius                            |
//! | `CBOX` | collision box (floats)                                          |
//! | `K`    | bone / skeleton keyframe data                                   |
//! | `M`    | muscle (morph) animation: name, length                          |
//! | `A`    | muscle animation frame data                                     |
//!
//! Records this parser does not interpret yet are kept in [`Model::extra`]
//! so nothing is lost when a model is read and written back.

use std::collections::BTreeMap;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum V3oError {
    #[error("line {line}: {msg}")]
    Parse { line: usize, msg: String },
    #[error("missing [VNUM] header, this is not a V3O model")]
    NoVersion,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    pub name: String,
    /// Texture file name as written in the model, e.g. `itw_normal.dds`.
    pub texture: String,
    /// All fields after the tag, unparsed, for round-tripping.
    pub raw: Vec<String>,
}

impl Surface {
    /// Field 7 (behind the 517): 2 when the alpha channel of the texture
    /// makes holes, 0 when it stands for something else, like shine.
    pub fn see_through(&self) -> bool {
        self.raw.get(6).is_none_or(|f| f.trim() != "0")
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    /// Remaining integer fields (meaning not yet known).
    pub extra: [i32; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Polygon {
    /// 0-based vertex indices.
    pub indices: Vec<u32>,
    /// 0-based index into [`Model::surfaces`].
    pub surface: u32,
    pub raw: Vec<i32>,
}

/// Any record that is kept as-is.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub tag: String,
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    /// Value of `[VNUM=...]`, e.g. `1.43`.
    pub version: String,
    /// All other `[KEY=VALUE]` lines. Flags like `[MUSCLE]` have an empty value.
    pub header: BTreeMap<String, String>,
    pub surfaces: Vec<Surface>,
    pub vertices: Vec<Vertex>,
    pub polygons: Vec<Polygon>,
    /// Bounding box in model units (min xyz, max xyz).
    pub bounding_box: Option<[f32; 6]>,
    /// Bounding sphere (center xyz, radius).
    pub bounding_sphere: Option<[f32; 4]>,
    /// Collision box (min xyz, max xyz).
    pub collision_box: Option<[f32; 6]>,
    /// Records not interpreted yet (`BP`, `K`, `M`, `A`, unknown tags).
    pub extra: Vec<Record>,
}

/// A bone of a skinned model (`K` record).
#[derive(Debug, Clone, PartialEq)]
pub struct Bone {
    pub name: String,
    /// Index of the parent bone, `None` for the root (`anchor`).
    pub parent: Option<usize>,
    /// (vertex index, weight 0..1) of the vertices this bone moves.
    pub weights: Vec<(u32, f32)>,
}

/// Second copy of a vertex that two bones share (`BP` record): its position
/// and normal in the space of `bone`.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub vertex: u32,
    pub bone: usize,
}

pub const POSITION_SCALE: f32 = 100.0;
pub const NORMAL_SCALE: f32 = 256.0;
pub const UV_SCALE: f32 = 1024.0;

impl Model {
    /// Bones of a skinned model, in file order (empty for rigid models).
    pub fn bones(&self) -> Vec<Bone> {
        self.extra
            .iter()
            .filter(|r| r.tag == "K")
            .filter_map(|r| {
                let name = r.fields.first()?.clone();
                let ints: Vec<i64> = r.fields[1..]
                    .iter()
                    .map(|f| f.trim().parse::<i64>().unwrap_or(0))
                    .collect();
                let parent = (*ints.first()? as usize).checked_sub(1);
                // parent, sibling, child, 6 bounds, 16 matrix, 8 zero, count
                let n = *ints.get(33)? as usize;
                let weights = (0..n)
                    .filter_map(|i| {
                        let v = *ints.get(34 + 2 * i)?;
                        let w = *ints.get(35 + 2 * i)?;
                        Some(((v - 1).max(0) as u32, w as f32 / 1024.0))
                    })
                    .collect();
                Some(Bone {
                    name,
                    parent,
                    weights,
                })
            })
            .collect()
    }

    /// Positions of shared vertices in their second bone (`BP` records).
    pub fn blend_vertices(&self) -> Vec<BlendVertex> {
        self.extra
            .iter()
            .filter(|r| r.tag == "BP")
            .filter_map(|r| {
                let v: Vec<f32> = r
                    .fields
                    .iter()
                    .map(|f| f.trim().parse::<f32>().unwrap_or(0.0))
                    .collect();
                if v.len() < 8 {
                    return None;
                }
                Some(BlendVertex {
                    position: [
                        v[0] / POSITION_SCALE,
                        v[1] / POSITION_SCALE,
                        v[2] / POSITION_SCALE,
                    ],
                    normal: [
                        v[3] / NORMAL_SCALE,
                        v[4] / NORMAL_SCALE,
                        v[5] / NORMAL_SCALE,
                    ],
                    vertex: (v[6] as u32).saturating_sub(1),
                    bone: (v[7] as usize).saturating_sub(1),
                })
            })
            .collect()
    }

    /// Parse a model from the (already unpacked) file contents.
    ///
    /// The game's files are Windows-1252; any byte sequence is accepted.
    pub fn parse(data: &[u8]) -> Result<Self, V3oError> {
        let text: String = data.iter().map(|&b| b as char).collect();
        Self::parse_str(&text)
    }

    pub fn parse_str(text: &str) -> Result<Self, V3oError> {
        let mut m = Model::default();
        let mut have_version = false;

        for (i, raw_line) in text.lines().enumerate() {
            let line_no = i + 1;
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            // one model has something in front of its first header
            let line = line.find("[VNUM=").map_or(line, |at| &line[at..]);
            if let Some(inner) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                let (k, v) = inner.split_once('=').unwrap_or((inner, ""));
                if k == "VNUM" {
                    m.version = v.to_string();
                    have_version = true;
                } else {
                    m.header.insert(k.to_string(), v.to_string());
                }
                continue;
            }

            let mut parts = line.split(',').map(str::trim);
            let tag = parts.next().unwrap_or_default();
            let fields: Vec<&str> = parts.collect();
            let err = |msg: String| V3oError::Parse { line: line_no, msg };

            match tag {
                "SRF" => {
                    if fields.len() < 5 {
                        return Err(err("SRF record too short".into()));
                    }
                    m.surfaces.push(Surface {
                        name: fields[0].to_string(),
                        texture: fields[4].to_string(),
                        raw: fields.iter().map(|s| s.to_string()).collect(),
                    });
                }
                "D" => {
                    // some editors leave out the last ones
                    let mut v = ints(&fields, 8).map_err(err)?;
                    v.resize(v.len().max(12), 0);
                    m.vertices.push(Vertex {
                        position: [
                            v[0] as f32 / POSITION_SCALE,
                            v[1] as f32 / POSITION_SCALE,
                            v[2] as f32 / POSITION_SCALE,
                        ],
                        normal: [
                            v[3] as f32 / NORMAL_SCALE,
                            v[4] as f32 / NORMAL_SCALE,
                            v[5] as f32 / NORMAL_SCALE,
                        ],
                        uv: [v[6] as f32 / UV_SCALE, v[7] as f32 / UV_SCALE],
                        extra: [v[8], v[9], v[10], v[11]],
                    });
                }
                "P" => {
                    let v = ints(&fields, 9).map_err(err)?;
                    let n = v[0];
                    if n < 3 || 1 + n as usize > v.len() {
                        return Err(err(format!("polygon with {n} vertices")));
                    }
                    let mut indices = Vec::with_capacity(n as usize);
                    for &idx in &v[1..=n as usize] {
                        if idx < 1 {
                            return Err(err(format!("vertex index {idx} (expected 1-based)")));
                        }
                        indices.push(idx as u32 - 1);
                    }
                    let surface = v[8].max(1) as u32 - 1;
                    m.polygons.push(Polygon {
                        indices,
                        surface,
                        raw: v,
                    });
                }
                "BOX" => {
                    let v = ints(&fields, 6).map_err(err)?;
                    m.bounding_box = Some(std::array::from_fn(|i| v[i] as f32));
                }
                "N" => {
                    let v = ints(&fields, 4).map_err(err)?;
                    m.bounding_sphere = Some(std::array::from_fn(|i| v[i] as f32));
                }
                "CBOX" => {
                    let v = floats(&fields, 6).map_err(err)?;
                    m.collision_box = Some(std::array::from_fn(|i| v[i]));
                }
                _ => m.extra.push(Record {
                    tag: tag.to_string(),
                    fields: fields.iter().map(|s| s.to_string()).collect(),
                }),
            }
        }

        // some mods leave out the header
        if !have_version && m.polygons.is_empty() {
            return Err(V3oError::NoVersion);
        }
        m.validate()?;
        Ok(m)
    }

    fn validate(&self) -> Result<(), V3oError> {
        let nv = self.vertices.len() as u32;
        for (i, p) in self.polygons.iter().enumerate() {
            if let Some(&bad) = p.indices.iter().find(|&&ix| ix >= nv) {
                return Err(V3oError::Parse {
                    line: 0,
                    msg: format!("polygon {i} uses vertex {} but model has {nv}", bad + 1),
                });
            }
        }
        Ok(())
    }

    /// Value of a numeric header such as `NUMVERTICES`.
    pub fn header_num(&self, key: &str) -> Option<usize> {
        self.header.get(key)?.parse().ok()
    }

    /// Number of triangles after fanning polygons with more than 3 vertices.
    pub fn triangle_count(&self) -> usize {
        self.polygons.iter().map(|p| p.indices.len() - 2).sum()
    }

    /// Export as Wavefront OBJ (opens in Blender and most 3D viewers).
    ///
    /// The game is Z-up; OBJ viewers usually expect Y-up, so Y and Z are swapped.
    pub fn to_obj(&self, name: &str) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        let _ = writeln!(s, "# exported by OpenEmergency\no {name}");
        for v in &self.vertices {
            let [x, y, z] = v.position;
            let _ = writeln!(s, "v {x} {z} {}", -y);
        }
        for v in &self.vertices {
            let [x, y] = v.uv;
            let _ = writeln!(s, "vt {x} {}", 1.0 - y);
        }
        for v in &self.vertices {
            let [x, y, z] = v.normal;
            let _ = writeln!(s, "vn {x} {z} {}", -y);
        }
        let mut current = u32::MAX;
        for p in &self.polygons {
            if p.surface != current {
                current = p.surface;
                let mat = self
                    .surfaces
                    .get(current as usize)
                    .map(|s| s.name.as_str())
                    .unwrap_or("default");
                let _ = writeln!(s, "usemtl {mat}");
            }
            s.push('f');
            for &i in &p.indices {
                let i = i + 1;
                let _ = write!(s, " {i}/{i}/{i}");
            }
            s.push('\n');
        }
        s
    }
}

fn ints(fields: &[&str], min: usize) -> Result<Vec<i32>, String> {
    if fields.len() < min {
        return Err(format!(
            "expected at least {min} fields, got {}",
            fields.len()
        ));
    }
    fields
        .iter()
        .map(|f| {
            f.parse::<i32>()
                .map_err(|_| format!("not an integer: {f:?}"))
        })
        .collect()
}

fn floats(fields: &[&str], min: usize) -> Result<Vec<f32>, String> {
    if fields.len() < min {
        return Err(format!(
            "expected at least {min} fields, got {}",
            fields.len()
        ));
    }
    fields
        .iter()
        .map(|f| f.parse::<f32>().map_err(|_| format!("not a number: {f:?}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // A hand-written model in the same layout as the game files.
    const QUAD: &str = "[VNUM=1.43]\r\n\
// <OPTIONS>\r\n\
[NUMSURFACES=1]\r\n\
[NUMVERTICES=4]\r\n\
[NUMPOLYGONS=2]\r\n\
\r\n\
SRF, test, 0, 0, 0, test.dds, 517, 0, 0, 0, , 0, 0, 0, 76, 76, 76, 0, 0\r\n\
D, 0, 0, 0, 0, 0, 256, 0, 0, 0, 0, 0, 0\r\n\
D, 100, 0, 0, 0, 0, 256, 1024, 0, 0, 0, 0, 0\r\n\
D, 100, 100, 0, 0, 0, 256, 1024, 1024, 0, 0, 0, 0\r\n\
D, 0, 100, 0, 0, 0, 256, 0, 1024, 0, 0, 0, 0\r\n\
P, 3, 1, 2, 3, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0\r\n\
P, 3, 1, 3, 4, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0\r\n\
BOX, 0, 0, 0, 1, 1, 0\r\n\
N, 0, 0, 0, 1\r\n\
CBOX, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0\r\n\
M, open, 400\r\n";

    #[test]
    fn takes_what_the_game_takes() {
        let bare: String = QUAD
            .lines()
            .filter(|l| !l.starts_with('['))
            .map(|l| match l.strip_prefix("D") {
                Some(_) => format!("{}\n", l.strip_suffix(", 0").unwrap()),
                None => format!("{l}\n"),
            })
            .collect();
        let m = Model::parse_str(&bare).unwrap();
        assert_eq!((m.vertices.len(), m.polygons.len()), (4, 2));
        assert!(Model::parse_str(&format!("ben{QUAD}")).is_ok());
        assert!(Model::parse_str("something else").is_err());
    }

    #[test]
    fn parses_bones() {
        let text = "[VNUM=1.43]\nK, anchor, 0, 0, 2, 0,0,0,0,0,0, 16384,0,0,0,0,16384,0,0,0,0,16384,0,0,0,0,16384, 0,0,0,0,0,0,0,0, 0\n\
K, pelvis, 1, 0, 0, 0,0,0,0,0,0, 16384,0,0,0,0,16384,0,0,0,0,16384,0,0,0,0,16384, 0,0,0,0,0,0,0,0, 2, 1, 512, 3, 1024\n\
BP, 100, 200, 300, 0, 256, 0, 1, 2\n";
        let m = Model::parse_str(text).unwrap();
        let b = m.bones();
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].parent, None);
        assert_eq!(b[1].parent, Some(0));
        assert_eq!(b[1].weights, vec![(0, 0.5), (2, 1.0)]);
        let bp = m.blend_vertices();
        assert_eq!(bp[0].position, [1.0, 2.0, 3.0]);
        assert_eq!((bp[0].vertex, bp[0].bone), (0, 1));
    }

    #[test]
    fn surface_says_whether_it_is_see_through() {
        let solid = Model::parse_str(QUAD).unwrap();
        assert!(!solid.surfaces[0].see_through());
        let leaves = Model::parse_str(&QUAD.replace("517, 0,", "517, 2,")).unwrap();
        assert!(leaves.surfaces[0].see_through());
    }

    #[test]
    fn parses_quad() {
        let m = Model::parse_str(QUAD).unwrap();
        assert_eq!(m.version, "1.43");
        assert_eq!(m.header_num("NUMVERTICES"), Some(4));
        assert_eq!(m.surfaces[0].texture, "test.dds");
        assert_eq!(m.vertices.len(), 4);
        assert_eq!(m.vertices[2].position, [1.0, 1.0, 0.0]);
        assert_eq!(m.vertices[0].normal, [0.0, 0.0, 1.0]);
        assert_eq!(m.vertices[2].uv, [1.0, 1.0]);
        assert_eq!(m.polygons[1].indices, vec![0, 2, 3]);
        assert_eq!(m.polygons[1].surface, 0);
        assert_eq!(m.triangle_count(), 2);
        assert_eq!(m.collision_box, Some([0.0, 0.0, 0.0, 1.0, 1.0, 0.0]));
        assert_eq!(m.extra[0].tag, "M");
    }

    #[test]
    fn rejects_out_of_range_index() {
        let bad = QUAD.replace("P, 3, 1, 3, 4", "P, 3, 1, 3, 9");
        assert!(Model::parse_str(&bad).is_err());
    }

    #[test]
    fn requires_version() {
        assert!(matches!(
            Model::parse_str("D, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0"),
            Err(V3oError::NoVersion)
        ));
    }

    #[test]
    fn obj_export_has_faces() {
        let obj = Model::parse_str(QUAD).unwrap().to_obj("quad");
        assert!(obj.contains("usemtl test"));
        assert_eq!(obj.lines().filter(|l| l.starts_with("f ")).count(), 2);
    }
}
