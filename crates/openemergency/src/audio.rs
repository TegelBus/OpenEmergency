//! Sound: ambience of the map's sound zones, sirens, radio calls and what
//! the scripts play. Without a sound card (or with a broken file) the game
//! simply stays quiet.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::Arc;

use glam::{Vec2, Vec3};
use oe_formats::emitter::xml_tags;
use oe_formats::modinfo::decode_text;
use oe_vfs::Vfs;
use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source};

/// Sounds further away than this can't be heard.
const RANGE: f32 = 6500.0;
const MAX_VOICES: usize = 24;

/// What scripts ask for; the ids are handed out by the script host.
#[derive(Debug, Clone, PartialEq)]
pub enum SoundRequest {
    Play {
        id: i64,
        path: String,
        at: Option<Vec3>,
        looped: bool,
    },
    Stop(i64),
    /// The sound moves along with this actor.
    Attach(i64, i64),
}

/// A piece of music: `Audio/Soundtracks/soundtracks.xml`.
#[derive(Debug, Clone, PartialEq)]
struct Piece {
    track: String,
    id: String,
    file: String,
    level: f32,
    /// What follows it: an id, "prev" or "stop".
    next: String,
}

/// The pieces of every soundtrack, in order.
fn read_tracks(text: &str) -> Vec<Piece> {
    let mut track = String::new();
    let mut all = Vec::new();
    for t in oe_formats::emitter::xml_tags(text) {
        let get = |k: &str| t.attrs.get(k).cloned().unwrap_or_default();
        match t.name.to_lowercase().as_str() {
            "soundtrack" => track = get("name"),
            "music" => all.push(Piece {
                track: track.clone(),
                id: get("id").trim().to_string(),
                file: get("file"),
                level: get("level").trim().parse().unwrap_or(0.0),
                next: get("next").trim().to_string(),
            }),
            _ => {}
        }
    }
    all
}

/// The voice the music has.
const MUSIC: i64 = -1;

struct Voice {
    sink: Sink,
    at: Option<Vec3>,
    follows: Option<i64>,
    gain: f32,
    looped: bool,
    /// Ambience fades in and out.
    fade: f32,
    fade_to: f32,
}

#[derive(Default)]
pub struct Audio {
    stream: Option<OutputStream>,
    /// Tried to open the sound card already.
    opened: bool,
    samples: HashMap<String, Option<Arc<[u8]>>>,
    voices: HashMap<i64, Voice>,
    /// `file.wav` to its full path under `Audio/`.
    index: HashMap<String, String>,
    sirens: Vec<String>,
    /// Radio call files per command.
    calls: HashMap<String, Vec<String>>,
    /// Vehicle to its siren voice.
    siren_of: HashMap<u32, i64>,
    zone_voices: HashMap<String, i64>,
    tracks: Vec<Piece>,
    /// Which piece plays, which came before it, and which one has to start.
    music: Option<usize>,
    music_before: Option<usize>,
    music_wanted: Option<usize>,
    next: i64,
    missing: HashSet<String>,
    /// 0..1, from the options.
    pub volume: f32,
}

/// Loudness of a sound at distance `d`.
pub fn loudness(d: f32) -> f32 {
    let k = (1.0 - d / RANGE).clamp(0.0, 1.0);
    k * k
}

/// Files whose name fits a department, best first; others when none does.
pub fn siren_for(sirens: &[String], prototype: &str) -> Option<String> {
    let p = prototype.to_lowercase();
    let words: &[&str] = if p.contains("police") || p.contains("politie") {
        &["pol"]
    } else if p.contains("ambulance") {
        &["amb", "rtw", "doc"]
    } else if p.contains("fire") || p.contains("brandweer") {
        &["fire", "feu", "brand"]
    } else {
        &["tec", "thw"]
    };
    let name = |s: &String| s.rsplit('/').next().unwrap_or(s).to_string();
    sirens
        .iter()
        .find(|s| words.iter().any(|w| name(s).contains(w)))
        .or(sirens.first())
        .cloned()
}

/// Decode, to check a file or to play it.
fn decode(data: Arc<[u8]>) -> Result<impl Source<Item = f32> + Send, String> {
    let len = data.len() as u64;
    let hint = if data.starts_with(b"OggS") {
        "ogg"
    } else if data.first() == Some(&0xff) {
        "mp2"
    } else {
        "wav"
    };
    Decoder::builder()
        .with_data(Cursor::new(data))
        .with_byte_len(len)
        .with_hint(hint)
        .build()
        .map_err(|e| e.to_string())
}

