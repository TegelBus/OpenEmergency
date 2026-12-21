//! Maps (`.e4m`, magic `EM3M`, shared with Emergency 3).
//!
//! ```text
//! "EM3M"  u32 version (0x103)  u32 sub_version (291, 292 adds one byte)
//! [u8 if sub_version >= 292]   u32 unknown   u32 width (513)   u32 height (513)
//! u16 heights[width * height]            row 0 = north (+Y)
//! astr ground texture                   e.g. "mod:Maps/freeplay.eft"
//! u8
//! 2 x border polygon: u32 kind (0x102), u32 n, n x (f32 x,y,z), u32, f32 bbox[6]
//!     the outer map border and the inner (camera) border
//! u32 object_count   u32 table_count   table_count x wstr0 prototype path
//! object records (variable layout per object type)
//! ```
//!
//! The height map covers x, y in [-16384, 16384] (cm), 64 cm per cell, and
//! `z = h * 0.06 - 1981.1875` (h = 20000 is the usual ground level, -781.19).
//!
//! Object records are not fully decoded yet. Every object has its prototype
//! path (wstr0) followed by 4 bytes, a position (3 x f32) and a row-major 3x3
//! rotation (9 x f32). The loader finds objects by that pattern; on every map
//! tested the number found equals `object_count`.

use thiserror::Error;

pub const WORLD_HALF_SIZE: f32 = 16384.0;
pub const HEIGHT_SCALE: f32 = 0.06;
pub const HEIGHT_OFFSET: f32 = -1981.1875;

