use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, RichText};
use eframe::{egui_glow, glow};
use oe_assets::{load_model, ModelAsset, TextureCache};
use oe_vfs::{GameInstall, InstalledMod, Vfs};

use crate::renderer::{Camera, DrawOptions, Renderer};

const ACCENT: Color32 = Color32::from_rgb(47, 128, 255);
const WARN: Color32 = Color32::from_rgb(240, 190, 60);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Vehicles,
    Persons,
    Buildings,
    Objects,
    All,
}

impl Category {
    const ALL: [Category; 5] = [
        Category::Vehicles,
        Category::Persons,
        Category::Buildings,
        Category::Objects,
        Category::All,
    ];

    fn label(self) -> &'static str {
        match self {
            Category::Vehicles => "Vehicles",
            Category::Persons => "Persons",
            Category::Buildings => "Buildings",
            Category::Objects => "Objects",
            Category::All => "All",
        }
    }

    fn of(key: &str) -> Category {
        if key.starts_with("models/vehicles/") {
            Category::Vehicles
        } else if key.starts_with("models/persons/") {
            Category::Persons
        } else if key.starts_with("models/houses/") || key.starts_with("models/openhouses/") {
            Category::Buildings
        } else {
            Category::Objects
        }
    }
}

struct Entry {
    key: String,
    name: String,
    folder: String,
    category: Category,
    from_mod: bool,
    is_part: bool,
}

/// Options given on the command line (used for testing and shortcuts).
#[derive(Default, Clone)]
pub struct StartupArgs {
    pub game: Option<PathBuf>,
    pub mod_name: Option<String>,
    pub model: Option<String>,
    pub screenshot: Option<PathBuf>,
    pub no_textures: bool,
}

struct ScreenshotJob {
    path: PathBuf,
    frames: u32,
    requested: bool,
    result: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
}

pub struct OpenEmergencyApp {
    game: Option<GameInstall>,
    game_error: Option<String>,
    mods: Vec<InstalledMod>,
    active_mod: Option<String>,
    vfs: Option<Vfs>,
    textures: Option<TextureCache>,
    entries: Vec<Entry>,

    category: Category,
    search: String,
    hide_parts: bool,
    only_mod_files: bool,
    selected: Option<usize>,

    current: Option<Arc<ModelAsset>>,
    load_error: Option<String>,
    camera: Camera,
    opts: DrawOptions,
    renderer: Arc<Mutex<Option<Renderer>>>,
    renderer_error: Option<String>,
    screenshot: Option<ScreenshotJob>,
    /// Don't write settings (used for test runs).
    read_only_settings: bool,
    show_skinned_anyway: bool,
    status: String,
}

impl OpenEmergencyApp {
    pub fn new(cc: &eframe::CreationContext<'_>, args: StartupArgs) -> Self {
        style(&cc.egui_ctx);

        let mut renderer_error = None;
        let renderer = match cc.gl.as_ref() {
            Some(gl) => match Renderer::new(gl) {
                Ok(r) => Some(r),
                Err(e) => {
                    renderer_error = Some(format!("3D renderer failed to start: {e}"));
                    None
                }
            },
            None => {
                renderer_error = Some("No OpenGL context available".into());
                None
            }
        };

        let use_stored = args.screenshot.is_none();
        let stored = |key: &str| {
            cc.storage
                .filter(|_| use_stored)
                .and_then(|s| s.get_string(key))
        };
        let game_dir = args
            .game
            .clone()
            .or_else(|| {
                stored("game_dir")
                    .map(PathBuf::from)
                    .filter(|p| p.join("Data").is_dir())
            })
            .or_else(crate::detect::find_game);
        let active_mod = args
            .mod_name
            .clone()
            .or_else(|| stored("active_mod").filter(|s| !s.is_empty()));

        let mut app = OpenEmergencyApp {
            game: None,
            game_error: None,
            mods: Vec::new(),
            active_mod: None,
            vfs: None,
            textures: None,
            entries: Vec::new(),
            category: Category::Vehicles,
            search: String::new(),
            hide_parts: true,
            only_mod_files: false,
            selected: None,
            current: None,
            load_error: None,
            camera: Camera {
                target: glam::Vec3::ZERO,
                yaw: -0.75,
                pitch: 0.38,
                distance: 500.0,
                radius: 200.0,
            },
            opts: DrawOptions {
                textures: !args.no_textures,
                grid: true,
                alpha_test: true,
            },
            renderer: Arc::new(Mutex::new(renderer)),
            renderer_error,
            screenshot: args.screenshot.clone().map(|path| ScreenshotJob {
                path,
                frames: 0,
                requested: false,
                result: Arc::new(Mutex::new(None)),
            }),
            read_only_settings: args.screenshot.is_some(),
            show_skinned_anyway: false,
            status: String::new(),
        };

        if let Some(dir) = game_dir {
            app.open_game(&dir);
            if let Some(m) = active_mod {
                app.select_mod(Some(m));
            }
        }
        if let Some(wanted) = args.model {
            app.category = Category::All;
            app.hide_parts = false;
            let wanted = oe_vfs::normalize(&wanted);
            let found = app
                .entries
                .iter()
                .position(|e| e.key == wanted)
                .or_else(|| app.entries.iter().position(|e| e.key.contains(&wanted)));
            match found {
                Some(i) => app.select_entry(i),
                None => app.status = format!("Model {wanted:?} not found"),
            }
        }
        app
    }

