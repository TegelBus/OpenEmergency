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

/// Half the width of a map of the original; see [`Map::half_size`].
pub const WORLD_HALF_SIZE: f32 = 16384.0;
/// Heights per side in a map of the original.
const USUAL_HEIGHTS: usize = 513;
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

    /// Does it count for somebody at height `z`? What closes off the bank
    /// below a bridge says nothing about the bridge.
    pub fn reaches(&self, z: f32) -> bool {
        const BELOW: f32 = 100.0;
        const ABOVE: f32 = 25.0;
        if self.height <= 0.0 {
            return true;
        }
        let all = self.points.iter().map(|p| p[2]);
        let (lo, hi) = all.fold((f32::MAX, f32::MIN), |(a, b), z| (a.min(z), b.max(z)));
        (lo - BELOW..=hi + self.height + ABOVE).contains(&z)
    }
}

/// A place that tells the script when something gets there.
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub name: String,
    /// What sets it off, see the constants below.
    pub kind: u32,
    /// With [`Trigger::NAMED`]: only things with this name.
    pub only: String,
    pub points: Vec<[f32; 3]>,
    pub height: f32,
}

impl Trigger {
    pub const OBJECTS: u32 = 1;
    pub const VEHICLES: u32 = 2;
    pub const PERSONS: u32 = 4;
    pub const NAMED: u32 = 8;
    pub const SQUAD_VEHICLES: u32 = 16;
    pub const SQUAD_PERSONS: u32 = 32;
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
    /// `Flags` of this very object; the editor can change them.
    pub flags: Option<i32>,
    /// Fire points (`ID` of the `FireChild`) that burn from the start.
    pub burning: Vec<i32>,
    /// For persons: how they are at the start.
    pub person: Option<PersonStart>,
    /// For persons: the group of texts they pick from when spoken to.
    pub talk: Option<String>,
    /// For vehicles and persons: the path of the map they go along.
    pub route: Option<String>,
    /// For persons: the path they flee along.
    pub flight: Option<String>,
    /// For vehicles: the name of the person who is stuck in it.
    pub trapped: Option<String>,
    /// For things: the name of the person who lies under it.
    pub pins: Option<String>,
    /// For persons: what they do when nothing else is asked of them, as an
    /// animation (`talkto`, `sit`).
    pub pose: Option<String>,
}

/// One part of the result of a mission: up to the least all is well, from
/// the most on nothing is left; `share` is its percentage of the whole.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Range {
    pub least: u32,
    pub most: u32,
    pub share: u32,
}

/// What the result of a mission is made of. The injured and the dead count
/// from the start: those the map has lying there are in it too.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Scoring {
    pub injured: Range,
    pub dead: Range,
    pub houses: Range,
    pub vehicles: Range,
    pub objects: Range,
    /// Minutes.
    pub time: Range,
    pub budget: Range,
}

/// `7 x (u32 least, u32 most, u32 percent), u32 medal, u32 its percentage`,
/// close to the end, before a table of 256 x 256 bytes.
fn find_scoring(b: &[u8]) -> Option<Scoring> {
    const SIZE: usize = 23 * 4;
    let end = b.len().checked_sub(0x10000 + SIZE)?;
    (end.saturating_sub(4096)..=end).rev().find_map(|o| {
        let n = |i: usize| {
            let at = o + 4 * i;
            u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
        };
        if n(21) > 6 || n(22) > 100 {
            return None;
        }
        let part = |i: usize| Range {
            least: n(3 * i),
            most: n(3 * i + 1),
            share: n(3 * i + 2),
        };
        let all: [Range; 7] = std::array::from_fn(part);
        let fine = |r: &Range| r.least <= r.most && r.most < 10_000_000 && r.share <= 100;
        let whole = all.iter().filter(|r| fine(r)).map(|r| r.share).sum::<u32>();
        (all.iter().all(fine) && whole == 100).then(|| Scoring {
            injured: all[0],
            dead: all[1],
            houses: all[2],
            vehicles: all[3],
            objects: all[4],
            time: all[5],
            budget: all[6],
        })
    })
}

/// How the editor left a person.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PersonStart {
    /// `PERSONSTATE_…`: 0 well, 1 injured, 3 dead.
    pub state: u8,
    /// 0 for the injured, 1000 for everybody else.
    pub health: f32,
    /// What is left of the life of an injured person, 0..1000.
    pub life: f32,
    /// `INJUREREASON_…`
    pub reason: u8,
    /// `EQUIP_…`: what they have in their hands.
    pub equipment: u32,
    /// Life an injured person loses in a second.
    pub drain: f32,
    /// The same while they have something dangerous on them.
    pub poison: f32,
    /// Life they win in a second with a doctor.
    pub gain: f32,
    /// `ROLE_…`: 1 civilian, 2 squad, 3 gangster, 4 drowning, 5 animal.
    pub role: Option<i32>,
    /// `BEHAVIOUR_…`, one row of numbers per role.
    pub behaviour: i32,
}

/// Something that burns or can burn without being part of an object: a pool
/// of oil, a gas cloud. Scripts light it by its name.
#[derive(Debug, Clone, PartialEq)]
pub struct FireSpot {
    pub name: String,
    pub position: [f32; 3],
    pub inner: f32,
    pub outer: f32,
    pub material: String,
    pub small: Vec<SpotEffect>,
    pub large: Vec<SpotEffect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpotEffect {
    pub effect: String,
    /// From the middle of the spot.
    pub offset: [f32; 3],
    /// Degrees around the vertical axis.
    pub turn: f32,
}

/// After name and box: `u32 0x104`, position, the two radii, the material, `u32 0`, and
/// the effects of a small and of a large fire: `u32 n`, n times a name and
/// its place and rotation (6 x f32).
fn find_fire_spots(b: &[u8], start: usize) -> Vec<FireSpot> {
    let u32_at = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
    let effects = |mut o: usize| {
        let n = u32_at(o).filter(|n| *n <= 32)?;
        o += 4;
        let mut all = Vec::new();
        for _ in 0..n {
            let (effect, end) = ascii_at(b, o)?;
            o = end + 24;
            b.get(end..o)?;
            all.push(SpotEffect {
                effect,
                offset: std::array::from_fn(|k| f32_at(b, end + 4 * k)),
                turn: f32_at(b, end + 12),
            });
        }
        Some((all, o))
    };
    let read = |(name, end): (String, usize)| {
        let o = end + 24;
        if u32_at(o)? != 0x104 {
            return None;
        }
        let f = |k: usize| f32_at(b, o + 4 + 4 * k);
        let (material, end) = ascii_at(b, o + 24)?;
        let (small, end) = effects(end + 4)?;
        let (large, _) = effects(end)?;
        Some(FireSpot {
            name,
            position: [f(0), f(1), f(2)],
            inner: f(3),
            outer: f(4),
            material,
            small,
            large,
        })
    };
    let all = virtual_objects(b, start, 0x80).into_iter();
    all.filter_map(read).collect()
}

/// What stands behind the rates of a person: `u8`, the path they walk, the
/// path they flee along (both wstr0, may be empty), `u32`, `u32 role`, `u8`,
/// `u32 behaviour`, `u8`, and the name of the group of texts they pick from.
/// Gangsters have 24 bytes more before the behaviour: how far they see, hear
/// and shoot, how often, and the angle they look at; and an `f32` after it.
#[derive(Debug, Default)]
struct Ways {
    walk: Option<String>,
    flight: Option<String>,
    role: Option<i32>,
    behaviour: i32,
    talk: Option<String>,
}

fn i32_le(b: &[u8]) -> i32 {
    b.try_into().map_or(0, i32::from_le_bytes)
}

fn ways_at(b: &[u8], o: usize) -> Option<Ways> {
    let path = |o: usize| {
        let n = u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?) as usize;
        let found = wstr_at(b, o);
        (n == 0 || found.is_some()).then_some((found.map(|f| f.0), o + 6 + 2 * n))
    };
    let (walk, o) = path(o + 1)?;
    let (flight, o) = path(o)?;
    let role = i32::from_le_bytes(b.get(o + 4..o + 8)?.try_into().ok()?);
    let (sees, more) = if role == 3 { (24, 28) } else { (0, 0) };
    let at = o + 9 + sees;
    let behaviour = b.get(at..at + 4).map_or(0, i32_le);
    Some(Ways {
        walk,
        flight,
        role: (1..=5).contains(&role).then_some(role),
        behaviour: if (0..64).contains(&behaviour) {
            behaviour
        } else {
            0
        },
        talk: ascii_at(b, o + 14 + more).map(|t| t.0),
    })
}