#[derive(Debug, Error)]
pub enum E4mError {
    #[error("not an Emergency map (bad magic)")]
    BadMagic,
    #[error("unexpected end of file at {0:#x}")]
    Eof(usize),
    #[error("unsupported map layout: {0}")]
    Layout(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Border {
    pub points: Vec<[f32; 3]>,
    /// min xyz, max xyz
    pub bounds: [f32; 6],
}

/// A terrain-class area (virtual object): water, road, rails, no-go zones…
/// The polygon's z values are the surface height (used for water).
#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    /// Name of the virtual object, e.g. "park" (scripts find it by name).
    pub name: String,
    /// Terrain class as named by the game, e.g. "Deep Water", "Road".
    pub class: String,
    /// The polygon lies at the bottom of the area (e.g. the river bed).
    pub points: Vec<[f32; 3]>,
    /// Height of the area above its polygon; for water this is the depth,
    /// so the water surface is at `points[i].z + height`.
    pub height: f32,
}

impl Area {
    pub fn is_water(&self) -> bool {
        self.class.to_lowercase().contains("water")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MapObject {
    /// Name given in the editor ("Unnamed" when none), used by scripts.
    pub name: String,
    pub prototype: String,
    pub position: [f32; 3],
    /// Row-major 3x3 rotation.
    pub rotation: [f32; 9],
    /// Commands set on this object in the editor (they replace the
    /// prototype's), e.g. the alarm commands of a mod's dispatch person.
    pub commands: Option<Vec<String>>,
}

/// The command list stored after an object's transform: `u32 count`, then
/// `count` times `u32 len, len ASCII bytes, 0`. It follows the idle
/// animation name a little after the floats.
fn commands_after(b: &[u8], pos: usize) -> Option<Vec<String>> {
    for q in pos..(pos + 160).min(b.len().saturating_sub(4)) {
        let count = u32::from_le_bytes(b[q..q + 4].try_into().ok()?) as usize;
        if !(1..=100).contains(&count) {
            continue;
        }
        let mut r = q + 4;
        let mut out = Vec::new();
        for _ in 0..count {
            if r + 4 > b.len() {
                break;
            }
            let n = u32::from_le_bytes(b[r..r + 4].try_into().ok()?) as usize;
            if !(1..64).contains(&n) || r + 5 + n > b.len() {
                break;
            }
            let s = &b[r + 4..r + 4 + n];
            if !s.iter().all(|c| (33..127).contains(c)) || b[r + 4 + n] != 0 {
                break;
            }
            out.push(String::from_utf8_lossy(s).into_owned());
            r += 5 + n;
        }
        if out.len() == count {
            return Some(out);
        }
    }
    None
}

#[derive(Debug, Clone)]
pub struct Map {
    pub version: u32,
    pub sub_version: u32,
    pub width: usize,
    pub height: usize,
    pub heights: Vec<u16>,
    pub ground_texture: String,
    pub borders: Vec<Border>,
    pub object_count: u32,
    pub prototypes: Vec<String>,
    pub objects: Vec<MapObject>,
    pub areas: Vec<Area>,
}

struct Reader<'a> {
    b: &'a [u8],
    o: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], E4mError> {
        let s = self
            .b
            .get(self.o..self.o + n)
            .ok_or(E4mError::Eof(self.o))?;
        self.o += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, E4mError> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, E4mError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, E4mError> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn astr(&mut self) -> Result<String, E4mError> {
        let n = self.u32()? as usize;
        if n > 4096 {
            return Err(E4mError::Layout(format!(
                "string of {n} bytes at {:#x}",
                self.o
            )));
        }
        Ok(self.take(n)?.iter().map(|&c| c as char).collect())
    }
    /// UTF-16 string with a 0 terminator that is not counted in the length.
    fn wstr0(&mut self) -> Result<String, E4mError> {
        let n = self.u32()? as usize;
        if n > 4096 {
            return Err(E4mError::Layout(format!(
                "string of {n} chars at {:#x}",
                self.o
            )));
        }
        let s = utf16(self.take(2 * n)?);
        self.take(2)?;
        Ok(s)
    }
}

fn utf16(b: &[u8]) -> String {
    let units: Vec<u16> = b
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    String::from_utf16_lossy(&units)
}

fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

impl Map {
    pub fn parse(data: &[u8]) -> Result<Map, E4mError> {
        if !data.starts_with(b"EM3M") {
            return Err(E4mError::BadMagic);
        }
        let mut r = Reader { b: data, o: 4 };
        let version = r.u32()?;
        let sub_version = r.u32()?;
        if sub_version >= 292 {
            r.u8()?;
        }
        let _unknown = r.u32()?;
        let width = r.u32()? as usize;
        let height = r.u32()? as usize;
        if width == 0 || height == 0 || width > 4097 || height > 4097 {
            return Err(E4mError::Layout(format!("height map {width}x{height}")));
        }
        let heights: Vec<u16> = r
            .take(width * height * 2)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        let ground_texture = r.astr()?;
        r.u8()?;

        let mut borders = Vec::new();
        for _ in 0..2 {
            let _kind = r.u32()?;
            let n = r.u32()? as usize;
            if n > 10_000 {
                return Err(E4mError::Layout(format!("border with {n} points")));
            }
            let mut points = Vec::with_capacity(n);
            for _ in 0..n {
                points.push([r.f32()?, r.f32()?, r.f32()?]);
            }
            let _flags = r.u32()?;
            let mut bounds = [0.0; 6];
            for b in &mut bounds {
                *b = r.f32()?;
            }
            borders.push(Border { points, bounds });
        }

        let object_count = r.u32()?;
        let table_count = r.u32()? as usize;
        if table_count > 1_000_000 {
            return Err(E4mError::Layout(format!("{table_count} prototypes")));
        }
        let mut prototypes = Vec::with_capacity(table_count);
        for _ in 0..table_count {
            prototypes.push(r.wstr0()?);
        }
        let objects = find_objects(data, r.o);
        let areas = find_areas(data, r.o);
        Ok(Map {
            version,
            sub_version,
            width,
            height,
            heights,
            ground_texture,
            borders,
            object_count,
            prototypes,
            objects,
            areas,
        })
    }

