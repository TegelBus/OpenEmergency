//! Sharper textures: twice as large, with the details filled in by a small
//! neural network (Real-ESRGAN's `realesr-general-x4v3`, see `model/`).
//!
//! The network makes a picture four times as large; that is halved again,
//! which hides most of what it makes up. The graphics card does the work, a
//! little each frame, when the player asks for it; the results are kept on
//! disk, so that it is done only once. They replace the textures in place.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use eframe::glow::{self, HasContext};
use oe_assets::Texture;

/// Layers that make 64 channels of 64; one from 3 comes before them, and one
/// to 48 after.
const DEEP: usize = 32;
/// Pixels around a tile that its edge (nearly) depends on.
pub const MARGIN: usize = 12;
/// What goes through the network at once.
const TILE: usize = 128;
const SIDE: usize = TILE + 2 * MARGIN;
/// Larger pictures (all pixels together) are fine enough, and take longest.
const MOST: usize = 512 * 512;
const LARGEST: u32 = 1024;
/// Changes when the results do.
const VERSION: u32 = 2;

const QUAD: &str = "
const vec2 P[3] = vec2[3](vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
void main() { gl_Position = vec4(P[gl_VertexID], 0.0, 1.0); }
";

/// One layer, 16 channels at a time: each a sum over the 3 by 3 pixels
/// around it of all channels before.
const LAYER: &str = "
uniform sampler2DArray u_in;
uniform ivec2 u_most;
layout(std140) uniform Weights {
  vec4 bias[4];
  vec4 slope[4];
  mat4 w[36 * IN];
};
layout(location = 0) out vec4 o0;
layout(location = 1) out vec4 o1;
layout(location = 2) out vec4 o2;
layout(location = 3) out vec4 o3;
vec4 bend(vec4 v, vec4 s) { return max(v, 0.0) + s * min(v, 0.0); }
void main() {
  ivec2 at = ivec2(gl_FragCoord.xy);
  vec4 a = bias[0], b = bias[1], c = bias[2], d = bias[3];
  for (int k = 0; k < 9; k++) {
    ivec2 q = clamp(at + ivec2(k % 3 - 1, k / 3 - 1), ivec2(0), u_most);
    for (int i = 0; i < IN; i++) {
      vec4 v = texelFetch(u_in, ivec3(q, i), 0);
      int n = k * IN + i;
      a += w[n] * v;
      b += w[n + 9 * IN] * v;
      c += w[n + 18 * IN] * v;
      d += w[n + 27 * IN] * v;
    }
  }
  o0 = bend(a, slope[0]);
  o1 = bend(b, slope[1]);
  o2 = bend(c, slope[2]);
  o3 = bend(d, slope[3]);
}
";

/// The old picture with what the network adds to it, at twice the size. The
/// network also wipes out grain and shifts colours a little; what is gone on
/// average around a pixel is put back.
const LAST: &str = "
uniform sampler2DArray u_in;
uniform sampler2DArray u_old;
layout(location = 0) out vec4 o0;
vec3 mean(ivec2 p) {
  p = clamp(p, ivec2(0), textureSize(u_in, 0).xy - 1);
  vec3 all;
  for (int c = 0; c < 3; c++) {
    vec4 sum = vec4(0.0);
    for (int y = 0; y < 4; y++) sum += texelFetch(u_in, ivec3(p, c * 4 + y), 0);
    all[c] = dot(sum, vec4(1.0 / 16.0));
  }
  return all;
}
void main() {
  ivec2 at = ivec2(gl_FragCoord.xy);
  ivec2 p = at / 2, s = at % 2;
  ivec2 n = s * 2 - 1;
  vec3 more;
  for (int c = 0; c < 3; c++) {
    vec4 a = texelFetch(u_in, ivec3(p, c * 4 + s.y * 2), 0);
    vec4 b = texelFetch(u_in, ivec3(p, c * 4 + s.y * 2 + 1), 0);
    vec4 both = a + b;
    more[c] = 0.25 * (s.x == 0 ? both.x + both.y : both.z + both.w);
  }
  vec3 off = (9.0 * mean(p) + 3.0 * (mean(p + ivec2(n.x, 0)) + mean(p + ivec2(0, n.y)))
    + mean(p + n)) / 16.0;
  more -= 0.9 * off;
  o0 = vec4(clamp(texelFetch(u_old, ivec3(p, 0), 0).rgb + more, 0.0, 1.0), 1.0);
}
";

fn half(b: [u8; 2]) -> f32 {
    let h = u16::from_le_bytes(b) as u32;
    let (sign, exp, frac) = ((h & 0x8000) << 16, (h >> 10) & 31, h & 1023);
    if exp == 0 {
        let v = frac as f32 / 16_777_216.0;
        return if sign > 0 { -v } else { v };
    }
    f32::from_bits(sign | ((exp + 112) << 23) | (frac << 13))
}

/// The buffers for `LAYER`, four (or three) for each layer.
fn weights() -> Vec<Vec<Vec<f32>>> {
    let data = include_bytes!("../model/realesr-general-x4v3.f16");
    let mut all = data.as_chunks::<2>().0.iter().map(|b| half(*b));
    let mut take = |n: usize| -> Vec<f32> { all.by_ref().take(n).collect() };
    let mut layers = Vec::new();
    for n in 0..DEEP + 2 {
        let from = if n == 0 { 3 } else { 64 };
        let to = if n == DEEP + 1 { 48 } else { 64 };
        let w = take(to * from * 9);
        let bias = take(to);
        let slope = match n <= DEEP {
            true => take(to),
            false => vec![1.0; to],
        };
        let wide = from.div_ceil(4) * 4;
        let parts = (0..to / 16).map(|p| {
            let mut out = [&bias[p * 16..][..16], &slope[p * 16..][..16]].concat();
            for o in (p * 16..p * 16 + 16).step_by(4) {
                for k in 0..9 {
                    for i in 0..wide {
                        // a column for each channel in
                        out.extend((o..o + 4).map(|o| match i < from {
                            true => w[(o * from + i) * 9 + k],
                            false => 0.0,
                        }));
                    }
                }
            }
            out
        });
        layers.push(parts.collect());
    }
    layers
}

/// What lies around the picture.
#[derive(Clone, Copy, PartialEq)]
pub enum Edge {
    /// The other side: walls, roads.
    Wrap,
    /// More of the same.
    Clamp,
    /// The picture has it with it: `MARGIN` pixels on all sides.
    Around,
}

struct Item {
    texture: glow::Texture,
    picture: Arc<Texture>,
    edge: Edge,
}

impl Item {
    /// Size without what is around it.
    fn size(&self) -> (usize, usize) {
        let less = if self.edge == Edge::Around {
            2 * MARGIN
        } else {
            0
        };
        let t = &self.picture;
        (t.width as usize - less, t.height as usize - less)
    }

    fn pixels(&self) -> usize {
        self.size().0 * self.size().1
    }

    /// Where a pixel is in the data, also a little outside.
    fn at(&self, x: isize, y: isize) -> usize {
        let t = &self.picture;
        let (w, h) = (t.width as isize, t.height as isize);
        let m = MARGIN as isize;
        let (x, y) = match self.edge {
            Edge::Wrap => (x.rem_euclid(w), y.rem_euclid(h)),
            Edge::Clamp => (x.clamp(0, w - 1), y.clamp(0, h - 1)),
            Edge::Around => ((x + m).clamp(0, w - 1), (y + m).clamp(0, h - 1)),
        };
        ((y * w + x) * 4) as usize
    }
}

/// A texture as the graphics card wants it: DXT1 or DXT5, all sizes.
struct Packed {
    width: u32,
    height: u32,
    alpha: bool,
    levels: Vec<Vec<u8>>,
}

enum Ask {
    /// Is it on disk?
    Look(usize, Item),
    /// Pack and keep what the network made.
    Pack(usize, Item, Vec<u8>),
}

enum Told {
    Known(usize, Item, Packed),
    Made(usize, Item, Packed),
    New(usize, Item),
}

/// The tile that is going through the network.
struct Work {
    item: Item,
    round: usize,
    big: Vec<u8>,
    tile: usize,
    layer: usize,
}

struct Machine {
    first: glow::Program,
    middle: glow::Program,
    last: glow::Program,
    empty: glow::VertexArray,
    layers: Vec<Vec<glow::Buffer>>,
    old: glow::Texture,
    /// Two sets of 16 times four channels, to go back and forth between.
    sets: [(glow::Texture, Vec<glow::Framebuffer>); 2],
    result: (glow::Texture, glow::Framebuffer),
}

pub struct Sharper {
    machine: Option<Machine>,
    ask: Sender<Ask>,
    told: Receiver<Told>,
    waiting: VecDeque<Item>,
    work: Option<Work>,
    /// Of another map when it is not the same.
    round: usize,
    /// Asked and not answered.
    asked: usize,
    pub done: usize,
    /// Pixels done, and all that were asked for.
    pub pixels: (usize, usize),
}

unsafe fn compile(gl: &glow::Context, define: &str, src: &str) -> Result<glow::Program, String> {
    let program = gl.create_program()?;
    for (kind, src) in [(glow::VERTEX_SHADER, QUAD), (glow::FRAGMENT_SHADER, src)] {
        let shader = gl.create_shader(kind)?;
        let text = format!(
            "#version 330 core\nprecision highp float;\nprecision highp sampler2DArray;\n{define}\n{src}"
        );
        gl.shader_source(shader, &text);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            return Err(gl.get_shader_info_log(shader));
        }
        gl.attach_shader(program, shader);
        gl.delete_shader(shader);
    }
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
        return Err(gl.get_program_info_log(program));
    }
    gl.use_program(Some(program));
    if let Some(n) = gl.get_uniform_block_index(program, "Weights") {
        gl.uniform_block_binding(program, n, 0);
    }
    gl.uniform_1_i32(gl.get_uniform_location(program, "u_in").as_ref(), 0);
    gl.uniform_1_i32(gl.get_uniform_location(program, "u_old").as_ref(), 1);
    Ok(program)
}

