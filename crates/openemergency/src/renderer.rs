//! Minimal OpenGL renderer for one model, drawn inside an egui panel.
//!
//! All GL calls happen inside the egui paint callback, so the renderer only
//! touches the GL context on the thread and at the time egui allows it.

use std::sync::Arc;

use eframe::egui_glow::ShaderVersion;
use eframe::glow::{self, HasContext};
use glam::{Mat4, Vec3};
use oe_assets::{ModelAsset, Texture};

struct GpuSurface {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    count: i32,
    texture: Option<glow::Texture>,
    alpha: bool,
}

struct Grid {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    count: i32,
}

pub struct Renderer {
    program: glow::Program,
    surfaces: Vec<GpuSurface>,
    grid: Option<Grid>,
    pending: Option<Arc<ModelAsset>>,
    clear_model: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub radius: f32,
}

impl Camera {
    pub fn framing(asset: &ModelAsset) -> Camera {
        let radius = asset.radius().max(1.0);
        Camera {
            target: Vec3::from(asset.center()),
            yaw: -0.75,
            pitch: 0.38,
            distance: radius * 2.6,
            radius,
        }
    }

    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(cp * cy, cp * sy, sp) * self.distance
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        // The game is Z-up.
        let view = Mat4::look_at_rh(self.eye(), self.target, Vec3::Z);
        let near = (self.distance - self.radius * 3.0).max(self.radius * 0.02);
        let far = self.distance + self.radius * 30.0;
        Mat4::perspective_rh_gl(40f32.to_radians(), aspect.max(0.01), near, far) * view
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DrawOptions {
    pub textures: bool,
    pub grid: bool,
    pub alpha_test: bool,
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
uniform mat4 u_mvp;
OUT vec3 v_normal;
OUT vec2 v_uv;
void main() {
  v_normal = a_normal;
  v_uv = a_uv;
  gl_Position = u_mvp * vec4(a_pos, 1.0);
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
uniform sampler2D u_tex;
uniform int u_mode;        // 0 = lit model, 1 = flat color (grid)
uniform int u_use_tex;
uniform int u_alpha_test;
uniform vec4 u_color;
uniform vec3 u_light;
void main() {
  if (u_mode == 1) {
    gl_FragColor = u_color;
    return;
  }
  vec4 base = u_use_tex == 1 ? texture2D(u_tex, v_uv) : vec4(0.78, 0.78, 0.80, 1.0);
  if (u_alpha_test == 1 && base.a < 0.5) discard;
  vec3 n = normalize(v_normal);
  if (!gl_FrontFacing) n = -n;
  float key = max(dot(n, normalize(u_light)), 0.0);
  float fill = max(dot(n, normalize(vec3(-0.6, 0.5, 0.4))), 0.0);
  float sky = 0.5 + 0.5 * n.z;
  float light = 0.32 + 0.62 * key + 0.16 * fill + 0.12 * sky;
  gl_FragColor = vec4(base.rgb * light, 1.0);
}
"#;

unsafe fn compile(gl: &glow::Context, version: ShaderVersion) -> Result<glow::Program, String> {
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
            "precision mediump float;\n"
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

unsafe fn upload_texture(gl: &glow::Context, tex: &Texture) -> Option<glow::Texture> {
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
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        glow::LINEAR_MIPMAP_LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::REPEAT as i32);
    Some(t)
}

fn as_bytes<T>(data: &[T]) -> &[u8] {
    // SAFETY: only used with plain f32/u32 arrays.
    unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data)) }
}

impl Renderer {
    pub fn new(gl: &glow::Context) -> Result<Renderer, String> {
        let version = ShaderVersion::get(gl);
        let program = unsafe { compile(gl, version)? };
        Ok(Renderer {
            program,
            surfaces: Vec::new(),
            grid: None,
            pending: None,
            clear_model: false,
        })
    }

    /// Show this model from the next frame on.
    pub fn set_model(&mut self, asset: Option<Arc<ModelAsset>>) {
        self.clear_model = asset.is_none();
        self.pending = asset;
    }

    unsafe fn free_model(&mut self, gl: &glow::Context) {
        for s in self.surfaces.drain(..) {
            gl.delete_vertex_array(s.vao);
            gl.delete_buffer(s.vbo);
            gl.delete_buffer(s.ebo);
            if let Some(t) = s.texture {
                gl.delete_texture(t);
            }
        }
        if let Some(g) = self.grid.take() {
            gl.delete_vertex_array(g.vao);
            gl.delete_buffer(g.vbo);
        }
    }

