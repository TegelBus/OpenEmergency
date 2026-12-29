//! Renders a loaded map: sky, terrain with its ground texture, every object,
//! the player's vehicles, sun shadows, water, selection rings and the
//! flashing emergency lights.

use crate::sharper::{Edge, Sharper};
use std::cell::RefCell;
use std::collections::{hash_map::Entry, HashMap, HashSet};
use std::sync::Arc;

use crate::daylight::{falling, Sky};
use eframe::egui_glow::ShaderVersion;
use eframe::glow::{self, HasContext};
use glam::{Mat4, Vec3, Vec4};
use oe_assets::house::Show;
use oe_assets::{decode_dxt1, ModelAsset, Texture, WorldAsset};
use oe_formats::eft::{GroundTexture, TILE_PIXELS};

/// Strategy-game camera looking down at a point on the ground.
#[derive(Clone, Copy, Debug)]
pub struct RtsCamera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl RtsCamera {
    pub const MIN_DISTANCE: f32 = 600.0;
    pub const MAX_DISTANCE: f32 = 14000.0;

    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(cp * cy, cp * sy, sp) * self.distance
    }

    /// The nearest and the farthest that can be seen.
    fn reach(&self) -> (f32, f32) {
        let near = (self.distance * 0.05).max(20.0);
        (near, self.distance * 4.0 + 30000.0)
    }

    pub fn proj(&self, aspect: f32) -> Mat4 {
        let (near, far) = self.reach();
        Mat4::perspective_rh_gl(45f32.to_radians(), aspect.max(0.01), near, far)
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        self.proj(aspect) * Mat4::look_at_rh(self.eye(), self.target, Vec3::Z)
    }

    /// Unit vectors along the ground for "forward" (away from the camera) and "right".
    pub fn ground_axes(&self) -> (Vec3, Vec3) {
        let (sy, cy) = self.yaw.sin_cos();
        let forward = Vec3::new(-cy, -sy, 0.0);
        let right = Vec3::new(-sy, cy, 0.0);
        (forward, right)
    }

    /// Like the original: whatever is in view stays within `b` (min xyz,
    /// max xyz), so nobody sees the edge of the map or what waits behind it.
    pub fn stay_within(&mut self, b: [f32; 6], aspect: f32) {
        loop {
            let (mut lo, mut hi) = (Vec3::ZERO, Vec3::ZERO);
            // the bottom of the screen is covered by the panels
            for (x, y) in [(-1.0, 1.0), (1.0, 1.0), (-1.0, -0.5), (1.0, -0.5)] {
                let (from, dir) = self.ray(x, y, aspect);
                let t = (self.target.z - from.z) / dir.z.min(-0.001);
                let off = from + dir * t - self.target;
                // looking far ahead does not count in full
                let off = off.clamp_length_max(self.distance * 1.2);
                lo = lo.min(off);
                hi = hi.max(off);
            }
            let fits = hi.x - lo.x <= b[3] - b[0] && hi.y - lo.y <= b[4] - b[1];
            if !fits && self.distance > Self::MIN_DISTANCE {
                self.distance = (self.distance * 0.97).max(Self::MIN_DISTANCE);
                continue;
            }
            let keep = |v: f32, from: f32, to: f32| {
                if from <= to {
                    v.clamp(from, to)
                } else {
                    (from + to) * 0.5
                }
            };
            self.target.x = keep(self.target.x, b[0] - lo.x, b[3] - hi.x);
            self.target.y = keep(self.target.y, b[1] - lo.y, b[4] - hi.y);
            return;
        }
    }

    /// World-space ray through a point of the screen given in normalized
    /// device coordinates (-1..1, y up).
    pub fn ray(&self, ndc_x: f32, ndc_y: f32, aspect: f32) -> (Vec3, Vec3) {
        let inv = self.view_proj(aspect).inverse();
        let a = inv.project_point3(Vec3::new(ndc_x, ndc_y, -1.0));
        let b = inv.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));
        (a, (b - a).normalize())
    }
}

/// A model drawn somewhere this frame (vehicles and other moving things).
#[derive(Clone)]
pub struct DynamicModel {
    pub model: Arc<ModelAsset>,
    pub transform: Mat4,
}

/// A skinned model (person, animal) posed this frame: one vertex list per
/// surface of `model`.
#[derive(Clone)]
pub struct SkinnedModel {
    pub model: Arc<ModelAsset>,
    pub surfaces: Vec<Vec<[f32; 8]>>,
    pub transform: Mat4,
}

/// A glowing light (headlights, blue lights).
#[derive(Clone, Copy)]
pub struct Corona {
    pub position: Vec3,
    pub color: [f32; 3],
    pub size: f32,
}

/// Light that a lamp throws on whatever is below it.
#[derive(Clone)]
pub struct Pool {
    /// The first two are the side where the lamp is.
    pub corners: [Vec3; 4],
    pub color: Vec3,
    pub map: Arc<Texture>,
}

/// One particle: a camera-facing textured quad.
#[derive(Clone, Copy)]
pub struct Sprite {
    pub position: Vec3,
    pub size: f32,
    pub rotation: f32,
    pub color: [f32; 4],
}

/// Particles that share a texture and a blend mode.
#[derive(Clone)]
pub struct ParticleBatch {
    pub texture: Arc<oe_assets::Texture>,
    /// Added to the picture (fire, sparks) instead of blended (smoke).
    pub additive: bool,
    pub sprites: Vec<Sprite>,
}

/// A band lying flat: a fire hose, the bar of a road block.
#[derive(Clone)]
pub struct Ribbon {
    pub points: Vec<Vec3>,
    pub width: f32,
    pub color: [f32; 3],
}

/// A flat ring on the ground (selection, destination).
#[derive(Clone, Copy)]
pub struct Ring {
    pub center: Vec3,
    pub radius: f32,
    pub color: [f32; 4],
}

/// Everything that changes from frame to frame.
#[derive(Clone, Default)]
pub struct FrameScene {
    /// The picture of a film, and the file name of the texture it is on.
    pub film: Option<(String, Arc<oe_formats::mpeg::Picture>)>,
    pub dynamic: Vec<DynamicModel>,
    pub skinned: Vec<SkinnedModel>,
    pub coronas: Vec<Corona>,
    pub pools: Vec<Pool>,
    /// Lit windows: colour and corners.
    pub panes: Arc<Vec<(Vec3, Vec<Vec3>)>>,
    /// Sheets that make what is below them lighter.
    pub veils: Arc<Vec<(Vec3, Vec<Vec3>)>>,
    /// The same of traffic lights, which change all the time.
    pub signals: Arc<Vec<(Vec3, Vec<Vec3>)>>,
    /// Pictures for the pools, by file name.
    pub lightmaps: Arc<HashMap<String, Arc<Texture>>>,
    pub sky: Sky,
    pub rings: Vec<Ring>,
    /// Fire hoses and barrier tape.
    pub ribbons: Vec<Ribbon>,
    pub particles: Vec<ParticleBatch>,
    /// Houses shown without their roof.
    pub open_houses: std::collections::HashSet<usize>,
    /// Map instances that were moved or removed.
    pub hidden: Arc<std::collections::HashSet<usize>>,
}

#[derive(Clone, Copy)]
pub struct WorldDrawOptions {
    pub fog: bool,
    pub shadows: bool,
    /// HDR, ambient occlusion, bloom, tone mapping, anti-aliasing.
    pub enhanced: bool,
    /// On top of that: finer and softer shadows, smooth edges.
    pub high: bool,
    /// Textures twice as fine.
    pub sharper: bool,
    /// Make them for the whole map now, while the game waits.
    pub sharpen_all: bool,
}

/// How far finer textures for the whole map are.
#[derive(Clone, Copy, Debug)]
pub struct Progress {
    /// 0 to 1.
    pub share: f32,
    /// About so many seconds more.
    pub left: Option<f32>,
    pub ready: bool,
}

struct Mesh {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    count: i32,
}

struct GpuSurface {
    mesh: Mesh,
    texture: Option<glow::Texture>,
    alpha: bool,
    /// Blended over what is below it.
    thin: bool,
}

/// What of the objects is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Pass {
    Shadow,
    Solid,
    Thin,
}

struct TerrainCell {
    mesh: Mesh,
    texture: Option<glow::Texture>,
    /// Column and row.
    at: (usize, usize),
    /// Is a finer one on its way?
    asked: bool,
}

struct LightMap {
    fbo: glow::Framebuffer,
    light: glow::Texture,
    size: i32,
}

struct ShadowMap {
    fbo: glow::Framebuffer,
    depth: glow::Texture,
    size: i32,
}

pub struct WorldRenderer {
    program: glow::Program,
    terrain: Vec<TerrainCell>,
    terrain_textures: Vec<glow::Texture>,
    models: Vec<Vec<GpuSurface>>,
    looks: HashMap<usize, oe_assets::Look>,
    /// Models that are never still.
    movers: Vec<(usize, Arc<ModelAsset>)>,
    water: Option<Mesh>,
    /// per model: (transform, bounding sphere) of each instance
    instances: Vec<Vec<(Mat4, Vec4, oe_assets::house::Show, usize)>>,
    /// model textures, shared between surfaces and models
    /// Textures of models by file name, for films.
    by_name: HashMap<String, glow::Texture>,
    /// The picture of a film that is on its texture now.
    shown: Option<Arc<oe_formats::mpeg::Picture>>,
    textures: HashMap<usize, glow::Texture>,
    /// GPU copies of dynamic models, keyed by the asset's address (the Arc
    /// is kept so the address stays unique)
    dynamic: HashMap<usize, (Arc<ModelAsset>, Vec<GpuSurface>)>,
    /// per-frame quads (sky, rings, coronas)
    scratch: Option<Mesh>,
    /// keeps particle textures alive while their GPU copy is cached
    particle_textures: Vec<Arc<oe_assets::Texture>>,
    decals: Vec<(Mesh, glow::Texture)>,
    shadow: Option<ShadowMap>,
    /// The size of shadow map that was asked for last.
    shadow_tried: i32,
    /// Seen from above: how much light the lamps give, and up to what height.
    lamplight: Option<LightMap>,
    lamplight_tried: bool,
    /// Lit windows, and the list they were made from.
    panes: [Option<(usize, Option<Mesh>)>; 3],
    post: Option<crate::post::PostFx>,
    post_tried: bool,
    anisotropy: Option<f32>,
    pending: Option<Arc<WorldAsset>>,
    /// Makes finer textures; none where that cannot be done.
    sharper: Option<Sharper>,
    s3tc: bool,
    /// Textures that are still as they came.
    plain: HashMap<glow::Texture, (Arc<Texture>, Edge)>,
    /// What was on the screen the last time.
    seen: RefCell<HashSet<glow::Texture>>,
    /// The map, for the ground.
    world: Option<Arc<WorldAsset>>,
    /// Ground that was asked for.
    finer_ground: HashSet<glow::Texture>,
    /// When the last picture was drawn, about how many seconds from one to the next.
    /// How far the textures of the whole map are, when that was asked.
    pub progress: Option<Progress>,
    speed: f32,
    painted: Option<std::time::Instant>,
    pace: f32,
    /// (test) When everything was fine enough to look at.
    started: Option<std::time::Instant>,
    pub ready: bool,
    pub drawn_last_frame: usize,
}

const VERTEX: &str = r#"
#ifdef NEW_SHADER_INTERFACE
  #define IN in
  #define OUT out
#else
  #define IN attribute
  #define OUT varying