unsafe fn stack(
    gl: &glow::Context,
    side: usize,
    deep: i32,
    half: bool,
) -> Result<glow::Texture, String> {
    let t = gl.create_texture()?;
    let to = glow::TEXTURE_2D_ARRAY;
    gl.bind_texture(to, Some(t));
    let (inside, kind) = match half {
        true => (glow::RGBA16F, glow::HALF_FLOAT),
        false => (glow::RGBA8, glow::UNSIGNED_BYTE),
    };
    let (s, none) = (side as i32, glow::PixelUnpackData::Slice(None));
    gl.tex_image_3d(to, 0, inside as i32, s, s, deep, 0, glow::RGBA, kind, none);
    for p in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
        gl.tex_parameter_i32(to, p, glow::NEAREST as i32);
    }
    Ok(t)
}

impl Machine {
    unsafe fn new(gl: &glow::Context) -> Result<Machine, String> {
        let first = compile(gl, "#define IN 1", LAYER)?;
        let middle = compile(gl, "#define IN 16", LAYER)?;
        let last = compile(gl, "", LAST)?;
        let most = gl.get_parameter_i32(glow::MAX_UNIFORM_BLOCK_SIZE);
        let layers = weights();
        if (layers[1][0].len() * 4) as i32 > most {
            return Err("not enough room for the network".into());
        }
        let mut buffers = Vec::new();
        for l in &layers {
            let mut parts = Vec::new();
            for p in l {
                let b = gl.create_buffer()?;
                gl.bind_buffer(glow::UNIFORM_BUFFER, Some(b));
                let bytes: Vec<u8> = p.iter().flat_map(|v| v.to_ne_bytes()).collect();
                gl.buffer_data_u8_slice(glow::UNIFORM_BUFFER, &bytes, glow::STATIC_DRAW);
                parts.push(b);
            }
            buffers.push(parts);
        }
        gl.bind_buffer(glow::UNIFORM_BUFFER, None);
        let set = || -> Result<_, String> {
            let t = stack(gl, SIDE, 16, true)?;
            let mut frames = Vec::new();
            for part in 0..4 {
                let f = gl.create_framebuffer()?;
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
                let spots: Vec<u32> = (0..4).map(|n| glow::COLOR_ATTACHMENT0 + n).collect();
                for (n, spot) in spots.iter().enumerate() {
                    let l = part * 4 + n as i32;
                    gl.framebuffer_texture_layer(glow::FRAMEBUFFER, *spot, Some(t), 0, l);
                }
                gl.draw_buffers(&spots);
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    return Err("cannot draw to so many pictures".into());
                }
                frames.push(f);
            }
            Ok((t, frames))
        };
        let sets = [set()?, set()?];
        let result = stack(gl, SIDE * 2, 1, false)?;
        let frame = gl.create_framebuffer()?;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frame));
        let spot = glow::COLOR_ATTACHMENT0;
        gl.framebuffer_texture_layer(glow::FRAMEBUFFER, spot, Some(result), 0, 0);
        Ok(Machine {
            first,
            middle,
            last,
            empty: gl.create_vertex_array()?,
            layers: buffers,
            old: stack(gl, SIDE, 1, false)?,
            sets,
            result: (result, frame),
        })
    }

    /// Put a tile in.
    unsafe fn load(&self, gl: &glow::Context, w: &Work) {
        let t = &w.item.picture;
        let (tx, ty, cw, ch) = w.spot();
        let mut rgba = Vec::with_capacity((cw + 2 * MARGIN) * (ch + 2 * MARGIN) * 4);
        let of = |n: usize| n as isize - MARGIN as isize;
        for y in 0..ch + 2 * MARGIN {
            for x in 0..cw + 2 * MARGIN {
                let i = w.item.at(of(tx + x), of(ty + y));
                rgba.extend_from_slice(&t.rgba[i..i + 4]);
            }
        }
        gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(self.old));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_sub_image_3d(
            glow::TEXTURE_2D_ARRAY,
            0,
            0,
            0,
            0,
            (cw + 2 * MARGIN) as i32,
            (ch + 2 * MARGIN) as i32,
            1,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(&rgba)),
        );
    }

    unsafe fn step(&self, gl: &glow::Context, w: &mut Work) {
        let (_, _, cw, ch) = w.spot();
        let (pw, ph) = ((cw + 2 * MARGIN) as i32, (ch + 2 * MARGIN) as i32);
        if w.layer == 0 {
            self.load(gl, w);
        }
        let to = glow::TEXTURE_2D_ARRAY;
        let program = if w.layer == 0 {
            self.first
        } else {
            self.middle
        };
        gl.use_program(Some(program));
        let most = gl.get_uniform_location(program, "u_most");
        gl.uniform_2_i32(most.as_ref(), pw - 1, ph - 1);
        let from = match w.layer {
            0 => self.old,
            n => self.sets[(n + 1) % 2].0,
        };
        gl.bind_texture(to, Some(from));
        gl.viewport(0, 0, pw, ph);
        for (part, weights) in self.layers[w.layer].iter().enumerate() {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.sets[w.layer % 2].1[part]));
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, 0, Some(*weights));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
        w.layer += 1;
        if w.layer < self.layers.len() {
            return;
        }
        // to the picture
        gl.use_program(Some(self.last));
        gl.bind_texture(to, Some(self.sets[(w.layer + 1) % 2].0));
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(to, Some(self.old));
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.result.1));
        gl.viewport(0, 0, pw * 2, ph * 2);
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_texture(to, None);
        gl.active_texture(glow::TEXTURE0);
        w.fetch(gl);
        w.layer = 0;
        w.tile += 1;
    }
}