/// Who lies under a thing: behind its fire points `u8, u8 1` and a name.
fn pins_after(b: &[u8], o: usize) -> Option<String> {
    let n = u32::from_le_bytes(b.get(o + 5..o + 9)?.try_into().ok()?) as usize;
    let at = o + 9 + 6 * n.min(1000) + 1;
    (*b.get(at)? == 1).then(|| wstr_at(b, at + 1).map(|w| w.0))?
}

/// A place to look from, as the editor saves it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapCamera {
    pub eye: [f32; 3],
    /// Degrees from the x axis in the direction one looks.
    pub yaw: f32,
    /// Degrees down from the horizon.
    pub pitch: f32,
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

/// The flags stored after an object's transform: `u32, f32, u32 n, n u32
/// child ids, u32`, the name of the idle animation (`u32 len`, ASCII, 0), the
/// commands (`u32 count`, strings like that one), `i32 -1`, `u32 n` numbers
/// (houses have some), `u32 1`, again `u32 n` child ids, a byte, and then
/// `u32 flags`.
fn flags_after(b: &[u8], pos: usize) -> Option<(i32, usize)> {
    let u32_at = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?) as usize);
    let count = |o: usize, max: usize| u32_at(o).filter(|n| *n <= max);
    let mut o = pos + 8;
    o += 4 + 4 * count(o, 1000)? + 4;
    o += 4 + count(o, 64)? + 1;
    let commands = count(o, 100)?;
    o += 4;
    for _ in 0..commands {
        o += 4 + count(o, 64)? + 1;
    }
    o += 4;
    o += 4 + 4 * count(o, 1000)?;
    if u32_at(o)? != 1 {
        return None;
    }
    o += 4;
    o += 4 + 4 * count(o, 1000)? + 1;
    Some((u32_at(o)? as u32 as i32, o + 4))
}

/// Behind the flags: `i32 -1, u8 1, u32 n`, n times a fire point (`u32 id,
/// u8 burning, u8`), and for persons `12 bytes, u32 equipment, u8 state, 3 bytes, f32
/// health, f32 life, u8 reason`; 51 bytes on from the start of that a list
/// (`u32 n`, n times 8 bytes) and `f32` the life lost in a second while
/// injured, while contaminated, and won under a doctor.
fn start_after(b: &[u8], o: usize, person: bool) -> Option<(Vec<i32>, Option<PersonStart>, Ways)> {
    let i32_at = |o: usize| Some(i32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
    if i32_at(o)? != -1 {
        return None;
    }
    let n = i32_at(o + 5).filter(|n| (0..=64).contains(n))? as usize;
    let list = o + 9;
    let mut burning = Vec::new();
    for k in 0..n {
        if *b.get(list + 6 * k + 4)? == 1 {
            burning.push(i32_at(list + 6 * k)?);
        }
    }
    let q = list + 6 * n;
    let start = person && b.len() > q + 40;
    let rates = i32_at(q + 51)
        .filter(|n| (0..=64).contains(n))
        .map(|n| q + 55 + 8 * n as usize)
        .filter(|o| b.len() >= o + 12);
    let ways = rates.filter(|_| person).and_then(|o| ways_at(b, o + 12));
    let ways = ways.unwrap_or_default();
    let rates = rates
        .map(|o| [f32_at(b, o), f32_at(b, o + 4), f32_at(b, o + 8)])
        .filter(|r| r.iter().all(|v| (0.0..=1000.0).contains(v)));
    let start = start.then(|| PersonStart {
        state: b[q + 16],
        health: f32_at(b, q + 20),
        life: f32_at(b, q + 24),
        reason: b[q + 28],
        equipment: i32_at(q + 12).unwrap_or(0) as u32,
        drain: rates.map_or(2.0, |r| r[0]),
        poison: rates.map_or(2.0, |r| r[1]),
        gain: rates.map_or(10.0, |r| r[2]),
        role: ways.role,
        behaviour: ways.behaviour,
    });
    let start = start
        .filter(|p| p.state < 16 && [p.health, p.life].iter().all(|v| (0.0..=1e5).contains(v)));
    Some((burning, start, ways))
}

/// A name as `u32 len`, ASCII, 0.
fn ascii_at(b: &[u8], o: usize) -> Option<(String, usize)> {
    let n = u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?) as usize;
    let s = b.get(o + 4..o + 4 + n).filter(|_| (1..64).contains(&n))?;
    let text = s.iter().all(|c| (32..127).contains(c)) && b.get(o + 4 + n) == Some(&0);
    text.then(|| (String::from_utf8_lossy(s).into_owned(), o + 5 + n))
}

/// The name of the idle animation, see [`flags_after`].
fn pose_after(b: &[u8], pos: usize) -> Option<String> {
    let children = u32::from_le_bytes(b.get(pos + 8..pos + 12)?.try_into().ok()?);
    let o = pos + 16 + 4 * children.min(1000) as usize;
    ascii_at(b, o).map(|r| r.0)
}

/// The route of a vehicle, somewhere in `b`, what comes behind its flags:
/// twice `f32 5000`, `u8 0, u8 1`, and the name of the path (wstr0, may be
/// empty).
fn route_after(b: &[u8]) -> Option<String> {
    wstr_at(b, route_at(b)?).map(|r| r.0)
}

fn route_at(b: &[u8]) -> Option<usize> {
    const BEFORE: [u8; 10] = [0x00, 0x40, 0x9c, 0x45, 0x00, 0x40, 0x9c, 0x45, 0, 1];
    let at = b.windows(BEFORE.len()).position(|w| w == BEFORE)?;
    Some(at + BEFORE.len())
}