#endif
IN vec3 a_pos;
IN vec3 a_normal;
IN vec2 a_uv;
uniform mat4 u_vp;
uniform mat4 u_model;
OUT vec3 v_normal;
OUT vec2 v_uv;
OUT vec3 v_world;
void main() {
  vec4 w = u_model * vec4(a_pos, 1.0);
  v_world = w.xyz;
  v_normal = mat3(u_model) * a_normal;
  v_uv = a_uv;
  gl_Position = u_vp * w;
}
"#;

const FRAGMENT: &str = r#"
#ifdef NEW_SHADER_INTERFACE
  #define IN in
  out vec4 frag_color;
  #define gl_FragColor frag_color
  #define texture2D texture
#else
  #define IN varying
#endif
IN vec3 v_normal;
IN vec2 v_uv;
IN vec3 v_world;
uniform sampler2D u_tex;
uniform sampler2D u_shadow;
uniform int u_pass;         // 0 = colour, 1 = shadow depth
// 0 = grey, 1 = texture, 2 = water, 3 = corona, 4 = ring, 5 = sky
// (for 3-5 the colour comes in through the normal)
uniform int u_use_tex;
uniform int u_alpha_test;
uniform int u_shadow_on;
uniform float u_spec;
uniform int u_even;         // 1: the same light from all sides, 2: no shadow on it
uniform vec4 u_color;
uniform vec3 u_eye;
uniform vec3 u_sun;
uniform vec3 u_sun_color;
uniform vec3 u_fog_color;
uniform float u_fog_start;
uniform float u_fog_end;
uniform mat4 u_light_vp;
uniform float u_texel;
uniform int u_linear;       // 1: textures are converted to linear light (enhanced)
uniform vec3 u_amb_sky;
uniform vec3 u_amb_ground;
uniform vec3 u_zenith;
uniform float u_glow;
uniform int u_blend;        // 1: decals, the texture's alpha counts
uniform sampler2D u_lamps;  // light of the lamps, seen from above
uniform vec4 u_lamp_area;   // middle, half size, 1 if there are any
uniform float u_curve;      // from screen values to light
uniform float u_time;
uniform float u_wet;        // how wet the streets are
uniform float u_soft;       // soft shadows: what a cm is on the shadow map, or 0
uniform sampler2D u_behind; // how far away what is behind the particles is
uniform vec4 u_lens;        // near, far and the size of the picture; or 0
uniform int u_coverage;     // 1: alpha says how much of the pixel is covered

float hash(vec2 p) {
  vec3 q = fract(vec3(p.xyx) * 0.1031);
  q += dot(q, q.yzx + 33.33);
  return fract((q.x + q.y) * q.z);
}

// smooth noise with its slope: (value, d/dx, d/dy)
vec3 noise(vec2 p) {
  vec2 i = floor(p);
  vec2 f = p - i;
  vec2 u = f * f * (3.0 - 2.0 * f);
  vec2 du = 6.0 * f * (1.0 - f);
  float a = hash(i);
  float b = hash(i + vec2(1.0, 0.0));
  float c = hash(i + vec2(0.0, 1.0));
  float d = hash(i + vec2(1.0, 1.0));
  float k = a - b - c + d;
  return vec3(a + (b - a) * u.x + (c - a) * u.y + k * u.x * u.y,
              du * vec2(b - a + k * u.y, c - a + k * u.x));
}

// how water slopes: layers of waves that drift different ways
vec2 ripples(vec2 p, float far) {
  vec2 s = vec2(0.0);
  float size = 260.0;
  float high = 1.0;
  vec2 way = vec2(0.8, 0.6);
  for (int i = 0; i < 5; i++) {
    // too small to see from here: would only flicker
    float seen = clamp(size * 110.0 / far - 0.4, 0.0, 1.0);
    vec2 q = p + way * u_time * (14.0 + size * 0.15);
    // longer across the wind than along it
    q = vec2(dot(q, way), dot(q, vec2(-way.y, way.x)) * 0.6) / size;
    vec3 n = noise(q);
    s += (way * n.y + vec2(-way.y, way.x) * n.z * 0.6) * high * seen;
    size *= 0.52;
    high *= 0.92;
    way = vec2(way.x * 0.36 - way.y * 0.93, way.x * 0.93 + way.y * 0.36);
  }
  return s;
}

vec3 sky_at(vec3 r) {
  return mix(u_fog_color, u_zenith, pow(clamp(r.z, 0.0, 1.0), 0.55));
}

vec3 lamplight(vec3 w, vec3 n) {
  if (u_lamp_area.w == 0.0) return vec3(0.0);
  vec2 p = (w.xy - u_lamp_area.xy) / u_lamp_area.z;
  vec4 l = texture2D(u_lamps, p * 0.5 + 0.5);
  float edge = 1.0 - smoothstep(0.85, 1.0, max(abs(p.x), abs(p.y)));
  // the lamp hangs at height l.a and shines down
  float below = 1.0 - smoothstep(l.a + 40.0, l.a + 160.0, w.z);
  return l.rgb * edge * below * (0.6 + 0.4 * n.z);
}

vec3 lin(vec3 c) {
  return u_linear == 1 ? pow(c, vec3(2.2)) : c;
}

// soft shadows: sharp where they start, softer further away
float soft_sun(vec3 p, float ndl) {
  float turn = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) * 6.2832;
  float slope = sqrt(1.0 - ndl * ndl) / max(ndl, 0.2);
  float depth = 1.0 / 22000.0; // a cm in depth
  float reach = 55.0;
  float above = 0.0;
  float found = 0.0;
  for (int i = 0; i < 8; i++) {
    float r = sqrt((float(i) + 0.5) / 8.0) * reach;
    float a = float(i) * 2.39996 + turn;
    float d = texture2D(u_shadow, p.xy + vec2(cos(a), sin(a)) * r * u_soft).r;
    if (d < p.z - (5.0 + r * slope) * depth) { above += d; found += 1.0; }
  }
  if (found == 0.0) return 1.0;
  float gap = (p.z - above / found) / depth;
  float wide = clamp(gap * 0.035, 3.0, reach);
  float lit = 0.0;
  for (int i = 0; i < 16; i++) {
    float r = sqrt((float(i) + 0.5) / 16.0) * wide;
    float a = float(i) * 2.39996 + turn;
    float d = texture2D(u_shadow, p.xy + vec2(cos(a), sin(a)) * r * u_soft).r;
    lit += (p.z - (5.0 + r * slope) * depth > d) ? 0.0 : 1.0;
  }
  return lit / 16.0;
}

float sun_visible(vec3 w, float ndl) {
  if (u_shadow_on == 0) return 1.0;
  vec4 lp = u_light_vp * vec4(w, 1.0);
  vec3 p = lp.xyz / lp.w * 0.5 + 0.5;
  if (p.x < 0.0 || p.x > 1.0 || p.y < 0.0 || p.y > 1.0 || p.z > 1.0) return 1.0;
  if (u_soft > 0.0) {
    vec2 q = abs(p.xy - 0.5) * 2.0;
    return mix(soft_sun(p, ndl), 1.0, smoothstep(0.85, 1.0, max(q.x, q.y)));
  }
  float bias = 0.0008 + 0.0025 * (1.0 - ndl);
  float lit = 0.0;
  for (int i = -1; i <= 1; i++) {
    for (int j = -1; j <= 1; j++) {
      float d = texture2D(u_shadow, p.xy + vec2(float(i), float(j)) * u_texel).r;
      lit += (p.z - bias > d) ? 0.0 : 1.0;
    }
  }
  // fade out towards the edge of the shadow map
  vec2 e = abs(p.xy - 0.5) * 2.0;
  float edge = smoothstep(0.85, 1.0, max(e.x, e.y));
  return mix(lit / 9.0, 1.0, edge);
}