    /// Ground height (cm) at world position x, y, bilinear.
    pub fn height_at(&self, x: f32, y: f32) -> f32 {
        let (w, h) = (self.width, self.height);
        let u = ((x + WORLD_HALF_SIZE) / (2.0 * WORLD_HALF_SIZE) * (w - 1) as f32)
            .clamp(0.0, (w - 1) as f32 - 0.001);
        let v = ((WORLD_HALF_SIZE - y) / (2.0 * WORLD_HALF_SIZE) * (h - 1) as f32)
            .clamp(0.0, (h - 1) as f32 - 0.001);
        let (i, j) = (u as usize, v as usize);
        let (fu, fv) = (u - i as f32, v - j as f32);
        let at = |i: usize, j: usize| self.heights[j * w + i] as f32;
        let hgt = at(i, j) * (1.0 - fu) * (1.0 - fv)
            + at(i + 1, j) * fu * (1.0 - fv)
            + at(i, j + 1) * (1.0 - fu) * fv
            + at(i + 1, j + 1) * fu * fv;
        hgt * HEIGHT_SCALE + HEIGHT_OFFSET
    }

    /// Height of grid vertex (col, row) in cm.
    pub fn grid_height(&self, col: usize, row: usize) -> f32 {
        self.heights[row * self.width + col] as f32 * HEIGHT_SCALE + HEIGHT_OFFSET
    }

    /// World position of grid vertex (col, row).
    pub fn grid_xy(&self, col: usize, row: usize) -> [f32; 2] {
        let s = 2.0 * WORLD_HALF_SIZE;
        [
            -WORLD_HALF_SIZE + col as f32 / (self.width - 1) as f32 * s,
            WORLD_HALF_SIZE - row as f32 / (self.height - 1) as f32 * s,
        ]
    }