impl Audio {
    pub fn new() -> Audio {
        Audio {
            volume: 0.7,
            ..Audio::default()
        }
    }

    /// For test runs: never touches the sound card.
    pub fn silent() -> Audio {
        Audio {
            opened: true,
            ..Audio::new()
        }
    }

    /// Forget the previous game's sounds and look up the new one's.
    pub fn load(&mut self, vfs: &Vfs) {
        self.stop_all();
        self.samples.clear();
        self.missing.clear();
        self.index.clear();
        self.sirens.clear();
        self.calls.clear();
        self.tracks = vfs
            .read("Audio/Soundtracks/soundtracks.xml")
            .map(|d| read_tracks(&oe_formats::modinfo::decode_text(&d)))
            .unwrap_or_default();
        for key in vfs.files().into_keys() {
            let key = key.to_string();
            if !key.starts_with("audio/") || !key.ends_with(".wav") {
                continue;
            }
            if key.contains("siren") {
                self.sirens.push(key.clone());
            }
            let file = key.rsplit('/').next().unwrap_or(&key).to_string();
            self.index.insert(file, key);
        }
        self.sirens.sort();
        if let Ok(d) = vfs.read("Specs/audiocommands.xml") {
            let mut current = String::new();
            for t in xml_tags(&decode_text(&d)) {
                if t.name.eq_ignore_ascii_case("command") && !t.closing {
                    current = t.get("name").unwrap_or("").to_lowercase();
                } else if t.name.eq_ignore_ascii_case("sample") {
                    if let Some(f) = t.get("file") {
                        self.calls
                            .entry(current.clone())
                            .or_default()
                            .push(f.to_lowercase());
                    }
                }
            }
        }
        println!(
            "audio: {} files, {} sirens, calls for {} commands",
            self.index.len(),
            self.sirens.len(),
            self.calls.len()
        );
    }

    fn open(&mut self) -> bool {
        if !self.opened {
            self.opened = true;
            match OutputStreamBuilder::open_default_stream() {
                Ok(mut s) => {
                    s.log_on_drop(false);
                    self.stream = Some(s);
                }
                Err(e) => eprintln!("no sound: {e}"),
            }
        }
        self.stream.is_some()
    }

    fn sample(&mut self, vfs: &Vfs, path: &str) -> Option<Arc<[u8]>> {
        // scripts write both "mod:Audio/…" and "mod:/Audio/…"
        let clean = path.replace("mod:/", "mod:");
        if let Some(s) = self.samples.get(&clean) {
            return s.clone();
        }
        let data = match vfs.read(&clean) {
            Ok(d) => {
                let d: Arc<[u8]> = d.into();
                match decode(d.clone()) {
                    Ok(_) => Some(d),
                    Err(e) => {
                        eprintln!("audio: {clean}: {e}");
                        None
                    }
                }
            }
            Err(_) => {
                if self.missing.insert(clean.clone()) {
                    eprintln!("audio: {clean} is missing");
                }
                None
            }
        };
        self.samples.insert(clean, data.clone());
        data
    }

    /// The sound of a film (MPEG layer II). Dropping it stops it.
    pub fn film(&mut self, data: Arc<[u8]>) -> Option<Sink> {
        if !self.open() {
            return None;
        }
        let source = decode(data).map_err(|e| eprintln!("film: {e}")).ok()?;
        let sink = Sink::connect_new(self.stream.as_ref()?.mixer());
        sink.set_volume(self.volume);
        sink.append(source);
        Some(sink)
    }

    fn new_id(&mut self) -> i64 {
        // below zero, so they never clash with ids given to scripts
        self.next -= 1;
        self.next - 1000
    }

    fn start(
        &mut self,
        vfs: &Vfs,
        id: i64,
        path: &str,
        at: Option<Vec3>,
        looped: bool,
        gain: f32,
    ) -> bool {
        let Some(data) = self.sample(vfs, path) else {
            return false;
        };
        if !self.open() || self.voices.len() >= MAX_VOICES {
            return false;
        }
        let Some(stream) = &self.stream else {
            return false;
        };
        let Ok(source) = decode(data) else {
            return false;
        };
        if std::env::var_os("OE_AUDIO_LOG").is_some() {
            println!("sound {id}: {path}{}", if looped { " (loop)" } else { "" });
        }
        let sink = Sink::connect_new(stream.mixer());
        // silent until the first update knows how far away it is
        sink.set_volume(0.0);
        if looped {
            sink.append(source.repeat_infinite());
        } else {
            sink.append(source);
        }
        self.voices.insert(
            id,
            Voice {
                sink,
                at,
                follows: None,
                gain,
                looped,
                fade: 1.0,
                fade_to: 1.0,
            },
        );
        true
    }