impl Work {
    fn new(item: Item, round: usize) -> Work {
        let (w, h) = item.size();
        Work {
            item,
            round,
            big: vec![255; w * h * 16],
            tile: 0,
            layer: 0,
        }
    }

    fn across(&self) -> usize {
        self.item.size().0.div_ceil(TILE)
    }

    fn ready(&self) -> bool {
        self.tile >= self.across() * self.item.size().1.div_ceil(TILE)
    }

    /// Corner and size of the tile.
    fn spot(&self) -> (usize, usize, usize, usize) {
        let (wide, high) = self.item.size();
        let (x, y) = (
            self.tile % self.across() * TILE,
            self.tile / self.across() * TILE,
        );
        let (w, h) = (wide - x, high - y);
        (x, y, w.min(TILE), h.min(TILE))
    }

    unsafe fn fetch(&mut self, gl: &glow::Context) {
        let (x, y, w, h) = self.spot();
        let mut part = vec![0u8; w * h * 16];
        gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
        gl.read_pixels(
            2 * MARGIN as i32,
            2 * MARGIN as i32,
            2 * w as i32,
            2 * h as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut part)),
        );
        let wide = self.item.size().0 * 2 * 4;
        for (n, row) in part.chunks_exact(w * 8).enumerate() {
            let to = (y * 2 + n) * wide + x * 8;
            self.big[to..to + row.len()].copy_from_slice(row);
        }
    }
}