/// Who is stuck in a vehicle: 6 bytes behind its route, a name (wstr0, may
/// be empty).
fn trapped_after(b: &[u8]) -> Option<String> {
    let at = route_at(b)?;
    let n = u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize;
    if n > 400 {
        return None;
    }
    wstr_at(b, at + 4 + 2 * n + 2 + 6).map(|r| r.0)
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
    pub triggers: Vec<Trigger>,
    /// For maps of missions: what the result is made of.
    pub scoring: Option<Scoring>,
    /// Named routes (`traffic_car02`, `traffic_person01`, `train1`, …).
    pub paths: Vec<MapPath>,
    pub streets: Vec<Street>,
    pub spawners: Vec<Spawner>,
    pub waiting: Vec<WaitingPoint>,
    pub halts: Vec<Halt>,
    pub sounds: Vec<SoundZone>,
    pub decals: Vec<Decal>,
    /// Bridges one can cross: height by cell of [`DECK_CELL`] cm. Not in
    /// the file; whoever loads the bridge models fills it.
    pub decks: std::collections::HashMap<(i32, i32), f32>,
    /// The kind of terrain of those that are no bridge: a platform where
    /// only persons may go, a landing place for helicopters.
    pub deck_terrain: std::collections::HashMap<(i32, i32), std::sync::Arc<str>>,
    /// The water areas, ready to look up heights in.
    pub waters: Vec<Water>,
    /// Where the player looks at the start.
    pub camera: Option<MapCamera>,
    /// Named places to look at, for cut scenes.
    pub cameras: Vec<(String, MapCamera)>,
    /// What people say when asked: name of the group, and the texts.
    pub talks: Vec<(String, Vec<String>)>,
    /// The group of those who have none of their own.
    pub usual_talk: Option<String>,
    pub atmosphere: Option<Atmosphere>,
    /// Where a pontoon bridge can be laid.
    pub bridge_sites: Vec<BridgeSite>,
    pub fire_spots: Vec<FireSpot>,
}

/// A place for a pontoon bridge ("bridge install point" of the editor).
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeSite {
    /// The middle.
    pub position: [f32; 3],
    /// Rotation, first row first.
    pub rotation: [f32; 9],
    /// Half the length, the width and the height.
    pub half: [f32; 3],
}

impl BridgeSite {
    /// The direction it runs in.
    pub fn along(&self) -> [f32; 2] {
        [self.rotation[0], self.rotation[3]]
    }

    pub fn ends(&self) -> [[f32; 2]; 2] {
        let ([x, y], [p, q, _], l) = (self.along(), self.position, self.half[0]);
        [[p - x * l, q - y * l], [p + x * l, q + y * l]]
    }

    /// Height of its surface: it floats, and lies on the banks.
    pub fn surface(&self, map: &Map, x: f32, y: f32) -> f32 {
        let ground = map.terrain_at(x, y) + 6.0;
        map.water_at(x, y).map_or(ground, |w| ground.max(w + 26.0))
    }
}

/// Find them: a virtual object of kind 0x40000 with, after its name, an
/// empty box and then half its size, its position and its rotation.
fn find_bridge_sites(b: &[u8], start: usize) -> Vec<BridgeSite> {
    const MARK: [u8; 8] = [3, 1, 0, 0, 0, 0, 4, 0];
    let mut all = Vec::new();
    for i in start..b.len().saturating_sub(MARK.len()) {
        if b[i..i + MARK.len()] != MARK {
            continue;
        }
        let Some((_, end)) = wstr_at(b, i + 12) else {
            continue;
        };
        let o = end + 24;
        if o + 60 > b.len() {
            continue;
        }
        let f = |k: usize| f32_at(b, o + 4 * k);
        let site = BridgeSite {
            half: [f(0), f(1), f(2)],
            position: [f(3), f(4), f(5)],
            rotation: std::array::from_fn(|k| f(6 + k)),
        };
        let real = site.half.iter().all(|h| (1.0..WORLD_HALF_SIZE).contains(h));
        if real && is_rotation(&site.rotation) {
            all.push(site);
        }
    }
    all
}

/// Where passers-by stop for a while: shop windows, kiosks, benches.
#[derive(Debug, Clone, PartialEq)]
pub struct WaitingPoint {
    pub name: String,
    pub position: [f32; 3],
    /// Where they look.
    pub direction: [f32; 2],
    pub radius: f32,
    pub active: bool,
    pub kind: u32,
    /// How many of them stop, 0..1.
    pub chance: f32,
    /// Seconds, give or take `variation`.
    pub duration: f32,
    pub variation: f32,
}

impl WaitingPoint {
    /// Kinds: everybody, and a bench to sit on.
    pub const STAND: u32 = 0;
    pub const BENCH: u32 = 8;
    /// Where a transporter lets its boat into the water, and where boats land.
    pub const LAUNCH: u32 = 6;
    pub const LANDING: u32 = 7;
}

/// Where buses and taxis stop.
#[derive(Debug, Clone, PartialEq)]
pub struct Halt {
    pub name: String,
    /// The kerb.
    pub kerb: [f32; 3],
    /// Where the vehicle stands, and which way.
    pub position: [f32; 3],
    pub direction: [f32; 2],
}

/// Virtual objects of one kind: name, and where the record goes on after it.
fn virtual_objects(b: &[u8], start: usize, kind: u32) -> Vec<(String, usize)> {
    let mut mark = vec![3, 1, 0, 0];
    mark.extend(kind.to_le_bytes());
    let last = b.len().saturating_sub(200);
    (start..last)
        .filter(|&i| b[i..i + 8] == mark[..])
        .filter_map(|i| wstr_at(b, i + 12))
        .filter(|(_, o)| *o < last)
        .collect()
}

/// After name and box: `u32 0x104`, direction, position, radius, `u8 active`,
/// `u32 kind`, chance, duration, variation and one more radius.
fn find_waiting_points(b: &[u8], start: usize) -> Vec<WaitingPoint> {
    let read = |(name, end): (String, usize)| {
        let o = end + 24;
        if b[o..o + 4] != [4, 1, 0, 0] {
            return None;
        }
        let f = |k: usize| f32_at(b, o + 4 + 4 * k);
        let g = |k: usize| f32_at(b, o + 37 + 4 * k);
        let kind = u32::from_le_bytes(b[o + 33..o + 37].try_into().ok()?);
        let good = [f(6), g(0), g(1), g(2)];
        let good = good.iter().all(|v| (0.0..1.0e5).contains(v));
        good.then_some(WaitingPoint {
            name,
            direction: [f(0), f(1)],
            position: [f(3), f(4), f(5)],
            radius: f(6),
            active: b[o + 32] != 0,
            kind,
            chance: g(0),
            duration: g(1),
            variation: g(2),
        })
    };
    let all = virtual_objects(b, start, 0x10000).into_iter();
    all.filter_map(read).collect()
}

/// After name and an empty box: `u32 0x102`, the kerb, the middle of the
/// bay, its rotation, and the bay as a polygon.
fn find_halts(b: &[u8], start: usize) -> Vec<Halt> {
    let read = |(name, end): (String, usize)| {
        let o = end + 24;
        if b[o..o + 4] != [2, 1, 0, 0] {
            return None;
        }
        let f = |k: usize| f32_at(b, o + 4 + 4 * k);
        let turn: [f32; 9] = std::array::from_fn(|k| f(6 + k));
        is_rotation(&turn).then_some(Halt {
            name,
            kerb: [f(0), f(1), f(2)],
            position: [f(3), f(4), f(5)],
            direction: [turn[0], turn[1]],
        })
    };
    let all = virtual_objects(b, start, 0x80000).into_iter();
    all.filter_map(read).collect()
}