    pub fn request(&mut self, vfs: &Vfs, r: SoundRequest) {
        match r {
            SoundRequest::Play {
                id,
                path,
                at,
                looped,
            } => {
                self.start(vfs, id, &path, at, looped, 1.0);
            }
            SoundRequest::Stop(id) => {
                self.voices.remove(&id);
            }
            SoundRequest::Attach(id, actor) => {
                if let Some(v) = self.voices.get_mut(&id) {
                    v.follows = Some(actor);
                }
            }
        }
    }

    /// The radio answer to a command.
    pub fn call(&mut self, vfs: &Vfs, command: &str, random: u32) {
        let file = self
            .calls
            .get(&command.to_lowercase())
            .filter(|c| !c.is_empty())
            .map(|c| c[random as usize % c.len()].clone());
        if let Some(path) = file.and_then(|f| self.index.get(&f).cloned()) {
            let id = self.new_id();
            self.start(vfs, id, &path, None, false, 0.8);
        }
    }

    /// Play a file once, by its name alone.
    pub fn play(&mut self, vfs: &Vfs, file: &str, gain: f32) {
        if let Some(path) = self.index.get(file).cloned() {
            let id = self.new_id();
            self.start(vfs, id, &path, None, false, gain);
        }
    }

    /// Play this soundtrack, from its quietest piece.
    pub fn soundtrack(&mut self, vfs: &Vfs, name: &str) {
        self.music_wanted = self.tracks.iter().position(|p| p.track == name);
        self.play_music(vfs);
    }

    /// The piece of the same soundtrack that goes with this excitement.
    pub fn music_level(&mut self, level: f32) {
        let Some(track) = self.music.map(|i| self.tracks[i].track.clone()) else {
            return;
        };
        let fits = |p: &Piece| p.track == track && (p.level - level).abs() < 0.05;
        let i = self.tracks.iter().position(fits);
        if i.is_some() && i != self.music {
            self.music_wanted = i;
        }
    }

    /// Start what is wanted, or what follows when a piece has ended.
    pub fn play_music(&mut self, vfs: &Vfs) {
        if self.music_wanted.is_none() && !self.voices.contains_key(&MUSIC) {
            if let Some(now) = self.music {
                let p = &self.tracks[now];
                let all = &self.tracks;
                self.music_wanted = match p.next.as_str() {
                    "prev" => self.music_before,
                    n => all.iter().position(|q| q.track == p.track && q.id == n),
                };
            }
        }
        let Some(i) = self.music_wanted.take() else {
            return;
        };
        self.voices.remove(&MUSIC);
        let p = self.tracks[i].clone();
        if self.start(vfs, MUSIC, &p.file, None, p.next == p.id, 0.4) {
            self.music_before = self.music.filter(|m| *m != i);
            self.music = Some(i);
        } else {
            self.music = None;
        }
    }

    pub fn stop_all(&mut self) {
        self.music = None;
        self.music_wanted = None;
        self.voices.clear();
        self.siren_of.clear();
        self.zone_voices.clear();
    }

    /// Keep one siren going for each of these vehicles: (id, prototype).
    pub fn sirens(&mut self, vfs: &Vfs, on: &[(u32, String)]) {
        let gone: Vec<u32> = self
            .siren_of
            .keys()
            .copied()
            .filter(|v| !on.iter().any(|o| o.0 == *v))
            .collect();
        for v in gone {
            if let Some(id) = self.siren_of.remove(&v) {
                self.voices.remove(&id);
            }
        }
        for (v, proto) in on {
            if self.siren_of.contains_key(v) {
                continue;
            }
            let Some(path) = siren_for(&self.sirens, proto) else {
                return;
            };
            let id = self.new_id();
            if self.start(vfs, id, &path, Some(Vec3::ZERO), true, 0.7) {
                if let Some(voice) = self.voices.get_mut(&id) {
                    voice.follows = Some(*v as i64);
                }
                self.siren_of.insert(*v, id);
            }
        }
    }