impl Sharper {
    pub fn new() -> Sharper {
        let (ask, asks) = channel();
        let (tell, told) = channel();
        let folder = eframe::storage_dir("OpenEmergency").map(|d| d.join("sharper"));
        if let Some(f) = &folder {
            let _ = std::fs::create_dir_all(f);
        }
        std::thread::spawn(move || {
            for a in asks {
                let answer = match a {
                    Ask::Look(round, item) => {
                        let file = folder.as_ref().map(|f| file_of(f, &item));
                        match file.and_then(|f| Packed::read(&f)) {
                            Some(p) => Told::Known(round, item, p),
                            None => Told::New(round, item),
                        }
                    }
                    Ask::Pack(round, item, big) => {
                        let p = Packed::of(&item, big);
                        if let Some(f) = &folder {
                            p.write(&file_of(f, &item));
                        }
                        Told::Made(round, item, p)
                    }
                };
                if tell.send(answer).is_err() {
                    return;
                }
            }
        });
        Sharper {
            machine: None,
            ask,
            told,
            waiting: VecDeque::new(),
            work: None,
            round: 0,
            asked: 0,
            done: 0,
            pixels: (0, 0),
        }
    }

    /// Another map: what was going on is about textures that are gone.
    pub fn forget(&mut self) {
        self.round += 1;
        self.waiting.clear();
        self.work = None;
        self.done = 0;
        self.pixels = (0, 0);
    }

