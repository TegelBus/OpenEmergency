//! Renders a loaded map: terrain with its ground texture and every object.

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui_glow::ShaderVersion;
use eframe::glow::{self, HasContext};
use glam::{Mat4, Vec3, Vec4};
use oe_assets::{decode_dxt1, ModelAsset, Texture, WorldAsset};
use oe_formats::eft::{GroundTexture, GRID, TILE_PIXELS};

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

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let view = Mat4::look_at_rh(self.eye(), self.target, Vec3::Z);
        let near = (self.distance * 0.05).max(20.0);
        let far = self.distance * 4.0 + 30000.0;
        Mat4::perspective_rh_gl(45f32.to_radians(), aspect.max(0.01), near, far) * view
    }

    /// Unit vectors along the ground for "forward" (away from the camera) and "right".
    pub fn ground_axes(&self) -> (Vec3, Vec3) {
        let (sy, cy) = self.yaw.sin_cos();
        let forward = Vec3::new(-cy, -sy, 0.0);
        let right = Vec3::new(-sy, cy, 0.0);
        (forward, right)
    }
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
}

struct TerrainCell {
    mesh: Mesh,
    texture: Option<glow::Texture>,
}

pub struct WorldRenderer {
    program: glow::Program,
    terrain: Vec<TerrainCell>,
    terrain_textures: Vec<glow::Texture>,
    models: Vec<Vec<GpuSurface>>,
    water: Option<Mesh>,
    /// per model: (transform, bounding sphere) of each instance
    instances: Vec<Vec<(Mat4, Vec4)>>,
    pending: Option<Arc<WorldAsset>>,
    pub ready: bool,
    pub drawn_last_frame: usize,
}

#[derive(Clone, Copy)]
pub struct WorldDrawOptions {
    pub fog: bool,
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
uniform int u_use_tex;      // 0 = grey, 1 = texture, 2 = u_color (water)
uniform int u_alpha_test;
uniform vec4 u_color;
uniform vec3 u_eye;
uniform vec3 u_sun;
uniform vec3 u_fog_color;
uniform float u_fog_start;
uniform float u_fog_end;
void main() {
  float d = distance(v_world, u_eye);
  float f = clamp((d - u_fog_start) / max(u_fog_end - u_fog_start, 1.0), 0.0, 1.0);
  if (u_use_tex == 2) {
    // water: darker straight down, brighter (sky reflection) at grazing angles
    vec3 view = normalize(u_eye - v_world);
    float fresnel = pow(1.0 - max(view.z, 0.0), 3.0);
    vec3 w = mix(u_color.rgb, vec3(0.62, 0.72, 0.80), fresnel * 0.7);
    gl_FragColor = vec4(mix(w, u_fog_color, f * f), mix(u_color.a, 1.0, fresnel * 0.5));
    return;
  }
  vec4 base = u_use_tex == 1 ? texture2D(u_tex, v_uv) : vec4(0.62, 0.62, 0.6, 1.0);
  if (u_alpha_test == 1 && base.a < 0.5) discard;
  vec3 n = normalize(v_normal);
  if (!gl_FrontFacing) n = -n;
  float sun = max(dot(n, u_sun), 0.0);
  float sky = 0.55 + 0.45 * n.z;
  vec3 color = base.rgb * (0.38 * sky + 0.72 * sun);
  gl_FragColor = vec4(mix(color, u_fog_color, f * f), 1.0);
}
"#;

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

unsafe fn delete_mesh(gl: &glow::Context, m: &Mesh) {
    gl.delete_vertex_array(m.vao);
    gl.delete_buffer(m.vbo);
    gl.delete_buffer(m.ebo);
}

unsafe fn set_sampling(gl: &glow::Context, mipmaps: bool, wrap: u32) {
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
}

unsafe fn upload_rgba(gl: &glow::Context, tex: &Texture, wrap: u32) -> Option<glow::Texture> {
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
    set_sampling(gl, true, wrap);
    Some(t)
}

/// Ground tiles are DXT1. Upload them compressed when the driver supports
/// S3TC (practically every desktop GPU), otherwise decode them.
unsafe fn upload_ground_tile(
    gl: &glow::Context,
    ground: &GroundTexture,
    tile: usize,
    s3tc: bool,
) -> Option<glow::Texture> {
    let size = TILE_PIXELS as u32;
    if s3tc {
        let t = gl.create_texture().ok()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(t));
        gl.compressed_tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::COMPRESSED_RGB_S3TC_DXT1_EXT as i32,
            size as i32,
            size as i32,
            0,
            ground.tile(tile).len() as i32,
            ground.tile(tile),
        );
        if gl.get_error() == glow::NO_ERROR {
            set_sampling(gl, false, glow::CLAMP_TO_EDGE);
            return Some(t);
        }
        gl.delete_texture(t);
    }
    let decoded = decode_dxt1(ground.tile(tile), size, size).ok()?;
    upload_rgba(gl, &decoded, glow::CLAMP_TO_EDGE)
}

