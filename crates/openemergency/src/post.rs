//! "Enhanced graphics": the world is drawn into an HDR off-screen image and
//! then finished with ambient occlusion, bloom, filmic tone mapping and
//! anti-aliasing before it goes on screen.

use eframe::egui_glow::ShaderVersion;
use eframe::glow::{self, HasContext};
use glam::Mat4;

const VERTEX: &str = r#"
#ifdef NEW_SHADER_INTERFACE
  #define IN in
  #define OUT out
#else
  #define IN attribute
  #define OUT varying
#endif
IN vec2 a_pos;
OUT vec2 v_uv;
void main() {
  v_uv = a_pos * 0.5 + 0.5;
  gl_Position = vec4(a_pos, 0.0, 1.0);
}
"#;

const COMMON: &str = r#"
#ifdef NEW_SHADER_INTERFACE
  #define IN in
  out vec4 frag_color;
  #define gl_FragColor frag_color
  #define texture2D texture
#else
  #define IN varying
#endif
IN vec2 v_uv;
"#;

/// Screen-space ambient occlusion from the depth buffer.
const AO: &str = r#"
uniform sampler2D u_depth;
uniform mat4 u_proj;
uniform mat4 u_inv_proj;
uniform vec2 u_texel;
uniform float u_radius;

vec3 view_pos(vec2 uv) {
  float d = texture2D(u_depth, uv).r;
  vec4 p = u_inv_proj * vec4(uv * 2.0 - 1.0, d * 2.0 - 1.0, 1.0);
  return p.xyz / p.w;
}

float hash(vec2 p) {
  return fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453);
}

void main() {
  float d = texture2D(u_depth, v_uv).r;
  if (d >= 0.99999) { gl_FragColor = vec4(1.0); return; }
  vec3 p = view_pos(v_uv);
  vec3 px = view_pos(v_uv + vec2(u_texel.x, 0.0)) - p;
  vec3 py = view_pos(v_uv + vec2(0.0, u_texel.y)) - p;
  vec3 n = normalize(cross(px, py));
  if (dot(n, -p) < 0.0) n = -n;
  vec3 helper = abs(n.y) < 0.9 ? vec3(0.0, 1.0, 0.0) : vec3(1.0, 0.0, 0.0);
  vec3 t = normalize(cross(helper, n));
  vec3 b = cross(n, t);
  float spin = hash(gl_FragCoord.xy) * 6.2831;
  float occluded = 0.0;
  for (int i = 0; i < 12; i++) {
    float fi = float(i);
    float r = (fi + 0.5) / 12.0;
    float a = fi * 2.39996 + spin;
    vec3 dir = t * cos(a) * r + b * sin(a) * r + n * (0.25 + 0.75 * sqrt(1.0 - r * r));
    vec3 s = p + dir * u_radius * (0.3 + 0.7 * r);
    vec4 c = u_proj * vec4(s, 1.0);
    vec2 suv = c.xy / c.w * 0.5 + 0.5;
    if (suv.x < 0.0 || suv.y < 0.0 || suv.x > 1.0 || suv.y > 1.0) continue;
    float sz = view_pos(suv).z;
    float range = smoothstep(0.0, 1.0, u_radius / max(abs(p.z - sz), 0.001));
    occluded += (sz >= s.z + u_radius * 0.04 ? 1.0 : 0.0) * range;
  }
  gl_FragColor = vec4(vec3(1.0 - occluded / 12.0), 1.0);
}
"#;

/// Separable blur; `u_dir` is one texel along x or y.
const BLUR: &str = r#"
uniform sampler2D u_src;
uniform vec2 u_dir;
void main() {
  vec4 c = texture2D(u_src, v_uv) * 0.227027;
  c += texture2D(u_src, v_uv + u_dir * 1.384615) * 0.316216;
  c += texture2D(u_src, v_uv - u_dir * 1.384615) * 0.316216;
  c += texture2D(u_src, v_uv + u_dir * 3.230769) * 0.070270;
  c += texture2D(u_src, v_uv - u_dir * 3.230769) * 0.070270;
  gl_FragColor = c;
}
"#;

