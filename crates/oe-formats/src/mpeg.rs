//! MPEG-1 films (`.mpg`), as the game uses them for its intro, the scenes
//! before a mission and the supervisor on the radio: a program stream with
//! one picture and one sound stream (ISO 11172). Sound (layer II) is only
//! taken apart here; pictures are decoded.

/// The two streams of a film, without their packets.
#[derive(Debug, Default, Clone)]
pub struct Streams {
    pub video: Vec<u8>,
    pub audio: Vec<u8>,
}

/// Take a program stream apart. A bare picture stream is fine too.
pub fn demux(data: &[u8]) -> Streams {
    let mut out = Streams::default();
    if data.starts_with(&[0, 0, 1, 0xb3]) {
        out.video = data.to_vec();
        return out;
    }
    let mut i = 0;
    while let Some(&[_, _, _, id]) = data.get(i..i + 4) {
        if data[i..i + 3] != [0, 0, 1] {
            i += 1;
            continue;
        }
        match id {
            0xba => {
                i += 12;
                continue;
            }
            0xb9 => break,
            0xbb.. => {}
            _ => {
                i += 4;
                continue;
            }
        }
        let Some(&[hi, lo]) = data.get(i + 4..i + 6) else {
            break;
        };
        let start = i + 6;
        let end = (start + u16::from_be_bytes([hi, lo]) as usize).min(data.len());
        let kept = match id {
            0xc0 => Some(&mut out.audio),
            0xe0 => Some(&mut out.video),
            _ => None,
        };
        if let Some(to) = kept {
            to.extend_from_slice(payload(&data[start..end]));
        }
        i = end;
    }
    out
}

/// What is in a packet after its stuffing, buffer size and time stamps.
fn payload(p: &[u8]) -> &[u8] {
    let mut i = p.iter().take_while(|b| **b == 0xff).count();
    let at = |i: usize| p.get(i).copied().unwrap_or(0);
    if at(i) >> 6 == 1 {
        i += 2;
    }
    i += match at(i) >> 4 {
        2 => 5,
        3 => 10,
        _ => 1,
    };
    p.get(i..).unwrap_or_default()
}

/// One decoded picture, four bytes (RGBA) per pixel.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

// ---- code tables ------------------------------------------------------------

/// A code table: `(length, value)` for every possible next `bits` bits.
struct Codes {
    bits: u32,
    all: Vec<(u8, u16)>,
}