    unsafe fn upload(&mut self, gl: &glow::Context, asset: &ModelAsset) {
        self.free_model(gl);
        let stride = (8 * std::mem::size_of::<f32>()) as i32;
        for s in &asset.surfaces {
            let Ok(vao) = gl.create_vertex_array() else {
                continue;
            };
            let Ok(vbo) = gl.create_buffer() else {
                continue;
            };
            let Ok(ebo) = gl.create_buffer() else {
                continue;
            };
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, as_bytes(&s.vertices), glow::STATIC_DRAW);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
            gl.buffer_data_u8_slice(
                glow::ELEMENT_ARRAY_BUFFER,
                as_bytes(&s.indices),
                glow::STATIC_DRAW,
            );
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 12);
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 2, glow::FLOAT, false, stride, 24);
            gl.bind_vertex_array(None);
            let texture = s.texture.as_ref().and_then(|t| upload_texture(gl, t));
            self.surfaces.push(GpuSurface {
                vao,
                vbo,
                ebo,
                count: s.indices.len() as i32,
                texture,
                alpha: s.texture.as_ref().is_some_and(|t| t.has_alpha),
            });
        }

        // Ground grid under the model, 1 line per meter (100 units).
        let b = asset.bounds;
        let z = b[2];
        let half = (asset.radius() * 2.5 / 100.0).ceil().max(3.0) * 100.0;
        let (cx, cy) = (
            ((b[0] + b[3]) / 2.0 / 100.0).round() * 100.0,
            ((b[1] + b[4]) / 2.0 / 100.0).round() * 100.0,
        );
        let mut lines: Vec<f32> = Vec::new();
        let mut k = -half;
        while k <= half + 0.1 {
            for (x0, y0, x1, y1) in [
                (cx + k, cy - half, cx + k, cy + half),
                (cx - half, cy + k, cx + half, cy + k),
            ] {
                lines.extend_from_slice(&[x0, y0, z, 0.0, 0.0, 1.0, 0.0, 0.0]);
                lines.extend_from_slice(&[x1, y1, z, 0.0, 0.0, 1.0, 0.0, 0.0]);
            }
            k += 100.0;
        }
        if let (Ok(vao), Ok(vbo)) = (gl.create_vertex_array(), gl.create_buffer()) {
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, as_bytes(&lines), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
            gl.bind_vertex_array(None);
            self.grid = Some(Grid {
                vao,
                vbo,
                count: (lines.len() / 8) as i32,
            });
        }
    }

    /// Draw into the current viewport (set up by egui for the callback rect).
    pub fn paint(&mut self, gl: &glow::Context, camera: &Camera, aspect: f32, opts: DrawOptions) {
        unsafe {
            if let Some(asset) = self.pending.take() {
                self.upload(gl, &asset);
            } else if self.clear_model {
                self.free_model(gl);
                self.clear_model = false;
            }

            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(true);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);

            gl.use_program(Some(self.program));
            let loc = |name: &str| gl.get_uniform_location(self.program, name);
            let mvp = camera.view_proj(aspect);
            gl.uniform_matrix_4_f32_slice(loc("u_mvp").as_ref(), false, &mvp.to_cols_array());
            let light = (camera.eye() - camera.target).normalize() + Vec3::new(0.3, -0.2, 0.9);
            gl.uniform_3_f32(loc("u_light").as_ref(), light.x, light.y, light.z);
            gl.uniform_1_i32(loc("u_tex").as_ref(), 0);
            gl.active_texture(glow::TEXTURE0);

            if opts.grid {
                if let Some(g) = &self.grid {
                    gl.enable(glow::BLEND);
                    gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                    gl.uniform_1_i32(loc("u_mode").as_ref(), 1);
                    gl.uniform_4_f32(loc("u_color").as_ref(), 0.55, 0.6, 0.7, 0.35);
                    gl.bind_vertex_array(Some(g.vao));
                    gl.draw_arrays(glow::LINES, 0, g.count);
                    gl.disable(glow::BLEND);
                }
            }

            gl.uniform_1_i32(loc("u_mode").as_ref(), 0);
            for s in &self.surfaces {
                let use_tex = opts.textures && s.texture.is_some();
                gl.uniform_1_i32(loc("u_use_tex").as_ref(), use_tex as i32);
                gl.uniform_1_i32(
                    loc("u_alpha_test").as_ref(),
                    (use_tex && opts.alpha_test && s.alpha) as i32,
                );
                gl.bind_texture(glow::TEXTURE_2D, if use_tex { s.texture } else { None });
                gl.bind_vertex_array(Some(s.vao));
                gl.draw_elements(glow::TRIANGLES, s.count, glow::UNSIGNED_INT, 0);
            }

            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);
            gl.disable(glow::DEPTH_TEST);
        }
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        unsafe {
            self.free_model(gl);
            gl.delete_program(self.program);
        }
    }
}