    fn open_game(&mut self, dir: &Path) {
        match GameInstall::open(dir) {
            Ok(game) => {
                self.mods = game.mods();
                self.game = Some(game);
                self.game_error = None;
                self.active_mod = None;
                self.rebuild_vfs();
            }
            Err(e) => {
                self.game = None;
                self.vfs = None;
                self.entries.clear();
                self.game_error = Some(format!(
                    "{e}. Choose the folder that contains Em4.exe and the Data folder."
                ));
            }
        }
    }

    fn select_mod(&mut self, name: Option<String>) {
        let resolved = match (&self.game, name) {
            (Some(game), Some(n)) => game.find_mod(&n).map(|m| m.folder),
            _ => None,
        };
        if resolved != self.active_mod {
            self.active_mod = resolved;
            self.rebuild_vfs();
        }
    }

    fn rebuild_vfs(&mut self) {
        let Some(game) = &self.game else { return };
        let active = self
            .active_mod
            .as_ref()
            .and_then(|f| self.mods.iter().find(|m| &m.folder == f));
        let vfs = game.vfs(active);
        let roots: Vec<PathBuf> = vfs.layer_roots().iter().map(|p| p.to_path_buf()).collect();
        let data_root = roots.last().cloned().unwrap_or_default();

        let mut entries: Vec<Entry> = vfs
            .files_with_extension("v3o")
            .into_iter()
            .map(|(key, real)| {
                let rel = roots
                    .iter()
                    .find_map(|r| real.strip_prefix(r).ok())
                    .unwrap_or(real)
                    .to_path_buf();
                let name = rel
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let folder = rel
                    .parent()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let lower = name.to_lowercase();
                Entry {
                    key: key.to_string(),
                    category: Category::of(key),
                    from_mod: !real.starts_with(&data_root),
                    is_part: lower.contains("door")
                        || lower.contains("wheel")
                        || lower.contains("_tuer"),
                    name,
                    folder,
                }
            })
            .collect();
        entries.sort_by(|a, b| {
            a.folder
                .to_lowercase()
                .cmp(&b.folder.to_lowercase())
                .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        self.textures = Some(TextureCache::new(&vfs));
        self.status = format!(
            "{} models · {}",
            entries.len(),
            self.active_mod.as_deref().unwrap_or("base game")
        );
        self.entries = entries;
        self.vfs = Some(vfs);
        self.selected = None;
        self.current = None;
        self.load_error = None;
        if let Some(r) = self.renderer.lock().unwrap().as_mut() {
            r.set_model(None);
        }
    }

    fn select_entry(&mut self, index: usize) {
        self.selected = Some(index);
        let (Some(vfs), Some(textures)) = (&self.vfs, self.textures.as_mut()) else {
            return;
        };
        let key = self.entries[index].key.clone();
        match load_model(vfs, textures, &key) {
            Ok(asset) => {
                let asset = Arc::new(asset);
                self.camera = Camera::framing(&asset);
                if let Some(r) = self.renderer.lock().unwrap().as_mut() {
                    r.set_model(Some(asset.clone()));
                }
                self.current = Some(asset);
                self.load_error = None;
            }
            Err(e) => {
                self.current = None;
                self.load_error = Some(e.to_string());
                if let Some(r) = self.renderer.lock().unwrap().as_mut() {
                    r.set_model(None);
                }
            }
        }
    }

    fn visible_entries(&self) -> Vec<usize> {
        let needle = self.search.to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.category == Category::All || e.category == self.category)
            .filter(|(_, e)| !self.hide_parts || !e.is_part)
            .filter(|(_, e)| !self.only_mod_files || e.from_mod)
            .filter(|(_, e)| needle.is_empty() || e.key.contains(&needle))
            .map(|(i, _)| i)
            .collect()
    }

    fn launch_original(&mut self) {
        let Some(game) = &self.game else { return };
        let exe = game.root.join("Em4.exe");
        match std::process::Command::new(&exe)
            .current_dir(&game.root)
            .spawn()
        {
            Ok(_) => self.status = "Started the original Emergency 4".into(),
            Err(e) => self.status = format!("Could not start {}: {e}", exe.display()),
        }
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(
            RichText::new("GAME FOLDER")
                .small()
                .strong()
                .color(Color32::GRAY),
        );
        match &self.game {
            Some(g) => {
                ui.label(RichText::new(g.root.display().to_string()).small());
            }
            None => {
                ui.label(RichText::new("Emergency 4 not found").color(WARN));
            }
        }
        if let Some(e) = &self.game_error {
            ui.label(RichText::new(e).small().color(WARN));
        }
        if ui.button("Choose folder…").clicked() {
            if let Some(dir) = rfd::FileDialog::new()
                .set_title("Emergency 4 folder (with Em4.exe)")
                .pick_folder()
            {
                self.open_game(&dir);
            }
        }

        if self.game.is_none() {
            return;
        }

        ui.add_space(10.0);
        ui.label(RichText::new("MOD").small().strong().color(Color32::GRAY));
        let current = self.active_mod.clone();
        let label = |m: &InstalledMod| m.info.as_ref().map_or(m.folder.clone(), |i| i.name.clone());
        let selected_text = current
            .as_ref()
            .and_then(|f| self.mods.iter().find(|m| &m.folder == f))
            .map_or("Base game (no mod)".to_string(), label);
        let mut choice: Option<Option<String>> = None;
        egui::ComboBox::from_id_salt("mod")
            .width(ui.available_width())
            .selected_text(selected_text)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(current.is_none(), "Base game (no mod)")
                    .clicked()
                {
                    choice = Some(None);
                }
                for m in &self.mods {
                    let is_sel = current.as_ref() == Some(&m.folder);
                    if ui.selectable_label(is_sel, label(m)).clicked() {
                        choice = Some(Some(m.folder.clone()));
                    }
                }
            });
        if let Some(c) = choice {
            self.select_mod(c);
        }
        if let Some(info) = current
            .as_ref()
            .and_then(|f| self.mods.iter().find(|m| &m.folder == f))
            .and_then(|m| m.info.as_ref())
        {
            ui.label(
                RichText::new(format!("by {}", info.author))
                    .small()
                    .color(Color32::GRAY),
            );
        }