void main() {
  if (u_pass == 1) {
    if (u_use_tex == 1 && u_alpha_test == 1 && texture2D(u_tex, v_uv).a < 0.5) discard;
    gl_FragColor = vec4(1.0);
    return;
  }
  if (u_use_tex == 8) {
    // the light of one lamp, drawn from above
    gl_FragColor = vec4(v_normal * pow(texture2D(u_tex, v_uv).rgb, vec3(u_curve)), v_world.z);
    return;
  }
  if (u_use_tex == 9) {
    // a lit window
    float d = distance(v_world, u_eye);
    float f = clamp((d - u_fog_start) / max(u_fog_end - u_fog_start, 1.0), 0.0, 1.0);
    gl_FragColor = vec4(mix(lin(v_normal) * u_glow, u_fog_color, f * f), 1.0);
    return;
  }
  if (u_use_tex == 10) {
    // rain (thin streaks) or snow (round flakes)
    vec2 q = abs(v_uv * 2.0 - 1.0);
    float a = u_color.r > 0.5 ? 1.0 - smoothstep(0.3, 1.0, length(q)) : (1.0 - q.x) * (1.0 - q.y * q.y);
    gl_FragColor = vec4(v_normal, a * u_color.a);
    return;
  }
  if (u_use_tex == 5) {
    float t = clamp(v_uv.x, 0.0, 1.0);
    gl_FragColor = vec4(mix(u_fog_color, u_zenith, pow(t, 0.55)), 1.0);
    return;
  }
  if (u_use_tex == 3) {
    float r = length(v_uv * 2.0 - 1.0);
    float a = exp(-r * r * 6.0) * 0.85 + exp(-r * r * 45.0);
    gl_FragColor = vec4(lin(v_normal) * a * u_glow, 1.0);
    return;
  }
  if (u_use_tex == 6) {
    // particle: the alpha rides in the whole part of u (u = corner + 2 * a255)
    float k = floor(v_uv.x * 0.5);
    vec2 uv = vec2(v_uv.x - 2.0 * k, v_uv.y);
    float a = k / 255.0;
    if (u_lens.x > 0.0) {
      // thinner towards whatever they touch, instead of cut off by it
      float n = u_lens.x;
      float r = u_lens.y;
      float there = texture2D(u_behind, gl_FragCoord.xy / u_lens.zw).r;
      vec2 z = vec2(there, gl_FragCoord.z) * 2.0 - 1.0;
      z = 2.0 * n * r / (vec2(r + n) - z * (r - n));
      a *= clamp((z.x - z.y) / 60.0, 0.0, 1.0);
    }
    vec4 t = texture2D(u_tex, uv);
    vec3 c = lin(v_normal) * lin(t.rgb);
    float d = distance(v_world, u_eye);
    float f = clamp((d - u_fog_start) / max(u_fog_end - u_fog_start, 1.0), 0.0, 1.0);
    if (u_color.r > 0.5) {
      gl_FragColor = vec4(c * t.a * a * u_color.g * (1.0 - f * f), 1.0);
    } else {
      gl_FragColor = vec4(mix(c, u_fog_color, f * f), t.a * a);
    }
    return;
  }
  if (u_use_tex == 7) {
    // a hose lying on the ground: lighter in the middle
    float s = 1.0 - pow(abs(v_uv.x * 2.0 - 1.0), 2.0) * 0.7;
    gl_FragColor = vec4(lin(v_normal) * s, 1.0);
    return;
  }
  if (u_use_tex == 4) {
    float r = length(v_uv * 2.0 - 1.0);
    float a = smoothstep(0.74, 0.82, r) * (1.0 - smoothstep(0.93, 1.0, r));
    gl_FragColor = vec4(lin(v_normal), a * u_color.a);
    return;
  }
  float d = distance(v_world, u_eye);
  float f = clamp((d - u_fog_start) / max(u_fog_end - u_fog_start, 1.0), 0.0, 1.0);
  if (u_use_tex == 2) {
    // water: darker straight down, brighter (sky reflection) at grazing angles
    vec3 view = normalize(u_eye - v_world);
    if (u_linear == 1) {
      vec2 s = ripples(v_world.xy, d);
      vec3 n = normalize(vec3(-s * 0.2, 1.0));
      float sun = sun_visible(v_world, u_sun.z);
      vec3 light = mix(u_amb_ground, u_amb_sky, 0.8) + u_sun_color * max(dot(n, u_sun), 0.0) * (0.35 + 0.65 * sun);
      // the sides of the waves that look at you let more light through
      float side = smoothstep(0.0, 1.0, 0.42 + dot(s, view.xy) * 0.5);
      vec3 c = mix(vec3(0.013, 0.046, 0.056), vec3(0.044, 0.112, 0.114), side) * light;
      vec3 r = reflect(-view, n);
      r.z = abs(r.z);
      float fresnel = 0.05 + 0.95 * pow(1.0 - clamp(dot(n, view), 0.0, 1.0), 5.0);
      c = mix(c, sky_at(r) * (0.6 + 0.4 * sun), fresnel);
      vec3 h = normalize(view + u_sun);
      float wide = pow(max(dot(n, h), 0.0), 180.0);
      c += u_sun_color * wide * sun * 1.6;
      // lamps on the bank
      c += lamplight(v_world, n) * (0.03 + 0.25 * pow(side, 6.0));
      gl_FragColor = vec4(mix(c, u_fog_color, f * f), 0.93 + 0.07 * fresnel);
      return;
    }
    float fresnel = pow(1.0 - clamp(view.z, 0.0, 1.0), 3.0);
    vec3 h = normalize(view + u_sun);
    float glint = pow(max(h.z, 0.0), 120.0) * sun_visible(v_world, 1.0);
    vec3 day = min(u_amb_sky + u_sun_color * u_sun.z, vec3(1.0));
    vec3 w = mix(lin(u_color.rgb) * day, mix(u_fog_color, u_zenith, 0.4), fresnel * 0.7) + u_sun_color * glint * 0.8;
    gl_FragColor = vec4(mix(w, u_fog_color, f * f), mix(u_color.a, 1.0, fresnel * 0.5));
    return;
  }
  vec4 base = u_use_tex == 1 ? texture2D(u_tex, v_uv) : vec4(0.62, 0.62, 0.6, 1.0);
  float cover = 1.0;
  if (u_alpha_test == 1) {
#ifdef NEW_SHADER_INTERFACE
    if (u_coverage == 1) {
      // smooth edges; and leaves far away must not thin out
      vec2 size = vec2(textureSize(u_tex, 0));
      vec2 tx = dFdx(v_uv) * size;
      vec2 ty = dFdy(v_uv) * size;
      float level = max(0.0, 0.5 * log2(max(dot(tx, tx), dot(ty, ty))));
      float a = base.a * (1.0 + min(level, 4.0) * 0.2);
      cover = clamp((a - 0.5) / max(fwidth(a), 0.0001) + 0.5, 0.0, 1.0);
      if (cover < 0.05) discard;
    } else
#endif
    if (base.a < 0.5) discard;
  }
  base.rgb = lin(base.rgb);
  // some models have corners without a direction
  float len = length(v_normal);
  vec3 n = len > 0.0001 ? v_normal / len : vec3(0.0, 0.0, 1.0);
  if (!gl_FrontFacing) n = -n;
  if (u_even > 0) n = vec3(0.0, 0.0, 1.0);
  float ndl = max(dot(n, u_sun), 0.0);
  float sun = u_even == 2 ? 1.0 : sun_visible(v_world, ndl);
  vec3 ambient = mix(u_amb_ground, u_amb_sky, n.z * 0.5 + 0.5);
  vec3 lamps = lamplight(v_world, n);
  float shine = 0.0;
  if (u_wet > 0.0 && u_linear == 1 && n.z > 0.5) {
    // wet: darker, and puddles where it is flat, but not in the grass
    float flat_ = smoothstep(0.9, 0.995, n.z);
    float green = clamp((base.g - max(base.r, base.b)) * 14.0, 0.0, 1.0);
    float low = noise(v_world.xy / 340.0).x * 0.65 + noise(v_world.xy / 95.0).x * 0.35;
    float pool = smoothstep(0.52, 0.66, low + 0.08 * u_wet) * flat_ * (1.0 - green);
    base.rgb *= mix(1.0, mix(0.62, 0.42, pool), u_wet);
    shine = u_wet * (1.0 - green * 0.8) * mix(0.25, 1.0, pool) * flat_;
  }
  vec3 color = base.rgb * (ambient + u_sun_color * ndl * sun + lamps);
  if (shine > 0.0) {
    vec3 view = normalize(u_eye - v_world);
    vec2 s = ripples(v_world.xy * 6.0, d * 6.0);
    vec3 m = normalize(vec3(n.xy - s * 0.02, n.z));
    vec3 r = reflect(-view, m);
    float fresnel = 0.04 + 0.96 * pow(1.0 - clamp(dot(m, view), 0.0, 1.0), 5.0);
    color = mix(color, sky_at(r), clamp(0.12 + fresnel * 2.0, 0.0, 1.0) * shine);
    color += lamps * 0.16 * shine;
  }
  if (u_spec > 0.0) {
    vec3 view = normalize(u_eye - v_world);
    vec3 h = normalize(view + u_sun);
    color += u_sun_color * pow(max(dot(n, h), 0.0), 48.0) * u_spec * sun;
    if (u_linear == 1) {
      // glossy paint: reflect the sky, more at grazing angles
      vec3 r = reflect(-view, n);
      vec3 sky = mix(u_amb_ground * 0.6, mix(u_fog_color, u_zenith, clamp(r.z, 0.0, 1.0)), smoothstep(-0.2, 0.1, r.z));
      float fresnel = 0.04 + 0.96 * pow(1.0 - clamp(dot(n, view), 0.0, 1.0), 5.0);
      color = mix(color, sky, fresnel * u_spec * 1.6);
    }
  }
  gl_FragColor = vec4(mix(color, u_fog_color, f * f), u_blend == 1 ? base.a : cover);
}
"#;

const SUN_COLOR: Vec3 = Vec3::new(0.80, 0.74, 0.62);
const HORIZON: Vec3 = Vec3::new(0.74, 0.81, 0.89);

unsafe fn compile(gl: &glow::Context) -> Result<glow::Program, String> {
    let version = ShaderVersion::get(gl);
    let program = gl.create_program()?;
    let header = format!(
        "{}\n{}\n",
        version.version_declaration(),
        if version.is_new_shader_interface() {
            "#define NEW_SHADER_INTERFACE"
        } else {
            ""
        }
    );
    let mut shaders = Vec::new();
    for (kind, src) in [
        (glow::VERTEX_SHADER, VERTEX),
        (glow::FRAGMENT_SHADER, FRAGMENT),
    ] {
        let precision = if kind == glow::FRAGMENT_SHADER && version.is_embedded() {
            "precision highp float;\n"
        } else {
            ""
        };
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, &format!("{header}{precision}{src}"));
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            return Err(gl.get_shader_info_log(shader));
        }
        gl.attach_shader(program, shader);
        shaders.push(shader);
    }
    gl.bind_attrib_location(program, 0, "a_pos");
    gl.bind_attrib_location(program, 1, "a_normal");
    gl.bind_attrib_location(program, 2, "a_uv");
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
        return Err(gl.get_program_info_log(program));
    }
    for s in shaders {
        gl.detach_shader(program, s);
        gl.delete_shader(s);
    }
    Ok(program)
}

fn as_bytes<T>(data: &[T]) -> &[u8] {
    // SAFETY: only used with plain f32/u32 arrays.
    unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data)) }
}

unsafe fn upload_mesh(gl: &glow::Context, vertices: &[[f32; 8]], indices: &[u32]) -> Option<Mesh> {
    let vao = gl.create_vertex_array().ok()?;
    let vbo = gl.create_buffer().ok()?;
    let ebo = gl.create_buffer().ok()?;
    let stride = 32;
    gl.bind_vertex_array(Some(vao));
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
    gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, as_bytes(vertices), glow::STATIC_DRAW);
    gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
    gl.buffer_data_u8_slice(
        glow::ELEMENT_ARRAY_BUFFER,
        as_bytes(indices),
        glow::STATIC_DRAW,
    );
    gl.enable_vertex_attrib_array(0);
    gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
    gl.enable_vertex_attrib_array(1);
    gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 12);
    gl.enable_vertex_attrib_array(2);
    gl.vertex_attrib_pointer_f32(2, 2, glow::FLOAT, false, stride, 24);
    gl.bind_vertex_array(None);
    Some(Mesh {
        vao,
        vbo,
        ebo,
        count: indices.len() as i32,
    })
}

/// Replace the contents of a scratch mesh (or create it).
unsafe fn update_mesh(
    gl: &glow::Context,
    mesh: &mut Option<Mesh>,
    vertices: &[[f32; 8]],
    indices: &[u32],
) -> Option<i32> {
    if mesh.is_none() {
        *mesh = upload_mesh(gl, vertices, indices);
        return mesh.as_ref().map(|m| m.count);
    }
    let m = mesh.as_mut()?;
    gl.bind_vertex_array(Some(m.vao));
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(m.vbo));
    gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, as_bytes(vertices), glow::STREAM_DRAW);
    gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(m.ebo));
    gl.buffer_data_u8_slice(
        glow::ELEMENT_ARRAY_BUFFER,
        as_bytes(indices),
        glow::STREAM_DRAW,
    );
    m.count = indices.len() as i32;
    Some(m.count)
}

unsafe fn delete_mesh(gl: &glow::Context, m: &Mesh) {
    gl.delete_vertex_array(m.vao);
    gl.delete_buffer(m.vbo);
    gl.delete_buffer(m.ebo);
}

unsafe fn set_sampling(gl: &glow::Context, mipmaps: bool, wrap: u32, anisotropy: Option<f32>) {
    let min = if mipmaps {
        glow::LINEAR_MIPMAP_LINEAR
    } else {
        glow::LINEAR
    };
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, min as i32);
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, wrap as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, wrap as i32);
    if let (true, Some(a)) = (mipmaps, anisotropy) {
        gl.tex_parameter_f32(glow::TEXTURE_2D, glow::TEXTURE_MAX_ANISOTROPY_EXT, a);
    }
}

unsafe fn upload_rgba(
    gl: &glow::Context,
    tex: &Texture,
    wrap: u32,
    anisotropy: Option<f32>,
) -> Option<glow::Texture> {
    let t = gl.create_texture().ok()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(t));
    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA8 as i32,
        tex.width as i32,
        tex.height as i32,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        glow::PixelUnpackData::Slice(Some(&tex.rgba)),
    );
    gl.generate_mipmap(glow::TEXTURE_2D);
    set_sampling(gl, true, wrap, anisotropy);
    Some(t)
}

/// Ground tiles are DXT1. Upload them compressed, with their mip levels,
/// when the driver supports S3TC (practically every desktop GPU),
/// otherwise decode them.
unsafe fn upload_ground_tile(
    gl: &glow::Context,
    world: &WorldAsset,
    ground: &GroundTexture,
    tile: usize,
    s3tc: bool,
    anisotropy: Option<f32>,
) -> Option<glow::Texture> {
    let size = TILE_PIXELS as i32;
    if s3tc {
        let t = gl.create_texture().ok()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(t));
        let single = [ground.tile(tile).to_vec()];
        let levels: &[Vec<u8>] = world.ground_mips.get(&tile).map_or(&single[..], |l| &l[..]);
        for (i, data) in levels.iter().enumerate() {
            let s = (size >> i).max(4);
            gl.compressed_tex_image_2d(
                glow::TEXTURE_2D,
                i as i32,
                glow::COMPRESSED_RGB_S3TC_DXT1_EXT as i32,
                s,
                s,
                0,
                data.len() as i32,
                data,
            );
        }
        if gl.get_error() == glow::NO_ERROR {
            let mips = levels.len() > 1;
            if mips {
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MAX_LEVEL,
                    levels.len() as i32 - 1,
                );
            }
            set_sampling(gl, mips, glow::CLAMP_TO_EDGE, anisotropy);
            return Some(t);
        }
        gl.delete_texture(t);
    }
    let decoded = decode_dxt1(ground.tile(tile), size as u32, size as u32).ok()?;
    upload_rgba(gl, &decoded, glow::CLAMP_TO_EDGE, anisotropy)
}