    /// Ambience: the files of the sound zones the listener is in.
    pub fn zones(&mut self, vfs: &Vfs, files: &[String]) {
        for f in files {
            let f = f.to_lowercase();
            if !self.zone_voices.contains_key(&f) {
                let Some(path) = self.index.get(&f).cloned() else {
                    continue;
                };
                let id = self.new_id();
                if self.start(vfs, id, &path, None, true, 0.35) {
                    if let Some(v) = self.voices.get_mut(&id) {
                        v.fade = 0.0;
                    }
                    self.zone_voices.insert(f, id);
                }
            }
        }
        for (f, id) in &self.zone_voices {
            if let Some(v) = self.voices.get_mut(id) {
                v.fade_to = if files.iter().any(|x| x.eq_ignore_ascii_case(f)) {
                    1.0
                } else {
                    0.0
                };
            }
        }
    }

    /// Volumes by distance; `find` gives an actor's position, None once it
    /// is gone. Called every frame, also while paused.
    pub fn update(&mut self, dt: f32, ear: Vec3, paused: bool, find: impl Fn(i64) -> Option<Vec3>) {
        let volume = self.volume;
        self.voices.retain(|_, v| {
            if let Some(a) = v.follows {
                match find(a) {
                    Some(p) => v.at = Some(p),
                    // the actor has left the map
                    None => return false,
                }
            }
            let step = dt / 1.5;
            v.fade += (v.fade_to - v.fade).clamp(-step, step);
            if v.fade <= 0.0 && v.fade_to <= 0.0 {
                return false;
            }
            let near = v.at.map_or(1.0, |p| loudness(p.distance(ear)));
            v.sink.set_volume(if paused {
                0.0
            } else {
                near * v.gain * v.fade * volume
            });
            v.looped || !v.sink.empty()
        });
        let voices = &self.voices;
        self.zone_voices.retain(|_, id| voices.contains_key(id));
        self.siren_of.retain(|_, id| voices.contains_key(id));
    }
}

/// Is `p` inside this outline?
pub fn inside(outline: &[[f32; 3]], p: Vec2) -> bool {
    let mut hit = false;
    let mut j = outline.len().wrapping_sub(1);
    for i in 0..outline.len() {
        let (a, b) = (outline[i], outline[j]);
        if (a[1] > p.y) != (b[1] > p.y) && p.x < (b[0] - a[0]) * (p.y - a[1]) / (b[1] - a[1]) + a[0]
        {
            hit = !hit;
        }
        j = i;
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAV file with `n` samples of 16-bit mono.
    fn wav(n: usize) -> Arc<[u8]> {
        let mut b = b"RIFF".to_vec();
        b.extend_from_slice(&(36 + 2 * n as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        for v in [16u32, 1 | 1 << 16, 22050, 44100, 2 | 16 << 16] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(2 * n as u32).to_le_bytes());
        for i in 0..n {
            b.extend_from_slice(&((i % 100) as i16 * 100).to_le_bytes());
        }
        b.into()
    }

    #[test]
    fn decodes_wav() {
        let s = decode(wav(500)).unwrap();
        assert_eq!(s.count(), 500);
        assert!(decode(Arc::from(&b"not a sound"[..])).is_err());
    }

    #[test]
    fn far_is_quiet() {
        assert_eq!(loudness(0.0), 1.0);
        assert!(loudness(3000.0) < loudness(1000.0));
        assert_eq!(loudness(RANGE * 2.0), 0.0);
    }

    #[test]
    fn siren_by_department() {
        let s = [
            "audio/fx/sirens/ambulance.wav",
            "audio/fx/sirens/police01.wav",
        ]
        .map(String::from)
        .to_vec();
        let pick = |p: &str| siren_for(&s, p).unwrap();
        assert!(pick("mod:Prototypes/Vehicles/Police/stw.e4p").contains("police"));
        assert!(pick("mod:Prototypes/Vehicles/Ambulance/rtw.e4p").contains("ambulance"));
    }

    #[test]
    fn zone_outline() {
        let sq = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
        ];
        assert!(inside(&sq, Vec2::new(5.0, 5.0)));
        assert!(!inside(&sq, Vec2::new(15.0, 5.0)));
        assert!(!inside(&[], Vec2::ZERO));
    }
}