/// Terrain mesh for one cell of the 16x16 world grid.
fn terrain_cell_mesh(world: &WorldAsset, col: usize, row: usize) -> (Vec<[f32; 8]>, Vec<u32>) {
    let map = &world.map;
    let per_cell = (map.width - 1) / GRID; // 32 height samples per cell
    let n = per_cell + 1;
    let mut vertices = Vec::with_capacity(n * n);
    let step = 2.0 * oe_formats::e4m::WORLD_HALF_SIZE / (map.width - 1) as f32;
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

impl WorldRenderer {
    pub fn new(gl: &glow::Context) -> Result<WorldRenderer, String> {
        Ok(WorldRenderer {
            program: unsafe { compile(gl)? },
            terrain: Vec::new(),
            terrain_textures: Vec::new(),
            models: Vec::new(),
            water: None,
            instances: Vec::new(),
            pending: None,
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
                if let Some(t) = s.texture {
                    gl.delete_texture(t);
                }
            }
        }
        self.instances.clear();
        if let Some(w) = self.water.take() {
            delete_mesh(gl, &w);
        }
    }

    unsafe fn upload(&mut self, gl: &glow::Context, world: &WorldAsset) {
        self.clear(gl);
        let s3tc = gl
            .supported_extensions()
            .iter()
            .any(|e| e.contains("texture_compression_s3tc"));

        // Terrain: every grid cell that overlaps the map border.
        let b = world.map.bounds();
        let mut tile_textures: HashMap<usize, glow::Texture> = HashMap::new();
        for row in 0..GRID {
            for col in 0..GRID {
                let cb = GroundTexture::cell_bounds(col, row);
                if cb[2] < b[0] || cb[0] > b[3] || cb[3] < b[1] || cb[1] > b[4] {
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
                    let t = upload_ground_tile(gl, g, tile, s3tc)?;
                    tile_textures.insert(tile, t);
                    Some(t)
                });
                self.terrain.push(TerrainCell { mesh, texture });
            }
        }
        self.terrain_textures = tile_textures.into_values().collect();

        // Models (textures shared between models are uploaded once).
        let mut tex_cache: HashMap<*const Texture, glow::Texture> = HashMap::new();
        for asset in &world.models {
            self.models
                .push(Self::upload_model(gl, asset, &mut tex_cache));
        }
        if !world.water.1.is_empty() {
            self.water = upload_mesh(gl, &world.water.0, &world.water.1);
        }
        self.instances = vec![Vec::new(); world.models.len()];
        for inst in &world.instances {
            self.instances[inst.model].push((
                Mat4::from_cols_array(&inst.transform),
                Vec4::from(inst.sphere),
            ));
        }
    }

    unsafe fn upload_model(
        gl: &glow::Context,
        asset: &ModelAsset,
        cache: &mut HashMap<*const Texture, glow::Texture>,
    ) -> Vec<GpuSurface> {
        let mut out = Vec::new();
        for s in &asset.surfaces {
            let Some(mesh) = upload_mesh(gl, &s.vertices, &s.indices) else {
                continue;
            };
            let texture = s.texture.as_ref().and_then(|t| {
                let key = Arc::as_ptr(t);
                if let Some(gt) = cache.get(&key) {
                    return Some(*gt);
                }
                let gt = upload_rgba(gl, t, glow::REPEAT)?;
                cache.insert(key, gt);
                Some(gt)
            });
            out.push(GpuSurface {
                mesh,
                texture,
                alpha: s.texture.as_ref().is_some_and(|t| t.has_alpha),
            });
        }
        out
    }

    pub fn paint(
        &mut self,
        gl: &glow::Context,
        camera: &RtsCamera,
        aspect: f32,
        opts: WorldDrawOptions,
    ) {
        unsafe {
            if let Some(world) = self.pending.take() {
                self.upload(gl, &world);
                self.ready = true;
            }
            let fog = Vec3::new(0.70, 0.78, 0.86);
            gl.clear_color(fog.x, fog.y, fog.z, 1.0);
            gl.clear_depth_f32(1.0);
            gl.depth_mask(true);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);

            let vp = camera.view_proj(aspect);
            let eye = camera.eye();
            gl.use_program(Some(self.program));
            let loc = |name: &str| gl.get_uniform_location(self.program, name);
            let (u_model, u_use_tex, u_alpha) =
                (loc("u_model"), loc("u_use_tex"), loc("u_alpha_test"));
            gl.uniform_matrix_4_f32_slice(loc("u_vp").as_ref(), false, &vp.to_cols_array());
            gl.uniform_3_f32(loc("u_eye").as_ref(), eye.x, eye.y, eye.z);
            let sun = Vec3::new(0.45, -0.35, 0.82).normalize();
            gl.uniform_3_f32(loc("u_sun").as_ref(), sun.x, sun.y, sun.z);
            gl.uniform_3_f32(loc("u_fog_color").as_ref(), fog.x, fog.y, fog.z);
            let fog_end = if opts.fog {
                camera.distance * 2.2 + 18000.0
            } else {
                1.0e9
            };
            gl.uniform_1_f32(loc("u_fog_start").as_ref(), fog_end * 0.45);
            gl.uniform_1_f32(loc("u_fog_end").as_ref(), fog_end);
            gl.uniform_1_i32(loc("u_tex").as_ref(), 0);
            gl.active_texture(glow::TEXTURE0);

            // terrain
            gl.uniform_matrix_4_f32_slice(u_model.as_ref(), false, &Mat4::IDENTITY.to_cols_array());
            gl.uniform_1_i32(u_alpha.as_ref(), 0);
            for c in &self.terrain {
                gl.uniform_1_i32(u_use_tex.as_ref(), c.texture.is_some() as i32);
                gl.bind_texture(glow::TEXTURE_2D, c.texture);
                gl.bind_vertex_array(Some(c.mesh.vao));
                gl.draw_elements(glow::TRIANGLES, c.mesh.count, glow::UNSIGNED_INT, 0);
            }

            // objects
            let planes = frustum_planes(&vp);
            let mut drawn = 0;
            for (surfaces, instances) in self.models.iter().zip(&self.instances) {
                let visible: Vec<&Mat4> = instances
                    .iter()
                    .filter(|(_, s)| sphere_visible(&planes, *s))
                    .map(|(m, _)| m)
                    .collect();
                if visible.is_empty() {
                    continue;
                }
                drawn += visible.len();
                for s in surfaces {
                    gl.uniform_1_i32(u_use_tex.as_ref(), s.texture.is_some() as i32);
                    gl.uniform_1_i32(u_alpha.as_ref(), (s.texture.is_some() && s.alpha) as i32);
                    gl.bind_texture(glow::TEXTURE_2D, s.texture);
                    gl.bind_vertex_array(Some(s.mesh.vao));
                    for m in &visible {
                        gl.uniform_matrix_4_f32_slice(u_model.as_ref(), false, &m.to_cols_array());
                        gl.draw_elements(glow::TRIANGLES, s.mesh.count, glow::UNSIGNED_INT, 0);
                    }
                }
            }
            self.drawn_last_frame = drawn;

            // water last, blended over everything below it
            if let Some(w) = &self.water {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                gl.depth_mask(false);
                gl.uniform_matrix_4_f32_slice(
                    u_model.as_ref(),
                    false,
                    &Mat4::IDENTITY.to_cols_array(),
                );
                gl.uniform_1_i32(u_use_tex.as_ref(), 2);
                gl.uniform_4_f32(loc("u_color").as_ref(), 0.16, 0.30, 0.34, 0.82);
                gl.bind_vertex_array(Some(w.vao));
                gl.draw_elements(glow::TRIANGLES, w.count, glow::UNSIGNED_INT, 0);
                gl.depth_mask(true);
                gl.disable(glow::BLEND);
            }

            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);
            gl.disable(glow::DEPTH_TEST);
        }
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        unsafe {
            self.clear(gl);
            gl.delete_program(self.program);
        }
    }
}