    pub fn add(&mut self, texture: glow::Texture, picture: &Arc<Texture>, edge: Edge) {
        let item = Item {
            texture,
            picture: picture.clone(),
            edge,
        };
        let (w, h) = item.size();
        let fits = |n: usize| (16..=LARGEST as usize).contains(&n) && n % 4 == 0;
        if !fits(w) || !fits(h) || w * h > MOST {
            return;
        }
        self.pixels.1 += item.pixels();
        self.asked += 1;
        let _ = self.ask.send(Ask::Look(self.round, item));
    }

    pub fn busy(&self, seen: &HashSet<glow::Texture>) -> bool {
        self.asked > 0 || self.work.is_some() || self.next(seen).is_some()
    }

    /// The smallest that waits of what is on the screen now.
    fn next(&self, seen: &HashSet<glow::Texture>) -> Option<usize> {
        let all = self.waiting.iter().enumerate();
        let here = all.filter(|(_, i)| seen.contains(&i.texture));
        here.min_by_key(|(_, i)| i.pixels()).map(|(n, _)| n)
    }

    /// Is all that was asked for either done or waiting for its turn?
    pub fn looked(&self) -> bool {
        self.asked == 0
    }

    /// Do a little of the work for what is `seen`: so many layers of a tile.
    /// Changes the frame buffer, the viewport and more. An error: it cannot
    /// be done here.
    pub unsafe fn step(
        &mut self,
        gl: &glow::Context,
        much: usize,
        seen: &HashSet<glow::Texture>,
    ) -> Result<(), String> {
        // a few finished ones each time: sending them takes a moment
        for _ in 0..much.max(2) {
            let Ok(t) = self.told.try_recv() else { break };
            self.asked -= 1;
            match t {
                Told::New(round, item) if round == self.round => self.waiting.push_back(item),
                Told::Known(round, item, p) if round == self.round => {
                    p.send(gl, item.texture);
                    self.done += 1;
                    self.pixels.0 += item.pixels();
                }
                Told::Made(round, item, p) if round == self.round => {
                    p.send(gl, item.texture);
                    self.done += 1;
                }
                _ => {}
            }
        }
        if self.work.is_none() && self.next(seen).is_none() {
            return Ok(());
        }
        if self.machine.is_none() {
            self.machine = Some(Machine::new(gl)?);
        }
        let Some(m) = &self.machine else {
            return Ok(());
        };
        for cap in [
            glow::BLEND,
            glow::DEPTH_TEST,
            glow::SCISSOR_TEST,
            glow::CULL_FACE,
        ] {
            gl.disable(cap);
        }
        gl.active_texture(glow::TEXTURE0);
        gl.bind_vertex_array(Some(m.empty));
        for _ in 0..much {
            if self.work.is_none() {
                let next = self.next(seen);
                let Some(item) = next.and_then(|n| self.waiting.remove(n)) else {
                    break;
                };
                self.work = Some(Work::new(item, self.round));
            }
            let Some(w) = &mut self.work else { break };
            let (.., wide, high) = w.spot();
            m.step(gl, w);
            if w.layer == 0 {
                self.pixels.0 += wide * high;
            }
            if w.ready() {
                if let Some(w) = self.work.take() {
                    self.asked += 1;
                    let _ = self.ask.send(Ask::Pack(w.round, w.item, w.big));
                }
            }
        }
        gl.bind_vertex_array(None);
        gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);
        gl.bind_buffer(glow::UNIFORM_BUFFER, None);
        Ok(())
    }
}