/// The light and the weather ("Map Properties" of the editor).
#[derive(Debug, Clone, PartialEq)]
pub struct Atmosphere {
    /// Picture with the light by time of day (down) and by how much a
    /// surface faces the sun (across).
    pub gradient: String,
    pub fog_color: [u8; 3],
    /// All 0..1.
    pub rain: f32,
    pub fog: f32,
    pub storm: f32,
    pub snow: f32,
    pub flash: f32,
}

/// The surface of a stretch of water.
#[derive(Debug, Clone, PartialEq)]
pub struct Water {
    pub points: Vec<[f32; 3]>,
    /// min x, min y, max x, max y
    pub bounds: [f32; 4],
    pub surface: f32,
}

impl Water {
    fn of(area: &Area) -> Option<Water> {
        let first = area.points.first()?;
        let mut bounds = [first[0], first[1], first[0], first[1]];
        for p in &area.points {
            bounds = [
                bounds[0].min(p[0]),
                bounds[1].min(p[1]),
                bounds[2].max(p[0]),
                bounds[3].max(p[1]),
            ];
        }
        let n = area.points.len() as f32;
        let bottom = area.points.iter().map(|p| p[2]).sum::<f32>() / n;
        Some(Water {
            points: area.points.clone(),
            bounds,
            surface: bottom + area.height,
        })
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        let b = self.bounds;
        x >= b[0] && y >= b[1] && x <= b[2] && y <= b[3] && inside(&self.points, x, y)
    }
}