        ui.add_space(10.0);
        ui.label(
            RichText::new("MODELS")
                .small()
                .strong()
                .color(Color32::GRAY),
        );
        ui.horizontal_wrapped(|ui| {
            for c in Category::ALL {
                if ui.selectable_label(self.category == c, c.label()).clicked() {
                    self.category = c;
                }
            }
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Search…")
                .desired_width(f32::INFINITY),
        );
        ui.checkbox(&mut self.hide_parts, "Hide doors and wheels");
        if self.active_mod.is_some() {
            ui.checkbox(&mut self.only_mod_files, "Only models from this mod");
        }
        ui.separator();

        let visible = self.visible_entries();
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let mut clicked = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, row_h, visible.len(), |ui, range| {
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                    for &i in &visible[range] {
                        let e = &self.entries[i];
                        let mut text = RichText::new(&e.name);
                        if e.from_mod {
                            text = text.color(ACCENT);
                        }
                        let resp = ui
                            .selectable_label(self.selected == Some(i), text)
                            .on_hover_text(format!("{}/{}", e.folder, e.name));
                        if resp.clicked() {
                            clicked = Some(i);
                        }
                    }
                });
            });
        ui.label(
            RichText::new(format!("{} shown · blue = from the mod", visible.len()))
                .small()
                .color(Color32::GRAY),
        );
        if let Some(i) = clicked {
            self.select_entry(i);
        }
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());

        // background
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(28, 32, 40));

        let hide_skinned =
            self.current.as_ref().is_some_and(|a| a.skinned) && !self.show_skinned_anyway;
        if self.current.is_some() && !hide_skinned {
            if response.dragged_by(egui::PointerButton::Primary) {
                let d = response.drag_delta();
                self.camera.yaw -= d.x * 0.008;
                self.camera.pitch = (self.camera.pitch + d.y * 0.008).clamp(-1.45, 1.45);
            }
            if response.dragged_by(egui::PointerButton::Secondary)
                || response.dragged_by(egui::PointerButton::Middle)
            {
                let d = response.drag_delta();
                let (sy, cy) = self.camera.yaw.sin_cos();
                let right = glam::Vec3::new(-sy, cy, 0.0);
                let scale = self.camera.distance * 0.0015;
                self.camera.target += right * (-d.x * scale) + glam::Vec3::Z * (d.y * scale);
            }
            if response.hovered() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 {
                    self.camera.distance = (self.camera.distance * (1.0 - scroll * 0.0015))
                        .clamp(self.camera.radius * 0.3, self.camera.radius * 20.0);
                }
            }
            if response.double_clicked() {
                if let Some(a) = &self.current {
                    self.camera = Camera::framing(a);
                }
            }

            let renderer = self.renderer.clone();
            let camera = self.camera;
            let opts = self.opts;
            let aspect = rect.width() / rect.height().max(1.0);
            let callback = egui::PaintCallback {
                rect,
                callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                    if let Some(r) = renderer.lock().unwrap().as_mut() {
                        r.paint(painter.gl(), &camera, aspect, opts);
                    }
                })),
            };
            ui.painter().add(callback);
        }

        // overlays
        let painter = ui.painter_at(rect);
        let mut y = rect.top() + 10.0;
        let mut line = |text: String, color: Color32, size: f32| {
            painter.text(
                egui::pos2(rect.left() + 14.0, y),
                egui::Align2::LEFT_TOP,
                text,
                egui::FontId::proportional(size),
                color,
            );
            y += size + 6.0;
        };
        if let Some(e) = &self.renderer_error {
            line(e.clone(), WARN, 14.0);
        }
        match (&self.current, self.selected) {
            (Some(a), Some(i)) => {
                let e = &self.entries[i];
                line(e.name.clone(), Color32::WHITE, 20.0);
                line(
                    format!(
                        "{}{}",
                        e.folder,
                        if e.from_mod { "  ·  from mod" } else { "" }
                    ),
                    Color32::GRAY,
                    13.0,
                );
                let b = a.bounds;
                line(
                    format!(
                        "{} vertices · {} triangles · {:.1} × {:.1} × {:.1} m",
                        a.vertex_count,
                        a.triangle_count,
                        (b[3] - b[0]) / 100.0,
                        (b[4] - b[1]) / 100.0,
                        (b[5] - b[2]) / 100.0
                    ),
                    Color32::GRAY,
                    13.0,
                );
                for m in &a.missing_textures {
                    line(format!("missing texture: {m}"), WARN, 13.0);
                }
                if hide_skinned {
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "This is an animated (skinned) model.\nIts skeleton pose is stored in the animation files,\nwhich OpenEmergency can't read yet.",
                        egui::FontId::proportional(16.0),
                        Color32::GRAY,
                    );
                }
            }
            _ => {
                let msg = if let Some(e) = &self.load_error {
                    (format!("Could not load model: {e}"), WARN)
                } else if self.game.is_none() {
                    (
                        "Choose your Emergency 4 folder on the left to begin.".into(),
                        Color32::GRAY,
                    )
                } else {
                    ("Pick a model on the left.".into(), Color32::GRAY)
                };
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    msg.0,
                    egui::FontId::proportional(16.0),
                    msg.1,
                );
            }
        }
        if self.current.is_some() && !hide_skinned {
            painter.text(
                egui::pos2(rect.left() + 14.0, rect.bottom() - 12.0),
                egui::Align2::LEFT_BOTTOM,
                "Drag to rotate · Right-drag to move · Scroll to zoom · Double-click to reset",
                egui::FontId::proportional(12.0),
                Color32::from_gray(140),
            );
        }
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(job) = self.screenshot.as_mut() else {
            return;
        };
        let shot = job.result.lock().unwrap().take();
        if let Some(image) = shot {
            let [w, h] = image.resolution();
            let bytes: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_array()).collect();
            let result = image::save_buffer(
                &job.path,
                &bytes,
                w as u32,
                h as u32,
                image::ColorType::Rgba8,
            );
            match result {
                Ok(()) => println!("screenshot saved to {}", job.path.display()),
                Err(e) => eprintln!("could not save screenshot: {e}"),
            }
            self.screenshot = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        job.frames += 1;
        if job.frames >= 5 && !job.requested {
            job.requested = true;
            let slot = job.result.clone();
            let ctx2 = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img| {
                    *slot.lock().unwrap() = Some(img);
                    ctx2.request_repaint();
                }),
            ));
        }
        ctx.request_repaint();
    }
}