/// The ground of a cell with a bit of the cells around it, so that finer
/// ones still fit together.
fn ground_with_edge(world: &WorldAsset, at: (usize, usize)) -> Option<Texture> {
    let ground = world.ground.as_ref()?;
    let (size, m) = (TILE_PIXELS as isize, crate::sharper::MARGIN as isize);
    let mut near: Vec<Option<Texture>> = Vec::new();
    for dy in -1..=1 {
        for dx in -1..=1 {
            let spot = |n: usize, d: isize| n.checked_add_signed(d).filter(|n| *n < ground.cells);
            near.push(spot(at.0, dx).zip(spot(at.1, dy)).and_then(|(col, row)| {
                let tile = ground.tile(ground.tile_at(col, row)?);
                decode_dxt1(tile, size as u32, size as u32).ok()
            }));
        }
    }
    let middle = near[4].as_ref()?;
    let wide = size + 2 * m;
    let mut rgba = Vec::with_capacity((wide * wide * 4) as usize);
    for y in -m..size + m {
        for x in -m..size + m {
            let (dx, dy) = (x.div_euclid(size), y.div_euclid(size));
            let (t, x, y) = match &near[((dy + 1) * 3 + dx + 1) as usize] {
                Some(t) => (t, x.rem_euclid(size), y.rem_euclid(size)),
                None => (middle, x.clamp(0, size - 1), y.clamp(0, size - 1)),
            };
            let i = ((y * size + x) * 4) as usize;
            rgba.extend_from_slice(&t.rgba[i..i + 4]);
        }
    }
    Some(Texture {
        width: wide as u32,
        height: wide as u32,
        rgba,
        has_alpha: false,
    })
}

/// Terrain mesh for one cell of the ground texture.
fn terrain_cell_mesh(world: &WorldAsset, col: usize, row: usize) -> (Vec<[f32; 8]>, Vec<u32>) {
    let map = &world.map;
    let per_cell = (map.width - 1) / map.cells(); // 32 height samples per cell
    let n = per_cell + 1;
    let mut vertices = Vec::with_capacity(n * n);
    let step = 2.0 * map.half_size() / (map.width - 1) as f32;
    for j in 0..n {
        for i in 0..n {
            let (gc, gr) = (col * per_cell + i, row * per_cell + j);
            let [x, y] = map.grid_xy(gc, gr);
            let z = map.grid_height(gc, gr);
            let h =
                |c: usize, r: usize| map.grid_height(c.min(map.width - 1), r.min(map.height - 1));
            let dzdx = (h(gc + 1, gr) - h(gc.saturating_sub(1), gr)) / (2.0 * step);
            let dzdy = (h(gc, gr.saturating_sub(1)) - h(gc, gr + 1)) / (2.0 * step);
            let nrm = Vec3::new(-dzdx, -dzdy, 1.0).normalize();
            vertices.push([
                x,
                y,
                z,
                nrm.x,
                nrm.y,
                nrm.z,
                i as f32 / per_cell as f32,
                j as f32 / per_cell as f32,
            ]);
        }
    }
    let mut indices = Vec::with_capacity(per_cell * per_cell * 6);
    for j in 0..per_cell {
        for i in 0..per_cell {
            let a = (j * n + i) as u32;
            let b = a + 1;
            let c = a + n as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    (vertices, indices)
}

fn frustum_planes(vp: &Mat4) -> [Vec4; 6] {
    let r = [vp.row(0), vp.row(1), vp.row(2), vp.row(3)];
    let mut planes = [
        r[3] + r[0],
        r[3] - r[0],
        r[3] + r[1],
        r[3] - r[1],
        r[3] + r[2],
        r[3] - r[2],
    ];
    for p in &mut planes {
        let len = p.truncate().length().max(1e-6);
        *p /= len;
    }
    planes
}

fn sphere_visible(planes: &[Vec4; 6], s: Vec4) -> bool {
    planes
        .iter()
        .all(|p| p.truncate().dot(s.truncate()) + p.w >= -s.w)
}

fn quad(
    out: &mut (Vec<[f32; 8]>, Vec<u32>),
    corners: [Vec3; 4],
    color: [f32; 3],
    uvs: [[f32; 2]; 4],
) {
    let base = out.0.len() as u32;
    for (c, uv) in corners.iter().zip(uvs) {
        out.0
            .push([c.x, c.y, c.z, color[0], color[1], color[2], uv[0], uv[1]]);
    }
    out.1
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// How screen values of light turn into light in the enhanced look; the
/// real 2.2 makes the game's nights too dark to play in.
const LIGHT_CURVE: f32 = 1.5;

#[derive(Clone, Copy, PartialEq)]
enum Fall {
    Rain,
    Hail,
    Snow,
}

/// Streaks of rain, stones of hail or flakes of snow around the middle of
/// the view.
fn precipitation(
    out: &mut (Vec<[f32; 8]>, Vec<u32>),
    camera: &RtsCamera,
    sky: &Sky,
    fall: Fall,
    light: Vec3,
) {
    let snow = fall == Fall::Snow;
    let amount = match fall {
        Fall::Rain => sky.rain,
        Fall::Hail => sky.hail,
        Fall::Snow => sky.snow,
    };
    if amount <= 0.0 {
        return;
    }
    let eye = camera.eye();
    let size = (camera.distance * 1.3).clamp(1200.0, 6000.0);
    let middle = eye.lerp(camera.target, 0.5);
    let wind = Vec3::new(0.8, 0.6, 0.0) * sky.storm;
    let velocity = match snow {
        true => wind * 500.0 - Vec3::Z * 130.0,
        false => wind * 1300.0 - Vec3::Z * 2600.0,
    };
    let most = if snow { 5000 } else { 4000 };
    let color = light.to_array();
    for (i, mut p) in falling(amount, most, middle, size, velocity, sky.time) {
        let to_eye = eye - p;
        let far = to_eye.length().max(1.0);
        if far < 120.0 {
            continue;
        }
        // about as wide on the screen at any distance
        let wide = match fall {
            Fall::Rain => 0.0009,
            Fall::Hail => 0.0017,
            Fall::Snow => 0.0022,
        };
        let width = far * wide + 0.3;
        let along = if snow {
            let turn = sky.time * 1.3 + i as f32;
            p += Vec3::new(turn.sin(), turn.cos(), 0.0) * 25.0;
            camera.ground_axes().1.cross(to_eye).normalize_or_zero() * width
        } else if fall == Fall::Hail {
            // stones, a little drawn out by their speed
            velocity.normalize() * width * 1.8
        } else {
            velocity * 0.012 * (far / 1500.0).max(0.6)
        };
        let across = along.cross(to_eye).normalize_or_zero() * width;
        let corners = [
            p - across - along,
            p + across - along,
            p + across + along,
            p - across + along,
        ];
        quad(out, corners, color, UV_QUAD);
    }
}

/// An off-screen picture that can hold bright light and heights.
unsafe fn create_light_map(gl: &glow::Context, size: i32) -> Option<LightMap> {
    let light = gl.create_texture().ok()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(light));
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA16F as i32,
        size,
        size,
        0,
        glow::RGBA,
        glow::HALF_FLOAT,
        glow::PixelUnpackData::Slice(None),
    );
    for (p, v) in [
        (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
    ] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
    }
    let previous = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);
    let fbo = gl.create_framebuffer().ok()?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(
        glow::FRAMEBUFFER,
        glow::COLOR_ATTACHMENT0,
        glow::TEXTURE_2D,
        Some(light),
        0,
    );
    let ok = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
    gl.bind_framebuffer(glow::FRAMEBUFFER, previous);
    if !ok {
        gl.delete_framebuffer(fbo);
        gl.delete_texture(light);
        return None;
    }
    Some(LightMap { fbo, light, size })
}

const UV_QUAD: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

unsafe fn create_shadow_map(gl: &glow::Context, size: i32) -> Option<ShadowMap> {
    let depth = gl.create_texture().ok()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(depth));
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::DEPTH_COMPONENT24 as i32,
        size,
        size,
        0,
        glow::DEPTH_COMPONENT,
        glow::UNSIGNED_INT,
        glow::PixelUnpackData::Slice(None),
    );
    for (p, v) in [
        (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
        (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
    ] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
    }
    let previous = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);
    let fbo = gl.create_framebuffer().ok()?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(
        glow::FRAMEBUFFER,
        glow::DEPTH_ATTACHMENT,
        glow::TEXTURE_2D,
        Some(depth),
        0,
    );
    gl.draw_buffers(&[glow::NONE]);
    gl.read_buffer(glow::NONE);
    let ok = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
    gl.bind_framebuffer(glow::FRAMEBUFFER, previous);
    gl.bind_texture(glow::TEXTURE_2D, None);
    if ok && gl.get_error() == glow::NO_ERROR {
        Some(ShadowMap { fbo, depth, size })
    } else {
        gl.delete_framebuffer(fbo);
        gl.delete_texture(depth);
        None
    }
}

impl WorldRenderer {
    pub fn new(gl: &glow::Context) -> Result<WorldRenderer, String> {
        let anisotropy = unsafe {
            gl.supported_extensions()
                .iter()
                .any(|e| e.contains("texture_filter_anisotropic"))
                .then(|| {
                    gl.get_parameter_f32(glow::MAX_TEXTURE_MAX_ANISOTROPY_EXT)
                        .min(8.0)
                })
                .filter(|a| *a > 1.0)
        };
        Ok(WorldRenderer {
            program: unsafe { compile(gl)? },
            terrain: Vec::new(),
            terrain_textures: Vec::new(),
            models: Vec::new(),
            looks: HashMap::new(),
            movers: Vec::new(),
            water: None,
            instances: Vec::new(),
            textures: HashMap::new(),
            by_name: HashMap::new(),
            shown: None,
            dynamic: HashMap::new(),
            scratch: None,
            particle_textures: Vec::new(),
            decals: Vec::new(),
            shadow: None,
            shadow_tried: 0,
            lamplight: None,
            lamplight_tried: false,
            panes: [None, None, None],
            post: None,
            post_tried: false,
            anisotropy,
            pending: None,
            sharper: None,
            s3tc: gl
                .supported_extensions()
                .iter()
                .any(|e| e.contains("texture_compression_s3tc")),
            plain: HashMap::new(),
            seen: RefCell::default(),
            world: None,
            finer_ground: HashSet::new(),
            progress: None,
            speed: 0.0,
            painted: None,
            pace: 0.0,
            started: None,
            ready: false,
            drawn_last_frame: 0,
        })
    }

    pub fn set_world(&mut self, world: Arc<WorldAsset>) {
        self.ready = false;
        self.pending = Some(world);
    }