/// Is x, y inside the polygon?
pub fn inside(points: &[[f32; 3]], x: f32, y: f32) -> bool {
    let mut inside = false;
    let mut j = points.len().wrapping_sub(1);
    for i in 0..points.len() {
        let (a, b) = (points[i], points[j]);
        if (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Less water than this over the ground is no water to swim or sail in, cm.
const SHALLOWEST: f32 = 25.0;

pub const DECK_CELL: f32 = 25.0;

/// A picture lying on the ground: road arrows, manhole covers, grass.
#[derive(Debug, Clone, PartialEq)]
pub struct Decal {
    pub texture: String,
    /// Position, normal and texture coordinates, in world space.
    pub vertices: Vec<[f32; 8]>,
    pub indices: Vec<u16>,
}

/// An area with its own background sound.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundZone {
    pub points: Vec<[f32; 3]>,
    /// File name in `Audio/Ambient`.
    pub file: String,
}

/// Where the game lets traffic and pedestrians appear.
#[derive(Debug, Clone, PartialEq)]
pub struct Spawner {
    /// The route they follow, by name.
    pub path: Option<String>,
    /// Seconds between two of them, give or take `variation`.
    pub interval: f32,
    pub variation: f32,
    pub position: [f32; 3],
    /// Prototype and weight.
    pub prototypes: Vec<(String, f32)>,
}

/// A route drawn in the editor, for traffic, pedestrians, trains, scripts.
#[derive(Debug, Clone, PartialEq)]
pub struct MapPath {
    pub name: String,
    pub points: Vec<[f32; 3]>,
}

/// The middle of a street, with the width of a lane for every stretch.
#[derive(Debug, Clone, PartialEq)]
pub struct Street {
    pub points: Vec<[f32; 3]>,
    pub lane_width: Vec<f32>,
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

/// Five floats, the fog colour and then the name of the light picture.
fn find_atmosphere(b: &[u8], start: usize) -> Option<Atmosphere> {
    let folder = b"timegradients/";
    let at = (start..b.len().checked_sub(folder.len())?)
        .find(|&i| b[i..i + folder.len()].eq_ignore_ascii_case(folder))?;
    let text = b[start..at].iter().rposition(|&c| c < 32)? + start + 1;
    let end = at + b[at..].iter().position(|&c| c == 0)?;
    // the length has at most two bytes that are not 0, so `text` is right
    // after it
    let len = text.checked_sub(4)?;
    if len < start + 23 || f32_at(b, len).to_bits() as usize != end - text {
        return None;
    }
    let amount = |i: usize| Some(f32_at(b, len - 23 + i * 4)).filter(|v| (0.0..=1.0).contains(v));
    Some(Atmosphere {
        gradient: String::from_utf8_lossy(&b[text..end]).into_owned(),
        fog_color: [b[len - 3], b[len - 2], b[len - 1]],
        rain: amount(0)?,
        fog: amount(1)?,
        storm: amount(2)?,
        snow: amount(3)?,
        flash: amount(4)?,
    })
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
        let (camera, cameras, talks, usual_talk) = find_cameras(data, r.o);
        let areas = find_areas(data, r.o);
        let paths = find_lines(data, r.o, 0x105)
            .into_iter()
            .filter_map(|(at, points)| {
                let name = name_before(data, at, r.o)?;
                Some(MapPath { name, points })
            })
            .collect();
        // sound zones are stored the same way as streets, with a file name
        // where streets have their lane widths
        let (sounds, streets): (Vec<_>, Vec<_>) = find_lines(data, r.o, 0x101)
            .into_iter()
            .map(|(at, points)| {
                let file = wstr_at(data, at + 12 + points.len() * 12 + 28)
                    .map(|w| w.0)
                    .filter(|f| f.to_lowercase().ends_with(".wav"));
                (at, points, file)
            })
            .partition(|z| z.2.is_some());
        let sounds = sounds
            .into_iter()
            .filter_map(|(_, points, file)| {
                Some(SoundZone {
                    points,
                    file: file?,
                })
            })
            .collect();
        let streets = streets
            .into_iter()
            // a street is an open line, this byte marks closed ones
            .filter(|(at, points, _)| data.get(at + 12 + points.len() * 12) == Some(&0))
            .filter_map(|(at, points, _)| {
                // u32, bounding box, then one width per stretch
                let o = at + 12 + points.len() * 12 + 4 + 24;
                let n = points.len() - 1;
                if o + n * 4 > data.len() {
                    return None;
                }
                let lane_width = (0..n)
                    .map(|k| Some(f32_at(data, o + 4 * k)).filter(|w| (60.0..2000.0).contains(w)))
                    .map(|w| w.unwrap_or(120.0))
                    .collect();
                Some(Street { points, lane_width })
            })
            .collect();
        let waters = areas
            .iter()
            .filter(|a: &&Area| a.is_water())
            .filter_map(Water::of)
            .collect();
        Ok(Map {
            waters,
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
            triggers: find_triggers(data, r.o),
            scoring: find_scoring(data),
            paths,
            streets,
            spawners: find_spawners(data, r.o),
            waiting: find_waiting_points(data, r.o),
            halts: find_halts(data, r.o),
            sounds,
            decals: find_decals(data, r.o),
            decks: Default::default(),
            deck_terrain: Default::default(),
            camera,
            cameras,
            talks,
            usual_talk,
            atmosphere: find_atmosphere(data, r.o),
            bridge_sites: find_bridge_sites(data, r.o),
            fire_spots: find_fire_spots(data, r.o),
        })
    }

    /// Height of the bridge at x, y, if there is one.
    pub fn deck_at(&self, x: f32, y: f32) -> Option<f32> {
        if self.decks.is_empty() {
            return None;
        }
        let c = |v: f32| (v / DECK_CELL).floor() as i32;
        self.decks.get(&(c(x), c(y))).copied()
    }

    /// The kind of terrain of the platform at x, y.
    pub fn deck_terrain_at(&self, x: f32, y: f32) -> Option<&str> {
        let c = |v: f32| (v / DECK_CELL).floor() as i32;
        self.deck_terrain.get(&(c(x), c(y))).map(|t| &**t)
    }

    /// Height (cm) of what one stands on at x, y: a bridge or the ground.
    pub fn height_at(&self, x: f32, y: f32) -> f32 {
        self.deck_at(x, y).unwrap_or_else(|| self.terrain_at(x, y))
    }

    /// What somebody at height `z` has below them at x, y: of a bridge and
    /// the ground under it the nearest one.
    pub fn floor_near(&self, x: f32, y: f32, z: f32) -> f32 {
        let ground = self.terrain_at(x, y);
        match self.deck_at(x, y) {
            Some(d) if (d - z).abs() <= (ground - z).abs() => d,
            _ => ground,
        }
    }

    /// Height of the water surface at x, y, where there is water.
    pub fn water_at(&self, x: f32, y: f32) -> Option<f32> {
        let on = self.waters.iter().filter(|w| w.contains(x, y));
        let z = on.map(|w| w.surface).reduce(f32::max)?;
        (z - self.terrain_at(x, y) > SHALLOWEST).then_some(z)
    }

    /// Height of what one sees from above at x, y: a bridge, water or the
    /// ground.
    pub fn top_at(&self, x: f32, y: f32) -> f32 {
        let h = self.height_at(x, y);
        self.water_at(x, y).map_or(h, |w| w.max(h))
    }

    /// The map covers x, y in [-half, half]. Every map of the original has
    /// 513 heights a side; ours may have more, with the same distance
    /// between them, and are larger.
    pub fn half_size(&self) -> f32 {
        WORLD_HALF_SIZE * self.cells() as f32 / crate::eft::GRID as f32
    }

    /// Cells of the ground texture per side.
    pub fn cells(&self) -> usize {
        let per_cell = (USUAL_HEIGHTS - 1) / crate::eft::GRID;
        ((self.width - 1) / per_cell).max(crate::eft::GRID)
    }

    /// World bounds of a cell of the ground texture, row 0 = north:
    /// min x, min y, max x, max y.
    pub fn cell_bounds(&self, col: usize, row: usize) -> [f32; 4] {
        let half = self.half_size();
        let size = 2.0 * half / self.cells() as f32;
        let (x0, y1) = (-half + col as f32 * size, half - row as f32 * size);
        [x0, y1 - size, x0 + size, y1]
    }

    /// Ground height (cm) at world position x, y, bilinear.
    pub fn terrain_at(&self, x: f32, y: f32) -> f32 {
        let (w, h) = (self.width, self.height);
        let half = self.half_size();
        let u = ((x + half) / (2.0 * half) * (w - 1) as f32).clamp(0.0, (w - 1) as f32 - 0.001);
        let v = ((half - y) / (2.0 * half) * (h - 1) as f32).clamp(0.0, (h - 1) as f32 - 0.001);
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
        let half = self.half_size();
        let s = 2.0 * half;
        [
            -half + col as f32 / (self.width - 1) as f32 * s,
            half - row as f32 / (self.height - 1) as f32 * s,
        ]
    }

    /// Not behind the outer border, where mods park what waits for a call.
    pub fn in_sight(&self, x: f32, y: f32) -> bool {
        let b = self.bounds();
        (b[0]..=b[3]).contains(&x) && (b[1]..=b[4]).contains(&y)
    }

    /// Everything the player gets to see: inside the border, and what the
    /// cameras of cut scenes look at outside it. (min x, min y, max x, max y)
    pub fn shown(&self) -> [f32; 4] {
        const AROUND: f32 = 4500.0;
        let b = self.bounds();
        let mut all = [b[0], b[1], b[3], b[4]];
        for (_, c) in &self.cameras {
            let ground = self.height_at(c.eye[0], c.eye[1]);
            let (yaw, pitch) = (c.yaw.to_radians(), c.pitch.to_radians());
            let far = ((c.eye[2] - ground) / pitch.tan().max(0.2)).clamp(0.0, 8000.0);
            let (x, y) = (c.eye[0] + far * yaw.cos(), c.eye[1] + far * yaw.sin());
            if x < b[0] || x > b[3] || y < b[1] || y > b[4] {
                all[0] = all[0].min(x - AROUND);
                all[1] = all[1].min(y - AROUND);
                all[2] = all[2].max(x + AROUND);
                all[3] = all[3].max(y + AROUND);
            }
        }
        all
    }

    /// The outer border's bounding box (min xyz, max xyz).
    pub fn bounds(&self) -> [f32; 6] {
        self.borders.first().map_or(
            [
                -self.half_size(),
                -self.half_size(),
                0.0,
                self.half_size(),
                self.half_size(),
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
            // particles have no size: an endless box
            v.is_finite() && (v.abs() < 1.0e6 || v.abs() == f32::MAX)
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
                    let person = name.to_lowercase().contains("/persons/");
                    let flags = flags_after(b, end + 4 + 48);
                    let vehicle = name.to_lowercase().contains("/vehicles/");
                    let route = flags.filter(|_| vehicle).and_then(|f| {
                        let rest = &b[f.1..b.len().min(f.1 + 300)];
                        // not the one of the next object
                        let next = rest.windows(needle.len()).position(|w| w == needle);
                        route_after(&rest[..next.unwrap_or(rest.len())])
                    });
                    let pins = flags
                        .filter(|_| !person && !vehicle)
                        .and_then(|f| pins_after(b, f.1));
                    let trapped = flags.filter(|_| vehicle).and_then(|f| {
                        let rest = &b[f.1..b.len().min(f.1 + 420)];
                        let next = rest.windows(needle.len()).position(|w| w == needle);
                        trapped_after(&rest[..next.unwrap_or(rest.len())])
                    });
                    let pose = flags
                        .filter(|_| person)
                        .and_then(|_| pose_after(b, end + 4 + 48));
                    let (burning, person, ways) = flags
                        .and_then(|f| start_after(b, f.1, person))
                        .unwrap_or_default();
                    out.push(MapObject {
                        burning,
                        talk: ways.talk,
                        flight: ways.flight,
                        person,
                        route: route.or(ways.walk),
                        trapped,
                        pins,
                        pose,
                        name: label,
                        prototype: name,
                        position: [f[0], f[1], f[2]],
                        rotation: f[3..12].try_into().unwrap(),
                        commands: commands_after(b, end + 4 + 48),
                        flags: flags.map(|f| f.0),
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

type Cameras = (
    Option<MapCamera>,
    Vec<(String, MapCamera)>,
    Vec<(String, Vec<String>)>,
    Option<String>,
);

/// The cameras, behind all objects and areas: the start camera (eye, yaw,
/// pitch, roll as f32), `u32 n`, n times a name (`u32 len`, ASCII, 0) and
/// such a camera. Then `u32 n` groups of texts: name, `u32 m`, m UTF-16
/// strings; last the name of the group for whoever has none.
fn find_cameras(b: &[u8], start: usize) -> Cameras {
    let u32_at = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?) as usize);
    let camera = |o: usize| {
        b.get(o..o + 24)?;
        let v: [f32; 6] = std::array::from_fn(|k| f32_at(b, o + 4 * k));
        let sane = v[..3].iter().all(|x| x.abs() < 40000.0)
            && v[0] != v[3]
            && v[3].abs() <= 360.0
            && (5.0..=90.0).contains(&v[4])
            && v[5].abs() < 0.5;
        sane.then_some(MapCamera {
            eye: [v[0], v[1], v[2]],
            yaw: v[3],
            pitch: v[4],
        })
    };
    let name = |o: usize| ascii_at(b, o);
    let list = |p: usize| {
        let n = u32_at(p).filter(|n| (1..=99).contains(n))?;
        name(p + 4)?;
        let first = camera(p - 24)?;
        let mut o = p + 4;
        let mut all = Vec::new();
        for _ in 0..n {
            let (label, at) = name(o)?;
            all.push((label, camera(at)?));
            o = at + 24;
        }
        Some((first, all, o))
    };
    let from = start.max(24);
    let Some((first, all, mut o)) = (from..b.len().saturating_sub(40)).find_map(list) else {
        return Default::default();
    };
    let mut talks = Vec::new();
    let mut group = |o: usize| {
        let (label, at) = name(o)?;
        let n = u32_at(at).filter(|n| *n < 200)?;
        let mut o = at + 4;
        let mut texts = Vec::new();
        for _ in 0..n {
            let (text, next) = wstr_at(b, o)?;
            texts.push(text);
            o = next;
        }
        talks.push((label, texts));
        Some(o)
    };
    let groups = u32_at(o).filter(|n| *n < 100).unwrap_or(0);
    o += 4;
    for _ in 0..groups {
        match group(o) {
            Some(next) => o = next,
            None => break,
        }
    }
    let usual = ascii_at(b, o).map(|t| t.0);
    (Some(first), all, talks, usual)
}

/// A UTF-16 string at `at`: `u32 len`, characters, `u16 0`. Gives the text
/// and the offset behind it.
fn wstr_at(b: &[u8], at: usize) -> Option<(String, usize)> {
    let n = u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize;
    if !(1..400).contains(&n) {
        return None;
    }
    let s = b.get(at + 4..at + 4 + 2 * n)?;
    if s.chunks(2).any(|c| c[1] != 0 || c[0] < 32)
        || b.get(at + 4 + 2 * n..at + 6 + 2 * n)? != [0, 0]
    {
        return None;
    }
    Some((utf16(s), at + 6 + 2 * n))
}

/// Find spawners: `f32 interval, f32 variation, u8 1, u8 has_path,
/// wstr0 path, 6 bytes, f32 x, y, z, f32 radius, u32 count`, then `count`
/// times `wstr0 prototype, f32 weight`.
fn find_spawners(b: &[u8], start: usize) -> Vec<Spawner> {
    let needle: Vec<u8> = "mod:P"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let mut out = Vec::new();
    let mut i = start.max(64) + 8;
    'scan: while i + needle.len() <= b.len() {
        if b[i..i + needle.len()] != needle[..] {
            i += 1;
            continue;
        }
        let c = i - 8;
        i += 1;
        let count = u32::from_le_bytes(b[c..c + 4].try_into().unwrap()) as usize;
        if !(1..400).contains(&count) {
            continue;
        }
        let mut at = c + 4;
        let mut prototypes = Vec::new();
        for _ in 0..count {
            let Some((name, end)) = wstr_at(b, at) else {
                continue 'scan;
            };
            if end + 4 > b.len() || !name.to_lowercase().ends_with(".e4p") {
                continue 'scan;
            }
            let weight = f32_at(b, end);
            if !(0.0..=10_000.0).contains(&weight) {
                continue 'scan;
            }
            prototypes.push((name, weight));
            at = end + 4;
        }
        let position = [f32_at(b, c - 16), f32_at(b, c - 12), f32_at(b, c - 8)];
        if !position.iter().all(|v| v.is_finite() && v.abs() < 1.0e6) {
            continue;
        }
        let mut spawner = Spawner {
            path: None,
            interval: 60.0,
            variation: 0.0,
            position,
            prototypes,
        };
        // the path's name ends 22 bytes before the count
        let name_end = c - 22;
        for len in 1..100usize {
            let Some(s) = name_end.checked_sub(6 + 2 * len).filter(|s| *s > start) else {
                break;
            };
            if let Some((name, end)) = wstr_at(b, s) {
                if end == name_end {
                    let (interval, variation) = (f32_at(b, s - 10), f32_at(b, s - 6));
                    if (0.1..100_000.0).contains(&interval) && (0.0..100_000.0).contains(&variation)
                    {
                        spawner.interval = interval;
                        spawner.variation = variation;
                    }
                    spawner.path = Some(name);
                    break;
                }
            }
        }
        out.push(spawner);
        i = at;
    }
    out
}

/// Find decals: `wstr0 texture, f32 angle, f32 width, height, f32 x, y, z,
/// u32 vertices, u32 indices, u32 triangles`, then the vertices (`f32 x, y,
/// z, u, v, nx, ny, nz`, already turned, relative to the position) and the u16 indices.
fn find_decals(b: &[u8], start: usize) -> Vec<Decal> {
    let needle: Vec<u8> = "mod:/T"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    let mut i = start.max(4);
    while i + needle.len() <= b.len() {
        if b[i..i + needle.len()] != needle[..] {
            i += 1;
            continue;
        }
        let text = wstr_at(b, i - 4);
        i += 2;
        let Some((texture, e)) = text else { continue };
        if e + 36 > b.len() || !f32_at(b, e).is_finite() {
            continue;
        }
        let (nv, ni, nt) = (u32_at(e + 24), u32_at(e + 28), u32_at(e + 32));
        let v0 = e + 36;
        let i0 = v0 + nv * 32;
        if !(3..5000).contains(&nv) || ni != nt * 3 || i0 + ni * 2 > b.len() {
            continue;
        }
        let at = [f32_at(b, e + 12), f32_at(b, e + 16), f32_at(b, e + 20)];
        let vertices: Vec<[f32; 8]> = (0..nv)
            .map(|k| {
                let f = |n: usize| f32_at(b, v0 + k * 32 + n * 4);
                [
                    at[0] + f(0),
                    at[1] + f(1),
                    at[2] + f(2),
                    f(5),
                    f(6),
                    f(7),
                    f(3),
                    f(4),
                ]
            })
            .collect();
        let indices: Vec<u16> = (0..ni)
            .map(|k| u16::from_le_bytes([b[i0 + 2 * k], b[i0 + 2 * k + 1]]))
            .collect();
        let sane = vertices
            .iter()
            .flatten()
            .all(|v| v.is_finite() && v.abs() < 1.0e6)
            && indices.iter().all(|k| (*k as usize) < nv);
        if sane {
            out.push(Decal {
                texture,
                vertices,
                indices,
            });
            i = i0 + ni * 2;
        }
    }
    out
}

/// Find polylines: `u32 kind, u32 0x102, u32 n, n x (f32 x, y, z)`. Gives
/// the offset of `kind` and the points.
fn find_lines(b: &[u8], start: usize, kind: u32) -> Vec<(usize, Vec<[f32; 3]>)> {
    let mut mark = kind.to_le_bytes().to_vec();
    mark.extend_from_slice(&0x102u32.to_le_bytes());
    let mut out = Vec::new();
    let mut i = start;
    while i + 12 <= b.len() {
        if b[i..i + 8] != mark[..] {
            i += 1;
            continue;
        }
        let n = u32::from_le_bytes(b[i + 8..i + 12].try_into().unwrap()) as usize;
        let end = i + 12 + n * 12;
        if (2..2000).contains(&n) && end <= b.len() {
            let points: Vec<[f32; 3]> = (0..n)
                .map(|k| {
                    let p = i + 12 + k * 12;
                    [f32_at(b, p), f32_at(b, p + 4), f32_at(b, p + 8)]
                })
                .collect();
            let sane = |p: &[f32; 3]| {
                p.iter().all(|v| v.is_finite())
                    && p[0].abs() < 2.0 * WORLD_HALF_SIZE
                    && p[1].abs() < 2.0 * WORLD_HALF_SIZE
                    && p[2].abs() < 10_000.0
            };
            if points.iter().all(sane) {
                out.push((i, points));
                i = end;
                continue;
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

/// Triggers: name and bounding box as with every virtual object, `u32
/// 0x102, f32 height, u32 kind`, a UTF-16 name, and the polygon (`u32
/// 0x102, u32 n`, n points).
fn find_triggers(b: &[u8], start: usize) -> Vec<Trigger> {
    const MARK: [u8; 4] = [2, 1, 0, 0];
    let u32_at = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
    let read = |i: usize| {
        let kind = u32_at(i + 8).filter(|k| *k < 64)?;
        let height = f32_at(b, i + 4);
        if !(1.0..1.0e5).contains(&height) {
            return None;
        }
        let (only, o) = match u32_at(i + 12)? {
            0 => (String::new(), i + 18),
            _ => wstr_at(b, i + 12)?,
        };
        if b.get(o - 2..o + 4)? != [0, 0, 2, 1, 0, 0] {
            return None;
        }
        let n = u32_at(o + 4).filter(|n| (3..20_000).contains(n))? as usize;
        let p = o + 8;
        b.get(p..p + 12 * n)?;
        let points: Vec<[f32; 3]> = (0..n)
            .map(|k| std::array::from_fn(|c| f32_at(b, p + 12 * k + 4 * c)))
            .collect();
        let sane = points.iter().flatten().all(|v| v.abs() < 1.0e6);
        sane.then_some(Trigger {
            // the name stands right in front of the box
            name: name_before(b, i + 1, start)?,
            kind,
            only,
            points,
            height,
        })
    };
    (start..b.len().saturating_sub(40))
        .filter(|&i| b[i..i + 4] == MARK)
        .filter_map(read)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_has_its_surface_above_the_bed() {
        let area = Area {
            name: "river".into(),
            class: "Deep Water".into(),
            points: vec![
                [0.0, 0.0, -300.0],
                [100.0, 0.0, -300.0],
                [100.0, 50.0, -300.0],
                [0.0, 50.0, -300.0],
            ],
            height: 200.0,
        };
        let w = Water::of(&area).unwrap();
        assert_eq!(w.surface, -100.0);
        assert!(w.contains(50.0, 25.0));
        assert!(!w.contains(50.0, 60.0));
        assert!(!w.contains(-1.0, 25.0));
    }

    #[test]
    fn a_vehicle_knows_its_route() {
        let record = |name: &str| {
            let mut b = vec![0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0];
            b.extend_from_slice(&5000f32.to_le_bytes());
            b.extend_from_slice(&5000f32.to_le_bytes());
            b.extend_from_slice(&[0, 1]);
            wstr0(&mut b, name);
            b.extend_from_slice(&[0; 20]);
            b
        };
        assert_eq!(route_after(&record("Ring 01")).as_deref(), Some("Ring 01"));
        assert_eq!(route_after(&record("")), None);
        assert_eq!(route_after(&[0; 40]), None);
    }

    #[test]
    fn a_wreck_knows_who_is_in_it() {
        for route in ["", "Ring 01"] {
            let mut b = vec![0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0];
            b.extend_from_slice(&5000f32.to_le_bytes());
            b.extend_from_slice(&5000f32.to_le_bytes());
            b.extend_from_slice(&[0, 1]);
            wstr0(&mut b, route);
            b.extend_from_slice(&[0; 6]);
            assert_eq!(trapped_after(&b), None);
            wstr0(&mut b, "personwreck3");
            assert_eq!(trapped_after(&b).as_deref(), Some("personwreck3"));
        }
    }

    #[test]
    fn a_person_knows_its_way() {
        for (walk, flight) in [("Bird 01", ""), ("", "flight2"), ("a", "b"), ("", "")] {
            let mut b = vec![1];
            wstr0(&mut b, walk);
            wstr0(&mut b, flight);
            b.extend_from_slice(&[1, 1, 0, 0, 3, 0, 0, 0, 0]);
            b.extend_from_slice(&[0; 24]);
            b.extend_from_slice(&[5, 0, 0, 0]);
            b.extend_from_slice(&30f32.to_le_bytes());
            b.push(0);
            b.extend_from_slice(&3u32.to_le_bytes());
            b.extend_from_slice(b"men\0");
            let w = ways_at(&b, 0).unwrap();
            let some = |s: &str| Some(s.to_string()).filter(|s| !s.is_empty());
            assert_eq!((w.walk, w.flight), (some(walk), some(flight)));
            assert_eq!((w.role, w.talk.as_deref()), (Some(3), Some("men")));
            assert_eq!(w.behaviour, 5);
        }
        assert!(ways_at(&[0; 10], 0).is_none());
    }

    #[test]
    fn finds_pools_of_oil() {
        let mut b = vec![7, 3, 1, 0, 0, 0x80, 0, 0, 0, 1, 2, 3, 4];
        wstr0(&mut b, "oil");
        b.extend_from_slice(&[0; 24]);
        b.extend_from_slice(&0x104u32.to_le_bytes());
        for v in [1.0f32, 2.0, 3.0, 150.0, 230.0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&6u32.to_le_bytes());
        b.extend_from_slice(b"Oilm04\0");
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&4u32.to_le_bytes());
        b.extend_from_slice(b"fire\0");
        for v in [5.0f32, 6.0, 7.0, 90.0, 0.0, 0.0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&[0; 300]);
        let all = find_fire_spots(&b, 0);
        assert_eq!(all.len(), 1);
        let s = &all[0];
        assert_eq!((s.name.as_str(), s.material.as_str()), ("oil", "Oilm04"));
        assert_eq!((s.position, s.outer), ([1.0, 2.0, 3.0], 230.0));
        assert_eq!(
            (s.small[0].offset, s.small[0].turn),
            ([5.0, 6.0, 7.0], 90.0)
        );
        assert!(s.large.is_empty());
    }

    #[test]
    fn knows_who_lies_under_a_thing() {
        let mut b = vec![255, 255, 255, 255, 1, 0, 0, 0, 0, 0, 1];
        wstr0(&mut b, "tired1");
        assert_eq!(pins_after(&b, 0).as_deref(), Some("tired1"));
        assert_eq!(pins_after(&[0; 40], 0), None);
    }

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
    fn finds_places_for_a_bridge() {
        let mut b = sample_map(291);
        for v in [0x103u32, 0x40000, 77] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        wstr0(&mut b, "Unnamed");
        b.extend_from_slice(&[0; 24]);
        for v in [
            500.0f32, 82.0, 100.0, 10.0, 20.0, 30.0, 0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let m = Map::parse(&b).unwrap();
        assert_eq!(m.bridge_sites.len(), 1);
        assert_eq!(m.bridge_sites[0].ends(), [[10.0, -480.0], [10.0, 520.0]]);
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

    #[test]
    fn finds_the_weather() {
        let mut b = sample_map(292);
        assert_eq!(Map::parse(&b).unwrap().atmosphere, None);
        for v in [1.0f32, 0.1, 0.3, 0.0, 0.38] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&[120, 170, 160]);
        let name = b"Textures/Timegradients/timegradient_cloudy.tga";
        b.extend_from_slice(&(name.len() as u32).to_le_bytes());
        b.extend_from_slice(name);
        b.push(0);
        let a = Map::parse(&b).unwrap().atmosphere.unwrap();
        assert_eq!(a.gradient.as_bytes(), name);
        assert_eq!((a.rain, a.storm, a.flash), (1.0, 0.3, 0.38));
        assert_eq!(a.fog_color, [120, 170, 160]);
    }

    #[test]
    fn finds_scoring() {
        let mut b = vec![255u8; 500];
        let parts = [
            2, 6, 25, 0, 2, 35, 0, 0, 0, 0, 3, 10, 3, 40, 15, 5, 15, 10, 2950, 7500, 5,
        ];
        for n in parts.into_iter().chain([1u32, 90]) {
            b.extend(n.to_le_bytes());
        }
        b.extend(vec![255; 0x10000 + 101]);
        let s = find_scoring(&b).unwrap();
        assert_eq!(
            (s.injured.least, s.dead.share, s.budget.most),
            (2, 35, 7500)
        );
        assert_eq!(find_scoring(&[0; 0x10000]), None);
    }

    #[test]
    fn finds_triggers() {
        let mut b = vec![9u8; 40];
        wstr0(&mut b, "chokingarea");
        let f = |b: &mut Vec<u8>, v: &[f32]| {
            v.iter().for_each(|v| b.extend_from_slice(&v.to_le_bytes()));
        };
        f(&mut b, &[0.0, 0.0, -800.0, 100.0, 100.0, -288.0]);
        b.extend_from_slice(&0x102u32.to_le_bytes());
        f(&mut b, &[512.0]);
        b.extend_from_slice(&12u32.to_le_bytes());
        wstr0(&mut b, "customer");
        b.extend_from_slice(&0x102u32.to_le_bytes());
        b.extend_from_slice(&3u32.to_le_bytes());
        f(
            &mut b,
            &[0.0, 0.0, -800.0, 100.0, 0.0, -800.0, 0.0, 100.0, -800.0],
        );
        b.extend_from_slice(&[1; 40]);
        let t = find_triggers(&b, 0);
        assert_eq!(t.len(), 1);
        assert_eq!(
            (t[0].name.as_str(), t[0].kind, t[0].only.as_str()),
            ("chokingarea", Trigger::PERSONS | Trigger::NAMED, "customer")
        );
        assert_eq!(t[0].points[1], [100.0, 0.0, -800.0]);
    }

    #[test]
    fn finds_cameras_and_talks() {
        let mut b = vec![9u8; 31];
        let cam = |b: &mut Vec<u8>, x: f32| {
            for v in [x, 200.0, 600.0, 72.3, 47.0, 0.0] {
                b.extend_from_slice(&v.to_le_bytes());
            }
        };
        let text = |b: &mut Vec<u8>, s: &str| {
            b.extend_from_slice(&(s.len() as u32).to_le_bytes());
            b.extend_from_slice(s.as_bytes());
            b.push(0);
        };
        cam(&mut b, 1.0);
        b.extend_from_slice(&1u32.to_le_bytes());
        text(&mut b, "Cutscene1");
        cam(&mut b, 2.0);
        b.extend_from_slice(&1u32.to_le_bytes());
        text(&mut b, "Civil");
        b.extend_from_slice(&2u32.to_le_bytes());
        wstr0(&mut b, "M02_CIVIL01");
        wstr0(&mut b, "M02_CIVIL02");
        text(&mut b, "Civil");
        let (first, all, talks, usual) = find_cameras(&b, 0);
        assert_eq!(first.unwrap().eye[0], 1.0);
        assert_eq!((all[0].0.as_str(), all[0].1.eye[0]), ("Cutscene1", 2.0));
        assert_eq!(talks[0].1, ["M02_CIVIL01", "M02_CIVIL02"]);
        assert_eq!(usual.as_deref(), Some("Civil"));
    }

    #[test]
    fn reads_how_things_start() {
        let mut b = Vec::new();
        b.extend_from_slice(&(-1i32).to_le_bytes());
        b.push(1);
        b.extend_from_slice(&2u32.to_le_bytes());
        for (id, on) in [(3941i32, 1u8), (12, 0)] {
            b.extend_from_slice(&id.to_le_bytes());
            b.extend_from_slice(&[on, on]);
        }
        b.extend_from_slice(&[0; 12]);
        b.extend_from_slice(&[64, 0, 0, 0, 1, 0, 0, 0]);
        b.extend_from_slice(&0f32.to_le_bytes());
        b.extend_from_slice(&800f32.to_le_bytes());
        b.push(3);
        b.extend_from_slice(&[0; 22]);
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&[0; 8]);
        for v in [0.5f32, 2.0, 7.0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let (burning, person, _) = start_after(&b, 0, true).unwrap();
        assert_eq!(burning, [3941]);
        let p = person.unwrap();
        assert_eq!((p.state, p.life, p.reason), (1, 800.0, 3));
        assert_eq!((p.drain, p.gain, p.equipment), (0.5, 7.0, 64));
    }

    #[test]
    fn finds_routes_and_streets() {
        let mut b = vec![7u8; 5]; // not aligned
        let line = |b: &mut Vec<u8>, kind: u32| {
            for v in [kind, 0x102, 2] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            for v in [0.0f32, 0.0, 1.0, 500.0, 0.0, 2.0] {
                b.extend_from_slice(&v.to_le_bytes());
            }
        };
        line(&mut b, 0x105);
        b.push(0);
        line(&mut b, 0x101);
        assert_eq!(find_lines(&b, 0, 0x105).len(), 1);
        let streets = find_lines(&b, 0, 0x101);
        assert_eq!(streets.len(), 1);
        assert_eq!(streets[0].1[1], [500.0, 0.0, 2.0]);
    }
}