impl eframe::App for OpenEmergencyApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        egui::Panel::top("top").exact_size(44.0).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                logo(ui);
                ui.label(RichText::new("OpenEmergency").size(20.0).strong());
                ui.label(
                    RichText::new(format!("v{} · pre-alpha", env!("CARGO_PKG_VERSION")))
                        .color(Color32::GRAY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled(false, egui::Button::new(RichText::new("Play").strong()))
                        .on_disabled_hover_text("The OpenEmergency game engine is not ready yet.");
                    if ui
                        .add_enabled(
                            self.game.is_some(),
                            egui::Button::new("Start original Emergency 4"),
                        )
                        .clicked()
                    {
                        self.launch_original();
                    }
                });
            });
        });

        egui::Panel::bottom("status")
            .exact_size(24.0)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new(&self.status).small().color(Color32::GRAY));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.current.as_ref().is_some_and(|a| a.skinned) {
                            ui.checkbox(&mut self.show_skinned_anyway, "Show skinned model anyway");
                        }
                        if self.current.is_some() {
                            ui.checkbox(&mut self.opts.grid, "Grid");
                            ui.checkbox(&mut self.opts.alpha_test, "Transparency");
                            ui.checkbox(&mut self.opts.textures, "Textures");
                        }
                    });
                });
            });

        egui::Panel::left("side")
            .resizable(true)
            .default_size(320.0)
            .min_size(240.0)
            .show(ui, |ui| {
                self.side_panel(ui);
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                self.viewport(ui);
            });

        self.handle_screenshot(ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.read_only_settings {
            return;
        }
        if let Some(g) = &self.game {
            storage.set_string("game_dir", g.root.display().to_string());
        }
        storage.set_string("active_mod", self.active_mod.clone().unwrap_or_default());
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        if let (Some(gl), Some(r)) = (gl, self.renderer.lock().unwrap().as_mut()) {
            r.destroy(gl);
        }
    }
}

fn logo(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    p.circle_filled(c, 13.0, ACCENT.gamma_multiply(0.25));
    p.circle_filled(c, 9.0, ACCENT.gamma_multiply(0.5));
    p.circle_filled(c, 5.5, Color32::from_rgb(170, 205, 255));
}

fn style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.all_styles_mut(|s| {
        s.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.6);
        s.visuals.hyperlink_color = ACCENT;
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
    });
}