    /// The outer border's bounding box (min xyz, max xyz).
    pub fn bounds(&self) -> [f32; 6] {
        self.borders.first().map_or(
            [
                -WORLD_HALF_SIZE,
                -WORLD_HALF_SIZE,
                0.0,
                WORLD_HALF_SIZE,
                WORLD_HALF_SIZE,
                0.0,
            ],
            |b| b.bounds,
        )
    }
}

fn is_rotation(m: &[f32]) -> bool {
    (0..3).all(|r| {
        let l = m[3 * r] * m[3 * r] + m[3 * r + 1] * m[3 * r + 1] + m[3 * r + 2] * m[3 * r + 2];
        (l - 1.0).abs() < 0.02
    }) && (m[0] * m[3] + m[1] * m[4] + m[2] * m[5]).abs() < 0.02
}

/// Find object placements after the prototype table (see module docs).
/// The name in front of an object or virtual object record: a length-
/// prefixed UTF-16 string, its terminator, then a bounding box (6 floats).
/// The last such string between `lo` and `pos` wins.
fn name_before(b: &[u8], pos: usize, lo: usize) -> Option<String> {
    let mut best = None;
    let from = lo.max(pos.saturating_sub(220));
    for k in from..pos.saturating_sub(4) {
        let n = u32::from_le_bytes(b[k..k + 4].try_into().unwrap()) as usize;
        if !(1..64).contains(&n) {
            continue;
        }
        let e = k + 4 + 2 * n;
        if e + 2 + 24 > pos {
            continue;
        }
        let s = &b[k + 4..e];
        if s.chunks(2).any(|c| c[1] != 0 || !(32..127).contains(&c[0])) {
            continue;
        }
        if b[e..e + 2] != [0, 0] {
            continue;
        }
        if (0..6).all(|q| {
            let v = f32_at(b, e + 2 + 4 * q);
            v.is_finite() && v.abs() < 1.0e6
        }) {
            best = Some(utf16(s));
        }
    }
    best
}

fn find_objects(b: &[u8], start: usize) -> Vec<MapObject> {
    let needle: Vec<u8> = "mod:"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let mut out = Vec::new();
    let mut i = start + 4;
    let mut last_end = start;
    while i + needle.len() <= b.len() {
        // strings are not aligned, so scan byte by byte
        if b[i..i + needle.len()] != needle[..] {
            i += 1;
            continue;
        }
        let n = u32::from_le_bytes(b[i - 4..i].try_into().unwrap()) as usize;
        let end = i + 2 * n + 2;
        // 4 unknown bytes, then 12 floats
        if (5..400).contains(&n) && end + 4 + 48 <= b.len() {
            let name = utf16(&b[i..i + 2 * n]);
            if name.to_lowercase().ends_with(".e4p") {
                let f: Vec<f32> = (0..12).map(|k| f32_at(b, end + 4 + 4 * k)).collect();
                if f.iter().all(|v| v.is_finite() && v.abs() < 1.0e6) && is_rotation(&f[3..]) {
                    let label =
                        name_before(b, i - 4, last_end).unwrap_or_else(|| "Unnamed".to_string());
                    out.push(MapObject {
                        name: label,
                        prototype: name,
                        position: [f[0], f[1], f[2]],
                        rotation: f[3..12].try_into().unwrap(),
                        commands: commands_after(b, end + 4 + 48),
                    });
                    i = end + 4 + 48;
                    last_end = i;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Find terrain-class areas after the prototype table.
///
/// Each one ends with: `u32 len, len bytes class name, u8 0, u32 0x102,
/// u32 n, n x (f32 x, y, z)` — the same polygon layout as the map borders.
fn find_areas(b: &[u8], start: usize) -> Vec<Area> {
    const MARK: [u8; 5] = [0x00, 0x02, 0x01, 0x00, 0x00];
    let mut out = Vec::new();
    let mut i = start;
    while i + MARK.len() + 4 <= b.len() {
        if b[i..i + MARK.len()] != MARK {
            i += 1;
            continue;
        }
        let end = i;
        let mut class = None;
        let mut height = 0.0;
        for len in 1..48usize {
            if end < len + 8 {
                break;
            }
            let s = end - len;
            let n = u32::from_le_bytes(b[s - 4..s].try_into().unwrap()) as usize;
            if n == len && b[s..end].iter().all(|c| (32..127).contains(c)) {
                class = Some(b[s..end].iter().map(|&c| c as char).collect::<String>());
                let h = f32_at(b, s - 8);
                if h.is_finite() && h.abs() < 100_000.0 {
                    height = h;
                }
                break;
            }
        }
        let o = i + MARK.len();
        let count = u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
        if let Some(class) = class.filter(|c| !c.starts_with("mod:")) {
            if (3..20_000).contains(&count) && o + 4 + count * 12 <= b.len() {
                let points: Vec<[f32; 3]> = (0..count)
                    .map(|k| {
                        let p = o + 4 + k * 12;
                        [f32_at(b, p), f32_at(b, p + 4), f32_at(b, p + 8)]
                    })
                    .collect();
                if points
                    .iter()
                    .flatten()
                    .all(|v| v.is_finite() && v.abs() < 1.0e6)
                {
                    // the class string starts `class.len()` bytes before
                    // the mark, after its u32 length
                    let class_start = end - class.len() - 4;
                    out.push(Area {
                        name: name_before(b, class_start, i.saturating_sub(4000))
                            .unwrap_or_default(),
                        class,
                        points,
                        height,
                    });
                    i = o + 4 + count * 12;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wstr0(out: &mut Vec<u8>, s: &str) {
        let u: Vec<u16> = s.encode_utf16().collect();
        out.extend_from_slice(&(u.len() as u32).to_le_bytes());
        for c in u {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.extend_from_slice(&[0, 0]);
    }

    fn sample_map(sub: u32) -> Vec<u8> {
        let mut b = b"EM3M".to_vec();
        let u = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
        let f = |b: &mut Vec<u8>, v: f32| b.extend_from_slice(&v.to_le_bytes());
        u(&mut b, 0x103);
        u(&mut b, sub);
        if sub >= 292 {
            b.push(0);
        }
        u(&mut b, 1234);
        u(&mut b, 3);
        u(&mut b, 3);
        for k in 0..9u16 {
            b.extend_from_slice(&(20000 + k * 100).to_le_bytes());
        }
        u(&mut b, 16);
        b.extend_from_slice(b"mod:Maps/test.ef");
        b.push(0);
        for _ in 0..2 {
            u(&mut b, 0x102);
            u(&mut b, 4);
            for p in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                f(&mut b, p.0);
                f(&mut b, p.1);
                f(&mut b, 0.0);
            }
            u(&mut b, 0xffff_ff01);
            for v in [-1.0, -1.0, 0.0, 1.0, 1.0, 0.0] {
                f(&mut b, v);
            }
        }
        u(&mut b, 1);
        u(&mut b, 1);
        wstr0(&mut b, "mod:Prototypes/Objects/a.e4p");
        // one object record: some header, group, prototype, 4 bytes, pose.
        // The extra byte puts the strings at an odd offset, as in real maps.
        b.push(7);
        u(&mut b, 2);
        u(&mut b, 0x103);
        wstr0(&mut b, "Unnamed");
        wstr0(&mut b, "mod:Prototypes/Objects/a.e4p");
        u(&mut b, 0);
        for v in [
            100.0, -200.0, 5.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ] {
            f(&mut b, v);
        }
        u(&mut b, 0);
        // one water area, 200 deep
        f(&mut b, 200.0);
        u(&mut b, 10);
        b.extend_from_slice(b"Deep Water");
        b.push(0);
        u(&mut b, 0x102);
        u(&mut b, 3);
        for p in [(0.0, 0.0), (100.0, 0.0), (0.0, 100.0)] {
            f(&mut b, p.0);
            f(&mut b, p.1);
            f(&mut b, -1300.0);
        }
        u(&mut b, 0xffff_ff01);
        b
    }

    #[test]
    fn parses_header_and_objects() {
        for sub in [291, 292] {
            let m = Map::parse(&sample_map(sub)).unwrap();
            assert_eq!((m.width, m.height), (3, 3));
            assert_eq!(m.ground_texture, "mod:Maps/test.ef");
            assert_eq!(m.borders.len(), 2);
            assert_eq!(
                m.prototypes,
                vec!["mod:Prototypes/Objects/a.e4p".to_string()]
            );
            assert_eq!(m.objects.len(), 1);
            assert_eq!(m.objects[0].position, [100.0, -200.0, 5.0]);
            assert_eq!(m.objects[0].rotation[1], 1.0);
            assert_eq!(m.areas.len(), 1);
            assert_eq!(m.areas[0].class, "Deep Water");
            assert!(m.areas[0].is_water());
            assert_eq!(m.areas[0].points[1], [100.0, 0.0, -1300.0]);
            assert_eq!(m.areas[0].height, 200.0);
        }
    }

    #[test]
    fn heights() {
        let m = Map::parse(&sample_map(291)).unwrap();
        // centre vertex (1,1) = 20400
        assert!((m.height_at(0.0, 0.0) - (20400.0 * HEIGHT_SCALE + HEIGHT_OFFSET)).abs() < 0.01);
        // north-west corner is row 0, col 0
        assert_eq!(m.grid_xy(0, 0), [-WORLD_HALF_SIZE, WORLD_HALF_SIZE]);
        assert!((m.grid_height(0, 0) - (20000.0 * HEIGHT_SCALE + HEIGHT_OFFSET)).abs() < 0.01);
    }

    #[test]
    fn bad_magic() {
        assert!(matches!(Map::parse(b"NOPE"), Err(E4mError::BadMagic)));
    }
}