/// The name says what is in the picture, so that a mod that changes it gets
/// a new one.
fn file_of(folder: &Path, item: &Item) -> PathBuf {
    let t = &item.picture;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |v: u32| hash = (hash ^ v as u64).wrapping_mul(0x0100_0000_01b3);
    for v in [VERSION, t.width, t.height, item.edge as u32] {
        add(v);
    }
    for p in t.rgba.as_chunks::<4>().0 {
        add(u32::from_le_bytes(*p));
    }
    folder.join(format!("{:016x}", hash ^ (hash >> 29)))
}

impl Packed {
    fn of(item: &Item, mut big: Vec<u8>) -> Packed {
        let t = &item.picture;
        let (w, h) = item.size();
        if t.has_alpha {
            soften_alpha(item, &mut big);
        }
        let mut now = Texture {
            width: w as u32 * 2,
            height: h as u32 * 2,
            rgba: big,
            has_alpha: t.has_alpha,
        };
        let mut levels = Vec::new();
        loop {
            levels.push(pack(&now));
            if now.width < 8 || now.height < 8 {
                break;
            }
            let most = now.width.max(now.height) / 2;
            now = now.limit_size(most);
        }
        Packed {
            width: w as u32 * 2,
            height: h as u32 * 2,
            alpha: t.has_alpha,
            levels,
        }
    }

    unsafe fn send(&self, gl: &glow::Context, texture: glow::Texture) {
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        let kind = match self.alpha {
            true => glow::COMPRESSED_RGBA_S3TC_DXT5_EXT,
            false => glow::COMPRESSED_RGB_S3TC_DXT1_EXT,
        };
        for (n, data) in self.levels.iter().enumerate() {
            let (w, h) = ((self.width >> n) as i32, (self.height >> n) as i32);
            let len = data.len() as i32;
            let to = glow::TEXTURE_2D;
            gl.compressed_tex_image_2d(to, n as i32, kind as i32, w, h, 0, len, data);
        }
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAX_LEVEL,
            self.levels.len() as i32 - 1,
        );
    }

    fn write(&self, file: &Path) {
        let mut out = b"OES1".to_vec();
        for v in [self.width, self.height, self.alpha as u32] {
            out.extend(v.to_le_bytes());
        }
        out.extend(self.levels.iter().flatten());
        // whole or not at all
        let half = file.with_extension("new");
        if std::fs::write(&half, out).is_ok() {
            let _ = std::fs::rename(half, file);
        }
    }

    fn read(file: &Path) -> Option<Packed> {
        let data = std::fs::read(file).ok()?;
        let (head, mut rest) = data.split_at_checked(16)?;
        let of = |n: usize| u32::from_le_bytes([head[n], head[n + 1], head[n + 2], head[n + 3]]);
        let (width, height, alpha) = (of(4), of(8), of(12) > 0);
        if !head.starts_with(b"OES1") || width > 2 * LARGEST || height > 2 * LARGEST {
            return None;
        }
        let mut levels = Vec::new();
        while !rest.is_empty() {
            let n = levels.len() as u32;
            let blocks = (width >> n).div_ceil(4) * (height >> n).div_ceil(4);
            let size = blocks as usize * if alpha { 16 } else { 8 };
            let (level, more) = rest.split_at_checked(size).filter(|_| size > 0)?;
            levels.push(level.to_vec());
            rest = more;
        }
        (!levels.is_empty()).then_some(Packed {
            width,
            height,
            alpha,
            levels,
        })
    }
}