    unsafe fn clear(&mut self, gl: &glow::Context) {
        for c in self.terrain.drain(..) {
            delete_mesh(gl, &c.mesh);
        }
        for t in self.terrain_textures.drain(..) {
            gl.delete_texture(t);
        }
        for m in self.models.drain(..) {
            for s in m {
                delete_mesh(gl, &s.mesh);
            }
        }
        for (_, (_, surfaces)) in self.dynamic.drain() {
            for s in surfaces {
                delete_mesh(gl, &s.mesh);
            }
        }
        self.particle_textures.clear();
        for (m, _) in self.decals.drain(..) {
            delete_mesh(gl, &m);
        }
        self.by_name.clear();
        self.plain.clear();
        self.finer_ground.clear();
        self.seen.borrow_mut().clear();
        if let Some(s) = &mut self.sharper {
            s.forget();
        }
        for (_, t) in self.textures.drain() {
            gl.delete_texture(t);
        }
        self.instances.clear();
        if let Some(w) = self.water.take() {
            delete_mesh(gl, &w);
        }
    }

    unsafe fn upload(&mut self, gl: &glow::Context, world: &WorldAsset) {
        self.clear(gl);
        let s3tc = self.s3tc;

        // Terrain: every grid cell that overlaps the map border.
        let b = world.map.shown();
        let mut tile_textures: HashMap<usize, glow::Texture> = HashMap::new();
        for row in 0..world.map.cells() {
            for col in 0..world.map.cells() {
                let cb = world.map.cell_bounds(col, row);
                if cb[2] < b[0] || cb[0] > b[2] || cb[3] < b[1] || cb[1] > b[3] {
                    continue;
                }
                let (v, i) = terrain_cell_mesh(world, col, row);
                let Some(mesh) = upload_mesh(gl, &v, &i) else {
                    continue;
                };
                let texture = world.ground.as_ref().and_then(|g| {
                    let tile = g.tile_at(col, row)?;
                    if let Some(t) = tile_textures.get(&tile) {
                        return Some(*t);
                    }
                    let t = upload_ground_tile(gl, world, g, tile, s3tc, self.anisotropy)?;
                    tile_textures.insert(tile, t);
                    Some(t)
                });
                self.terrain.push(TerrainCell {
                    mesh,
                    texture,
                    at: (col, row),
                    asked: false,
                });
            }
        }
        self.terrain_textures = tile_textures.into_values().collect();

        self.movers.clear();
        for (n, asset) in world.models.iter().enumerate() {
            let surfaces = self.upload_model(gl, asset);
            self.models.push(surfaces);
            if asset.always.is_some() {
                self.movers.push((n, asset.clone()));
            }
        }
        for d in &world.decals {
            let key = Arc::as_ptr(&d.texture) as usize;
            let texture = match self.textures.get(&key) {
                Some(t) => Some(*t),
                None => upload_rgba(gl, &d.texture, glow::CLAMP_TO_EDGE, self.anisotropy),
            };
            if let (Some(t), Some(m)) = (texture, upload_mesh(gl, &d.vertices, &d.indices)) {
                if self.textures.insert(key, t).is_none() {
                    self.plain.insert(t, (d.texture.clone(), Edge::Clamp));
                }
                self.decals.push((m, t));
            }
        }
        if !world.water.1.is_empty() {
            self.water = upload_mesh(gl, &world.water.0, &world.water.1);
        }
        self.looks = world.looks.clone();
        self.instances = vec![Vec::new(); world.models.len()];
        for (i, inst) in world.instances.iter().enumerate() {
            self.instances[inst.model].push((
                Mat4::from_cols_array(&inst.transform),
                Vec4::from(inst.sphere),
                inst.show,
                i,
            ));
        }
    }

    unsafe fn upload_model(&mut self, gl: &glow::Context, asset: &ModelAsset) -> Vec<GpuSurface> {
        let mut out = Vec::new();
        for s in &asset.surfaces {
            let Some(mesh) = upload_mesh(gl, &s.vertices, &s.indices) else {
                continue;
            };
            let texture = s.texture.as_ref().and_then(|t| {
                let key = Arc::as_ptr(t) as usize;
                let name = s.texture_name.rsplit(['/', '\\']).next();
                let name = name.unwrap_or_default().to_lowercase();
                if let Some(gt) = self.textures.get(&key) {
                    return Some(*gt);
                }
                let gt = upload_rgba(gl, t, glow::REPEAT, self.anisotropy)?;
                self.textures.insert(key, gt);
                self.plain.insert(gt, (t.clone(), Edge::Wrap));
                self.by_name.insert(name, gt);
                Some(gt)
            });
            out.push(GpuSurface {
                mesh,
                texture,
                alpha: s.has_holes(),
                thin: s.is_thin(),
            });
        }
        out
    }