/// Keep only what is brighter than white, for the glow.
const BRIGHT: &str = r#"
uniform sampler2D u_src;
uniform vec2 u_texel;
void main() {
  vec3 c = vec3(0.0);
  c += texture2D(u_src, v_uv + u_texel * vec2(-0.5, -0.5)).rgb;
  c += texture2D(u_src, v_uv + u_texel * vec2(0.5, -0.5)).rgb;
  c += texture2D(u_src, v_uv + u_texel * vec2(-0.5, 0.5)).rgb;
  c += texture2D(u_src, v_uv + u_texel * vec2(0.5, 0.5)).rgb;
  c *= 0.25;
  float l = max(c.r, max(c.g, c.b));
  float k = clamp((l - 0.9) / 0.6, 0.0, 1.0);
  gl_FragColor = vec4(c * k * k, 1.0);
}
"#;

/// Put everything together: occlusion, glow, tone mapping, gamma.
const COMPOSITE: &str = r#"
uniform sampler2D u_scene;
uniform sampler2D u_ao;
uniform sampler2D u_bloom;
uniform float u_exposure;
uniform float u_ao_strength;
uniform vec2 u_texel;
uniform float u_sharpen;

vec3 aces(vec3 x) {
  return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), 0.0, 1.0);
}

void main() {
  vec3 c = texture2D(u_scene, v_uv).rgb;
  // bring out the detail of the (low-resolution) textures a little
  vec3 around = texture2D(u_scene, v_uv + vec2(u_texel.x, 0.0)).rgb
              + texture2D(u_scene, v_uv - vec2(u_texel.x, 0.0)).rgb
              + texture2D(u_scene, v_uv + vec2(0.0, u_texel.y)).rgb
              + texture2D(u_scene, v_uv - vec2(0.0, u_texel.y)).rgb;
  vec3 detail = c - around * 0.25;
  c = max(c + detail * u_sharpen / (1.0 + dot(abs(detail), vec3(4.0))), vec3(0.0));
  float ao = texture2D(u_ao, v_uv).r;
  c *= mix(1.0, ao, u_ao_strength);
  c += texture2D(u_bloom, v_uv).rgb * 0.55;
  c = aces(c * u_exposure);
  c = pow(c, vec3(1.0 / 2.2));
  // a little more colour, and darker corners
  float grey = dot(c, vec3(0.299, 0.587, 0.114));
  c = mix(vec3(grey), c, 1.12);
  vec2 q = v_uv - 0.5;
  c *= 1.0 - dot(q, q) * 0.35;
  // luma in alpha for the anti-aliasing pass
  gl_FragColor = vec4(c, dot(c, vec3(0.299, 0.587, 0.114)));
}
"#;

/// FXAA (simplified 3.11 "quality" pass).
const FXAA: &str = r#"
uniform sampler2D u_src;
uniform vec2 u_texel;
void main() {
  vec3 rgbM = texture2D(u_src, v_uv).rgb;
  float lM = texture2D(u_src, v_uv).a;
  float lNW = texture2D(u_src, v_uv + vec2(-1.0, -1.0) * u_texel).a;
  float lNE = texture2D(u_src, v_uv + vec2(1.0, -1.0) * u_texel).a;
  float lSW = texture2D(u_src, v_uv + vec2(-1.0, 1.0) * u_texel).a;
  float lSE = texture2D(u_src, v_uv + vec2(1.0, 1.0) * u_texel).a;
  float lMin = min(lM, min(min(lNW, lNE), min(lSW, lSE)));
  float lMax = max(lM, max(max(lNW, lNE), max(lSW, lSE)));
  if (lMax - lMin < max(0.0312, lMax * 0.125)) {
    gl_FragColor = vec4(rgbM, 1.0);
    return;
  }
  vec2 dir = vec2(-((lNW + lNE) - (lSW + lSE)), ((lNW + lSW) - (lNE + lSE)));
  float reduce = max((lNW + lNE + lSW + lSE) * 0.25 * 0.125, 1.0 / 128.0);
  float rcp = 1.0 / (min(abs(dir.x), abs(dir.y)) + reduce);
  dir = clamp(dir * rcp, vec2(-8.0), vec2(8.0)) * u_texel;
  vec3 a = 0.5 * (texture2D(u_src, v_uv + dir * (1.0 / 3.0 - 0.5)).rgb
                + texture2D(u_src, v_uv + dir * (2.0 / 3.0 - 0.5)).rgb);
  vec3 b = a * 0.5 + 0.25 * (texture2D(u_src, v_uv - dir * 0.5).rgb
                           + texture2D(u_src, v_uv + dir * 0.5).rgb);
  float lB = dot(b, vec3(0.299, 0.587, 0.114));
  gl_FragColor = vec4((lB < lMin || lB > lMax) ? a : b, 1.0);
}
"#;