/// See-through parts, with straight lines between the middles of the pixels.
fn soften_alpha(item: &Item, big: &mut [u8]) {
    let (w, h) = item.size();
    let (w, h) = (w as isize, h as isize);
    let of = |x: isize, y: isize| item.picture.rgba[item.at(x, y) + 3] as u32;
    for y in 0..h * 2 {
        for x in 0..w * 2 {
            let (nx, ny) = (x / 2, y / 2);
            let (dx, dy) = (x % 2 * 2 - 1, y % 2 * 2 - 1);
            let side = of(nx + dx, ny) + of(nx, ny + dy);
            let sum = 9 * of(nx, ny) + 3 * side + of(nx + dx, ny + dy);
            big[((y * w * 2 + x) * 4 + 3) as usize] = ((sum + 8) / 16) as u8;
        }
    }
}

/// DXT1, or DXT5 when it is see-through somewhere.
fn pack(t: &Texture) -> Vec<u8> {
    let (w, h) = (t.width as usize, t.height as usize);
    let mut out = Vec::with_capacity(w * h);
    for by in (0..h).step_by(4) {
        for bx in (0..w).step_by(4) {
            let px: [[u8; 4]; 16] = std::array::from_fn(|i| {
                let (x, y) = ((bx + i % 4).min(w - 1), (by + i / 4).min(h - 1));
                let o = (y * w + x) * 4;
                [t.rgba[o], t.rgba[o + 1], t.rgba[o + 2], t.rgba[o + 3]]
            });
            if t.has_alpha {
                out.extend(pack_alpha(px.map(|p| p[3])));
            }
            out.extend(pack_colour(&px));
        }
    }
    out
}

fn pack_alpha(a: [u8; 16]) -> [u8; 8] {
    let (hi, lo) = (a.iter().max().unwrap(), a.iter().min().unwrap());
    let (hi, lo) = (*hi as u32, *lo as u32);
    let mut bits = 0u64;
    if hi > lo {
        for (i, v) in a.iter().enumerate() {
            // 0: the highest, 7 steps down to the lowest, which is number 1
            let down = ((hi - *v as u32) * 14 / (hi - lo)).div_ceil(2).min(7) as u64;
            let code = match down {
                0 => 0,
                7 => 1,
                n => n + 1,
            };
            bits |= code << (3 * i);
        }
    }
    let mut out = [0; 8];
    out[0] = hi as u8;
    out[1] = lo as u8;
    out[2..].copy_from_slice(&bits.to_le_bytes()[..6]);
    out
}