    /// Put the picture of a film on its texture.
    unsafe fn show_picture(&mut self, gl: &glow::Context, scene: &FrameScene) {
        let Some((name, p)) = &scene.film else { return };
        let Some(texture) = self.by_name.get(name) else {
            return;
        };
        if self.shown.as_ref().is_some_and(|s| Arc::ptr_eq(s, p)) {
            return;
        }
        gl.bind_texture(glow::TEXTURE_2D, Some(*texture));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            p.width as i32,
            p.height as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(&p.rgba)),
        );
        gl.generate_mipmap(glow::TEXTURE_2D);
        self.shown = Some(p.clone());
    }

    unsafe fn ensure_dynamic(&mut self, gl: &glow::Context, scene: &FrameScene) {
        let models = scene
            .dynamic
            .iter()
            .map(|d| &d.model)
            .chain(scene.skinned.iter().map(|d| &d.model));
        for model in models {
            let key = Arc::as_ptr(model) as usize;
            if !self.dynamic.contains_key(&key) {
                let surfaces = self.upload_model(gl, model);
                self.dynamic.insert(key, (model.clone(), surfaces));
            }
        }
    }

    /// Flags and trees in the wind, fans, radars, neon signs: those of one
    /// kind move together, so each kind is posed once.
    unsafe fn stir(&self, gl: &glow::Context, planes: &[Vec4; 6], scene: &FrameScene) {
        for (n, asset) in &self.movers {
            let Some(name) = asset.always.as_deref() else {
                continue;
            };
            let seen = |i: &(Mat4, Vec4, Show, usize)| {
                !scene.hidden.contains(&i.3) && sphere_visible(planes, i.1)
            };
            if !self.instances[*n].iter().any(seen) {
                continue;
            }
            let speed = asset.way(name).1;
            // these always go round, whatever the list says
            let Some(posed) = asset.posed(name, scene.sky.time * speed * 1000.0, true) else {
                continue;
            };
            for (s, vertices) in self.models[*n].iter().zip(&posed) {
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(s.mesh.vbo));
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, as_bytes(vertices), glow::DYNAMIC_DRAW);
            }
        }
    }

    /// Draw every object (static and dynamic) inside the frustum `planes`.
    unsafe fn draw_objects(
        &self,
        gl: &glow::Context,
        planes: &[Vec4; 6],
        scene: &FrameScene,
        pass: Pass,
    ) -> usize {
        let shadow_pass = pass == Pass::Shadow;
        let wanted = |s: &&GpuSurface| s.thin == (pass == Pass::Thin);
        let loc = |name: &str| gl.get_uniform_location(self.program, name);
        let u_even = loc("u_even");
        let (u_model, u_use_tex, u_alpha, u_spec) = (
            loc("u_model"),
            loc("u_use_tex"),
            loc("u_alpha_test"),
            loc("u_spec"),
        );
        let bind = |s: &GpuSurface| {
            gl.uniform_1_i32(u_use_tex.as_ref(), s.texture.is_some() as i32);
            gl.uniform_1_i32(
                u_alpha.as_ref(),
                (s.texture.is_some() && s.alpha && !s.thin) as i32,
            );
            gl.bind_texture(glow::TEXTURE_2D, s.texture);
            gl.bind_vertex_array(Some(s.mesh.vao));
            if let Some(t) = s.texture.filter(|_| !shadow_pass) {
                self.seen.borrow_mut().insert(t);
            }
        };
        let mut drawn = 0;
        gl.uniform_1_f32(u_spec.as_ref(), 0.0);
        for (n, (surfaces, instances)) in self.models.iter().zip(&self.instances).enumerate() {
            if !surfaces.iter().any(|s| wanted(&s)) {
                continue;
            }
            let look = self.looks.get(&n).copied().unwrap_or_default();
            if shadow_pass && !look.casts_shadow {
                continue;
            }
            let visible: Vec<&Mat4> = instances
                .iter()
                .filter(|(_, s, show, i)| {
                    let shown = match show {
                        Show::Always => true,
                        Show::Closed(h) => !scene.open_houses.contains(h),
                        Show::Open(h) => scene.open_houses.contains(h),
                    };
                    shown && !scene.hidden.contains(i) && sphere_visible(planes, *s)
                })
                .map(|(m, ..)| m)
                .collect();
            if visible.is_empty() {
                continue;
            }
            drawn += visible.len();
            let even = match (look.even, look.gets_shadow) {
                (false, _) => 0,
                (true, true) => 1,
                (true, false) => 2,
            };
            gl.uniform_1_i32(u_even.as_ref(), even);
            for s in surfaces.iter().filter(wanted) {
                if shadow_pass && s.alpha && s.texture.is_none() {
                    continue;
                }
                bind(s);
                for m in &visible {
                    gl.uniform_matrix_4_f32_slice(u_model.as_ref(), false, &m.to_cols_array());
                    gl.draw_elements(glow::TRIANGLES, s.mesh.count, glow::UNSIGNED_INT, 0);
                }
            }
        }
        gl.uniform_1_i32(u_even.as_ref(), 0);
        gl.uniform_1_f32(u_spec.as_ref(), 0.35);
        for d in &scene.dynamic {
            let c = d.transform.transform_point3(Vec3::from(d.model.center()));
            let r = d.model.radius() * d.transform.x_axis.truncate().length();
            if !sphere_visible(planes, c.extend(r)) {
                continue;
            }
            let Some((_, surfaces)) = self.dynamic.get(&(Arc::as_ptr(&d.model) as usize)) else {
                continue;
            };
            drawn += 1;
            gl.uniform_matrix_4_f32_slice(u_model.as_ref(), false, &d.transform.to_cols_array());
            for s in surfaces.iter().filter(wanted) {
                bind(s);
                gl.draw_elements(glow::TRIANGLES, s.mesh.count, glow::UNSIGNED_INT, 0);
            }
        }
        gl.uniform_1_f32(u_spec.as_ref(), 0.0);
        for d in scene.skinned.iter().filter(|_| pass != Pass::Thin) {
            let c = d.transform.transform_point3(Vec3::from(d.model.center()));
            if !sphere_visible(planes, c.extend(d.model.radius())) {
                continue;
            }
            let Some((_, surfaces)) = self.dynamic.get(&(Arc::as_ptr(&d.model) as usize)) else {
                continue;
            };
            drawn += 1;
            gl.uniform_matrix_4_f32_slice(u_model.as_ref(), false, &d.transform.to_cols_array());
            for (s, verts) in surfaces.iter().zip(&d.surfaces) {
                bind(s);
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(s.mesh.vbo));
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, as_bytes(verts), glow::STREAM_DRAW);
                gl.draw_elements(glow::TRIANGLES, s.mesh.count, glow::UNSIGNED_INT, 0);
            }
        }
        drawn
    }

    fn light_view_proj(camera: &RtsCamera, sun: Vec3, size: i32) -> (Mat4, f32) {
        let half = (camera.distance * 1.15).clamp(1500.0, 9000.0);
        let view = Mat4::look_at_rh(camera.target + sun * 30000.0, camera.target, Vec3::Z);
        // snap to whole shadow-map texels so shadows don't shimmer while
        // the camera moves
        let texel = 2.0 * half / size as f32;
        let o = view.transform_point3(camera.target);
        let snap = Vec3::new(
            (o.x / texel).round() * texel - o.x,
            (o.y / texel).round() * texel - o.y,
            0.0,
        );
        let view = Mat4::from_translation(snap) * view;
        let proj = Mat4::orthographic_rh_gl(-half, half, -half, half, 20000.0, 42000.0);
        (proj * view, half)
    }

    /// Draw the light of all lamps from above into a picture of its own.
    /// Returns half its size in the world, or None without lamps.
    unsafe fn draw_lamplight(
        &mut self,
        gl: &glow::Context,
        camera: &RtsCamera,
        scene: &FrameScene,
        enhanced: bool,
    ) -> Option<f32> {
        gl.uniform_1_i32(gl.get_uniform_location(self.program, "u_lamps").as_ref(), 2);
        let half = (camera.distance * 1.8).clamp(2500.0, 14000.0);
        let near: Vec<&Pool> = scene
            .pools
            .iter()
            .filter(|p| {
                let c = (p.corners[0] + p.corners[2]) * 0.5 - camera.target;
                c.x.abs().max(c.y.abs()) < half + 600.0
            })
            .collect();
        if near.is_empty() {
            return None;
        }
        if !self.lamplight_tried {
            self.lamplight_tried = true;
            self.lamplight = create_light_map(gl, 1536);
        }
        let (fbo, light, size) = self.lamplight.as_ref().map(|l| (l.fbo, l.light, l.size))?;
        let mut maps: Vec<&Arc<Texture>> = Vec::new();
        for p in &near {
            if !maps.iter().any(|m| Arc::ptr_eq(m, &p.map)) {
                maps.push(&p.map);
            }
        }
        for m in &maps {
            let key = Arc::as_ptr(m) as usize;
            if let Entry::Vacant(e) = self.textures.entry(key) {
                if let Some(t) = upload_rgba(gl, m, glow::CLAMP_TO_EDGE, None) {
                    e.insert(t);
                    self.particle_textures.push((*m).clone());
                }
            }
        }

        let screen = crate::post::Screen::capture(gl);
        gl.active_texture(glow::TEXTURE2);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.disable(glow::SCISSOR_TEST);
        gl.disable(glow::DEPTH_TEST);
        gl.viewport(0, 0, size, size);
        gl.clear_color(0.0, 0.0, 0.0, -30000.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        gl.enable(glow::BLEND);
        gl.blend_func(glow::ONE, glow::ONE);
        gl.blend_equation_separate(glow::FUNC_ADD, glow::MAX);

        let loc = |name: &str| gl.get_uniform_location(self.program, name);
        let c = camera.target;
        let vp = Mat4::from_cols(
            Vec4::new(1.0 / half, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 1.0 / half, 0.0, 0.0),
            Vec4::ZERO,
            Vec4::new(-c.x / half, -c.y / half, 0.0, 1.0),
        );
        gl.uniform_matrix_4_f32_slice(loc("u_vp").as_ref(), false, &vp.to_cols_array());
        let id = Mat4::IDENTITY.to_cols_array();
        gl.uniform_matrix_4_f32_slice(loc("u_model").as_ref(), false, &id);
        gl.uniform_1_i32(loc("u_pass").as_ref(), 0);
        gl.uniform_1_i32(loc("u_use_tex").as_ref(), 8);
        let curve = if enhanced { LIGHT_CURVE } else { 1.0 };
        gl.uniform_1_f32(loc("u_curve").as_ref(), curve);
        // by day one hardly sees them; at night they must stand out
        let strength = if scene.sky.lamps_on { 2.4 } else { 0.35 };
        for m in maps {
            let mut q = (Vec::new(), Vec::new());
            for p in near.iter().filter(|p| Arc::ptr_eq(&p.map, m)) {
                // the pictures have the lamp at the right or at the top
                let light = (p.color * 255.0 / 179.0).powf(curve) * strength;
                let uvs = [[1.0, 0.0], [0.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
                quad(&mut q, p.corners, light.to_array(), uvs);
            }
            let tex = self.textures.get(&(Arc::as_ptr(m) as usize)).copied();
            gl.bind_texture(glow::TEXTURE_2D, tex);
            if let Some(count) = update_mesh(gl, &mut self.scratch, &q.0, &q.1) {
                gl.bind_vertex_array(self.scratch.as_ref().map(|m| m.vao));
                gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, 0);
            }
        }
        gl.blend_equation(glow::FUNC_ADD);
        gl.disable(glow::BLEND);
        gl.enable(glow::DEPTH_TEST);
        screen.restore(gl);
        gl.active_texture(glow::TEXTURE2);
        gl.bind_texture(glow::TEXTURE_2D, Some(light));
        gl.active_texture(glow::TEXTURE0);
        Some(half)
    }

    unsafe fn draw_panes(
        &mut self,
        gl: &glow::Context,
        kind: usize,
        panes: &Arc<Vec<(Vec3, Vec<Vec3>)>>,
        glow: f32,
    ) {
        let key = Arc::as_ptr(panes) as usize;
        if self.panes[kind].as_ref().is_none_or(|p| p.0 != key) {
            if let Some((_, Some(m))) = self.panes[kind].take() {
                delete_mesh(gl, &m);
            }
            let mut q: (Vec<[f32; 8]>, Vec<u32>) = Default::default();
            for (c, points) in panes.iter() {
                let base = q.0.len() as u32;
                q.0.extend(
                    points
                        .iter()
                        .map(|p| [p.x, p.y, p.z, c.x, c.y, c.z, 0.0, 0.0]),
                );
                let n = points.len() as u32;
                q.1.extend((2..n).flat_map(|i| [base, base + i - 1, base + i]));
            }
            let mesh = match q.1.is_empty() {
                true => None,
                false => upload_mesh(gl, &q.0, &q.1),
            };
            self.panes[kind] = Some((key, mesh));
        }
        let Some((_, Some(m))) = &self.panes[kind] else {
            return;
        };
        let loc = |name: &str| gl.get_uniform_location(self.program, name);
        let id = Mat4::IDENTITY.to_cols_array();
        gl.uniform_matrix_4_f32_slice(loc("u_model").as_ref(), false, &id);
        gl.uniform_1_i32(loc("u_use_tex").as_ref(), 9);
        gl.uniform_1_f32(loc("u_glow").as_ref(), glow);
        gl.enable(glow::POLYGON_OFFSET_FILL);
        gl.polygon_offset(-2.0, -4.0);
        // black panes are to be seen through
        gl.enable(glow::BLEND);
        match kind {
            2 => gl.blend_func(glow::DST_COLOR, glow::ONE),
            _ => gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_COLOR),
        }
        gl.depth_mask(kind != 2);
        gl.bind_vertex_array(Some(m.vao));
        gl.draw_elements(glow::TRIANGLES, m.count, glow::UNSIGNED_INT, 0);
        gl.disable(glow::BLEND);
        gl.disable(glow::POLYGON_OFFSET_FILL);
        gl.depth_mask(true);
    }

    /// Can finer textures be made and shown here?
    pub fn can_sharpen(&self) -> bool {
        self.s3tc
    }

    /// (test) How the finer textures are going.
    pub fn finer(&self) -> String {
        let done = self.sharper.as_ref().map(|s| (s.done, s.pixels));
        let pace = self.pace * 1000.0;
        format!(
            "{done:?} finer, {pace:.1} ms a picture, {:?}",
            self.progress
        )
    }

    /// Go on with making finer textures of what is on the screen.
    unsafe fn sharpen(&mut self, gl: &glow::Context, whole_map: bool, view: &[Vec4; 6]) {
        let now = std::time::Instant::now();
        let long = now - self.painted.replace(now).unwrap_or(now);
        self.pace = self.pace * 0.95 + long.as_secs_f32().min(0.2) * 0.05;
        // (test) all of it before anything is drawn, for so many seconds;
        // none below 0
        let at_once = std::env::var("OE_SHARP").ok().and_then(|s| s.parse().ok());
        if !self.s3tc || at_once.is_some_and(|s: f32| s < 0.0) {
            return;
        }
        let sharper = self.sharper.get_or_insert_with(Sharper::new);
        let mut seen = std::mem::take(&mut *self.seen.borrow_mut());
        if whole_map {
            seen.extend(self.textures.values());
            // one that did not get here in time
            seen.extend(self.finer_ground.iter());
        }
        for t in &seen {
            if let Some((picture, edge)) = self.plain.remove(t) {
                sharper.add(*t, &picture, edge);
            }
        }
        if let Some(world) = &self.world {
            let mut fresh = 0;
            for c in &mut self.terrain {
                let b = world.map.cell_bounds(c.at.0, c.at.1);
                let (x, y) = ((b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5);
                let r = (b[2] - b[0]).hypot(b[3] - b[1]) * 0.5;
                let middle = Vec4::new(x, y, world.map.terrain_at(x, y), r);
                let Some(t) = c
                    .texture
                    .filter(|_| whole_map || sphere_visible(view, middle))
                else {
                    continue;
                };
                seen.insert(t);
                // one each time: it takes a moment
                if fresh > 0 && !whole_map {
                    continue;
                }
                if !std::mem::replace(&mut c.asked, true) && self.finer_ground.insert(t) {
                    fresh += 1;
                    if let Some(p) = ground_with_edge(world, c.at) {
                        sharper.add(t, &Arc::new(p), Edge::Around);
                    }
                }
            }
        }
        let screen = crate::post::Screen::capture(gl);
        // making them takes too much of most graphics cards to do it while
        // playing: then only those that are there already
        let much = match at_once {
            Some(_) => 34,
            None if whole_map => 12,
            None => 0,
        };
        let before = sharper.pixels.0;
        let start = *self.started.get_or_insert_with(std::time::Instant::now);
        loop {
            if let Err(e) = sharper.step(gl, much, &seen) {
                eprintln!("no finer textures: {e}");
                self.s3tc = false;
                break;
            }
            let more = at_once.is_some_and(|s| start.elapsed().as_secs_f32() < s);
            if !more || !sharper.busy(&seen) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        self.progress = whole_map.then(|| {
            let (done, all) = sharper.pixels;
            // pixels a second, once it is clear what is there already
            if sharper.looked() || self.speed > 0.0 {
                let now = (done - before) as f32 / long.as_secs_f32().max(0.001);
                self.speed = match self.speed {
                    0.0 => 150_000.0,
                    v => v * 0.99 + now * 0.01,
                };
            }
            let left = (all - done) as f32 / self.speed.max(1000.0);
            let ready = !sharper.busy(&seen);
            Progress {
                share: if ready {
                    1.0
                } else {
                    done as f32 / all.max(1) as f32
                },
                left: (self.speed > 0.0).then_some(left),
                ready,
            }
        });
        if at_once.is_some() {
            println!("{} finer textures in {:?}", sharper.done, start.elapsed());
        }
        screen.restore(gl);
    }

    pub fn paint(
        &mut self,
        gl: &glow::Context,
        camera: &RtsCamera,
        aspect: f32,
        opts: WorldDrawOptions,
        scene: &FrameScene,
    ) {
        unsafe {
            if let Some(world) = self.pending.take() {
                self.upload(gl, &world);
                self.world = Some(world);
                self.ready = true;
            }
            self.ensure_dynamic(gl, scene);
            self.show_picture(gl, scene);
            if opts.sharper {
                self.sharpen(
                    gl,
                    opts.sharpen_all,
                    &frustum_planes(&camera.view_proj(aspect)),
                );
            }
            let soft = opts.enhanced && opts.high;
            let fineness = if soft { 4096 } else { 2048 };
            if opts.shadows && self.shadow_tried != fineness {
                self.shadow_tried = fineness;
                if let Some(old) = self.shadow.take() {
                    gl.delete_framebuffer(old.fbo);
                    gl.delete_texture(old.depth);
                }
                self.shadow =
                    create_shadow_map(gl, fineness).or_else(|| create_shadow_map(gl, 2048));
            }
            let fineness = self.shadow.as_ref().map_or(2048, |s| s.size);

            gl.use_program(Some(self.program));
            let program = self.program;
            let loc = |name: &str| gl.get_uniform_location(program, name);
            let (u_model, u_use_tex, u_alpha, u_vp, u_pass) = (
                loc("u_model"),
                loc("u_use_tex"),
                loc("u_alpha_test"),
                loc("u_vp"),
                loc("u_pass"),
            );
            gl.uniform_1_i32(loc("u_tex").as_ref(), 0);
            gl.uniform_1_i32(loc("u_shadow").as_ref(), 1);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(true);

            let view = frustum_planes(&camera.view_proj(aspect));
            self.stir(gl, &view, scene);

            // ---- shadow map ------------------------------------------------
            let (light_vp, half) = Self::light_view_proj(camera, scene.sky.sun_dir, fineness);
            let shadows = opts.shadows && self.shadow.is_some();
            if let Some(sm) = self.shadow.as_ref().filter(|_| opts.shadows) {
                let mut viewport = [0i32; 4];
                gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
                let scissor = gl.is_enabled(glow::SCISSOR_TEST);
                let previous = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);

                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, None);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(sm.fbo));
                gl.disable(glow::SCISSOR_TEST);
                gl.viewport(0, 0, sm.size, sm.size);
                gl.clear_depth_f32(1.0);
                gl.clear(glow::DEPTH_BUFFER_BIT);
                gl.color_mask(false, false, false, false);
                gl.uniform_1_i32(u_pass.as_ref(), 1);
                gl.uniform_matrix_4_f32_slice(u_vp.as_ref(), false, &light_vp.to_cols_array());
                gl.enable(glow::POLYGON_OFFSET_FILL);
                gl.polygon_offset(1.5, 2.0);
                self.draw_objects(gl, &frustum_planes(&light_vp), scene, Pass::Shadow);
                gl.disable(glow::POLYGON_OFFSET_FILL);
                gl.color_mask(true, true, true, true);
                gl.uniform_1_i32(u_pass.as_ref(), 0);

                gl.bind_framebuffer(glow::FRAMEBUFFER, previous);
                gl.viewport(viewport[0], viewport[1], viewport[2], viewport[3]);
                if scissor {
                    gl.enable(glow::SCISSOR_TEST);
                }
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(sm.depth));
                gl.active_texture(glow::TEXTURE0);
            }

            let lamps = self.draw_lamplight(gl, camera, scene, opts.enhanced);

            // ---- main view -------------------------------------------------
            let screen = crate::post::Screen::capture(gl);
            if opts.enhanced && !self.post_tried {
                self.post_tried = true;
                match crate::post::PostFx::new(gl) {
                    Ok(p) => self.post = Some(p),
                    Err(e) => eprintln!("enhanced graphics unavailable: {e}"),
                }
            }
            let enhanced = opts.enhanced
                && self
                    .post
                    .as_mut()
                    .is_some_and(|p| p.begin(gl, screen.viewport[2], screen.viewport[3], soft));
            if !enhanced {
                screen.restore(gl);
            }
            gl.use_program(Some(self.program));
            let lin = |c: Vec3| if enhanced { c.powf(2.2) } else { c };
            let sky = &scene.sky;
            let lightning = Vec3::new(0.8, 0.88, 1.0) * sky.flash;
            let haze = HORIZON.lerp(sky.fog_color, (sky.fog * 3.0).min(1.0));
            let fog = lin(haze * (sky.level.powf(1.4) + lightning * 0.4));
            gl.clear_color(fog.x, fog.y, fog.z, 1.0);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);

            let vp = camera.view_proj(aspect);
            let eye = camera.eye();
            let sun = sky.sun_dir;
            gl.uniform_1_i32(u_pass.as_ref(), 0);
            gl.uniform_1_i32(loc("u_shadow_on").as_ref(), shadows as i32);
            gl.uniform_matrix_4_f32_slice(
                loc("u_light_vp").as_ref(),
                false,
                &light_vp.to_cols_array(),
            );
            gl.uniform_1_f32(loc("u_texel").as_ref(), 1.0 / fineness as f32);
            let cm = if soft && enhanced { 0.5 / half } else { 0.0 };
            gl.uniform_1_f32(loc("u_soft").as_ref(), cm);
            gl.uniform_1_f32(loc("u_time").as_ref(), sky.time % 3600.0);
            gl.uniform_1_f32(loc("u_wet").as_ref(), (sky.rain * 1.5).min(1.0));
            gl.uniform_1_i32(loc("u_linear").as_ref(), enhanced as i32);
            let (sun_color, amb_sky, amb_ground, zenith, glow) = if enhanced {
                (
                    Vec3::new(1.42, 1.30, 1.10),
                    Vec3::new(0.34, 0.40, 0.54),
                    Vec3::new(0.20, 0.18, 0.15),
                    Vec3::new(0.08, 0.24, 0.70) * 1.4,
                    3.5,
                )
            } else {
                (
                    SUN_COLOR,
                    Vec3::new(0.40, 0.46, 0.56),
                    Vec3::new(0.30, 0.28, 0.26),
                    Vec3::new(0.33, 0.53, 0.84),
                    1.0,
                )
            };
            // the picks above are for noon
            let curve = if enhanced { LIGHT_CURVE } else { 1.0 };
            let sun_color = sun_color * sky.sun.powf(curve);
            let shade = sky.shade.powf(curve) + lightning * 2.0;
            let (amb_sky, amb_ground) = (amb_sky * shade, amb_ground * shade);
            let zenith = lin(sky.level) * zenith;
            let zenith = zenith.lerp(fog, (sky.fog + sky.rain + sky.snow).min(1.0));
            gl.uniform_4_f32(
                loc("u_lamp_area").as_ref(),
                camera.target.x,
                camera.target.y,
                lamps.unwrap_or(1.0),
                lamps.is_some() as i32 as f32,
            );
            for (name, v) in [
                ("u_amb_sky", amb_sky),
                ("u_amb_ground", amb_ground),
                ("u_zenith", zenith),
            ] {
                gl.uniform_3_f32(loc(name).as_ref(), v.x, v.y, v.z);
            }
            gl.uniform_1_f32(loc("u_glow").as_ref(), glow);
            gl.uniform_3_f32(loc("u_eye").as_ref(), eye.x, eye.y, eye.z);
            gl.uniform_3_f32(loc("u_sun").as_ref(), sun.x, sun.y, sun.z);
            gl.uniform_3_f32(
                loc("u_sun_color").as_ref(),
                sun_color.x,
                sun_color.y,
                sun_color.z,
            );
            gl.uniform_3_f32(loc("u_fog_color").as_ref(), fog.x, fog.y, fog.z);
            let fog_end = if opts.fog {
                camera.distance * 2.2 + 18000.0
            } else {
                1.0e9
            };
            // thick fog leaves only what is near the middle of the view
            let thick = camera.distance * 1.7 + 1500.0;
            let fog_end = match opts.fog {
                true => fog_end * (thick / fog_end).powf(sky.fog.sqrt()),
                false => fog_end,
            };
            gl.uniform_1_f32(loc("u_fog_start").as_ref(), fog_end * 0.45);
            gl.uniform_1_f32(loc("u_fog_end").as_ref(), fog_end);
            gl.uniform_1_f32(loc("u_spec").as_ref(), 0.0);
            gl.active_texture(glow::TEXTURE0);

            // sky: a screen-filling quad, coloured by how far above the
            // horizon each corner looks
            {
                let mut sky = (Vec::new(), Vec::new());
                let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
                let base = 0u32;
                for (x, y) in corners {
                    let (_, dir) = camera.ray(x, y, aspect);
                    sky.0
                        .push([x, y, 0.0, 0.0, 0.0, 0.0, dir.z.max(0.0) * 2.5, 0.0]);
                }
                sky.1
                    .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
                if let Some(count) = update_mesh(gl, &mut self.scratch, &sky.0, &sky.1) {
                    gl.disable(glow::DEPTH_TEST);
                    gl.depth_mask(false);
                    gl.uniform_matrix_4_f32_slice(
                        u_vp.as_ref(),
                        false,
                        &Mat4::IDENTITY.to_cols_array(),
                    );
                    gl.uniform_matrix_4_f32_slice(
                        u_model.as_ref(),
                        false,
                        &Mat4::IDENTITY.to_cols_array(),
                    );
                    gl.uniform_1_i32(u_use_tex.as_ref(), 5);
                    gl.bind_vertex_array(self.scratch.as_ref().map(|m| m.vao));
                    gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, 0);
                    gl.enable(glow::DEPTH_TEST);
                    gl.depth_mask(true);
                }
            }

            gl.uniform_matrix_4_f32_slice(u_vp.as_ref(), false, &vp.to_cols_array());

            // terrain
            gl.uniform_matrix_4_f32_slice(u_model.as_ref(), false, &Mat4::IDENTITY.to_cols_array());
            gl.uniform_1_i32(u_alpha.as_ref(), 0);
            for c in &self.terrain {
                gl.uniform_1_i32(u_use_tex.as_ref(), c.texture.is_some() as i32);
                gl.bind_texture(glow::TEXTURE_2D, c.texture);
                gl.bind_vertex_array(Some(c.mesh.vao));
                gl.draw_elements(glow::TRIANGLES, c.mesh.count, glow::UNSIGNED_INT, 0);
            }

            // decals: painted on the ground
            if !self.decals.is_empty() {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                gl.depth_mask(false);
                gl.enable(glow::POLYGON_OFFSET_FILL);
                gl.polygon_offset(-2.0, -4.0);
                gl.disable(glow::CULL_FACE);
                gl.uniform_1_i32(u_use_tex.as_ref(), 1);
                gl.uniform_1_i32(loc("u_blend").as_ref(), 1);
                for (m, t) in &self.decals {
                    gl.bind_texture(glow::TEXTURE_2D, Some(*t));
                    gl.bind_vertex_array(Some(m.vao));
                    gl.draw_elements(glow::TRIANGLES, m.count, glow::UNSIGNED_INT, 0);
                }
                gl.uniform_1_i32(loc("u_blend").as_ref(), 0);
                gl.disable(glow::POLYGON_OFFSET_FILL);
                gl.depth_mask(true);
                gl.disable(glow::BLEND);
            }

            // objects and vehicles
            // like the original: what has two sides is modelled twice
            gl.enable(glow::CULL_FACE);
            gl.cull_face(glow::BACK);
            gl.front_face(glow::CCW);
            let smooth = enhanced && self.post.as_ref().is_some_and(|p| p.smooth());
            if smooth {
                gl.enable(glow::SAMPLE_ALPHA_TO_COVERAGE);
                gl.uniform_1_i32(loc("u_coverage").as_ref(), 1);
            }
            self.drawn_last_frame = self.draw_objects(gl, &frustum_planes(&vp), scene, Pass::Solid);
            if smooth {
                gl.disable(glow::SAMPLE_ALPHA_TO_COVERAGE);
                gl.uniform_1_i32(loc("u_coverage").as_ref(), 0);
            }
            gl.disable(glow::CULL_FACE);
            // skid marks and the like, over what is there
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            gl.depth_mask(false);
            gl.enable(glow::POLYGON_OFFSET_FILL);
            gl.polygon_offset(-2.0, -4.0);
            gl.uniform_1_i32(loc("u_blend").as_ref(), 1);
            self.draw_objects(gl, &frustum_planes(&vp), scene, Pass::Thin);
            gl.uniform_1_i32(loc("u_blend").as_ref(), 0);
            gl.disable(glow::POLYGON_OFFSET_FILL);
            gl.depth_mask(true);
            gl.disable(glow::BLEND);

            let glow = if enhanced { 1.3 } else { 1.0 };
            self.draw_panes(gl, 0, &scene.panes, glow);
            self.draw_panes(gl, 1, &scene.signals, glow);
            let veil = if enhanced { 2.2 } else { 1.0 };
            self.draw_panes(gl, 2, &scene.veils, veil);
            gl.uniform_1_f32(loc("u_glow").as_ref(), glow);

            // water, blended over everything below it
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            gl.depth_mask(false);
            gl.uniform_matrix_4_f32_slice(u_model.as_ref(), false, &Mat4::IDENTITY.to_cols_array());
            if let Some(w) = &self.water {
                gl.uniform_1_i32(u_use_tex.as_ref(), 2);
                gl.uniform_4_f32(loc("u_color").as_ref(), 0.15, 0.28, 0.33, 0.84);
                gl.bind_vertex_array(Some(w.vao));
                gl.draw_elements(glow::TRIANGLES, w.count, glow::UNSIGNED_INT, 0);
            }

            // fire hoses and road blocks
            if !scene.ribbons.is_empty() {
                let mut q = (Vec::new(), Vec::new());
                for band in &scene.ribbons {
                    let across = |a: Vec3, b: Vec3| {
                        // a cable hangs straight down: turn it to the camera
                        let along = (b - a).normalize_or_zero();
                        let across = match along.z.abs() > 0.99 {
                            true => along.cross(camera.eye() - a),
                            false => along.cross(Vec3::Z),
                        };
                        across.normalize_or_zero()
                    };
                    let all = &band.points;
                    // pieces share their ends, so that no gap opens in a bend
                    let end = |i: usize| {
                        let before = i.checked_sub(1).map(|k| across(all[k], all[i]));
                        let after = all.get(i + 1).map(|n| across(all[i], *n));
                        let sum = before.unwrap_or(Vec3::ZERO) + after.unwrap_or(Vec3::ZERO);
                        sum.normalize_or_zero() * band.width * 0.5
                    };
                    for (i, w) in all.windows(2).enumerate() {
                        let (side, next) = (end(i), end(i + 1));
                        let up = Vec3::Z * 5.0;
                        quad(
                            &mut q,
                            [
                                w[0] - side + up,
                                w[0] + side + up,
                                w[1] + next + up,
                                w[1] - next + up,
                            ],
                            band.color,
                            UV_QUAD,
                        );
                    }
                }
                if update_mesh(gl, &mut self.scratch, &q.0, &q.1).is_some() {
                    gl.uniform_1_i32(u_use_tex.as_ref(), 7);
                    gl.disable(glow::CULL_FACE);
                    gl.bind_vertex_array(self.scratch.as_ref().map(|m| m.vao));
                    gl.draw_elements(glow::TRIANGLES, q.1.len() as i32, glow::UNSIGNED_INT, 0);
                }
            }

            // selection rings, lying on the ground
            if !scene.rings.is_empty() {
                let mut q = (Vec::new(), Vec::new());
                for r in &scene.rings {
                    let c = r.center + Vec3::Z * 6.0;
                    let (dx, dy) = (Vec3::X * r.radius, Vec3::Y * r.radius);
                    let col = [r.color[0], r.color[1], r.color[2]];
                    quad(
                        &mut q,
                        [c - dx - dy, c + dx - dy, c + dx + dy, c - dx + dy],
                        col,
                        UV_QUAD,
                    );
                }
                if update_mesh(gl, &mut self.scratch, &q.0, &q.1).is_some() {
                    gl.uniform_1_i32(u_use_tex.as_ref(), 4);
                    gl.disable(glow::DEPTH_TEST);
                    gl.bind_vertex_array(self.scratch.as_ref().map(|m| m.vao));
                    for (i, r) in scene.rings.iter().enumerate() {
                        gl.uniform_4_f32(loc("u_color").as_ref(), 1.0, 1.0, 1.0, r.color[3]);
                        gl.draw_elements(glow::TRIANGLES, 6, glow::UNSIGNED_INT, i as i32 * 24);
                    }
                    gl.enable(glow::DEPTH_TEST);
                }
            }

            // particles: smoke blended back to front, then fire added on top
            if !scene.particles.is_empty() {
                let view = Mat4::look_at_rh(eye, camera.target, Vec3::Z);
                let right = view.row(0).truncate();
                let up = view.row(1).truncate();
                let mut order: Vec<&ParticleBatch> = scene.particles.iter().collect();
                order.sort_by_key(|b| b.additive);
                gl.uniform_1_i32(u_use_tex.as_ref(), 6);
                let post = self.post.as_ref().filter(|_| enhanced);
                let behind = post.and_then(|p| Some((p.depth_so_far(gl)?, p.size())));
                gl.uniform_1_i32(loc("u_behind").as_ref(), 3);
                if let Some((depth, (w, h))) = behind {
                    let (near, far) = camera.reach();
                    let lens = loc("u_lens");
                    gl.uniform_4_f32(lens.as_ref(), near, far, w as f32, h as f32);
                    gl.active_texture(glow::TEXTURE3);
                    gl.bind_texture(glow::TEXTURE_2D, Some(depth));
                } else {
                    gl.uniform_4_f32(loc("u_lens").as_ref(), 0.0, 0.0, 1.0, 1.0);
                }
                gl.active_texture(glow::TEXTURE0);
                for batch in order {
                    let key = Arc::as_ptr(&batch.texture) as usize;
                    let tex = match self.textures.get(&key) {
                        Some(t) => Some(*t),
                        None => {
                            let t = upload_rgba(gl, &batch.texture, glow::CLAMP_TO_EDGE, None);
                            if let Some(t) = t {
                                self.textures.insert(key, t);
                                self.particle_textures.push(batch.texture.clone());
                            }
                            t
                        }
                    };
                    let Some(tex) = tex else { continue };
                    let mut sprites: Vec<&Sprite> = batch.sprites.iter().collect();
                    if !batch.additive {
                        sprites.sort_by(|a, b| {
                            let da = (a.position - eye).length_squared();
                            let db = (b.position - eye).length_squared();
                            db.total_cmp(&da)
                        });
                    }
                    let mut q = (Vec::new(), Vec::new());
                    for sp in sprites {
                        let (sn, cs) = sp.rotation.sin_cos();
                        let h = sp.size * 0.5;
                        let r = (right * cs + up * sn) * h;
                        let u = (up * cs - right * sn) * h;
                        let a = (sp.color[3].clamp(0.0, 1.0) * 255.0).round() * 2.0;
                        let p = sp.position;
                        quad(
                            &mut q,
                            [p - r - u, p + r - u, p + r + u, p - r + u],
                            [sp.color[0], sp.color[1], sp.color[2]],
                            [[a, 1.0], [a + 1.0, 1.0], [a + 1.0, 0.0], [a, 0.0]],
                        );
                    }
                    let Some(count) = update_mesh(gl, &mut self.scratch, &q.0, &q.1) else {
                        continue;
                    };
                    if batch.additive {
                        gl.blend_func(glow::ONE, glow::ONE);
                        let glow_k = if enhanced { 1.6 } else { 1.0 };
                        gl.uniform_4_f32(loc("u_color").as_ref(), 1.0, glow_k, 0.0, 0.0);
                    } else {
                        gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                        gl.uniform_4_f32(loc("u_color").as_ref(), 0.0, 0.0, 0.0, 0.0);
                    }
                    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                    gl.bind_vertex_array(self.scratch.as_ref().map(|m| m.vao));
                    gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, 0);
                }
                gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            }

            // glowing lights: camera-facing quads, added on top
            if !scene.coronas.is_empty() {
                let view = Mat4::look_at_rh(eye, camera.target, Vec3::Z);
                let right = view.row(0).truncate();
                let up = view.row(1).truncate();
                let mut q = (Vec::new(), Vec::new());
                for c in &scene.coronas {
                    // pull the glow a little towards the camera so the lamp
                    // housing doesn't hide it
                    let p = c.position + (eye - c.position).normalize() * c.size * 0.6;
                    let (r, u) = (right * c.size, up * c.size);
                    quad(
                        &mut q,
                        [p - r - u, p + r - u, p + r + u, p - r + u],
                        c.color,
                        UV_QUAD,
                    );
                }
                if let Some(count) = update_mesh(gl, &mut self.scratch, &q.0, &q.1) {
                    gl.blend_func(glow::ONE, glow::ONE);
                    gl.uniform_1_i32(u_use_tex.as_ref(), 3);
                    gl.bind_vertex_array(self.scratch.as_ref().map(|m| m.vao));
                    gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, 0);
                }
            }

            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            for fall in [Fall::Rain, Fall::Hail, Fall::Snow] {
                let mut q = (Vec::new(), Vec::new());
                let light = lin(sky.level * 0.75 + 0.12) + lightning;
                precipitation(&mut q, camera, sky, fall, light);
                if q.1.is_empty() {
                    continue;
                }
                if let Some(count) = update_mesh(gl, &mut self.scratch, &q.0, &q.1) {
                    let rain = fall == Fall::Rain;
                    let strong = if rain { 0.4 } else { 0.9 };
                    let kind = if rain { 0.0 } else { 1.0 };
                    gl.uniform_4_f32(loc("u_color").as_ref(), kind, 0.0, 0.0, strong);
                    gl.uniform_1_i32(u_use_tex.as_ref(), 10);
                    gl.bind_vertex_array(self.scratch.as_ref().map(|m| m.vao));
                    gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, 0);
                }
            }

            gl.depth_mask(true);
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(None);
            for unit in [glow::TEXTURE1, glow::TEXTURE2, glow::TEXTURE3] {
                gl.active_texture(unit);
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
            if enhanced {
                if let Some(post) = self.post.as_mut() {
                    post.finish(gl, &screen, camera.proj(aspect), 45.0);
                }
            }
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);
            gl.disable(glow::DEPTH_TEST);
        }
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        unsafe {
            self.clear(gl);
            if let Some(m) = self.scratch.take() {
                delete_mesh(gl, &m);
            }
            if let Some(mut p) = self.post.take() {
                p.destroy(gl);
            }
            for (_, m) in self.panes.iter_mut().filter_map(Option::take) {
                if let Some(m) = m {
                    delete_mesh(gl, &m);
                }
            }
            if let Some(l) = self.lamplight.take() {
                gl.delete_framebuffer(l.fbo);
                gl.delete_texture(l.light);
            }
            if let Some(s) = self.shadow.take() {
                gl.delete_framebuffer(s.fbo);
                gl.delete_texture(s.depth);
            }
            gl.delete_program(self.program);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_stops_at_the_border() {
        let b = [-15000.0, -15000.0, 0.0, 15000.0, 15000.0, 0.0];
        for (distance, yaw, pitch) in [(5000.0, 0.7, 0.9), (14000.0, 2.0, 0.35), (3000.0, 4.0, 1.5)]
        {
            let mut c = RtsCamera {
                target: Vec3::new(20000.0, -20000.0, 0.0),
                yaw,
                pitch,
                distance,
            };
            c.stay_within(b, 1.6);
            for x in [-1.0, 1.0] {
                let (from, dir) = c.ray(x, -0.5, 1.6);
                let p = from - dir * (from.z / dir.z);
                assert!(p.x.abs() < 15001.0 && p.y.abs() < 15001.0, "{p}");
            }
        }
        // in the middle nothing changes
        let mut c = RtsCamera {
            target: Vec3::ZERO,
            yaw: 1.0,
            pitch: 0.9,
            distance: 4000.0,
        };
        c.stay_within(b, 1.6);
        assert_eq!((c.target, c.distance), (Vec3::ZERO, 4000.0));
    }
}