struct Target {
    fbo: glow::Framebuffer,
    color: glow::Texture,
    depth: Option<glow::Texture>,
    width: i32,
    height: i32,
}

pub struct PostFx {
    programs: [glow::Program; 5],
    quad: glow::VertexArray,
    quad_buffer: glow::Buffer,
    /// full size: scene (HDR + depth), LDR result; half: AO ×2, bloom ×2
    targets: Vec<Target>,
    size: (i32, i32),
    /// The scene is drawn into this first, with several samples a pixel.
    fine: Option<Fine>,
    /// Whether that was asked for the last time.
    fine_tried: bool,
    pub failed: bool,
}

struct Fine {
    fbo: glow::Framebuffer,
    color: glow::Renderbuffer,
    depth: glow::Renderbuffer,
}

unsafe fn make_fine(gl: &glow::Context, width: i32, height: i32) -> Option<Fine> {
    let most = gl.get_parameter_i32(glow::MAX_SAMPLES);
    // a very large picture has small pixels, and takes a lot of memory
    let samples = if width * height > 5_000_000 { 2 } else { 4 }.min(most);
    if samples < 2 {
        return None;
    }
    let color = gl.create_renderbuffer().ok()?;
    let depth = gl.create_renderbuffer().ok()?;
    let fbo = gl.create_framebuffer().ok()?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    for (buffer, format, place) in [
        (color, glow::RGBA16F, glow::COLOR_ATTACHMENT0),
        (depth, glow::DEPTH_COMPONENT24, glow::DEPTH_ATTACHMENT),
    ] {
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(buffer));
        gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, format, width, height);
        gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, place, glow::RENDERBUFFER, Some(buffer));
    }
    gl.bind_renderbuffer(glow::RENDERBUFFER, None);
    let fine = Fine { fbo, color, depth };
    let ok = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
    if ok && gl.get_error() == glow::NO_ERROR {
        return Some(fine);
    }
    fine.free(gl);
    None
}

impl Fine {
    unsafe fn free(self, gl: &glow::Context) {
        gl.delete_framebuffer(self.fbo);
        gl.delete_renderbuffer(self.color);
        gl.delete_renderbuffer(self.depth);
    }
}

const P_AO: usize = 0;
const P_BLUR: usize = 1;
const P_BRIGHT: usize = 2;
const P_COMPOSITE: usize = 3;
const P_FXAA: usize = 4;

const T_SCENE: usize = 0;
const T_LDR: usize = 1;
const T_AO: usize = 2;
const T_AO2: usize = 3;
const T_BLOOM: usize = 4;
const T_BLOOM2: usize = 5;

/// Saved state of the frame buffer the egui painter was drawing into.
#[derive(Clone, Copy)]
pub struct Screen {
    pub framebuffer: Option<glow::Framebuffer>,
    pub viewport: [i32; 4],
    pub scissor: bool,
}