fn pack_colour(px: &[[u8; 4]; 16]) -> [u8; 8] {
    // the line through the colours that they are spread along most
    let mean: [f32; 3] =
        std::array::from_fn(|c| px.iter().map(|p| p[c] as f32).sum::<f32>() / 16.0);
    let off = px.map(|p| -> [f32; 3] { std::array::from_fn(|c| p[c] as f32 - mean[c]) });
    let mut spread = [[0.0f32; 3]; 3];
    for o in &off {
        for (a, row) in spread.iter_mut().enumerate() {
            for (b, v) in row.iter_mut().enumerate() {
                *v += o[a] * o[b];
            }
        }
    }
    let most = (0..3).max_by(|a, b| spread[*a][*a].total_cmp(&spread[*b][*b]));
    let mut axis = spread[most.unwrap_or(0)];
    for _ in 0..4 {
        let next: [f32; 3] =
            std::array::from_fn(|c| (0..3).map(|k| spread[c][k] * axis[k]).sum::<f32>());
        let long = next.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        if long < 1e-6 {
            break;
        }
        axis = next.map(|v| v / long);
    }
    let square: f32 = axis.iter().map(|v| v * v).sum();
    let along = off.map(|o| {
        let dot: f32 = o.iter().zip(&axis).map(|(a, b)| a * b).sum();
        if square > 1e-9 {
            dot / square
        } else {
            0.0
        }
    });
    let (lo, hi) = along
        .iter()
        .fold((f32::MAX, f32::MIN), |m, v| (m.0.min(*v), m.1.max(*v)));
    let to565 = |k: f32| -> u16 {
        let of = |c: usize, steps: f32| {
            ((mean[c] + axis[c] * k).clamp(0.0, 255.0) / 255.0 * steps).round() as u16
        };
        (of(0, 31.0) << 11) | (of(1, 63.0) << 5) | of(2, 31.0)
    };
    let (mut a, mut b) = (to565(hi), to565(lo));
    if a < b {
        std::mem::swap(&mut a, &mut b);
    }
    let mut bits = 0u32;
    if a != b {
        let of = |c: u16| -> [i32; 3] {
            let (r, g, b) = ((c >> 11) as i32, (c >> 5 & 63) as i32, (c & 31) as i32);
            [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
        };
        let (ca, cb) = (of(a), of(b));
        let mix =
            |x: i32, y: i32| -> [i32; 3] { std::array::from_fn(|c| (ca[c] * x + cb[c] * y) / 3) };
        let four = [ca, cb, mix(2, 1), mix(1, 2)];
        for (i, p) in px.iter().enumerate() {
            let far =
                |k: &usize| -> i32 { (0..3).map(|c| (p[c] as i32 - four[*k][c]).pow(2)).sum() };
            let best = (0..4).min_by_key(far).unwrap_or(0);
            bits |= (best as u32) << (2 * i);
        }
    }
    let mut out = [0; 8];
    out[..2].copy_from_slice(&a.to_le_bytes());
    out[2..4].copy_from_slice(&b.to_le_bytes());
    out[4..].copy_from_slice(&bits.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats() {
        assert_eq!(half([0x00, 0x3c]), 1.0);
        assert_eq!(half([0x00, 0xc0]), -2.0);
        assert_eq!(half([0x00, 0x00]), 0.0);
    }

    #[test]
    fn the_network_is_whole() {
        let all = weights();
        assert_eq!(all.len(), DEEP + 2);
        assert_eq!(all[0][0].len(), 32 + 36 * 16);
        assert_eq!(all[1][3].len(), 32 + 36 * 16 * 16);
        assert_eq!(all[DEEP + 1].len(), 3);
        let size = include_bytes!("../model/realesr-general-x4v3.f16").len() / 2;
        assert_eq!(
            size,
            64 * 27 + 128 + DEEP * (64 * 64 * 9 + 128) + 48 * 64 * 9 + 48
        );
    }

    #[test]
    fn packed_pictures_stay_the_same() {
        let rgba: Vec<u8> = (0..16 * 16u32)
            // the colours of a block have to be on a line, or some get lost
            .flat_map(|i| {
                [
                    (i % 16 * 9) as u8,
                    (200 - i % 16 * 9) as u8,
                    80,
                    (i / 2) as u8,
                ]
            })
            .collect();
        let t = Texture {
            width: 16,
            height: 16,
            rgba,
            has_alpha: true,
        };
        let mut dds = vec![0u8; 128];
        dds[..4].copy_from_slice(b"DDS ");
        dds[12] = 16;
        dds[16] = 16;
        dds[80] = 4;
        dds[84..88].copy_from_slice(b"DXT5");
        dds.extend(pack(&t));
        let back = oe_assets::decode_texture(&dds, "a.dds").unwrap();
        for (a, b) in back.rgba.iter().zip(&t.rgba) {
            assert!(a.abs_diff(*b) < 16, "{a} {b}");
        }
    }

    #[test]
    fn kept_on_disk() {
        let p = Packed {
            width: 32,
            height: 8,
            alpha: false,
            levels: vec![vec![1; 128], vec![2; 32]],
        };
        let file = std::env::temp_dir().join(format!("oe_sharper_{}", std::process::id()));
        p.write(&file);
        let back = Packed::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!((back.width, back.height, back.alpha), (32, 8, false));
        assert_eq!(back.levels, p.levels);
    }
}