impl Codes {
    fn new(list: impl IntoIterator<Item = (&'static str, u16)>) -> Codes {
        let list: Vec<_> = list.into_iter().collect();
        let bits = list.iter().map(|c| c.0.len()).max().unwrap_or(1) as u32;
        let mut all = vec![(0, 0); 1 << bits];
        for (code, value) in list {
            let n = code.len() as u32;
            let first = usize::from_str_radix(code, 2).unwrap_or(0) << (bits - n);
            for slot in &mut all[first..first + (1 << (bits - n))] {
                debug_assert_eq!(slot.0, 0, "{code} starts like another code");
                *slot = (n as u8, value);
            }
        }
        Codes { bits, all }
    }
}

/// Value 33 is stuffing, 34 the escape.
const ADDRESS: [&str; 35] = [
    "1",
    "011",
    "010",
    "0011",
    "0010",
    "00011",
    "00010",
    "0000111",
    "0000110",
    "00001011",
    "00001010",
    "00001001",
    "00001000",
    "00000111",
    "00000110",
    "0000010111",
    "0000010110",
    "0000010101",
    "0000010100",
    "0000010011",
    "0000010010",
    "00000100011",
    "00000100010",
    "00000100001",
    "00000100000",
    "00000011111",
    "00000011110",
    "00000011101",
    "00000011100",
    "00000011011",
    "00000011010",
    "00000011001",
    "00000011000",
    "00000001111",
    "00000001000",
];

const QUANT: u16 = 16;
const FORWARD: u16 = 8;
const BACKWARD: u16 = 4;
const PATTERN: u16 = 2;
const INTRA: u16 = 1;

const TYPE_I: [(&str, u16); 2] = [("1", INTRA), ("01", QUANT | INTRA)];
const TYPE_P: [(&str, u16); 7] = [
    ("1", FORWARD | PATTERN),
    ("01", PATTERN),
    ("001", FORWARD),
    ("00011", INTRA),
    ("00010", QUANT | FORWARD | PATTERN),
    ("00001", QUANT | PATTERN),
    ("000001", QUANT | INTRA),
];
const TYPE_B: [(&str, u16); 11] = [
    ("10", FORWARD | BACKWARD),
    ("11", FORWARD | BACKWARD | PATTERN),
    ("010", BACKWARD),
    ("011", BACKWARD | PATTERN),
    ("0010", FORWARD),
    ("0011", FORWARD | PATTERN),
    ("00011", INTRA),
    ("00010", QUANT | FORWARD | BACKWARD | PATTERN),
    ("000011", QUANT | FORWARD | PATTERN),
    ("000010", QUANT | BACKWARD | PATTERN),
    ("000001", QUANT | INTRA),
];

const BLOCKS: [(&str, u16); 63] = [
    ("111", 60),
    ("1101", 4),
    ("1100", 8),
    ("1011", 16),
    ("1010", 32),
    ("10011", 12),
    ("10010", 48),
    ("10001", 20),
    ("10000", 40),
    ("01111", 28),
    ("01110", 44),
    ("01101", 52),
    ("01100", 56),
    ("01011", 1),
    ("01010", 61),
    ("01001", 2),
    ("01000", 62),
    ("001111", 24),
    ("001110", 36),
    ("001101", 3),
    ("001100", 63),
    ("0010111", 5),
    ("0010110", 9),
    ("0010101", 17),
    ("0010100", 33),
    ("0010011", 6),
    ("0010010", 10),
    ("0010001", 18),
    ("0010000", 34),
    ("00011111", 7),
    ("00011110", 11),
    ("00011101", 19),
    ("00011100", 35),
    ("00011011", 13),
    ("00011010", 49),
    ("00011001", 21),
    ("00011000", 41),
    ("00010111", 14),
    ("00010110", 50),
    ("00010101", 22),
    ("00010100", 42),
    ("00010011", 15),
    ("00010010", 51),
    ("00010001", 23),
    ("00010000", 43),
    ("00001111", 25),
    ("00001110", 37),
    ("00001101", 26),
    ("00001100", 38),
    ("00001011", 29),
    ("00001010", 45),
    ("00001001", 53),
    ("00001000", 57),
    ("00000111", 30),
    ("00000110", 46),
    ("00000101", 54),
    ("00000100", 58),
    ("000000111", 31),
    ("000000110", 47),
    ("000000101", 55),
    ("000000100", 59),
    ("000000011", 27),
    ("000000010", 39),
];

/// Without the sign that follows everything but 0.
const MOTION: [&str; 17] = [
    "1",
    "01",
    "001",
    "0001",
    "000011",
    "0000101",
    "0000100",
    "0000011",
    "000001011",
    "000001010",
    "000001001",
    "0000010001",
    "0000010000",
    "0000001111",
    "0000001110",
    "0000001101",
    "0000001100",
];

const DC_LUMA: [&str; 9] = [
    "100", "00", "01", "101", "110", "1110", "11110", "111110", "1111110",
];
const DC_CHROMA: [&str; 9] = [
    "00", "01", "10", "110", "1110", "11110", "111110", "1111110", "11111110",
];

const END: u16 = 0xffff;
const ESCAPE: u16 = 0xfffe;

/// `(code without sign, zeros before it, level)`.
#[rustfmt::skip]
const LEVELS: [(&str, u16, u16); 111] = [
    ("11", 0, 1), ("011", 1, 1), ("0100", 0, 2), ("0101", 2, 1),
    ("00101", 0, 3), ("00111", 3, 1), ("00110", 4, 1), ("000110", 1, 2),
    ("000111", 5, 1), ("000101", 6, 1), ("000100", 7, 1), ("0000110", 0, 4),
    ("0000100", 2, 2), ("0000111", 8, 1), ("0000101", 9, 1),
    ("00100110", 0, 5), ("00100001", 0, 6), ("00100101", 1, 3), ("00100100", 3, 2),
    ("00100111", 10, 1), ("00100011", 11, 1), ("00100010", 12, 1), ("00100000", 13, 1),
    ("0000001010", 0, 7), ("0000001100", 1, 4), ("0000001011", 2, 3), ("0000001111", 4, 2),
    ("0000001001", 5, 2), ("0000001110", 14, 1), ("0000001101", 15, 1), ("0000001000", 16, 1),
    ("000000011101", 0, 8), ("000000011000", 0, 9), ("000000010011", 0, 10), ("000000010000", 0, 11),
    ("000000011011", 1, 5), ("000000010100", 2, 4), ("000000011100", 3, 3), ("000000010010", 4, 3),
    ("000000011110", 6, 2), ("000000010101", 7, 2), ("000000010001", 8, 2), ("000000011111", 17, 1),
    ("000000011010", 18, 1), ("000000011001", 19, 1), ("000000010111", 20, 1), ("000000010110", 21, 1),
    ("0000000011010", 0, 12), ("0000000011001", 0, 13), ("0000000011000", 0, 14), ("0000000010111", 0, 15),
    ("0000000010110", 1, 6), ("0000000010101", 1, 7), ("0000000010100", 2, 5), ("0000000010011", 3, 4),
    ("0000000010010", 5, 3), ("0000000010001", 9, 2), ("0000000010000", 10, 2), ("0000000011111", 22, 1),
    ("0000000011110", 23, 1), ("0000000011101", 24, 1), ("0000000011100", 25, 1), ("0000000011011", 26, 1),
    ("00000000011111", 0, 16), ("00000000011110", 0, 17), ("00000000011101", 0, 18), ("00000000011100", 0, 19),
    ("00000000011011", 0, 20), ("00000000011010", 0, 21), ("00000000011001", 0, 22), ("00000000011000", 0, 23),
    ("00000000010111", 0, 24), ("00000000010110", 0, 25), ("00000000010101", 0, 26), ("00000000010100", 0, 27),
    ("00000000010011", 0, 28), ("00000000010010", 0, 29), ("00000000010001", 0, 30), ("00000000010000", 0, 31),
    ("000000000011000", 0, 32), ("000000000010111", 0, 33), ("000000000010110", 0, 34), ("000000000010101", 0, 35),
    ("000000000010100", 0, 36), ("000000000010011", 0, 37), ("000000000010010", 0, 38), ("000000000010001", 0, 39),
    ("000000000010000", 0, 40), ("000000000011111", 1, 8), ("000000000011110", 1, 9), ("000000000011101", 1, 10),
    ("000000000011100", 1, 11), ("000000000011011", 1, 12), ("000000000011010", 1, 13), ("000000000011001", 1, 14),
    ("0000000000010011", 1, 15), ("0000000000010010", 1, 16), ("0000000000010001", 1, 17), ("0000000000010000", 1, 18),
    ("0000000000010100", 6, 3), ("0000000000011010", 11, 2), ("0000000000011001", 12, 2), ("0000000000011000", 13, 2),
    ("0000000000010111", 14, 2), ("0000000000010110", 15, 2), ("0000000000010101", 16, 2), ("0000000000011111", 27, 1),
    ("0000000000011110", 28, 1), ("0000000000011101", 29, 1), ("0000000000011100", 30, 1), ("0000000000011011", 31, 1),
];

#[rustfmt::skip]
const ZIGZAG: [u8; 64] = [
     0,  1,  8, 16,  9,  2,  3, 10, 17, 24, 32, 25, 18, 11,  4,  5,
    12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13,  6,  7, 14, 21, 28,
    35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51,
    58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

#[rustfmt::skip]
const INTRA_WEIGHTS: [u8; 64] = [
     8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37,
    19, 22, 26, 27, 29, 34, 34, 38, 22, 22, 26, 27, 29, 34, 37, 40,
    22, 26, 27, 29, 32, 35, 40, 48, 26, 27, 29, 32, 35, 40, 48, 58,
    26, 27, 29, 34, 38, 46, 56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];

const RATES: [f32; 9] = [25.0, 23.976, 24.0, 25.0, 29.97, 30.0, 50.0, 59.94, 60.0];

struct Tables {
    address: Codes,
    kind: [Codes; 3],
    blocks: Codes,
    motion: Codes,
    dc: [Codes; 2],
    levels: Codes,
    /// Cosines of the inverse transform.
    cos: [[f32; 8]; 8],
}

impl Tables {
    fn new() -> Tables {
        let count = |list: &'static [&'static str]| {
            Codes::new(list.iter().enumerate().map(|(i, c)| (*c, i as u16)))
        };
        let levels = LEVELS.iter().map(|&(c, run, level)| (c, run << 8 | level));
        let more = [("10", END), ("000001", ESCAPE)];
        let mut cos = [[0.0; 8]; 8];
        for (x, row) in cos.iter_mut().enumerate() {
            for (u, c) in row.iter_mut().enumerate() {
                let k = if u == 0 { 0.5f32.sqrt() } else { 1.0 };
                let angle = (2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0;
                *c = 0.5 * k * angle.cos();
            }
        }
        Tables {
            address: count(&ADDRESS),
            kind: [Codes::new(TYPE_I), Codes::new(TYPE_P), Codes::new(TYPE_B)],
            blocks: Codes::new(BLOCKS),
            motion: count(&MOTION),
            dc: [count(&DC_LUMA), count(&DC_CHROMA)],
            levels: Codes::new(levels.chain(more)),
            cos,
        }
    }
}

// ---- bits -------------------------------------------------------------------

struct Bits {
    data: Vec<u8>,
    /// In bits.
    at: usize,
}

/// The stream is broken or at its end.
struct Broken;

impl Bits {
    /// The next `n` (up to 24) bits, zeros after the end.
    fn peek(&self, n: u32) -> u32 {
        let i = self.at / 8;
        let word = match self.data.get(i..i + 4) {
            Some(b) => u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
            None => (0..4).fold(0, |w, k| {
                w << 8 | self.data.get(i + k).copied().unwrap_or(0) as u32
            }),
        };
        if n == 0 {
            return 0;
        }
        (word << (self.at % 8)) >> (32 - n)
    }

    fn take(&mut self, n: u32) -> u32 {
        let v = self.peek(n);
        self.at += n as usize;
        v
    }

    fn code(&mut self, codes: &Codes) -> Result<u16, Broken> {
        let (n, value) = codes.all[self.peek(codes.bits) as usize];
        if n == 0 {
            return Err(Broken);
        }
        self.at += n as usize;
        Ok(value)
    }

    /// Move to just after the next start code and say which one it is.
    fn next_start(&mut self) -> Option<u8> {
        let from = self.at.div_ceil(8);
        let rest = self.data.get(from..)?;
        let i = rest.windows(4).position(|w| w[..3] == [0, 0, 1])?;
        self.at = (from + i + 4) * 8;
        Some(rest[i + 3])
    }
}

// ---- pictures ---------------------------------------------------------------

/// Brightness and the two colour planes, in whole macroblocks.
#[derive(Clone)]
struct Frame {
    planes: [Vec<u8>; 3],
}

#[derive(Clone, Copy, Default)]
struct Motion {
    /// In half pixels, or whole ones.
    whole: bool,
    /// Extra bits per component.
    size: u32,
    h: i32,
    v: i32,
}

/// Decodes the pictures of a film one after the other.
pub struct Film {
    bits: Bits,
    tables: Tables,
    pub width: usize,
    pub height: usize,
    /// Pictures per second.
    pub rate: f32,
    /// Macroblocks per row, rows.
    across: usize,
    down: usize,
    weights: [[u8; 64]; 2],
    /// The two reference pictures, the older one first.
    refs: [Option<Frame>; 2],
    /// The newer reference has not been shown yet.
    waiting: bool,
    kind: usize,
    motion: [Motion; 2],
    quant: i32,
    dc: [i32; 3],
    /// A start code that was read already.
    ahead: Option<u8>,
    done: bool,
}

impl Film {
    /// `video` is the picture stream; `None` when there is none in it.
    pub fn new(video: Vec<u8>) -> Option<Film> {
        let mut film = Film {
            bits: Bits { data: video, at: 0 },
            tables: Tables::new(),
            width: 0,
            height: 0,
            rate: 25.0,
            across: 0,
            down: 0,
            weights: [INTRA_WEIGHTS, [16; 64]],
            refs: [None, None],
            waiting: false,
            kind: 0,
            motion: [Motion::default(); 2],
            quant: 1,
            dc: [1024; 3],
            ahead: None,
            done: false,
        };
        while film.bits.next_start()? != 0xb3 {}
        film.sequence();
        (film.across > 0 && film.down > 0 && film.width <= 4096 && film.height <= 4096)
            .then_some(film)
    }

    /// Back to the first picture.
    pub fn rewind(&mut self) {
        self.bits.at = 0;
        self.refs = [None, None];
        self.waiting = false;
        self.ahead = None;
        self.done = false;
    }

    fn sequence(&mut self) {
        self.width = self.bits.take(12) as usize;
        self.height = self.bits.take(12) as usize;
        self.bits.take(4);
        let rate = self.bits.take(4) as usize;
        self.rate = RATES.get(rate).copied().unwrap_or(25.0);
        self.across = self.width.div_ceil(16);
        self.down = self.height.div_ceil(16);
        // bit rate, marker, buffer size, constrained
        self.bits.take(18);
        self.bits.take(12);
        for (n, usual) in [INTRA_WEIGHTS, [16; 64]].into_iter().enumerate() {
            self.weights[n] = usual;
            if self.bits.take(1) == 1 {
                for z in ZIGZAG {
                    self.weights[n][z as usize] = self.bits.take(8) as u8;
                }
            }
        }
    }

    /// The next picture to show, in the order they are shown.
    pub fn next_picture(&mut self) -> Option<Picture> {
        let frame = self.next_frame()?;
        Some(self.paint(&frame))
    }

    /// Go past a picture without making colours of it.
    pub fn skip_picture(&mut self) -> bool {
        self.next_frame().is_some()
    }

    fn next_frame(&mut self) -> Option<Frame> {
        while !self.done {
            let start = self.ahead.take().or_else(|| self.bits.next_start());
            match start {
                Some(0xb3) => {
                    let size = (self.width, self.height);
                    self.sequence();
                    if size != (self.width, self.height) {
                        self.done = true;
                    }
                }
                Some(0x00) => {
                    if let Some(f) = self.picture() {
                        return Some(f);
                    }
                }
                Some(0xb7) | None => self.done = true,
                _ => {}
            }
        }
        // the last one
        let left = std::mem::take(&mut self.waiting);
        left.then(|| self.refs[1].clone()).flatten()
    }

    /// Read a picture; says which one can be shown now.
    fn picture(&mut self) -> Option<Frame> {
        self.bits.take(10);
        let kind = self.bits.take(3) as usize;
        self.bits.take(16);
        if !(1..=3).contains(&kind) || (kind > 1 && self.refs[1].is_none()) {
            return None;
        }
        self.kind = kind;
        for n in 0..kind.saturating_sub(1) {
            let whole = self.bits.take(1) == 1;
            let size = self.bits.take(3).max(1) - 1;
            self.motion[n] = Motion {
                whole,
                size,
                ..Motion::default()
            };
        }
        let (w, h) = (self.across * 16, self.down * 16);
        let mut to = match (&self.refs[1], kind) {
            // whatever is broken looks like the picture before
            (Some(f), 2 | 3) => f.clone(),
            _ => Frame {
                planes: [vec![16; w * h], vec![128; w * h / 4], vec![128; w * h / 4]],
            },
        };
        let start = loop {
            match self.bits.next_start() {
                Some(row @ 0x01..=0xaf) => {
                    let _ = self.slice(row as usize - 1, &mut to);
                }
                Some(0xb2 | 0xb5) => {}
                other => break other,
            }
        };
        self.ahead = start;
        self.done |= start.is_none();
        if kind == 3 {
            return Some(to);
        }
        self.refs.swap(0, 1);
        let shown = std::mem::replace(&mut self.waiting, true);
        let before = shown.then(|| self.refs[0].clone()).flatten();
        self.refs[1] = Some(to);
        before
    }

    fn slice(&mut self, row: usize, to: &mut Frame) -> Result<(), Broken> {
        self.quant = self.bits.take(5) as i32;
        while self.bits.take(1) == 1 {
            self.bits.take(8);
        }
        self.dc = [1024; 3];
        self.still();
        let all = self.across * self.down;
        let mut at = row * self.across;
        let mut first = true;
        let mut before = 0;
        while self.bits.peek(23) != 0 {
            let mut step = 1;
            loop {
                match self.bits.code(&self.tables.address)? {
                    33 => {}
                    34 => step += 33,
                    n => {
                        step += n as usize;
                        break;
                    }
                }
            }
            if first {
                at += step - 1;
                first = false;
            } else {
                if step > 1 {
                    // left out: the same as the picture(s) it comes from
                    self.dc = [1024; 3];
                    if self.kind == 2 {
                        self.still();
                    }
                    for skipped in at + 1..(at + step).min(all) {
                        let how = if self.kind == 2 { FORWARD } else { before };
                        self.predict(skipped, how, to);
                    }
                }
                at += step;
            }
            if at >= all {
                return Err(Broken);
            }
            before = self.macroblock(at, to)?;
        }
        Ok(())
    }

    fn still(&mut self) {
        for m in &mut self.motion {
            (m.h, m.v) = (0, 0);
        }
    }

    fn macroblock(&mut self, at: usize, to: &mut Frame) -> Result<u16, Broken> {
        let kind = self.bits.code(&self.tables.kind[self.kind - 1])?;
        if kind & QUANT != 0 {
            self.quant = self.bits.take(5) as i32;
        }
        let intra = kind & INTRA != 0;
        if intra {
            self.still();
        } else {
            self.dc = [1024; 3];
            if kind & FORWARD != 0 {
                self.vector(0)?;
            } else if self.kind == 2 {
                self.still();
            }
            if kind & BACKWARD != 0 {
                self.vector(1)?;
            }
            let how = if self.kind == 2 { FORWARD } else { kind };
            self.predict(at, how, to);
        }
        let blocks = match kind {
            k if k & PATTERN != 0 => self.bits.code(&self.tables.blocks)?,
            _ if intra => 63,
            _ => 0,
        };
        for n in 0..6 {
            if blocks & (32 >> n) != 0 {
                self.block(at, n, intra, to)?;
            }
        }
        Ok(kind)
    }

    fn vector(&mut self, n: usize) -> Result<(), Broken> {
        let size = self.motion[n].size;
        let mut part = |before: i32| -> Result<i32, Broken> {
            let code = self.bits.code(&self.tables.motion)? as i32;
            if code == 0 {
                return Ok(before);
            }
            let minus = self.bits.take(1) == 1;
            let far = ((code - 1) << size) + self.bits.take(size) as i32 + 1;
            let v = if minus { before - far } else { before + far };
            let range = 16 << size;
            Ok((v + range).rem_euclid(2 * range) - range)
        };
        let h = part(self.motion[n].h)?;
        let v = part(self.motion[n].v)?;
        (self.motion[n].h, self.motion[n].v) = (h, v);
        Ok(())
    }

    /// Fill a macroblock from the pictures around it.
    fn predict(&self, at: usize, how: u16, to: &mut Frame) {
        let (x, y) = (at % self.across, at / self.across);
        // B pictures lie between both references, P pictures follow the last
        let ahead = [&self.refs[(self.kind == 2) as usize], &self.refs[1]];
        let mut mixed = false;
        for (n, flag) in [FORWARD, BACKWARD].into_iter().enumerate() {
            let Some(from) = ahead[n] else { continue };
            if how & flag == 0 {
                continue;
            }
            let m = self.motion[n];
            let (h, v) = if m.whole {
                (m.h * 2, m.v * 2)
            } else {
                (m.h, m.v)
            };
            for (p, plane) in to.planes.iter_mut().enumerate() {
                let (size, h, v) = match p {
                    0 => (16, h, v),
                    _ => (8, h / 2, v / 2),
                };
                let stride = self.across * size;
                let rows = self.down * size;
                fetch(
                    &from.planes[p],
                    plane,
                    (stride, rows),
                    (x * size, y * size),
                    (h, v),
                    size,
                    mixed,
                );
            }
            mixed = true;
        }
    }

    fn block(&mut self, at: usize, n: usize, intra: bool, to: &mut Frame) -> Result<(), Broken> {
        let mut c = [0i32; 64];
        let plane = n.saturating_sub(3);
        let mut i = 0;
        let weights = &self.weights[!intra as usize];
        if intra {
            let size = self.bits.code(&self.tables.dc[(plane > 0) as usize])? as u32;
            if size > 0 {
                let v = self.bits.take(size) as i32;
                let low = 1 << (size - 1);
                let d = if v < low { v - 2 * low + 1 } else { v };
                self.dc[plane] += d * 8;
            }
            c[0] = self.dc[plane];
            i = 1;
        }
        let mut last = 0;
        loop {
            let (run, level);
            if i == 0 && self.bits.peek(1) == 1 {
                // the very first one has a shorter code, as it can't be the end
                self.bits.take(1);
                (run, level) = (0, 1);
            } else {
                match self.bits.code(&self.tables.levels)? {
                    END => break,
                    ESCAPE => {
                        run = self.bits.take(6) as usize;
                        level = match self.bits.take(8) as i32 {
                            0 => self.bits.take(8) as i32,
                            128 => self.bits.take(8) as i32 - 256,
                            l if l > 128 => l - 256,
                            l => l,
                        };
                        i += run;
                        self.put(&mut c, &mut last, i, level, intra)?;
                        i += 1;
                        continue;
                    }
                    v => (run, level) = ((v >> 8) as usize, (v & 255) as i32),
                }
            }
            let minus = self.bits.take(1) == 1;
            i += run;
            let level = if minus { -level } else { level };
            let z = *ZIGZAG.get(i).ok_or(Broken)? as usize;
            c[z] = scale(level, self.quant * weights[z] as i32, intra);
            last = last.max(i);
            i += 1;
        }
        let (x, y) = (at % self.across, at / self.across);
        let (stride, x, y) = match plane {
            0 => (self.across * 16, x * 16 + n % 2 * 8, y * 16 + n / 2 * 8),
            _ => (self.across * 8, x * 8, y * 8),
        };
        let out = &mut to.planes[plane][y * stride + x..];
        if last == 0 {
            let v = (c[0] + 4) >> 3;
            for row in out.chunks_mut(stride).take(8) {
                for p in &mut row[..8] {
                    let old = if intra { 0 } else { *p as i32 };
                    *p = (old + v).clamp(0, 255) as u8;
                }
            }
            return Ok(());
        }
        let d = inverse(&c, &self.tables.cos);
        for (row, d) in out.chunks_mut(stride).zip(d.as_chunks::<8>().0) {
            for (p, d) in row.iter_mut().zip(d) {
                let old = if intra { 0 } else { *p as i32 };
                *p = (old + d.round() as i32).clamp(0, 255) as u8;
            }
        }
        Ok(())
    }

    fn put(
        &self,
        c: &mut [i32; 64],
        last: &mut usize,
        i: usize,
        level: i32,
        intra: bool,
    ) -> Result<(), Broken> {
        let z = *ZIGZAG.get(i).ok_or(Broken)? as usize;
        let weight = self.weights[!intra as usize][z] as i32;
        c[z] = scale(level, self.quant * weight, intra);
        *last = (*last).max(i);
        Ok(())
    }

    fn paint(&self, f: &Frame) -> Picture {
        let (w, h) = (self.width, self.height);
        let mut rgba = Vec::with_capacity(w * h * 4);
        let stride = self.across * 16;
        for y in 0..h {
            let luma = &f.planes[0][y * stride..][..w];
            let chroma = |p: usize| &f.planes[p][y / 2 * stride / 2..][..w.div_ceil(2)];
            let (blue, red) = (chroma(1), chroma(2));
            for (x, l) in luma.iter().enumerate() {
                let l = (*l as i32 - 16) * 298 + 128;
                let (b, r) = (blue[x / 2] as i32 - 128, red[x / 2] as i32 - 128);
                let c = |v: i32| (v >> 8).clamp(0, 255) as u8;
                rgba.extend([
                    c(l + 409 * r),
                    c(l - 100 * b - 208 * r),
                    c(l + 516 * b),
                    255,
                ]);
            }
        }
        Picture {
            width: w,
            height: h,
            rgba,
        }
    }
}

/// From the level in the stream to the coefficient.
fn scale(level: i32, by: i32, intra: bool) -> i32 {
    let l = if intra {
        2 * level
    } else {
        2 * level + level.signum()
    };
    let mut v = l * by / 16;
    // always odd, so rounding errors do not pile up
    if v & 1 == 0 {
        v -= v.signum();
    }
    v.clamp(-2048, 2047)
}

/// The inverse cosine transform.
fn inverse(c: &[i32; 64], cos: &[[f32; 8]; 8]) -> [f32; 64] {
    let mut half = [0.0f32; 64];
    for v in 0..8 {
        let row = &c[v * 8..v * 8 + 8];
        if row.iter().all(|c| *c == 0) {
            continue;
        }
        for x in 0..8 {
            half[v * 8 + x] = (0..8).map(|u| row[u] as f32 * cos[x][u]).sum();
        }
    }
    let mut out = [0.0f32; 64];
    for y in 0..8 {
        for v in 0..8 {
            let k = cos[y][v];
            for x in 0..8 {
                out[y * 8 + x] += k * half[v * 8 + x];
            }
        }
    }
    out
}

/// Copy a square from another picture, moved by half pixels; `mix` takes the
/// middle of that and what is there already.
fn fetch(
    from: &[u8],
    to: &mut [u8],
    (stride, rows): (usize, usize),
    (x, y): (usize, usize),
    (h, v): (i32, i32),
    size: usize,
    mix: bool,
) {
    let (hx, hy) = ((h & 1) as usize, (v & 1) as usize);
    let most = |all: usize, half: usize| (all - size - half) as i32;
    let sx = (x as i32 + (h >> 1)).clamp(0, most(stride, hx)) as usize;
    let sy = (y as i32 + (v >> 1)).clamp(0, most(rows, hy)) as usize;
    for r in 0..size {
        let a = &from[(sy + r) * stride + sx..][..size + hx];
        let b = &from[(sy + r + hy) * stride + sx..][..size + hx];
        let out = &mut to[(y + r) * stride + x..][..size];
        for (i, p) in out.iter_mut().enumerate() {
            let sum = a[i] as u32 + a[i + hx] as u32 + b[i] as u32 + b[i + hx] as u32;
            let v = match hx + hy {
                0 => a[i] as u32,
                _ => (sum + 2) >> 2,
            };
            *p = if mix { (*p as u32 + v).div_ceil(2) } else { v } as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every table is complete but for the codes that are never used.
    #[test]
    fn code_tables_fit() {
        let t = Tables::new();
        let free = |c: &Codes| c.all.iter().filter(|c| c.0 == 0).count();
        assert_eq!(free(&t.address), 22);
        assert_eq!(free(&t.blocks), 2);
        assert_eq!(free(&t.motion), 12);
        assert_eq!(free(&t.levels), 16);
        assert_eq!(free(&t.kind[1]), 1);
        assert_eq!(free(&t.kind[2]), 1);
        assert_eq!((free(&t.dc[0]), free(&t.dc[1])), (1, 1));
    }

    #[test]
    fn flat_block() {
        let mut c = [0; 64];
        c[0] = 80;
        let d = inverse(&c, &Tables::new().cos);
        assert!(d.iter().all(|v| (v - 10.0).abs() < 1e-3));
    }

    #[test]
    fn packets() {
        let mut d = vec![0, 0, 1, 0xba, 0x21, 0, 1, 0, 1, 0x80, 0, 1];
        d.extend([0, 0, 1, 0xe0, 0, 8, 0xff, 0x21, 0, 1, 0, 1, 7, 8]);
        d.extend([0, 0, 1, 0xc0, 0, 5, 0x40, 0x20, 0x0f, 5, 6]);
        d.extend([0, 0, 1, 0xb9]);
        let s = demux(&d);
        assert_eq!((s.video, s.audio), (vec![7, 8], vec![5, 6]));
    }

    #[test]
    fn halfway() {
        let from: Vec<u8> = (0..32 * 32).map(|i| (i % 32) as u8 * 4).collect();
        let mut to = vec![0; 32 * 32];
        fetch(&from, &mut to, (32, 32), (0, 0), (3, 0), 16, false);
        assert_eq!(to[..3], [6, 10, 14]);
        fetch(&from, &mut to, (32, 32), (0, 0), (0, 0), 16, true);
        assert_eq!(to[..3], [3, 7, 11]);
    }

    #[test]
    fn nothing_in_it() {
        assert!(Film::new(vec![0; 40]).is_none());
    }
}