impl Screen {
    pub unsafe fn capture(gl: &glow::Context) -> Screen {
        let mut viewport = [0i32; 4];
        gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
        Screen {
            framebuffer: gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING),
            viewport,
            scissor: gl.is_enabled(glow::SCISSOR_TEST),
        }
    }

    pub unsafe fn restore(&self, gl: &glow::Context) {
        gl.bind_framebuffer(glow::FRAMEBUFFER, self.framebuffer);
        let v = self.viewport;
        gl.viewport(v[0], v[1], v[2], v[3]);
        if self.scissor {
            gl.enable(glow::SCISSOR_TEST);
        } else {
            gl.disable(glow::SCISSOR_TEST);
        }
    }
}

unsafe fn compile(gl: &glow::Context, fragment: &str) -> Result<glow::Program, String> {
    let version = ShaderVersion::get(gl);
    let header = format!(
        "{}\n{}\n",
        version.version_declaration(),
        if version.is_new_shader_interface() {
            "#define NEW_SHADER_INTERFACE"
        } else {
            ""
        }
    );
    let precision = if version.is_embedded() {
        "precision highp float;\n"
    } else {
        ""
    };
    let program = gl.create_program()?;
    let mut shaders = Vec::new();
    for (kind, src) in [
        (glow::VERTEX_SHADER, VERTEX.to_string()),
        (glow::FRAGMENT_SHADER, format!("{COMMON}{fragment}")),
    ] {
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

unsafe fn make_target(
    gl: &glow::Context,
    width: i32,
    height: i32,
    hdr: bool,
    with_depth: bool,
) -> Option<Target> {
    let color = gl.create_texture().ok()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(color));
    let (internal, kind) = if hdr {
        (glow::RGBA16F, glow::HALF_FLOAT)
    } else {
        (glow::RGBA8, glow::UNSIGNED_BYTE)
    };
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        internal as i32,
        width,
        height,
        0,
        glow::RGBA,
        kind,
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
    let depth = if with_depth {
        let d = gl.create_texture().ok()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(d));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::DEPTH_COMPONENT24 as i32,
            width,
            height,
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
        Some(d)
    } else {
        None
    };
    let fbo = gl.create_framebuffer().ok()?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(
        glow::FRAMEBUFFER,
        glow::COLOR_ATTACHMENT0,
        glow::TEXTURE_2D,
        Some(color),
        0,
    );
    if let Some(d) = depth {
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::DEPTH_ATTACHMENT,
            glow::TEXTURE_2D,
            Some(d),
            0,
        );
    }
    gl.bind_texture(glow::TEXTURE_2D, None);
    if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
        gl.delete_framebuffer(fbo);
        gl.delete_texture(color);
        if let Some(d) = depth {
            gl.delete_texture(d);
        }
        return None;
    }
    Some(Target {
        fbo,
        color,
        depth,
        width,
        height,
    })
}

