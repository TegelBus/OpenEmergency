//! Playing together over the internet (`iroh`). (Part of `App`.)
//!
//! One player hosts and runs the simulation; up to three friends join with a
//! short code. Reliable streams carry `Hello`, `Welcome` (a compressed save),
//! `Changes` and camera positions; unreliable QUIC datagrams carry `Moves`
//! ten times a second, and guests draw 150 ms behind the host.

use super::*;
use iroh::{
    endpoint::{presets, Connection, RecvStream, SendStream},
    Endpoint, EndpointId,
};
use oe_vfs::{Origin, Vfs};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

const ALPN: &[u8] = b"openemergency/mp/2";
const PROTOCOL: u32 = 2;
const MAX_GUESTS: usize = 3;
/// The largest message a guest takes from the host (a snapshot is ~100 KB).
const MAX_FRAME: usize = 16 * 1024 * 1024;
/// The largest message the host takes from anybody.
const MAX_GUEST_FRAME: usize = 64 * 1024;
/// How many may be knocking at the same time.
const MAX_WAITING: usize = 8;
/// Messages for one guest that may wait for a slow line (~13 s of play).
const QUEUE: usize = 64;
/// How long to wait for the internet, and for somebody to say who they are.
const PATIENCE: Duration = Duration::from_secs(15);
const MAX_DGRAM: usize = 900;
const MOVES_EVERY: f32 = 0.10;
const CHANGES_EVERY: f32 = 0.20;
const INTERP_DELAY: f32 = 0.15;
/// How much one guest may ask: at once, and per second for longer.
const BURST: f32 = 120.0;
const PER_SECOND: f32 = 30.0;
/// The most units in one order or selection.
const MOST_UNITS: usize = 300;
const NO_INTERNET: &str = "no connection to the internet";
const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Encode an `EndpointId` as 52 base32 characters in four groups of 13.
pub fn format_join_code(id: &EndpointId) -> String {
    let bytes = id.as_bytes();
    let mut raw = String::with_capacity(52);
    let mut buf = 0u32;
    let mut bits = 0;
    for &b in bytes {
        buf = (buf << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            raw.push(BASE32[((buf >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        raw.push(BASE32[((buf << (5 - bits)) & 31) as usize] as char);
    }
    let mut grouped = String::with_capacity(55);
    for (i, ch) in raw.chars().enumerate() {
        if i > 0 && i % 13 == 0 {
            grouped.push('-');
        }
        grouped.push(ch);
    }
    grouped
}

/// Read a join code (grouped base32 or 64-character hex).
pub fn parse_join_code(code: &str) -> Result<EndpointId, String> {
    let clean: String = code
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if clean.len() == 64 {
        return EndpointId::from_str(&clean).map_err(|e| format!("invalid join code ({e})"));
    }
    if clean.len() != 52 {
        return Err(format!(
            "join code must be 52 characters (got {})",
            clean.len()
        ));
    }
    let mut out = Vec::with_capacity(32);
    let mut buf = 0u32;
    let mut bits = 0;
    for ch in clean.bytes() {
        let val = match ch {
            b'a'..=b'z' => u32::from(ch - b'a'),
            b'2'..=b'7' => u32::from(ch - b'2' + 26),
            _ => {
                return Err(format!(
                    "unexpected character '{}' in join code",
                    ch as char
                ))
            }
        };
        buf = (buf << 5) | val;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            if out.len() < 32 {
                out.push((buf >> bits) as u8);
            }
        }
    }
    let bytes: [u8; 32] = out
        .try_into()
        .map_err(|_| "join code length error".to_string())?;
    EndpointId::from_bytes(&bytes).map_err(|e| format!("invalid join code ({e})"))
}

/// Fast per-folder fingerprint of the active mod (or base prototypes/scripts).
pub fn fingerprint(vfs: &Vfs, active_mod: Option<&str>) -> Vec<(String, u64)> {
    let cats: &[&str] = if active_mod.is_some() {
        &["maps", "prototypes", "scripts", "specs"]
    } else {
        &["prototypes", "scripts"]
    };
    let mut hashes: Vec<(String, u64)> = cats
        .iter()
        .map(|c| ((*c).to_string(), 0xcbf2_9ce4_8422_2325))
        .collect();
    let fnv = |mut h: u64, data: &[u8]| {
        for &b in data {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h
    };
    for (norm, disk) in vfs.files() {
        let origin = vfs.resolve_with_origin(norm).map(|(_, o)| o);
        if active_mod.is_some() && matches!(origin, Some(Origin::Base) | None) {
            continue;
        }
        let Some(top) = norm.split('/').next() else {
            continue;
        };
        let Some((_, h)) = hashes.iter_mut().find(|(c, _)| c == top) else {
            continue;
        };
        *h = fnv(*h, norm.as_bytes());
        *h = fnv(*h, &[0xff]);
        if active_mod.is_some() {
            let len = std::fs::metadata(disk).map_or(0, |m| m.len());
            *h = fnv(*h, &len.to_le_bytes());
        }
    }
    hashes
}

/// None when both sides match; otherwise a human-readable explanation.
pub fn compare_fingerprints(
    host_mod: Option<&str>,
    host_fp: &[(String, u64)],
    guest_mod: Option<&str>,
    guest_fp: &[(String, u64)],
) -> Option<String> {
    if host_mod != guest_mod {
        return Some(format!(
            "the host plays '{}' while you have '{}'",
            host_mod.unwrap_or("Emergency 4 (no mod)"),
            guest_mod.unwrap_or("Emergency 4 (no mod)")
        ));
    }
    let mut diff = Vec::new();
    for (cat, h) in host_fp {
        let g = guest_fp.iter().find(|(c, _)| c == cat).map(|(_, v)| *v);
        if g != Some(*h) {
            diff.push(cat.as_str());
        }
    }
    (!diff.is_empty()).then(|| format!("game or mod files differ in: {}", diff.join(", ")))
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleMove {
    pub id: u32,
    pub pos: [f32; 2],
    pub heading: f32,
    pub speed: f32,
    pub steer: f32,
    pub altitude: f32,
    pub flags: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PersonMove {
    pub id: u32,
    pub pos: [f32; 2],
    pub heading: f32,
    pub flags: u8,
    pub anim: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MovesPacket {
    pub seq: u32,
    pub time: f32,
    pub vehicles: Vec<VehicleMove>,
    pub persons: Vec<PersonMove>,
}

impl MovesPacket {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(MAX_DGRAM);
        out.extend_from_slice(b"OEM1");
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.time.to_le_bytes());
        out.extend_from_slice(&(self.vehicles.len() as u16).to_le_bytes());
        out.extend_from_slice(&(self.persons.len() as u16).to_le_bytes());
        for v in &self.vehicles {
            out.extend_from_slice(&v.id.to_le_bytes());
            out.extend_from_slice(&v.pos[0].to_le_bytes());
            out.extend_from_slice(&v.pos[1].to_le_bytes());
            out.extend_from_slice(&v.heading.to_le_bytes());
            out.extend_from_slice(&v.speed.to_le_bytes());
            out.extend_from_slice(&v.steer.to_le_bytes());
            out.extend_from_slice(&v.altitude.to_le_bytes());
            out.push(v.flags);
        }
        for p in &self.persons {
            out.extend_from_slice(&p.id.to_le_bytes());
            out.extend_from_slice(&p.pos[0].to_le_bytes());
            out.extend_from_slice(&p.pos[1].to_le_bytes());
            out.extend_from_slice(&p.heading.to_le_bytes());
            out.push(p.flags);
            let a = p.anim.as_bytes();
            let n = a.len().min(63);
            out.push(n as u8);
            out.extend_from_slice(&a[..n]);
        }
        out
    }

    pub fn from_bytes(data: &[u8]) -> Option<MovesPacket> {
        if data.len() < 16 || &data[..4] != b"OEM1" {
            return None;
        }
        let mut i = 4;
        let u16_at = |i: &mut usize| -> Option<u16> {
            let b = data.get(*i..*i + 2)?;
            *i += 2;
            Some(u16::from_le_bytes([b[0], b[1]]))
        };
        let u32_at = |i: &mut usize| -> Option<u32> {
            let b = data.get(*i..*i + 4)?;
            *i += 4;
            Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let f32_at = |i: &mut usize| -> Option<f32> { Some(f32::from_bits(u32_at(i)?)) };

        let seq = u32_at(&mut i)?;
        let time = f32_at(&mut i)?;
        let vc = u16_at(&mut i)? as usize;
        let pc = u16_at(&mut i)? as usize;
        let mut vehicles = Vec::with_capacity(vc.min(128));
        for _ in 0..vc {
            let id = u32_at(&mut i)?;
            let x = f32_at(&mut i)?;
            let y = f32_at(&mut i)?;
            let heading = f32_at(&mut i)?;
            let speed = f32_at(&mut i)?;
            let steer = f32_at(&mut i)?;
            let altitude = f32_at(&mut i)?;
            let flags = *data.get(i)?;
            i += 1;
            vehicles.push(VehicleMove {
                id,
                pos: [x, y],
                heading,
                speed,
                steer,
                altitude,
                flags,
            });
        }
        let mut persons = Vec::with_capacity(pc.min(128));
        for _ in 0..pc {
            let id = u32_at(&mut i)?;
            let x = f32_at(&mut i)?;
            let y = f32_at(&mut i)?;
            let heading = f32_at(&mut i)?;
            let flags = *data.get(i)?;
            let n = *data.get(i + 1)? as usize;
            i += 2;
            let anim = std::str::from_utf8(data.get(i..i + n)?).ok()?.to_string();
            i += n;
            persons.push(PersonMove {
                id,
                pos: [x, y],
                heading,
                flags,
                anim,
            });
        }
        Some(MovesPacket {
            seq,
            time,
            vehicles,
            persons,
        })
    }
}

/// Split one tick's moves into self-contained datagrams of at most `MAX_DGRAM` bytes.
pub fn pack_moves(
    seq: u32,
    time: f32,
    vehicles: &[VehicleMove],
    persons: &[PersonMove],
) -> Vec<Vec<u8>> {
    let mut chunks = Vec::new();
    let mut cur = MovesPacket {
        seq,
        time,
        vehicles: Vec::new(),
        persons: Vec::new(),
    };
    let mut used = 16usize;
    for v in vehicles {
        if used + 29 > MAX_DGRAM && (!cur.vehicles.is_empty() || !cur.persons.is_empty()) {
            chunks.push(cur.to_bytes());
            cur.vehicles.clear();
            cur.persons.clear();
            used = 16;
        }
        cur.vehicles.push(v.clone());
        used += 29;
    }
    for p in persons {
        let sz = 18 + p.anim.len().min(63);
        if used + sz > MAX_DGRAM && (!cur.vehicles.is_empty() || !cur.persons.is_empty()) {
            chunks.push(cur.to_bytes());
            cur.vehicles.clear();
            cur.persons.clear();
            used = 16;
        }
        cur.persons.push(p.clone());
        used += sz;
    }
    if !cur.vehicles.is_empty() || !cur.persons.is_empty() {
        chunks.push(cur.to_bytes());
    }
    chunks
}

#[derive(Clone, Copy)]
struct VSample {
    time: f32,
    pos: V2,
    heading: f32,
    speed: f32,
    steer: f32,
    altitude: f32,
    flags: u8,
}

#[derive(Clone)]
struct PSample {
    time: f32,
    pos: V2,
    heading: f32,
    flags: u8,
    anim: String,
}

fn short_angle(from: f32, to: f32, t: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let diff = (to - from + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI;
    from + diff * t
}

/// Slides vehicles and persons smoothly ~150 ms behind the host's `Moves`.
#[derive(Default)]
pub struct GuestBuffer {
    render_time: Option<f32>,
    latest_time: f32,
    vehicles: HashMap<u32, VecDeque<VSample>>,
    persons: HashMap<u32, VecDeque<PSample>>,
}

impl GuestBuffer {
    pub fn clear(&mut self) {
        self.render_time = None;
        self.latest_time = 0.0;
        self.vehicles.clear();
        self.persons.clear();
    }

    pub fn push_moves(&mut self, pkt: MovesPacket) {
        if pkt.time > self.latest_time {
            self.latest_time = pkt.time;
        }
        if self.render_time.is_none() {
            self.render_time = Some((pkt.time - INTERP_DELAY).max(0.0));
        }
        for v in pkt.vehicles {
            let q = self.vehicles.entry(v.id).or_default();
            if q.back().is_some_and(|last| pkt.time < last.time) {
                continue;
            }
            if q.back()
                .is_some_and(|last| (pkt.time - last.time).abs() < 1e-4)
            {
                q.pop_back();
            }
            q.push_back(VSample {
                time: pkt.time,
                pos: V2::from_array(v.pos),
                heading: v.heading,
                speed: v.speed,
                steer: v.steer,
                altitude: v.altitude,
                flags: v.flags,
            });
            while q.len() > 10 {
                q.pop_front();
            }
        }
        for p in pkt.persons {
            let q = self.persons.entry(p.id).or_default();
            if q.back().is_some_and(|last| pkt.time < last.time) {
                continue;
            }
            if q.back()
                .is_some_and(|last| (pkt.time - last.time).abs() < 1e-4)
            {
                q.pop_back();
            }
            q.push_back(PSample {
                time: pkt.time,
                pos: V2::from_array(p.pos),
                heading: p.heading,
                flags: p.flags,
                anim: p.anim,
            });
            while q.len() > 10 {
                q.pop_front();
            }
        }
    }

    pub(super) fn push_resting(&mut self, spots: Vec<save::RestingSpot>) {
        for r in spots {
            if r.time > self.latest_time {
                self.latest_time = r.time;
            }
            if r.gone {
                if r.is_person {
                    self.persons.remove(&r.id);
                } else {
                    self.vehicles.remove(&r.id);
                }
                continue;
            }
            if r.is_person {
                let q = self.persons.entry(r.id).or_default();
                if q.back().is_none_or(|last| r.time >= last.time - 1e-3) {
                    let prev_flags = q.back().map_or(0, |l| l.flags & !1);
                    let prev_anim = q.back().map_or_else(String::new, |l| l.anim.clone());
                    q.push_back(PSample {
                        time: r.time,
                        pos: V2::from_array(r.pos),
                        heading: r.heading,
                        flags: prev_flags,
                        anim: prev_anim,
                    });
                    while q.len() > 10 {
                        q.pop_front();
                    }
                }
            } else {
                let q = self.vehicles.entry(r.id).or_default();
                if q.back().is_none_or(|last| r.time >= last.time - 1e-3) {
                    let (alt, flags) = q.back().map_or((0.0, 0xff), |l| (l.altitude, l.flags));
                    q.push_back(VSample {
                        time: r.time,
                        pos: V2::from_array(r.pos),
                        heading: r.heading,
                        speed: 0.0,
                        steer: 0.0,
                        altitude: alt,
                        flags,
                    });
                    while q.len() > 10 {
                        q.pop_front();
                    }
                }
            }
        }
    }

    fn advance_clock(&mut self, dt: f32) -> Option<f32> {
        let mut t = self.render_time? + dt;
        let goal = (self.latest_time - INTERP_DELAY).max(0.0);
        if (goal - t).abs() > 1.5 {
            t = goal;
        } else {
            t += (goal - t).clamp(-0.5 * dt, 0.5 * dt);
        }
        self.render_time = Some(t);
        Some(t)
    }

    fn sample_vehicle(&mut self, id: u32, t: f32) -> Option<(V2, f32, f32, f32, f32, u8)> {
        let q = self.vehicles.get_mut(&id)?;
        while q.len() > 2 && q[1].time <= t {
            q.pop_front();
        }
        let s0 = q.front().copied()?;
        Some(match q.get(1).copied() {
            Some(s1) if t >= s0.time && s1.time > s0.time => {
                let k = ((t - s0.time) / (s1.time - s0.time)).clamp(0.0, 1.0);
                (
                    s0.pos.lerp(s1.pos, k),
                    short_angle(s0.heading, s1.heading, k),
                    s0.speed + (s1.speed - s0.speed) * k,
                    s0.steer + (s1.steer - s0.steer) * k,
                    s0.altitude + (s1.altitude - s0.altitude) * k,
                    if k < 0.5 { s0.flags } else { s1.flags },
                )
            }
            None if t > s0.time && s0.speed > 5.0 => {
                let extra = (t - s0.time).min(0.22);
                (
                    s0.pos + V2::from_angle(s0.heading) * (s0.speed * extra),
                    s0.heading,
                    s0.speed,
                    s0.steer,
                    s0.altitude,
                    s0.flags,
                )
            }
            _ => (
                s0.pos,
                s0.heading,
                s0.speed,
                s0.steer,
                s0.altitude,
                s0.flags,
            ),
        })
    }

    pub fn step(
        &mut self,
        dt: f32,
        vehicles: &mut [Vehicle],
        persons: &mut [Person],
        map: &oe_formats::e4m::Map,
    ) -> Option<f32> {
        let t = self.advance_clock(dt)?;

        for v in vehicles {
            if let Some((pos, heading, speed, steer, alt, flags)) = self.sample_vehicle(v.id, t) {
                v.position = pos;
                v.heading = heading;
                v.speed = speed;
                v.steer = steer;
                if flags != 0xff {
                    v.altitude = alt;
                    v.below = flags & 1 != 0;
                    v.blue_lights = flags & 2 != 0;
                    v.siren = flags & 4 != 0;
                    v.light_on = flags & 8 != 0;
                    v.cannon = flags & 16 != 0;
                }
                v.wheel_spin += v.speed * dt / 20.0;
                v.update_transform(map);
            }
            v.animate(dt);
        }

        for p in persons {
            if p.in_vehicle.is_some() || p.carried_by.is_some() {
                continue;
            }
            if let Some(q) = self.persons.get_mut(&p.id) {
                while q.len() > 2 && q[1].time <= t {
                    q.pop_front();
                }
                if let Some(s0) = q.front() {
                    let (pos, heading, flags, anim) = match q.get(1) {
                        Some(s1) if t >= s0.time && s1.time > s0.time => {
                            let k = ((t - s0.time) / (s1.time - s0.time)).clamp(0.0, 1.0);
                            (
                                s0.pos.lerp(s1.pos, k),
                                short_angle(s0.heading, s1.heading, k),
                                if k < 0.5 { s0.flags } else { s1.flags },
                                if k < 0.5 { &s0.anim } else { &s1.anim },
                            )
                        }
                        _ => (s0.pos, s0.heading, s0.flags, &s0.anim),
                    };
                    p.position = pos;
                    p.heading = heading;
                    p.moving = flags & 1 != 0;
                    p.running = flags & 2 != 0;
                    p.in_water = flags & 4 != 0;
                    p.below = flags & 8 != 0;
                    p.pulls = flags & 16 != 0;
                    p.aiming = flags & 32 != 0;
                    if !anim.is_empty() && p.anim != anim.as_str() {
                        p.anim = crate::names::intern(anim);
                        p.anim_time = 0.0;
                    }
                }
            }
            p.anim_time += dt * 1000.0;
            let (x, y) = (p.position.x, p.position.y);
            let water = map.water_at(x, y).filter(|_| p.in_water);
            let z = match (p.house, water) {
                (Some(h), _) => h.1,
                _ if p.ledge.is_some_and(|l| l.0 == p.position) => p.ledge.map_or(0.0, |l| l.1),
                (_, Some(z)) => z,
                _ if p.below => map.terrain_at(x, y),
                _ => map.height_at(x, y),
            };
            p.transform = glam::Mat4::from_translation(Vec3::new(x, y, z))
                * glam::Mat4::from_rotation_z(match p.facing {
                    Some(a) if p.pulls => a,
                    _ => p.heading,
                });
        }
        Some(t)
    }
}

/// What a guest asks the host for.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) enum Ask {
    Order(players::Order),
    Call(players::Call),
}

/// What only one player has to know.
#[derive(Debug, Default, Serialize, Deserialize)]
struct News {
    notes: Vec<String>,
    comments: Vec<(String, String)>,
    help: Vec<String>,
    /// Scripts and boarding change what is selected.
    select: Vec<u32>,
    deselect: Vec<u32>,
}

#[derive(Serialize, Deserialize)]
enum ClientMsg {
    Hello {
        game_version: String,
        protocol: u32,
        name: String,
        active_mod: Option<String>,
        fingerprint: Vec<(String, u64)>,
    },
    /// Where they look (ground x, y and distance) and what they have selected.
    Look([f32; 3], Vec<u32>),
    Ask(Ask),
    Ping(u64),
    Bye,
}

#[derive(Serialize, Deserialize)]
enum ServerMsg {
    /// With a snapshot behind it.
    Welcome {
        player: u8,
    },
    Rejected(String),
    /// With the packed changes behind it.
    Changes,
    /// With a snapshot behind it.
    Snapshot,
    News(News),
    Pong(u64),
    Bye(String),
}

/// A message on its way to a guest: what it is, and packed data behind it.
struct Parcel {
    msg: ServerMsg,
    data: Vec<u8>,
}

/// A frame: length of the message, length of the data, message, data.
async fn write_frame<T: Serialize>(
    send: &mut SendStream,
    msg: &T,
    data: &[u8],
) -> Result<usize, String> {
    let head = serde_json::to_vec(msg).map_err(|e| e.to_string())?;
    if head.len() + data.len() > MAX_FRAME {
        return Err("message too large".into());
    }
    let mut frame = Vec::with_capacity(8 + head.len() + data.len());
    frame.extend((head.len() as u32).to_le_bytes());
    frame.extend((data.len() as u32).to_le_bytes());
    frame.extend(head);
    frame.extend(data);
    send.write_all(&frame).await.map_err(|e| e.to_string())?;
    Ok(frame.len())
}

async fn read_frame<T: for<'de> Deserialize<'de>>(
    recv: &mut RecvStream,
    most: usize,
) -> Result<(T, Vec<u8>), String> {
    let mut lens = [0u8; 8];
    recv.read_exact(&mut lens)
        .await
        .map_err(|e| e.to_string())?;
    let len = |i: usize| u32::from_le_bytes([lens[i], lens[i + 1], lens[i + 2], lens[i + 3]]);
    let (head, data) = (len(0) as usize, len(4) as usize);
    if head == 0 || head.saturating_add(data) > most {
        return Err(format!("invalid message size {head}+{data}"));
    }
    let mut buf = vec![0u8; head];
    recv.read_exact(&mut buf).await.map_err(|e| e.to_string())?;
    let msg = serde_json::from_slice(&buf).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; data];
    recv.read_exact(&mut buf).await.map_err(|e| e.to_string())?;
    Ok((msg, buf))
}

/// Fault injection for testing lag and lost packets on purpose.
#[derive(Clone, Copy, Default)]
pub struct Faults {
    pub lag_ms: u64,
    pub loss: f32,
}

enum HostOut {
    Moves(Vec<Vec<u8>>),
    Changes(Vec<u8>),
    News(u8, News),
    /// For one guest who lost track, or for all.
    Snapshot(Option<u8>, Vec<u8>),
    /// Somebody may come in. What is sent after this reaches them too.
    Admit {
        door: Door,
        player: u8,
        snapshot_gz: Vec<u8>,
    },
    Bye(String),
}

/// Somebody who knocks, and the way to answer.
struct Door {
    conn: Connection,
    reliable: tokio::sync::mpsc::Sender<Arc<Parcel>>,
    answer: tokio::sync::oneshot::Sender<Result<u8, String>>,
}

enum HostIn {
    Ready(String),
    Failed(String),
    JoinRequest {
        name: String,
        active_mod: Option<String>,
        fingerprint: Vec<(String, u64)>,
        door: Door,
    },
    /// The line of this guest was too slow: they need a fresh snapshot.
    LostTrack(u8),
    GuestLook(u8, [f32; 3], Vec<u32>),
    GuestAsks(u8, Ask),
    GuestLeft(u8, String),
}

enum GuestOut {
    Look([f32; 3], Vec<u32>),
    Ask(Ask),
    Bye,
}

enum GuestIn {
    Status(String),
    Welcome { player: u8, snapshot_gz: Vec<u8> },
    Moves(MovesPacket),
    Changes(Vec<u8>),
    Snapshot(Vec<u8>),
    News(News),
    Ended { reason: String, clean: bool },
}

pub struct NetStats {
    pub bytes_sent: Arc<AtomicU64>,
    pub dgrams_sent: Arc<AtomicU64>,
    pub dgrams_dropped: Arc<AtomicU64>,
    /// The longest it took to see what changed (µs): a frame waits for that.
    pub slowest: AtomicU64,
    pub started: Instant,
}

enum Role {
    Idle,
    Hosting {
        code: Option<String>,
        code_written: bool,
        tx: tokio::sync::mpsc::UnboundedSender<HostOut>,
        rx: Receiver<HostIn>,
        guests: Vec<(u8, String)>,
        sent_world: Box<save::SentWorld>,
        last_moved: HashMap<(bool, u32), ([f32; 2], f32, f32)>,
        moves_wait: f32,
        changes_wait: f32,
        seq: u32,
        toasts: Vec<String>,
        /// What each guest has selected, as far as both sides know.
        chosen: HashMap<u8, Vec<u32>>,
        stats: NetStats,
    },
    Guest {
        player: u8,
        status: String,
        connected: bool,
        finished_clean: bool,
        tx: tokio::sync::mpsc::UnboundedSender<GuestOut>,
        rx: Receiver<GuestIn>,
        buffer: GuestBuffer,
        queued_changes: Vec<Vec<u8>>,
        cam_wait: f32,
    },
}

pub struct Net {
    role: Role,
    pub join_input: String,
    pub player_name: String,
    pub notice: Option<(String, bool)>,
    pub host_file: Option<PathBuf>,
    pub auto_join: Option<String>,
    pub faults: Faults,
    pub live_test: bool,
    pub dumped: bool,
    pub tried: bool,
}

impl Net {
    pub(super) fn from_args(args: &StartupArgs) -> Net {
        Net {
            host_file: args.host.clone(),
            auto_join: args.join.clone(),
            faults: Faults {
                lag_ms: args.net_lag,
                loss: args.net_loss.clamp(0.0, 1.0),
            },
            live_test: args.join.is_some() && args.screenshot.is_some(),
            ..Default::default()
        }
    }
}

impl Default for Net {
    fn default() -> Net {
        Net {
            role: Role::Idle,
            join_input: String::new(),
            player_name: "Friend".to_string(),
            notice: None,
            host_file: None,
            auto_join: None,
            faults: Faults::default(),
            live_test: false,
            dumped: false,
            tried: false,
        }
    }
}

fn spawn_host_thread(
    faults: Faults,
    ctx: egui::Context,
) -> (
    tokio::sync::mpsc::UnboundedSender<HostOut>,
    Receiver<HostIn>,
    NetStats,
) {
    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<HostOut>();
    let (in_tx, in_rx) = mpsc::channel::<HostIn>();
    let bytes_sent = Arc::new(AtomicU64::new(0));
    let dgrams_sent = Arc::new(AtomicU64::new(0));
    let dgrams_dropped = Arc::new(AtomicU64::new(0));
    let stats = NetStats {
        bytes_sent: bytes_sent.clone(),
        dgrams_sent: dgrams_sent.clone(),
        dgrams_dropped: dgrams_dropped.clone(),
        slowest: AtomicU64::new(0),
        started: Instant::now(),
    };

    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        else {
            let _ = in_tx.send(HostIn::Failed("could not start network runtime".into()));
            return;
        };
        rt.block_on(async move {
            let ep = match Endpoint::builder(presets::N0)
                .alpns(vec![ALPN.to_vec()])
                .bind()
                .await
            {
                Ok(e) => e,
                Err(e) => {
                    let _ = in_tx.send(HostIn::Failed(format!("network bind failed: {e}")));
                    ctx.request_repaint();
                    return;
                }
            };
            if tokio::time::timeout(PATIENCE, ep.online()).await.is_err() {
                let _ = in_tx.send(HostIn::Failed(NO_INTERNET.into()));
                ctx.request_repaint();
                ep.close().await;
                return;
            }
            let code = format_join_code(&ep.id());
            let _ = in_tx.send(HostIn::Ready(code));
            ctx.request_repaint();

            struct Peer {
                player: u8,
                conn: Connection,
                reliable: tokio::sync::mpsc::Sender<Arc<Parcel>>,
                /// Missed something: only a snapshot helps.
                lost: bool,
                asked: bool,
            }
            let peers: Arc<tokio::sync::Mutex<Vec<Peer>>> =
                Arc::new(tokio::sync::Mutex::new(Vec::new()));

            let peers_accept = peers.clone();
            let in_accept = in_tx.clone();
            let ctx_accept = ctx.clone();
            let bytes_accept = bytes_sent.clone();
            let ep_accept = ep.clone();
            let waiting = Arc::new(tokio::sync::Semaphore::new(MAX_WAITING));
            tokio::spawn(async move {
                while let Some(incoming) = ep_accept.accept().await {
                    let Ok(place) = waiting.clone().try_acquire_owned() else {
                        incoming.refuse();
                        continue;
                    };
                    let peers = peers_accept.clone();
                    let in_tx = in_accept.clone();
                    let ctx = ctx_accept.clone();
                    let bytes_sent = bytes_accept.clone();
                    tokio::spawn(async move {
                        let hello = tokio::time::timeout(PATIENCE, async {
                            let conn = incoming.await.ok()?;
                            let (send, mut recv) = conn.accept_bi().await.ok()?;
                            let (msg, _) = read_frame(&mut recv, MAX_GUEST_FRAME).await.ok()?;
                            Some((conn, send, recv, msg))
                        });
                        let Ok(Some((conn, mut send, mut recv, hello))) = hello.await else {
                            return;
                        };
                        let ClientMsg::Hello {
                            game_version,
                            protocol,
                            name,
                            active_mod,
                            fingerprint,
                        } = hello
                        else {
                            return;
                        };
                        if protocol != PROTOCOL || game_version != env!("CARGO_PKG_VERSION") {
                            let reason = format!(
                                "version mismatch (host v{}, you v{game_version})",
                                env!("CARGO_PKG_VERSION")
                            );
                            refuse(&conn, &mut send, reason).await;
                            return;
                        }
                        let (rel_tx, mut rel_rx) = tokio::sync::mpsc::channel::<Arc<Parcel>>(QUEUE);
                        let (answer, answered) = tokio::sync::oneshot::channel();
                        let request = HostIn::JoinRequest {
                            name,
                            active_mod,
                            fingerprint,
                            door: Door {
                                conn: conn.clone(),
                                reliable: rel_tx,
                                answer,
                            },
                        };
                        if in_tx.send(request).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                        let player = match answered.await {
                            Ok(Ok(player)) => player,
                            Ok(Err(reason)) => {
                                refuse(&conn, &mut send, reason).await;
                                return;
                            }
                            Err(_) => return,
                        };
                        drop(place);

                        let writer = async {
                            while let Some(p) = rel_rx.recv().await {
                                if faults.lag_ms > 0 {
                                    tokio::time::sleep(Duration::from_millis(faults.lag_ms)).await;
                                }
                                match write_frame(&mut send, &p.msg, &p.data).await {
                                    Ok(n) => {
                                        bytes_sent.fetch_add(n as u64, Relaxed);
                                    }
                                    Err(_) => break,
                                }
                                if matches!(p.msg, ServerMsg::Bye(_)) {
                                    let _ = send.finish();
                                    let _ = send.stopped().await;
                                    break;
                                }
                            }
                            "disconnected"
                        };
                        let reader = async {
                            // so many at once, and so many a second after that
                            let (mut left, mut since) = (BURST, Instant::now());
                            loop {
                                match read_frame::<ClientMsg>(&mut recv, MAX_GUEST_FRAME).await {
                                    Ok((ClientMsg::Look(c, ids), _)) => {
                                        let _ = in_tx.send(HostIn::GuestLook(player, c, ids));
                                    }
                                    Ok((ClientMsg::Ask(a), _)) => {
                                        let _ = in_tx.send(HostIn::GuestAsks(player, a));
                                        ctx.request_repaint();
                                    }
                                    Ok((ClientMsg::Ping(_), _)) => {}
                                    Ok((ClientMsg::Bye, _)) => break "left the game",
                                    Ok((ClientMsg::Hello { .. }, _)) | Err(_) => {
                                        break "disconnected"
                                    }
                                }
                                left += since.elapsed().as_secs_f32() * PER_SECOND;
                                left = left.min(BURST) - 1.0;
                                since = Instant::now();
                                if left < 0.0 {
                                    break "sent too much";
                                }
                            }
                        };
                        // whichever ends first ends it all
                        let reason = tokio::select! {
                            r = writer => r,
                            r = reader => r,
                        };
                        conn.close(0u32.into(), b"bye");
                        peers.lock().await.retain(|p| p.player != player);
                        let _ = in_tx.send(HostIn::GuestLeft(player, reason.into()));
                        ctx.request_repaint();
                    });
                }
            });

            let mut rng = 0x9e37_79b9_7f4a_7c15u64;
            while let Some(cmd) = out_rx.recv().await {
                match cmd {
                    HostOut::Moves(chunks) => {
                        let list: Vec<Connection> =
                            peers.lock().await.iter().map(|p| p.conn.clone()).collect();
                        if list.is_empty() {
                            continue;
                        }
                        for chunk in chunks {
                            for conn in &list {
                                rng ^= rng << 13;
                                rng ^= rng >> 7;
                                rng ^= rng << 17;
                                let roll = (rng >> 40) as f32 / ((1u32 << 24) as f32);
                                if faults.loss > 0.0 && roll < faults.loss {
                                    dgrams_dropped.fetch_add(1, Relaxed);
                                    continue;
                                }
                                let len = chunk.len() as u64;
                                let data = chunk.clone().into();
                                let conn = conn.clone();
                                let bytes_sent = bytes_sent.clone();
                                let dgrams_sent = dgrams_sent.clone();
                                let lag = faults.lag_ms;
                                if lag > 0 {
                                    tokio::spawn(async move {
                                        tokio::time::sleep(Duration::from_millis(lag)).await;
                                        if conn.send_datagram(data).is_ok() {
                                            bytes_sent.fetch_add(len, Relaxed);
                                            dgrams_sent.fetch_add(1, Relaxed);
                                        }
                                    });
                                } else if conn.send_datagram(data).is_ok() {
                                    bytes_sent.fetch_add(len, Relaxed);
                                    dgrams_sent.fetch_add(1, Relaxed);
                                }
                            }
                        }
                    }
                    HostOut::Changes(gz) => {
                        let parcel = Arc::new(Parcel {
                            msg: ServerMsg::Changes,
                            data: gz,
                        });
                        for p in peers.lock().await.iter_mut() {
                            if !p.lost {
                                p.lost = p.reliable.try_send(parcel.clone()).is_err();
                                p.asked = false;
                            } else if !p.asked && p.reliable.capacity() == QUEUE {
                                // what was waiting is out: the line works again
                                p.asked = true;
                                let _ = in_tx.send(HostIn::LostTrack(p.player));
                                ctx.request_repaint();
                            }
                        }
                    }
                    HostOut::News(player, news) => {
                        let parcel = Arc::new(Parcel {
                            msg: ServerMsg::News(news),
                            data: Vec::new(),
                        });
                        let mut peers = peers.lock().await;
                        let peer = peers.iter_mut().find(|p| p.player == player);
                        if let Some(p) = peer.filter(|p| !p.lost) {
                            p.lost = p.reliable.try_send(parcel).is_err();
                        }
                    }
                    HostOut::Snapshot(to, gz) => {
                        let parcel = Arc::new(Parcel {
                            msg: ServerMsg::Snapshot,
                            data: gz,
                        });
                        for p in peers.lock().await.iter_mut() {
                            if to.is_none_or(|to| to == p.player) {
                                p.lost = p.reliable.try_send(parcel.clone()).is_err();
                                p.asked = false;
                            }
                        }
                    }
                    HostOut::Admit {
                        door,
                        player,
                        snapshot_gz,
                    } => {
                        let mut peers = peers.lock().await;
                        let _ = door.reliable.try_send(Arc::new(Parcel {
                            msg: ServerMsg::Welcome { player },
                            data: snapshot_gz,
                        }));
                        if door.answer.send(Ok(player)).is_err() {
                            // gone before the door was open
                            let _ = in_tx.send(HostIn::GuestLeft(player, "disconnected".into()));
                            ctx.request_repaint();
                            continue;
                        }
                        peers.push(Peer {
                            player,
                            conn: door.conn,
                            reliable: door.reliable,
                            lost: false,
                            asked: false,
                        });
                    }
                    HostOut::Bye(why) => {
                        let parcel = Arc::new(Parcel {
                            msg: ServerMsg::Bye(why),
                            data: Vec::new(),
                        });
                        for p in peers.lock().await.iter() {
                            let _ = p.reliable.try_send(parcel.clone());
                        }
                        tokio::time::sleep(Duration::from_millis(180 + faults.lag_ms)).await;
                        break;
                    }
                }
            }
            ep.close().await;
        });
    });

    (out_tx, in_rx, stats)
}

/// Say why somebody can't come in, and wait until they have heard it.
async fn refuse(conn: &Connection, send: &mut SendStream, reason: String) {
    let _ = write_frame(send, &ServerMsg::Rejected(reason), &[]).await;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
}

fn spawn_guest_thread(
    code_or_file: String,
    name: String,
    active_mod: Option<String>,
    fp: Vec<(String, u64)>,
    faults: Faults,
    ctx: egui::Context,
) -> (
    tokio::sync::mpsc::UnboundedSender<GuestOut>,
    Receiver<GuestIn>,
) {
    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<GuestOut>();
    let (in_tx, in_rx) = mpsc::channel::<GuestIn>();

    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        else {
            let _ = in_tx.send(GuestIn::Ended {
                reason: "could not start network runtime".into(),
                clean: false,
            });
            return;
        };
        rt.block_on(async move {
            let raw_code = if code_or_file.contains('/') || code_or_file.ends_with(".code") {
                let _ = in_tx.send(GuestIn::Status("Waiting for host join code…".into()));
                ctx.request_repaint();
                let path = PathBuf::from(&code_or_file);
                let mut found = None;
                for _ in 0..150 {
                    if let Ok(s) = std::fs::read_to_string(&path) {
                        if !s.trim().is_empty() {
                            found = Some(s.trim().to_string());
                            break;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                match found {
                    Some(c) => c,
                    None => {
                        let _ = in_tx.send(GuestIn::Ended {
                            reason: "timed out waiting for host join code".into(),
                            clean: false,
                        });
                        ctx.request_repaint();
                        return;
                    }
                }
            } else {
                code_or_file
            };

            let target = match parse_join_code(&raw_code) {
                Ok(id) => id,
                Err(e) => {
                    let _ = in_tx.send(GuestIn::Ended {
                        reason: e,
                        clean: false,
                    });
                    ctx.request_repaint();
                    return;
                }
            };

            let _ = in_tx.send(GuestIn::Status("Connecting to host…".into()));
            ctx.request_repaint();
            let ep = match Endpoint::bind(presets::N0).await {
                Ok(e) => e,
                Err(e) => {
                    let _ = in_tx.send(GuestIn::Ended {
                        reason: format!("network error: {e}"),
                        clean: false,
                    });
                    ctx.request_repaint();
                    return;
                }
            };
            if tokio::time::timeout(PATIENCE, ep.online()).await.is_err() {
                let _ = in_tx.send(GuestIn::Ended {
                    reason: NO_INTERNET.into(),
                    clean: false,
                });
                ctx.request_repaint();
                ep.close().await;
                return;
            }

            let mut conn_res = ep.connect(target, ALPN).await;
            if conn_res.is_err() {
                tokio::time::sleep(Duration::from_millis(500)).await;
                conn_res = ep.connect(target, ALPN).await;
            }
            let conn = match conn_res {
                Ok(c) => c,
                Err(e) => {
                    let _ = in_tx.send(GuestIn::Ended {
                        reason: format!("could not reach host: {e}"),
                        clean: false,
                    });
                    ctx.request_repaint();
                    ep.close().await;
                    return;
                }
            };

            let (mut send, mut recv) = match conn.open_bi().await {
                Ok(s) => s,
                Err(e) => {
                    let _ = in_tx.send(GuestIn::Ended {
                        reason: format!("connection failed: {e}"),
                        clean: false,
                    });
                    ctx.request_repaint();
                    ep.close().await;
                    return;
                }
            };

            let hello = ClientMsg::Hello {
                game_version: env!("CARGO_PKG_VERSION").to_string(),
                protocol: PROTOCOL,
                name,
                active_mod,
                fingerprint: fp,
            };
            if let Err(e) = write_frame(&mut send, &hello, &[]).await {
                let _ = in_tx.send(GuestIn::Ended {
                    reason: format!("handshake failed: {e}"),
                    clean: false,
                });
                ctx.request_repaint();
                ep.close().await;
                return;
            }

            let patience = Duration::from_secs(45);
            let first: (ServerMsg, Vec<u8>) =
                match tokio::time::timeout(patience, read_frame(&mut recv, MAX_FRAME)).await {
                    Ok(Ok(m)) => m,
                    Ok(Err(e)) => {
                        let _ = in_tx.send(GuestIn::Ended {
                            reason: format!("handshake error: {e}"),
                            clean: false,
                        });
                        ctx.request_repaint();
                        ep.close().await;
                        return;
                    }
                    Err(_) => {
                        let _ = in_tx.send(GuestIn::Ended {
                            reason: "host did not respond".into(),
                            clean: false,
                        });
                        ctx.request_repaint();
                        ep.close().await;
                        return;
                    }
                };

            match first {
                (ServerMsg::Rejected(why), _) => {
                    let _ = in_tx.send(GuestIn::Ended {
                        reason: why,
                        clean: false,
                    });
                    ctx.request_repaint();
                    ep.close().await;
                    return;
                }
                (ServerMsg::Welcome { player }, snapshot_gz) => {
                    let _ = in_tx.send(GuestIn::Welcome {
                        player,
                        snapshot_gz,
                    });
                    ctx.request_repaint();
                }
                _ => {
                    let _ = in_tx.send(GuestIn::Ended {
                        reason: "unexpected answer from host".into(),
                        clean: false,
                    });
                    ctx.request_repaint();
                    ep.close().await;
                    return;
                }
            }

            let conn_dgram = conn.clone();
            let in_dgram = in_tx.clone();
            let ctx_dgram = ctx.clone();
            let dgram_task = tokio::spawn(async move {
                while let Ok(bytes) = conn_dgram.read_datagram().await {
                    if let Some(pkt) = MovesPacket::from_bytes(&bytes) {
                        let _ = in_dgram.send(GuestIn::Moves(pkt));
                        ctx_dgram.request_repaint();
                    }
                }
            });

            let writer = tokio::spawn(async move {
                while let Some(cmd) = out_rx.recv().await {
                    let msg = match cmd {
                        GuestOut::Look(c, ids) => ClientMsg::Look(c, ids),
                        GuestOut::Ask(a) => ClientMsg::Ask(a),
                        GuestOut::Bye => {
                            let _ = write_frame(&mut send, &ClientMsg::Bye, &[]).await;
                            let _ = send.finish();
                            break;
                        }
                    };
                    if faults.lag_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(faults.lag_ms)).await;
                    }
                    if write_frame(&mut send, &msg, &[]).await.is_err() {
                        break;
                    }
                }
            });

            let mut reason = "connection to host lost".to_string();
            let mut clean = false;
            loop {
                match read_frame::<ServerMsg>(&mut recv, MAX_FRAME).await {
                    Ok((ServerMsg::Changes, gz)) => {
                        let _ = in_tx.send(GuestIn::Changes(gz));
                        ctx.request_repaint();
                    }
                    Ok((ServerMsg::Snapshot, gz)) => {
                        let _ = in_tx.send(GuestIn::Snapshot(gz));
                        ctx.request_repaint();
                    }
                    Ok((ServerMsg::News(n), _)) => {
                        let _ = in_tx.send(GuestIn::News(n));
                        ctx.request_repaint();
                    }
                    Ok((ServerMsg::Bye(why), _)) => {
                        clean = why == "test_done";
                        reason = if clean {
                            "host finished".into()
                        } else {
                            format!("host closed the game ({why})")
                        };
                        break;
                    }
                    Ok((ServerMsg::Pong(_), _)) => {}
                    Ok(_) | Err(_) => break,
                }
            }
            dgram_task.abort();
            writer.abort();
            conn.close(0u32.into(), b"bye");
            ep.close().await;
            let _ = in_tx.send(GuestIn::Ended { reason, clean });
            ctx.request_repaint();
        });
    });

    (out_tx, in_rx)
}

impl App {
    pub(super) fn is_hosting(&self) -> bool {
        matches!(self.net.role, Role::Hosting { .. })
    }

    pub(super) fn is_guest(&self) -> bool {
        matches!(self.net.role, Role::Guest { .. })
    }

    /// True while an automated `--join` test run is still watching the host.
    pub(super) fn guest_still_watching(&self) -> bool {
        match &self.net.role {
            Role::Guest { finished_clean, .. } => self.net.live_test && !*finished_clean,
            _ => self.net.live_test && !self.net.dumped,
        }
    }

    pub(super) fn net_guest_count(&self) -> usize {
        match &self.net.role {
            Role::Hosting { guests, .. } => guests.len(),
            _ => 0,
        }
    }

    /// Note a city-wide toast so connected guests see it too.
    pub(super) fn net_note_toast(&mut self, text: &str) {
        if self.borrowed_seat {
            return;
        }
        if let Role::Hosting { toasts, guests, .. } = &mut self.net.role {
            if !guests.is_empty() {
                toasts.push(text.to_string());
            }
        }
    }

    pub(super) fn start_hosting(&mut self) {
        if self.is_hosting() {
            return;
        }
        self.stop_net("restarting");
        let (tx, rx, stats) = spawn_host_thread(self.net.faults, self.ctx.clone());
        self.state.together = true;
        self.net.role = Role::Hosting {
            code: None,
            code_written: false,
            tx,
            rx,
            guests: Vec::new(),
            sent_world: Box::default(),
            last_moved: HashMap::new(),
            moves_wait: 0.0,
            changes_wait: 0.0,
            seq: 0,
            toasts: Vec::new(),
            chosen: HashMap::new(),
            stats,
        };
    }

    pub(super) fn start_joining(&mut self, code: &str) {
        let Some(vfs) = self.vfs.clone() else {
            self.net.notice = Some(("Choose your Emergency 4 folder first".into(), true));
            return;
        };
        self.stop_net("switching");
        let fp = fingerprint(&vfs, self.active_mod.as_deref());
        let (tx, rx) = spawn_guest_thread(
            code.trim().to_string(),
            self.net.player_name.clone(),
            self.active_mod.clone(),
            fp,
            self.net.faults,
            self.ctx.clone(),
        );
        self.net.notice = None;
        self.net.role = Role::Guest {
            player: 1,
            status: "Connecting…".into(),
            connected: false,
            finished_clean: false,
            tx,
            rx,
            buffer: GuestBuffer::default(),
            queued_changes: Vec::new(),
            cam_wait: 0.0,
        };
    }

    pub(super) fn stop_net(&mut self, why: &str) {
        let old = std::mem::replace(&mut self.net.role, Role::Idle);
        match old {
            Role::Hosting { tx, .. } => {
                let _ = tx.send(HostOut::Bye(why.to_string()));
                self.seats.clear();
                self.state.owners.clear();
                self.state.together = false;
            }
            Role::Guest { tx, .. } => {
                let _ = tx.send(GuestOut::Bye);
                self.leave_host();
            }
            Role::Idle => {}
        }
    }

    /// Without its host a guest's world stands still: back to the menu.
    fn leave_host(&mut self) {
        self.net.role = Role::Idle;
        self.player = 0;
        if matches!(self.screen, Screen::InGame | Screen::Loading) {
            self.pending_save = None;
            self.loading = None;
            self.paused = false;
            self.screen = Screen::Multiplayer;
        }
    }

    /// The world as it is now, after bringing everybody up to this moment:
    /// changes from here on fit both those who watched and those who start here.
    fn fresh_snapshot(&mut self) -> Result<Vec<u8>, String> {
        self.flush_host_changes();
        let gz = self.snapshot_bytes()?;
        let seeded = self.seed_sent_world();
        if let Role::Hosting { sent_world, .. } = &mut self.net.role {
            **sent_world = seeded;
        }
        Ok(gz)
    }

    /// Send a fresh snapshot to one guest, or to everyone (a save was loaded).
    pub(super) fn net_send_snapshot(&mut self, to: Option<u8>) {
        if self.net_guest_count() == 0 {
            return;
        }
        match self.fresh_snapshot() {
            Ok(gz) => {
                if let Role::Hosting { tx, .. } = &self.net.role {
                    let _ = tx.send(HostOut::Snapshot(to, gz));
                }
            }
            Err(e) => eprintln!("snapshot: {e}"),
        }
    }

    /// The host's world comes in, on this map or another.
    fn enter_world(&mut self, ctx: &egui::Context, save: save::Save) {
        if let Role::Guest {
            buffer,
            queued_changes,
            ..
        } = &mut self.net.role
        {
            // all of that is older than this
            buffer.clear();
            queued_changes.clear();
        }
        let same_map = self.map_path == save.map && self.active_mod == save.active_mod;
        if same_map && self.world.is_some() && self.screen == Screen::InGame {
            let player = self.player;
            self.restore(save);
            self.player = player;
            return;
        }
        self.challenge = save.challenge;
        self.difficulty = save.difficulty;
        if !(same_map && self.loading.is_some()) {
            let (map, title) = (save.map.clone(), save.title.clone());
            self.start_loading(ctx, &map, &title);
        }
        self.pending_save = self.loading.is_some().then(|| Box::new(save));
    }

    /// Poll network events regardless of which screen is open.
    pub(super) fn net_poll(&mut self, ctx: &egui::Context) {
        if let Some(code) = self.net.auto_join.take() {
            self.screen = Screen::Multiplayer;
            self.start_joining(&code);
        }
        if self.net.host_file.is_some()
            && self.screen == Screen::InGame
            && !self.is_hosting()
            && !self.is_guest()
        {
            self.start_hosting();
        }

        // Drain host events
        let mut host_events = Vec::new();
        if let Role::Hosting { rx, .. } = &self.net.role {
            while let Ok(ev) = rx.try_recv() {
                host_events.push(ev);
            }
        }
        for ev in host_events {
            match ev {
                HostIn::Ready(c) => {
                    if let Role::Hosting { code, .. } = &mut self.net.role {
                        *code = Some(c);
                    }
                }
                HostIn::Failed(e) => {
                    self.net.notice = Some((e.clone(), true));
                    self.toast(e);
                    self.net.role = Role::Idle;
                    self.net.host_file = None;
                }
                HostIn::JoinRequest {
                    name,
                    active_mod,
                    fingerprint: guest_fp,
                    door,
                } => match self.accept_guest(&name, active_mod.as_deref(), &guest_fp) {
                    Ok((player, snapshot_gz)) => {
                        if let Role::Hosting { tx, .. } = &self.net.role {
                            let _ = tx.send(HostOut::Admit {
                                door,
                                player,
                                snapshot_gz,
                            });
                        }
                    }
                    Err(why) => {
                        let _ = door.answer.send(Err(why));
                    }
                },
                HostIn::LostTrack(player) => self.net_send_snapshot(Some(player)),
                HostIn::GuestLook(player, [x, y, far], ids) => {
                    if [x, y, far].iter().all(|n| n.is_finite()) {
                        self.as_player(player, |a| {
                            a.camera.target.x = x;
                            a.camera.target.y = y;
                            a.camera.distance = far.clamp(100.0, 20_000.0);
                        });
                    }
                    self.guest_chooses(player, &ids);
                }
                HostIn::GuestAsks(player, ask) => {
                    self.guest_asks(player, ask);
                }
                HostIn::GuestLeft(player, why) => {
                    let mut who = format!("Player {player}");
                    if let Role::Hosting { guests, .. } = &mut self.net.role {
                        if let Some(pos) = guests.iter().position(|(p, _)| *p == player) {
                            who = guests.remove(pos).1;
                        }
                    }
                    if let Role::Hosting { chosen, .. } = &mut self.net.role {
                        chosen.remove(&player);
                    }
                    self.seats.retain(|s| s.player != player);
                    self.state.owners.retain(|_, p| *p != player);
                    self.toast(format!("{who} {why}"));
                }
            }
        }

        if self.screen == Screen::InGame {
            if let (
                Some(path),
                Role::Hosting {
                    code: Some(c),
                    code_written,
                    ..
                },
            ) = (self.net.host_file.as_ref(), &mut self.net.role)
            {
                if !*code_written {
                    let _ = std::fs::write(path, c.as_bytes());
                    *code_written = true;
                }
            }
        }

        // Drain guest events
        let mut guest_events = Vec::new();
        if let Role::Guest { rx, .. } = &self.net.role {
            while let Ok(ev) = rx.try_recv() {
                guest_events.push(ev);
            }
        }
        if self.is_hosting() && self.screen == Screen::InGame && self.in_mission() {
            // missions are for one
            self.stop_net("the host started a mission");
        }
        for ev in guest_events {
            match ev {
                GuestIn::Status(s) => {
                    if let Role::Guest { status, .. } = &mut self.net.role {
                        *status = s;
                    }
                }
                GuestIn::Welcome {
                    player,
                    snapshot_gz,
                } => match Self::decode_snapshot(&snapshot_gz) {
                    Ok(save) => {
                        self.player = player;
                        if let Role::Guest {
                            player: slot,
                            status,
                            connected,
                            ..
                        } = &mut self.net.role
                        {
                            *slot = player;
                            *connected = true;
                            *status = format!("Connected as player {player}");
                        }
                        self.enter_world(ctx, save);
                    }
                    Err(e) => {
                        self.net.notice = Some((e, true));
                        self.stop_net("bad snapshot");
                    }
                },
                GuestIn::Snapshot(gz) => {
                    if let Ok(save) = Self::decode_snapshot(&gz) {
                        let camera = self.camera;
                        let chosen = self.selected_ids();
                        let there = self.map_path == save.map;
                        self.enter_world(ctx, save);
                        if there && self.screen == Screen::InGame {
                            self.camera = camera;
                            for id in chosen {
                                self.select_also(id, true);
                            }
                        }
                    }
                }
                GuestIn::News(n) => {
                    for id in n.deselect {
                        self.select_also(id, false);
                    }
                    for id in n.select {
                        self.select_also(id, true);
                    }
                    for (id, text) in n.comments {
                        self.comment(&id, text);
                    }
                    for text in n.help {
                        let time = 14.0 + text.len() as f32 / 12.0;
                        self.help_text = (!text.is_empty()).then_some((text, time));
                    }
                    if !n.notes.is_empty() {
                        self.toast(n.notes.join(" · "));
                    }
                }
                GuestIn::Moves(pkt) => {
                    if let Role::Guest { buffer, .. } = &mut self.net.role {
                        buffer.push_moves(pkt);
                    }
                }
                GuestIn::Changes(gz) => {
                    if self.world.is_some() && self.screen == Screen::InGame {
                        if let Ok(spots) = self.apply_changes(&gz) {
                            if let Role::Guest { buffer, .. } = &mut self.net.role {
                                buffer.push_resting(spots);
                            }
                        }
                    } else if let Role::Guest { queued_changes, .. } = &mut self.net.role {
                        queued_changes.push(gz);
                    }
                }
                GuestIn::Ended { reason, clean } => {
                    if self.net.live_test && !self.net.dumped {
                        self.print_net_dump("GUEST");
                        self.net.dumped = true;
                    }
                    if clean {
                        if let Role::Guest { finished_clean, .. } = &mut self.net.role {
                            *finished_clean = true;
                        }
                    } else {
                        self.net.notice = Some((reason.clone(), true));
                        self.toast(reason);
                        self.leave_host();
                    }
                }
            }
        }

        // Apply any `Changes` that arrived while the guest was still loading the map
        if self.world.is_some() && self.screen == Screen::InGame {
            let pending = match &mut self.net.role {
                Role::Guest { queued_changes, .. } if !queued_changes.is_empty() => {
                    std::mem::take(queued_changes)
                }
                _ => Vec::new(),
            };
            for gz in pending {
                if let Ok(spots) = self.apply_changes(&gz) {
                    if let Role::Guest { buffer, .. } = &mut self.net.role {
                        buffer.push_resting(spots);
                    }
                }
            }
        }
    }

    fn accept_guest(
        &mut self,
        name: &str,
        guest_mod: Option<&str>,
        guest_fp: &[(String, u64)],
    ) -> Result<(u8, Vec<u8>), String> {
        if self.screen != Screen::InGame || self.world.is_none() || self.in_mission() {
            return Err("the host does not have a free play game open yet".into());
        }
        let Some(vfs) = self.vfs.clone() else {
            return Err("host game files unavailable".into());
        };
        let host_fp = fingerprint(&vfs, self.active_mod.as_deref());
        if let Some(diff) =
            compare_fingerprints(self.active_mod.as_deref(), &host_fp, guest_mod, guest_fp)
        {
            return Err(diff);
        }
        let player = match &self.net.role {
            Role::Hosting { guests, .. } => {
                if guests.len() >= MAX_GUESTS {
                    return Err("the game is full (4 players)".into());
                }
                (1..=3u8)
                    .find(|n| guests.iter().all(|(p, _)| p != n))
                    .ok_or_else(|| "the game is full".to_string())?
            }
            _ => return Err("host is not accepting players".into()),
        };
        let gz = self.fresh_snapshot()?;
        let label = if name.trim().is_empty() {
            format!("Player {player}")
        } else {
            name.trim().chars().take(24).collect()
        };
        if let Role::Hosting { guests, .. } = &mut self.net.role {
            guests.push((player, label.clone()));
        }
        self.as_player(player, |_| {});
        self.toast(format!("{label} joined the game"));
        Ok((player, gz))
    }

    /// Host tick: broadcast 10 Hz `Moves` and 5 Hz `Changes` to watching guests.
    pub(super) fn net_host_step(&mut self, wall_dt: f32) {
        let has_guests = match &mut self.net.role {
            Role::Hosting {
                guests,
                moves_wait,
                changes_wait,
                ..
            } => {
                *moves_wait += wall_dt;
                *changes_wait += wall_dt;
                !guests.is_empty()
            }
            _ => false,
        };
        if !has_guests || self.world.is_none() {
            return;
        }

        let (send_moves, send_changes) = match &mut self.net.role {
            Role::Hosting {
                moves_wait,
                changes_wait,
                ..
            } => {
                let m = *moves_wait >= MOVES_EVERY;
                let c = *changes_wait >= CHANGES_EVERY;
                if m {
                    *moves_wait = (*moves_wait - MOVES_EVERY).min(MOVES_EVERY);
                }
                if c {
                    *changes_wait = (*changes_wait - CHANGES_EVERY).min(CHANGES_EVERY);
                }
                (m, c)
            }
            _ => (false, false),
        };

        if send_moves {
            let now = self.sim_time;
            let mut v_moves = Vec::new();
            let mut p_moves = Vec::new();
            if let Role::Hosting {
                last_moved,
                seq,
                tx,
                ..
            } = &mut self.net.role
            {
                *seq = seq.wrapping_add(1);
                let cur_seq = *seq;
                for v in &self.vehicles {
                    if v.hidden {
                        continue;
                    }
                    let pos = v.position.to_array();
                    let moved = match last_moved.get(&(false, v.id)) {
                        Some((lp, lh, _)) => {
                            V2::from_array(*lp).distance(v.position) > 0.5
                                || (*lh - v.heading).abs() > 0.004
                                || v.is_moving()
                                || v.flight.is_some()
                                || v.raid.is_some()
                        }
                        None => v.is_moving() || v.flight.is_some() || v.raid.is_some(),
                    };
                    let active_at = if moved {
                        now
                    } else {
                        last_moved.get(&(false, v.id)).map_or(-10.0, |(_, _, t)| *t)
                    };
                    if moved || (now - active_at <= 0.6 && active_at >= 0.0) {
                        last_moved.insert((false, v.id), (pos, v.heading, active_at));
                        let flags = (v.below as u8)
                            | ((v.blue_lights as u8) << 1)
                            | ((v.siren as u8) << 2)
                            | ((v.light_on as u8) << 3)
                            | ((v.cannon as u8) << 4);
                        v_moves.push(VehicleMove {
                            id: v.id,
                            pos,
                            heading: v.heading,
                            speed: v.speed,
                            steer: v.steer,
                            altitude: v.altitude,
                            flags,
                        });
                    }
                }
                for p in &self.persons {
                    if p.in_vehicle.is_some() || p.carried_by.is_some() || p.hidden || p.unseen {
                        continue;
                    }
                    let pos = p.position.to_array();
                    let moved = match last_moved.get(&(true, p.id)) {
                        Some((lp, lh, _)) => {
                            V2::from_array(*lp).distance(p.position) > 0.5
                                || (*lh - p.heading).abs() > 0.006
                                || p.is_moving()
                        }
                        None => p.is_moving(),
                    };
                    let active_at = if moved {
                        now
                    } else {
                        last_moved.get(&(true, p.id)).map_or(-10.0, |(_, _, t)| *t)
                    };
                    if moved || (now - active_at <= 0.6 && active_at >= 0.0) {
                        last_moved.insert((true, p.id), (pos, p.heading, active_at));
                        let flags = (p.moving as u8)
                            | ((p.running as u8) << 1)
                            | ((p.in_water as u8) << 2)
                            | ((p.below as u8) << 3)
                            | ((p.pulls as u8) << 4)
                            | ((p.aiming as u8) << 5);
                        p_moves.push(PersonMove {
                            id: p.id,
                            pos,
                            heading: p.heading,
                            flags,
                            anim: p.anim.to_string(),
                        });
                    }
                }
                let chunks = pack_moves(cur_seq, now, &v_moves, &p_moves);
                if !chunks.is_empty() {
                    let _ = tx.send(HostOut::Moves(chunks));
                }
            }
        }

        if send_changes {
            self.flush_host_changes();
            self.send_news();
        }
    }

    fn flush_host_changes(&mut self) {
        let has_guests =
            matches!(&self.net.role, Role::Hosting { guests, .. } if !guests.is_empty());
        if !has_guests {
            return;
        }
        let (mut prev, toasts) = match &mut self.net.role {
            Role::Hosting {
                sent_world, toasts, ..
            } => (std::mem::take(&mut **sent_world), std::mem::take(toasts)),
            _ => return,
        };
        let from = Instant::now();
        let built = self.build_changes(&mut prev, toasts);
        let took = from.elapsed().as_micros() as u64;
        if let Role::Hosting {
            sent_world,
            tx,
            stats,
            ..
        } = &mut self.net.role
        {
            stats.slowest.fetch_max(took, Relaxed);
            **sent_world = prev;
            if let Some(gz) = built {
                let _ = tx.send(HostOut::Changes(gz));
            }
        }
    }

    /// Tell each guest what is only for them.
    fn send_news(&mut self) {
        let Role::Hosting { chosen, tx, .. } = &mut self.net.role else {
            return;
        };
        for seat in &mut self.seats {
            let now = seat.selected_ids();
            let known = chosen.entry(seat.player).or_default();
            let new = |a: &[u32], b: &[u32]| -> Vec<u32> {
                a.iter().filter(|id| !b.contains(id)).copied().collect()
            };
            let news = News {
                notes: std::mem::take(&mut seat.notes),
                comments: std::mem::take(&mut seat.comments),
                help: std::mem::take(&mut seat.help_notes),
                select: new(&now, known),
                deselect: new(known, &now),
            };
            *known = now;
            let said = !(news.notes.is_empty() && news.comments.is_empty() && news.help.is_empty());
            if said || !(news.select.is_empty() && news.deselect.is_empty()) {
                let _ = tx.send(HostOut::News(seat.player, news));
            }
        }
    }

    /// What a guest has selected. Only what is there, and is ours.
    fn guest_chooses(&mut self, player: u8, ids: &[u32]) {
        let mut ids: Vec<u32> = ids.iter().copied().take(MOST_UNITS).collect();
        ids.retain(|id| self.selectable(*id));
        self.as_player(player, |a| {
            a.selected = None;
            a.group.clear();
            a.selected_persons.clear();
            for &id in &ids {
                a.select_also(id, true);
            }
        });
        let seat = self.seats.iter().find(|s| s.player == player);
        let now = seat.map(|s| s.selected_ids()).unwrap_or_default();
        if let Role::Hosting { chosen, .. } = &mut self.net.role {
            chosen.insert(player, now);
        }
    }

    /// Do what a guest asks for, as far as they may.
    /// Never trust it: it may come from a broken or a changed game.
    fn guest_asks(&mut self, player: u8, ask: Ask) -> bool {
        if self.screen != Screen::InGame || self.world.is_none() {
            return false;
        }
        let near = |v: &Vec3| v.is_finite() && v.abs().max_element() < 1.0e6;
        match ask {
            Ask::Order(mut o) => {
                o.player = player;
                o.units.truncate(MOST_UNITS);
                o.units.retain(|id| self.selectable(*id));
                if o.units.is_empty() || !near(&o.at) {
                    return false;
                }
                self.guest_chooses(player, &o.units);
                self.carry_out(&o)
            }
            Ask::Call(mut c) => {
                c.player = player;
                if matches!(&c.what, players::CallFor::Send { to, .. } if !near(to)) {
                    return false;
                }
                self.answer_call(&c)
            }
        }
    }

    /// Ask the host for something. It answers with what changes, or with a note.
    pub(super) fn net_ask(&mut self, ask: Ask) -> bool {
        match &self.net.role {
            Role::Guest { tx, .. } => tx.send(GuestOut::Ask(ask)).is_ok(),
            _ => false,
        }
    }

    /// What others see of a player.
    pub(super) fn player_name(&self, player: u8) -> String {
        if let Role::Hosting { guests, .. } = &self.net.role {
            if let Some((_, name)) = guests.iter().find(|g| g.0 == player) {
                return name.clone();
            }
        }
        match player {
            0 => "The host".to_string(),
            n => format!("Player {n}"),
        }
    }

    /// Guest frame step: no simulation, only smooth 150 ms interpolation and eye candy.
    pub(super) fn net_guest_step(&mut self, dt: f32) {
        self.settle_ground();
        let Some(world) = self.world.clone() else {
            return;
        };
        let cam_send = [
            self.camera.target.x,
            self.camera.target.y,
            self.camera.distance,
        ];
        let chosen = self.selected_ids();
        let mut rendered_at = None;
        if let Role::Guest {
            buffer,
            tx,
            cam_wait,
            ..
        } = &mut self.net.role
        {
            rendered_at = buffer.step(dt, &mut self.vehicles, &mut self.persons, &world.map);
            *cam_wait += dt;
            if *cam_wait >= 0.5 {
                *cam_wait = 0.0;
                let _ = tx.send(GuestOut::Look(cam_send, chosen));
            }
        }
        if let Some(t) = rendered_at {
            self.sim_time = t;
        } else {
            self.sim_time += dt;
        }
        if let Some(vfs) = self.vfs.clone() {
            self.fires.update_visuals(&vfs, dt);
            self.fires.update_map_effects(&vfs, dt, self.camera.target);
        }
        self.carry_loads();
        self.water_cannons(dt);
        self.hold_equipment();
        self.look_inside();
        self.drag_along();
        self.lights_only_step(dt);
        if let Some((_, age)) = &mut self.order_marker {
            *age += dt;
            if *age > 1.2 {
                self.order_marker = None;
            }
        }
        if let Some((_, t)) = &mut self.toast {
            *t -= dt;
            if *t <= 0.0 {
                self.toast = None;
            }
        }
        if self.screenshot.is_some() {
            self.supervisor_step(dt);
            self.projection_step(dt);
        }
    }

    pub(super) fn net_stats_line(&self) -> String {
        match &self.net.role {
            Role::Hosting { stats, guests, .. } => {
                let secs = stats.started.elapsed().as_secs_f64().max(0.001);
                let bytes = stats.bytes_sent.load(Relaxed);
                let dgrams = stats.dgrams_sent.load(Relaxed);
                let dropped = stats.dgrams_dropped.load(Relaxed);
                format!(
                    "guests {}, sent {:.1} KB ({:.1} KB/s), dgrams {} (dropped {}), changes in {:.1} ms at most",
                    guests.len(),
                    bytes as f64 / 1024.0,
                    bytes as f64 / 1024.0 / secs,
                    dgrams,
                    dropped,
                    stats.slowest.load(Relaxed) as f64 / 1000.0
                )
            }
            _ => "not hosting".into(),
        }
    }

    /// (test) A guest who joined with `OE_DO` does that once the city is there.
    pub(super) fn guest_test(&mut self) {
        let there = matches!(self.net.role, Role::Guest { connected, .. } if connected);
        if there && self.net.live_test && !self.net.tried && self.screen == Screen::InGame {
            self.net.tried = true;
            self.test_play();
        }
    }

    /// Print every vehicle and person coordinate so a two-game test can compare them.
    pub(super) fn print_net_dump(&self, tag: &str) {
        let mut vs: Vec<_> = self
            .vehicles
            .iter()
            .filter(|v| !v.hidden)
            .map(|v| (v.id, v.position.x, v.position.y, v.heading.to_degrees()))
            .collect();
        vs.sort_by_key(|v| v.0);
        for (id, x, y, h) in vs {
            println!("NET_DUMP {tag} V {id} {x:.1} {y:.1} {h:.1}");
        }
        let mut ps: Vec<_> = self
            .persons
            .iter()
            .filter(|p| !p.hidden && !p.unseen)
            .map(|p| (p.id, p.position.x, p.position.y, p.in_vehicle))
            .collect();
        ps.sort_by_key(|p| p.0);
        for (id, x, y, inv) in ps {
            println!("NET_DUMP {tag} P {id} {x:.1} {y:.1} {inv:?}");
        }
    }

    pub(super) fn multiplayer_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let there = |p: &str| self.vfs.as_ref().is_some_and(|v| v.exists(p));
        let maps: Vec<(&str, &str)> = [
            ("Maps/freeplay.e4m", "Host Free Play"),
            ("Maps/dfreeplay.e4m", "Host Free Play Deluxe"),
        ]
        .into_iter()
        .filter(|m| there(m.0))
        .collect();

        let status = match &self.net.role {
            Role::Guest { status, .. } => Some(status.clone()),
            _ => None,
        };
        let mut join_clicked = false;
        let mut cancel_clicked = false;
        let mut host_choice = None;
        let notice = self.net.notice.clone();
        let mod_label = self.active_mod_label();

        let (back, ()) = Self::page(ui, "Multiplayer", |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgba_premultiplied(38, 30, 18, 220))
                .stroke(Stroke::new(1.0, WARN))
                .corner_radius(6.0)
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.label(
                        RichText::new(
                            "Privacy notice: direct connections between players let the friends in your session see your IP address.",
                        )
                        .color(WARN),
                    );
                });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Active mod:").color(Color32::GRAY));
                ui.label(RichText::new(&mod_label).strong().color(ACCENT));
                ui.label(
                    RichText::new("(everyone must have the same mod active)").color(Color32::GRAY),
                );
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Your name:");
                ui.add(egui::TextEdit::singleline(&mut self.net.player_name).desired_width(180.0));
            });
            ui.add_space(16.0);

            ui.label(
                RichText::new("WATCH OR PLAY ALONG")
                    .small()
                    .strong()
                    .color(Color32::GRAY),
            );
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.net.join_input)
                        .hint_text("Paste your friend's 52-character join code")
                        .desired_width(410.0),
                );
                let can_join = status.is_none() && !self.net.join_input.trim().is_empty();
                if ui
                    .add_enabled(can_join, egui::Button::new("Join"))
                    .clicked()
                {
                    join_clicked = true;
                }
            });
            if let Some(s) = &status {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(s);
                    if ui.button("Cancel").clicked() {
                        cancel_clicked = true;
                    }
                });
            }
            if let Some((msg, bad)) = &notice {
                ui.add_space(6.0);
                let col = if *bad { WARN } else { Color32::GRAY };
                ui.label(RichText::new(msg).color(col));
            }

            ui.add_space(20.0);
            ui.label(
                RichText::new("HOST A GAME")
                    .small()
                    .strong()
                    .color(Color32::GRAY),
            );
            ui.label(
                RichText::new(
                    "Start a Free Play game as host. Open the pause menu (Esc) in game to copy your join code.",
                )
                .color(Color32::GRAY),
            );
            ui.add_space(8.0);
            for (path, label) in &maps {
                if Self::big_button(ui, label, status.is_none()).clicked() {
                    host_choice = Some((*path, *label));
                }
                ui.add_space(6.0);
            }
        });

        if cancel_clicked {
            self.stop_net("cancelled");
        }
        if join_clicked {
            let code = self.net.join_input.clone();
            self.start_joining(&code);
        }
        if let Some((path, title)) = host_choice {
            self.start_hosting();
            self.start_loading(&ctx, path, title);
        } else if back {
            if status.is_some() {
                self.stop_net("cancelled");
            }
            self.screen = Screen::Menu;
        }
    }

    /// The multiplayer box inside the pause menu: invite friends or see connection status.
    pub(super) fn pause_multiplayer_ui(&mut self, ui: &mut egui::Ui) {
        if self.in_mission() || self.round.is_some() {
            return;
        }
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);
        if self.is_guest() {
            ui.label(
                RichText::new(format!("Playing along as player {}", self.player)).color(ACCENT),
            );
            return;
        }
        if !self.is_hosting() {
            ui.label(
                RichText::new("Direct connections share your IP address with joining friends.")
                    .small()
                    .color(Color32::GRAY),
            );
            if Self::big_button(ui, "Invite friends", true).clicked() {
                self.start_hosting();
            }
            return;
        }
        let (code, guests): (Option<String>, Vec<String>) = match &self.net.role {
            Role::Hosting { code, guests, .. } => (
                code.clone(),
                guests.iter().map(|(_, n)| n.clone()).collect(),
            ),
            _ => (None, Vec::new()),
        };
        match code {
            Some(c) => {
                ui.label(
                    RichText::new("Join code for friends:")
                        .small()
                        .color(Color32::GRAY),
                );
                ui.label(RichText::new(&c).monospace().size(12.0));
                ui.horizontal(|ui| {
                    if ui.button("Copy join code").clicked() {
                        ui.ctx().copy_text(c);
                        self.toast("Join code copied to clipboard");
                    }
                    if ui.button("Stop hosting").clicked() {
                        self.stop_net("host closed multiplayer");
                    }
                });
                let line = if guests.is_empty() {
                    "Waiting for friends (0/3 joined)".to_string()
                } else {
                    format!("Joined ({}/3): {}", guests.len(), guests.join(", "))
                };
                ui.label(RichText::new(line).small().color(Color32::GRAY));
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Preparing join code…");
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_code_roundtrips_base32_and_hex() {
        let raw = [
            0x1b, 0xd5, 0x5e, 0x15, 0x67, 0x5c, 0xf9, 0x09, 0x30, 0x54, 0xcd, 0x02, 0x2f, 0x6a,
            0x63, 0x7d, 0xbb, 0x7d, 0xa8, 0x2a, 0x27, 0xbc, 0x6a, 0x5a, 0xf7, 0x42, 0x6a, 0x49,
            0x04, 0x43, 0x4d, 0xcb,
        ];
        let id = EndpointId::from_bytes(&raw).unwrap();
        let code = format_join_code(&id);
        assert_eq!(code.replace('-', "").len(), 52);
        assert_eq!(parse_join_code(&code).unwrap(), id);
        assert_eq!(parse_join_code(&code.to_uppercase()).unwrap(), id);
        assert_eq!(parse_join_code(&id.to_string()).unwrap(), id);
        assert!(parse_join_code("too-short").is_err());
    }

    #[test]
    fn fingerprints_report_what_differs() {
        let a = vec![("scripts".into(), 11), ("specs".into(), 22)];
        let b = vec![("scripts".into(), 99), ("specs".into(), 22)];
        assert_eq!(
            compare_fingerprints(Some("ModA"), &a, Some("ModA"), &a),
            None
        );
        assert_eq!(
            compare_fingerprints(Some("ModA"), &a, Some("ModB"), &a),
            Some("the host plays 'ModA' while you have 'ModB'".into())
        );
        assert_eq!(
            compare_fingerprints(Some("ModA"), &a, Some("ModA"), &b),
            Some("game or mod files differ in: scripts".into())
        );
    }

    #[test]
    fn moves_packets_chunk_and_roundtrip() {
        let vs: Vec<VehicleMove> = (0..45)
            .map(|i| VehicleMove {
                id: i,
                pos: [i as f32 * 10.0, -50.0],
                heading: 1.25,
                speed: 400.0,
                steer: -0.1,
                altitude: 0.0,
                flags: 3,
            })
            .collect();
        let ps: Vec<PersonMove> = (0..30)
            .map(|i| PersonMove {
                id: 100 + i,
                pos: [12.0, i as f32],
                heading: -0.5,
                flags: 1,
                anim: "walk".into(),
            })
            .collect();
        let chunks = pack_moves(7, 42.5, &vs, &ps);
        assert!(chunks.len() >= 2);
        let mut got_v = Vec::new();
        let mut got_p = Vec::new();
        for c in chunks {
            assert!(c.len() <= MAX_DGRAM);
            let pkt = MovesPacket::from_bytes(&c).unwrap();
            assert_eq!(pkt.seq, 7);
            assert_eq!(pkt.time, 42.5);
            got_v.extend(pkt.vehicles);
            got_p.extend(pkt.persons);
        }
        assert_eq!(got_v, vs);
        assert_eq!(got_p, ps);
    }

    #[test]
    fn guest_buffer_slides_150ms_behind() {
        let mut buf = GuestBuffer::default();
        buf.push_moves(MovesPacket {
            seq: 1,
            time: 1.0,
            vehicles: vec![VehicleMove {
                id: 5,
                pos: [0.0, 0.0],
                heading: 0.0,
                speed: 100.0,
                steer: 0.0,
                altitude: 0.0,
                flags: 0,
            }],
            persons: Vec::new(),
        });
        buf.push_moves(MovesPacket {
            seq: 2,
            time: 1.2,
            vehicles: vec![VehicleMove {
                id: 5,
                pos: [200.0, 0.0],
                heading: 0.0,
                speed: 100.0,
                steer: 0.0,
                altitude: 0.0,
                flags: 0,
            }],
            persons: Vec::new(),
        });
        // render_time started at 1.0 - 0.15 = 0.85; stepping 0.20 s brings it to ~1.05,
        // a quarter of the way between t=1.0 (x=0) and t=1.2 (x=200).
        let t = buf.advance_clock(0.20).unwrap();
        assert!((1.04..=1.06).contains(&t), "t was {t}");
        let (pos, _, _, _, _, _) = buf.sample_vehicle(5, t).unwrap();
        assert!((40.0..=60.0).contains(&pos.x), "pos.x was {}", pos.x);
    }
}