impl PostFx {
    pub fn new(gl: &glow::Context) -> Result<PostFx, String> {
        unsafe {
            let programs = [
                compile(gl, AO)?,
                compile(gl, BLUR)?,
                compile(gl, BRIGHT)?,
                compile(gl, COMPOSITE)?,
                compile(gl, FXAA)?,
            ];
            let quad = gl.create_vertex_array()?;
            let quad_buffer = gl.create_buffer()?;
            gl.bind_vertex_array(Some(quad));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(quad_buffer));
            let verts: [f32; 6] = [-1.0, -1.0, 3.0, -1.0, -1.0, 3.0];
            let bytes: Vec<u8> = verts.iter().flat_map(|v| v.to_le_bytes()).collect();
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
            gl.bind_vertex_array(None);
            Ok(PostFx {
                programs,
                quad,
                quad_buffer,
                targets: Vec::new(),
                size: (0, 0),
                fine: None,
                fine_tried: false,
                failed: false,
            })
        }
    }

    unsafe fn free_targets(&mut self, gl: &glow::Context) {
        if let Some(f) = self.fine.take() {
            f.free(gl);
        }
        for t in self.targets.drain(..) {
            gl.delete_framebuffer(t.fbo);
            gl.delete_texture(t.color);
            if let Some(d) = t.depth {
                gl.delete_texture(d);
            }
        }
    }

    /// Make sure the off-screen images match the view and start drawing
    /// the scene into them. Returns false if that isn't possible.
    pub unsafe fn begin(
        &mut self,
        gl: &glow::Context,
        width: i32,
        height: i32,
        smooth: bool,
    ) -> bool {
        if self.failed || width < 8 || height < 8 {
            return false;
        }
        let other = self.size != (width, height) || self.fine_tried != smooth;
        if other || self.targets.is_empty() {
            self.free_targets(gl);
            let (hw, hh) = ((width / 2).max(1), (height / 2).max(1));
            let made = [
                make_target(gl, width, height, true, true),
                make_target(gl, width, height, false, false),
                make_target(gl, hw, hh, false, false),
                make_target(gl, hw, hh, false, false),
                make_target(gl, hw, hh, true, false),
                make_target(gl, hw, hh, true, false),
            ];
            if made.iter().any(|t| t.is_none()) {
                for t in made.into_iter().flatten() {
                    self.targets.push(t);
                }
                self.free_targets(gl);
                self.failed = true;
                return false;
            }
            self.targets = made.into_iter().flatten().collect();
            self.size = (width, height);
            self.fine_tried = smooth;
            if smooth {
                // forget errors of others
                (0..16).any(|_| gl.get_error() == glow::NO_ERROR);
                self.fine = make_fine(gl, width, height);
            }
        }
        let t = &self.targets[T_SCENE];
        let fbo = self.fine.as_ref().map_or(t.fbo, |f| f.fbo);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.disable(glow::SCISSOR_TEST);
        gl.viewport(0, 0, t.width, t.height);
        true
    }

    /// Is the scene drawn with several samples a pixel?
    pub fn smooth(&self) -> bool {
        self.fine.is_some()
    }

    /// What has been drawn up to now as a picture of how far away it is.
    /// Only when the scene goes somewhere else first.
    pub unsafe fn depth_so_far(&self, gl: &glow::Context) -> Option<glow::Texture> {
        let fine = self.fine.as_ref()?;
        let to = &self.targets[T_SCENE];
        let (w, h) = (to.width, to.height);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fine.fbo));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(to.fbo));
        gl.blit_framebuffer(
            0,
            0,
            w,
            h,
            0,
            0,
            w,
            h,
            glow::DEPTH_BUFFER_BIT,
            glow::NEAREST,
        );
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fine.fbo));
        to.depth
    }

    pub fn size(&self) -> (i32, i32) {
        self.size
    }

    unsafe fn pass(
        &self,
        gl: &glow::Context,
        program: usize,
        target: Option<usize>,
        inputs: &[(&str, glow::Texture)],
    ) -> glow::Program {
        let p = self.programs[program];
        gl.use_program(Some(p));
        if let Some(t) = target {
            let t = &self.targets[t];
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo));
            gl.viewport(0, 0, t.width, t.height);
        }
        for (i, (name, tex)) in inputs.iter().enumerate() {
            gl.active_texture(glow::TEXTURE0 + i as u32);
            gl.bind_texture(glow::TEXTURE_2D, Some(*tex));
            gl.uniform_1_i32(gl.get_uniform_location(p, name).as_ref(), i as i32);
        }
        p
    }

    unsafe fn draw(&self, gl: &glow::Context) {
        gl.bind_vertex_array(Some(self.quad));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
    }

    /// Finish the frame and draw it into `screen`.
    pub unsafe fn finish(
        &mut self,
        gl: &glow::Context,
        screen: &Screen,
        proj: Mat4,
        ao_radius: f32,
    ) {
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::BLEND);
        gl.depth_mask(false);
        if let Some(f) = &self.fine {
            let to = &self.targets[T_SCENE];
            let (w, h) = (to.width, to.height);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(f.fbo));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(to.fbo));
            gl.depth_mask(true);
            for what in [glow::COLOR_BUFFER_BIT, glow::DEPTH_BUFFER_BIT] {
                gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, what, glow::NEAREST);
            }
            gl.depth_mask(false);
        }
        let t = |i: usize| self.targets[i].color;
        let half = &self.targets[T_AO];
        let half_texel = [1.0 / half.width as f32, 1.0 / half.height as f32];
        let full = &self.targets[T_SCENE];
        let full_texel = [1.0 / full.width as f32, 1.0 / full.height as f32];
        let depth = full.depth.expect("scene target has depth");
        let set2 = |p: glow::Program, name: &str, v: [f32; 2]| {
            gl.uniform_2_f32(gl.get_uniform_location(p, name).as_ref(), v[0], v[1]);
        };

        // ambient occlusion at half size, then blurred
        let p = self.pass(gl, P_AO, Some(T_AO), &[("u_depth", depth)]);
        gl.uniform_matrix_4_f32_slice(
            gl.get_uniform_location(p, "u_proj").as_ref(),
            false,
            &proj.to_cols_array(),
        );
        gl.uniform_matrix_4_f32_slice(
            gl.get_uniform_location(p, "u_inv_proj").as_ref(),
            false,
            &proj.inverse().to_cols_array(),
        );
        set2(p, "u_texel", full_texel);
        gl.uniform_1_f32(gl.get_uniform_location(p, "u_radius").as_ref(), ao_radius);
        self.draw(gl);
        let p = self.pass(gl, P_BLUR, Some(T_AO2), &[("u_src", t(T_AO))]);
        set2(p, "u_dir", [half_texel[0], 0.0]);
        self.draw(gl);
        let p = self.pass(gl, P_BLUR, Some(T_AO), &[("u_src", t(T_AO2))]);
        set2(p, "u_dir", [0.0, half_texel[1]]);
        self.draw(gl);

        // glow from everything brighter than white
        let p = self.pass(gl, P_BRIGHT, Some(T_BLOOM), &[("u_src", t(T_SCENE))]);
        set2(p, "u_texel", full_texel);
        self.draw(gl);
        for step in [1.0f32, 2.0] {
            let p = self.pass(gl, P_BLUR, Some(T_BLOOM2), &[("u_src", t(T_BLOOM))]);
            set2(p, "u_dir", [half_texel[0] * step, 0.0]);
            self.draw(gl);
            let p = self.pass(gl, P_BLUR, Some(T_BLOOM), &[("u_src", t(T_BLOOM2))]);
            set2(p, "u_dir", [0.0, half_texel[1] * step]);
            self.draw(gl);
        }

        // tone mapping
        let p = self.pass(
            gl,
            P_COMPOSITE,
            Some(T_LDR),
            &[
                ("u_scene", t(T_SCENE)),
                ("u_ao", t(T_AO)),
                ("u_bloom", t(T_BLOOM)),
            ],
        );
        gl.uniform_1_f32(gl.get_uniform_location(p, "u_exposure").as_ref(), 1.0);
        gl.uniform_1_f32(gl.get_uniform_location(p, "u_ao_strength").as_ref(), 0.85);
        gl.uniform_1_f32(gl.get_uniform_location(p, "u_sharpen").as_ref(), 0.6);
        set2(p, "u_texel", full_texel);
        self.draw(gl);

        // anti-aliasing, straight onto the screen
        screen.restore(gl);
        let p = self.pass(gl, P_FXAA, None, &[("u_src", t(T_LDR))]);
        set2(p, "u_texel", full_texel);
        self.draw(gl);

        for i in 0..3 {
            gl.active_texture(glow::TEXTURE0 + i);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
        gl.active_texture(glow::TEXTURE0);
        gl.bind_vertex_array(None);
        gl.use_program(None);
        gl.depth_mask(true);
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        unsafe {
            self.free_targets(gl);
            for p in self.programs {
                gl.delete_program(p);
            }
            gl.delete_vertex_array(self.quad);
            gl.delete_buffer(self.quad_buffer);
        }
    }
}
