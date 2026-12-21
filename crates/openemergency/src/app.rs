//! The OpenEmergency game shell: main menu, mods, options, loading screen
//! and the game view.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Align2, Color32, FontId, Key, Pos2, Rect, RichText, Stroke, Vec2};
use eframe::{egui_glow, glow};
use glam::Vec3;
use oe_assets::{load_world, WorldAsset};
use oe_vfs::{GameInstall, InstalledMod, Vfs};

use crate::viewer::{self, StartupArgs};
use crate::world_renderer::{RtsCamera, WorldDrawOptions, WorldRenderer};

pub const ACCENT: Color32 = Color32::from_rgb(47, 128, 255);
const WARN: Color32 = Color32::from_rgb(240, 190, 60);
const PANEL: Color32 = Color32::from_rgba_premultiplied(14, 18, 26, 225);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Menu,
    Campaign,
    Mods,
    Options,
    Loading,
    InGame,
    Viewer,
}

struct Loading {
    title: String,
    progress: Arc<Mutex<(f32, String)>>,
    result: Receiver<Result<WorldAsset, String>>,
}

struct ScreenshotJob {
    path: PathBuf,
    frames: u32,
    requested: bool,
    result: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
}

struct Mission {
    label: String,
    path: String,
}

pub struct App {
    gl: Option<Arc<glow::Context>>,
    game: Option<GameInstall>,
    game_error: Option<String>,
    mods: Vec<InstalledMod>,
    active_mod: Option<String>,
    vfs: Option<Arc<Vfs>>,
    missions: Vec<Mission>,

    screen: Screen,
    message: Option<(String, Color32)>,

    loading: Option<Loading>,
    world: Option<Arc<WorldAsset>>,
    world_renderer: Arc<Mutex<Option<WorldRenderer>>>,
    renderer_error: Option<String>,
    camera: RtsCamera,
    paused: bool,
    fog: bool,
    minimap: Option<egui::TextureHandle>,

    viewer: Option<viewer::OpenEmergencyApp>,
    screenshot: Option<ScreenshotJob>,
    read_only_settings: bool,
    start_camera: Option<[f32; 5]>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, args: StartupArgs) -> App {
        style(&cc.egui_ctx);
        let use_stored = args.screenshot.is_none();
        let stored = |key: &str| {
            cc.storage
                .filter(|_| use_stored)
                .and_then(|s| s.get_string(key))
        };

        let (world_renderer, renderer_error) = match cc.gl.as_ref() {
            Some(gl) => match WorldRenderer::new(gl) {
                Ok(r) => (Some(r), None),
                Err(e) => (None, Some(format!("3D renderer failed to start: {e}"))),
            },
            None => (None, Some("No OpenGL context".to_string())),
        };

        let mut app = App {
            gl: cc.gl.clone(),
            game: None,
            game_error: None,
            mods: Vec::new(),
            active_mod: None,
            vfs: None,
            missions: Vec::new(),
            screen: Screen::Menu,
            message: None,
            loading: None,
            world: None,
            world_renderer: Arc::new(Mutex::new(world_renderer)),
            renderer_error,
            camera: RtsCamera {
                target: Vec3::ZERO,
                yaw: -std::f32::consts::FRAC_PI_2,
                pitch: 0.95,
                distance: 4500.0,
            },
            paused: false,
            fog: true,
            minimap: None,
            viewer: None,
            screenshot: args.screenshot.clone().map(|path| ScreenshotJob {
                path,
                frames: 0,
                requested: false,
                result: Arc::new(Mutex::new(None)),
            }),
            read_only_settings: args.screenshot.is_some(),
            start_camera: args.camera,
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
        if let Some(dir) = game_dir {
            app.open_game(&dir);
        }
        let wanted_mod = args
            .mod_name
            .clone()
            .or_else(|| stored("active_mod").filter(|s| !s.is_empty()));
        if wanted_mod.is_some() {
            app.select_mod(wanted_mod);
        }

        if args.viewer {
            app.open_viewer(args.clone());
        } else if let Some(map) = &args.start_map {
            let path = if map.eq_ignore_ascii_case("freeplay") {
                "Maps/freeplay.e4m".to_string()
            } else if map.contains('/') {
                map.clone()
            } else {
                format!("Maps/{map}.e4m")
            };
            app.start_loading(&cc.egui_ctx, &path, map);
        } else if let Some(screen) = &args.screen {
            app.screen = match screen.as_str() {
                "campaign" => Screen::Campaign,
                "mods" => Screen::Mods,
                "options" => Screen::Options,
                _ => Screen::Menu,
            };
        }
        app
    }

    // ---- game folder and mods -------------------------------------------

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

        let mut missions: Vec<Mission> = vfs
            .files_with_extension("e4m")
            .into_iter()
            .filter_map(|(key, _)| {
                let name = key.strip_prefix("maps/")?.strip_suffix(".e4m")?;
                let label = if let Some(n) =
                    name.strip_prefix('m').and_then(|n| n.parse::<u32>().ok())
                {
                    format!("Mission {n}")
                } else if let Some(n) = name.strip_prefix('d').and_then(|n| n.parse::<u32>().ok()) {
                    format!("Deluxe mission {n}")
                } else if name == "tutorial" {
                    "Tutorial".to_string()
                } else {
                    return None;
                };
                Some(Mission {
                    label,
                    path: key.to_string(),
                })
            })
            .collect();
        missions.sort_by_key(|m| {
            let tutorial = m.label != "Tutorial";
            let deluxe = m.label.starts_with("Deluxe");
            let n: u32 = m
                .label
                .rsplit(' ')
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            (tutorial, deluxe, n)
        });
        self.missions = missions;
        self.vfs = Some(Arc::new(vfs));
    }

    fn active_mod_label(&self) -> String {
        self.active_mod
            .as_ref()
            .and_then(|f| self.mods.iter().find(|m| &m.folder == f))
            .map(|m| m.info.as_ref().map_or(m.folder.clone(), |i| i.name.clone()))
            .unwrap_or_else(|| "Emergency 4 (no mod)".to_string())
    }

    fn launch_original(&mut self) {
        let Some(game) = &self.game else { return };
        let exe = game.root.join("Em4.exe");
        self.message = Some(
            match std::process::Command::new(&exe)
                .current_dir(&game.root)
                .spawn()
            {
                Ok(_) => ("Started the original Emergency 4".into(), Color32::GRAY),
                Err(e) => (format!("Could not start {}: {e}", exe.display()), WARN),
            },
        );
    }

    fn open_viewer(&mut self, mut args: StartupArgs) {
        if self.viewer.is_none() {
            args.game = self.game.as_ref().map(|g| g.root.clone());
            args.mod_name = self.active_mod.clone();
            self.viewer = Some(viewer::OpenEmergencyApp::new(self.gl.as_deref(), args));
        }
        self.screen = Screen::Viewer;
    }

    // ---- loading ----------------------------------------------------------

    fn start_loading(&mut self, ctx: &egui::Context, map_path: &str, title: &str) {
        let Some(vfs) = self.vfs.clone() else {
            self.message = Some((
                "Choose your Emergency 4 folder first (Options).".into(),
                WARN,
            ));
            return;
        };
        if !vfs.exists(map_path) {
            self.message = Some((format!("This game or mod has no {map_path}"), WARN));
            return;
        }
        let progress = Arc::new(Mutex::new((0.0, "Starting".to_string())));
        let (tx, rx) = channel();
        let path = map_path.to_string();
        let prog = progress.clone();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let result = load_world(&vfs, &path, &|p, t| {
                *prog.lock().unwrap() = (p, t.to_string());
                ctx2.request_repaint();
            });
            let _ = tx.send(result);
            ctx2.request_repaint();
        });
        self.loading = Some(Loading {
            title: title.to_string(),
            progress,
            result: rx,
        });
        self.screen = Screen::Loading;
        self.message = None;
    }

    fn poll_loading(&mut self, ctx: &egui::Context) {
        let Some(loading) = &self.loading else { return };
        let Ok(result) = loading.result.try_recv() else {
            return;
        };
        self.loading = None;
        match result {
            Ok(world) => {
                let world = Arc::new(world);
                let inner = world
                    .map
                    .borders
                    .get(1)
                    .or(world.map.borders.first())
                    .map(|b| b.bounds);
                let (cx, cy) =
                    inner.map_or((0.0, 0.0), |b| ((b[0] + b[3]) / 2.0, (b[1] + b[4]) / 2.0));
                self.camera = RtsCamera {
                    target: Vec3::new(cx, cy, world.map.height_at(cx, cy)),
                    yaw: -std::f32::consts::FRAC_PI_2,
                    pitch: 0.95,
                    distance: 4500.0,
                };
                if let Some([x, y, d, yaw, pitch]) = self.start_camera.take() {
                    self.camera.target = Vec3::new(x, y, world.map.height_at(x, y));
                    self.camera.distance = d;
                    self.camera.yaw = yaw.to_radians();
                    self.camera.pitch = pitch.to_radians();
                }
                self.minimap = world.minimap.as_ref().map(|t| {
                    let img = egui::ColorImage::from_rgba_unmultiplied(
                        [t.width as usize, t.height as usize],
                        &t.rgba,
                    );
                    ctx.load_texture("minimap", img, egui::TextureOptions::LINEAR)
                });
                if let Some(r) = self.world_renderer.lock().unwrap().as_mut() {
                    r.set_world(world.clone());
                }
                self.world = Some(world);
                self.paused = false;
                self.screen = Screen::InGame;
            }
            Err(e) => {
                self.message = Some((format!("Could not load the map: {e}"), WARN));
                self.screen = Screen::Menu;
            }
        }
    }

    // ---- screens -----------------------------------------------------------

    fn menu_background(ui: &mut egui::Ui) -> Rect {
        let rect = ui.max_rect();
        let p = ui.painter();
        p.rect_filled(rect, 0.0, Color32::from_rgb(10, 13, 20));
        // soft blue and red "emergency light" glows
        for (pos, color, r) in [
            (
                rect.left_top() + Vec2::new(rect.width() * 0.18, rect.height() * 0.22),
                ACCENT,
                420.0,
            ),
            (
                rect.right_bottom() - Vec2::new(rect.width() * 0.15, rect.height() * 0.2),
                Color32::from_rgb(220, 40, 50),
                360.0,
            ),
        ] {
            for k in 0..14 {
                let t = k as f32 / 14.0;
                p.circle_filled(pos, r * (1.0 - t), color.gamma_multiply(0.012 + 0.01 * t));
            }
        }
        rect
    }

    fn big_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
        let button = egui::Button::new(RichText::new(text).size(22.0).strong())
            .min_size(Vec2::new(320.0, 52.0))
            .corner_radius(6.0);
        ui.add_enabled(enabled, button)
    }

    fn title(ui: &mut egui::Ui, text: &str) {
        ui.label(
            RichText::new(text)
                .size(40.0)
                .strong()
                .color(Color32::WHITE),
        );
    }

    fn show_message(&mut self, ui: &mut egui::Ui) {
        if let Some((m, c)) = &self.message {
            ui.add_space(8.0);
            ui.label(RichText::new(m).color(*c));
        }
    }

    fn menu_screen(&mut self, ui: &mut egui::Ui) {
        let rect = Self::menu_background(ui);
        let ctx = ui.ctx().clone();
        let has_game = self.vfs.is_some();
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(80.0, 60.0))),
            |ui| {
                ui.vertical(|ui| {
                    ui.add_space(20.0);
                    ui.horizontal(|ui| {
                        logo(ui, 46.0);
                        ui.label(
                            RichText::new("OpenEmergency")
                                .size(54.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                    });
                    ui.label(
                        RichText::new("An open-source engine for Emergency 4")
                            .size(18.0)
                            .color(Color32::GRAY),
                    );
                    ui.add_space(40.0);

                    if Self::big_button(ui, "Free Play", has_game).clicked() {
                        self.start_loading(&ctx, "Maps/freeplay.e4m", "Free Play");
                    }
                    ui.add_space(8.0);
                    if Self::big_button(ui, "Campaign", has_game).clicked() {
                        self.screen = Screen::Campaign;
                    }
                    ui.add_space(8.0);
                    if Self::big_button(ui, "Mods", has_game).clicked() {
                        self.screen = Screen::Mods;
                    }
                    ui.add_space(8.0);
                    if Self::big_button(ui, "Options", true).clicked() {
                        self.screen = Screen::Options;
                    }
                    ui.add_space(8.0);
                    if Self::big_button(ui, "Quit", true).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }

                    ui.add_space(24.0);
                    if has_game {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Playing:").color(Color32::GRAY));
                            ui.label(
                                RichText::new(self.active_mod_label())
                                    .strong()
                                    .color(ACCENT),
                            );
                        });
                    } else {
                        ui.label(
                            RichText::new("Emergency 4 was not found on this computer.")
                                .color(WARN),
                        );
                        if ui.button("Choose Emergency 4 folder…").clicked() {
                            self.choose_folder();
                        }
                    }
                    self.show_message(ui);
                });
            },
        );
        ui.painter().text(
            rect.right_bottom() - Vec2::new(16.0, 12.0),
            Align2::RIGHT_BOTTOM,
            format!(
                "v{} · pre-alpha · not affiliated with Sixteen Tons",
                env!("CARGO_PKG_VERSION")
            ),
            FontId::proportional(12.0),
            Color32::from_gray(110),
        );
    }

    fn choose_folder(&mut self) {
        if let Some(dir) = rfd::FileDialog::new()
            .set_title("Emergency 4 folder (with Em4.exe)")
            .pick_folder()
        {
            self.open_game(&dir);
        }
    }

    fn page<R>(
        ui: &mut egui::Ui,
        title: &str,
        content: impl FnOnce(&mut egui::Ui) -> R,
    ) -> (bool, R) {
        let rect = Self::menu_background(ui);
        let mut back = false;
        let r = ui
            .scope_builder(
                egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(80.0, 50.0))),
                |ui| {
                    ui.vertical(|ui| {
                        if ui.button(RichText::new("Back").size(16.0)).clicked() {
                            back = true;
                        }
                        ui.add_space(10.0);
                        Self::title(ui, title);
                        ui.add_space(16.0);
                        content(ui)
                    })
                    .inner
                },
            )
            .inner;
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            back = true;
        }
        (back, r)
    }

    fn campaign_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let missions: Vec<(String, String)> = self
            .missions
            .iter()
            .map(|m| (m.label.clone(), m.path.clone()))
            .collect();
        let (back, choice) = Self::page(ui, "Campaign", |ui| {
            ui.label(
                RichText::new("Missions don't run yet: you can explore each mission's map.")
                    .color(Color32::GRAY),
            );
            ui.add_space(10.0);
            let mut choice = None;
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("missions")
                    .spacing([12.0, 10.0])
                    .show(ui, |ui| {
                        for (i, (label, path)) in missions.iter().enumerate() {
                            let b = egui::Button::new(RichText::new(label).size(17.0))
                                .min_size(Vec2::new(220.0, 40.0));
                            if ui.add(b).clicked() {
                                choice = Some((path.clone(), label.clone()));
                            }
                            if i % 4 == 3 {
                                ui.end_row();
                            }
                        }
                    });
            });
            choice
        });
        if back {
            self.screen = Screen::Menu;
        }
        if let Some((path, label)) = choice {
            self.start_loading(&ctx, &path, &label);
        }
    }

    fn mods_screen(&mut self, ui: &mut egui::Ui) {
        let mods: Vec<(Option<String>, String, String, String)> = std::iter::once((
            None,
            "Emergency 4".to_string(),
            "Sixteen Tons Entertainment".to_string(),
            "The original game without mods.".to_string(),
        ))
        .chain(self.mods.iter().map(|m| {
            let i = m.info.clone().unwrap_or_default();
            (
                Some(m.folder.clone()),
                if i.name.is_empty() {
                    m.folder.clone()
                } else {
                    i.name
                },
                i.author,
                i.comment,
            )
        }))
        .collect();
        let active = self.active_mod.clone();
        let (back, choice) = Self::page(ui, "Mods", |ui| {
            ui.label(
                RichText::new(
                    "Mods are installed with the original ModInstaller. Pick the one to play.",
                )
                .color(Color32::GRAY),
            );
            ui.add_space(10.0);
            let mut choice = None;
            for (folder, name, author, comment) in &mods {
                let selected = *folder == active;
                let frame = egui::Frame::new()
                    .fill(if selected {
                        ACCENT.gamma_multiply(0.25)
                    } else {
                        Color32::from_rgba_premultiplied(30, 34, 44, 200)
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if selected {
                            ACCENT
                        } else {
                            Color32::from_gray(60)
                        },
                    ))
                    .corner_radius(6.0)
                    .inner_margin(12.0);
                let resp = frame
                    .show(ui, |ui| {
                        ui.set_width(520.0);
                        ui.label(RichText::new(name).size(18.0).strong());
                        if !author.is_empty() {
                            ui.label(RichText::new(format!("by {author}")).color(Color32::GRAY));
                        }
                        if !comment.is_empty() {
                            ui.label(RichText::new(comment).small());
                        }
                    })
                    .response
                    .interact(egui::Sense::click());
                if resp.clicked() {
                    choice = Some(folder.clone());
                }
                ui.add_space(6.0);
            }
            choice
        });
        if let Some(c) = choice {
            self.select_mod(c);
            self.message = Some((
                format!("Now playing: {}", self.active_mod_label()),
                Color32::GRAY,
            ));
        }
        if back {
            self.screen = Screen::Menu;
        }
    }

    fn options_screen(&mut self, ui: &mut egui::Ui) {
        let game = self.game.as_ref().map(|g| g.root.display().to_string());
        let error = self.game_error.clone();
        let mut choose = false;
        let mut original = false;
        let mut viewer = false;
        let mut fog = self.fog;
        let (back, _) = Self::page(ui, "Options", |ui| {
            ui.label(
                RichText::new("EMERGENCY 4 FOLDER")
                    .small()
                    .strong()
                    .color(Color32::GRAY),
            );
            match &game {
                Some(g) => ui.label(g),
                None => ui.label(RichText::new("Not found").color(WARN)),
            };
            if let Some(e) = &error {
                ui.label(RichText::new(e).small().color(WARN));
            }
            choose = ui.button("Choose folder…").clicked();
            ui.add_space(16.0);
            ui.label(
                RichText::new("GRAPHICS")
                    .small()
                    .strong()
                    .color(Color32::GRAY),
            );
            ui.checkbox(&mut fog, "Distance fog");
            ui.add_space(16.0);
            ui.label(RichText::new("OTHER").small().strong().color(Color32::GRAY));
            original = ui
                .add_enabled(
                    game.is_some(),
                    egui::Button::new("Start the original Emergency 4"),
                )
                .clicked();
            viewer = ui
                .add_enabled(
                    game.is_some(),
                    egui::Button::new("Model viewer (developer tool)"),
                )
                .clicked();
        });
        self.fog = fog;
        if choose {
            self.choose_folder();
        }
        if original {
            self.launch_original();
        }
        if viewer {
            self.open_viewer(StartupArgs::default());
        }
        if back {
            self.screen = Screen::Menu;
        }
    }

    fn loading_screen(&mut self, ui: &mut egui::Ui) {
        let rect = Self::menu_background(ui);
        let Some(loading) = &self.loading else { return };
        let (p, text) = loading.progress.lock().unwrap().clone();
        let painter = ui.painter();
        painter.text(
            rect.center() - Vec2::new(0.0, 60.0),
            Align2::CENTER_CENTER,
            &loading.title,
            FontId::proportional(36.0),
            Color32::WHITE,
        );
        painter.text(
            rect.center() - Vec2::new(0.0, 20.0),
            Align2::CENTER_CENTER,
            self.active_mod_label(),
            FontId::proportional(16.0),
            ACCENT,
        );
        let bar =
            Rect::from_center_size(rect.center() + Vec2::new(0.0, 30.0), Vec2::new(480.0, 10.0));
        painter.rect_filled(bar, 5.0, Color32::from_gray(40));
        painter.rect_filled(
            Rect::from_min_size(
                bar.min,
                Vec2::new(bar.width() * p.clamp(0.0, 1.0), bar.height()),
            ),
            5.0,
            ACCENT,
        );
        painter.text(
            bar.center_bottom() + Vec2::new(0.0, 18.0),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(14.0),
            Color32::GRAY,
        );
        ui.ctx().request_repaint();
    }

    fn game_screen(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let Some(world) = self.world.clone() else {
            self.screen = Screen::Menu;
            return;
        };

        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.paused = !self.paused;
        }
        if !self.paused {
            self.update_camera(ui, &response, rect, &world);
        }

        let renderer = self.world_renderer.clone();
        let camera = self.camera;
        let aspect = rect.width() / rect.height().max(1.0);
        let opts = WorldDrawOptions { fog: self.fog };
        ui.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                if let Some(r) = renderer.lock().unwrap().as_mut() {
                    r.paint(painter.gl(), &camera, aspect, opts);
                }
            })),
        });
        let (ready, drawn) = self
            .world_renderer
            .lock()
            .unwrap()
            .as_ref()
            .map_or((false, 0), |r| (r.ready, r.drawn_last_frame));

        let painter = ui.painter_at(rect);
        if let Some(e) = &self.renderer_error {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                e,
                FontId::proportional(16.0),
                WARN,
            );
        }
        if !ready {
            painter.rect_filled(rect, 0.0, Color32::from_rgb(10, 13, 20));
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Preparing the world…",
                FontId::proportional(22.0),
                Color32::WHITE,
            );
            ui.ctx().request_repaint();
        }

        // top-left info
        let info = Rect::from_min_size(rect.min + Vec2::new(12.0, 12.0), Vec2::new(300.0, 62.0));
        painter.rect_filled(info, 6.0, PANEL);
        painter.text(
            info.min + Vec2::new(12.0, 10.0),
            Align2::LEFT_TOP,
            world_title(&world),
            FontId::proportional(18.0),
            Color32::WHITE,
        );
        painter.text(
            info.min + Vec2::new(12.0, 36.0),
            Align2::LEFT_TOP,
            self.active_mod_label(),
            FontId::proportional(13.0),
            ACCENT,
        );

        // minimap
        self.draw_minimap(ui, rect, &world);

        // controls hint and stats
        painter.text(
            rect.left_bottom() + Vec2::new(14.0, -12.0),
            Align2::LEFT_BOTTOM,
            "WASD / arrows: move · Q/E: rotate · R/F: tilt · scroll: zoom · right-drag: rotate · Esc: menu",
            FontId::proportional(13.0),
            Color32::from_gray(235),
        );
        painter.text(
            rect.right_top() + Vec2::new(-14.0, 14.0),
            Align2::RIGHT_TOP,
            format!("{} objects · {} drawn", world.stats.instances, drawn),
            FontId::proportional(12.0),
            Color32::from_gray(235),
        );

        if self.paused {
            self.pause_menu(ui, rect);
        } else {
            ui.ctx().request_repaint();
        }
    }

    fn update_camera(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: Rect,
        world: &WorldAsset,
    ) {
        let (dt, keys, scroll, pointer, focused) = ui.input(|i| {
            let k = |a: Key, b: Key| i.key_down(a) || i.key_down(b);
            (
                i.stable_dt.min(0.05),
                [
                    k(Key::W, Key::ArrowUp),
                    k(Key::S, Key::ArrowDown),
                    k(Key::A, Key::ArrowLeft),
                    k(Key::D, Key::ArrowRight),
                    i.key_down(Key::Q),
                    i.key_down(Key::E),
                    i.key_down(Key::R),
                    i.key_down(Key::F),
                ],
                i.smooth_scroll_delta.y,
                i.pointer.hover_pos(),
                i.focused,
            )
        });
        let cam = &mut self.camera;
        let (forward, right) = cam.ground_axes();
        let speed = cam.distance * 1.1 * dt;
        let mut mv = Vec3::ZERO;
        if keys[0] {
            mv += forward;
        }
        if keys[1] {
            mv -= forward;
        }
        if keys[2] {
            mv -= right;
        }
        if keys[3] {
            mv += right;
        }
        // scroll at the screen edge, like the original
        if let (Some(p), true) = (pointer, focused) {
            if rect.contains(p) && !response.dragged() {
                let edge = 6.0;
                if p.x < rect.left() + edge {
                    mv -= right;
                }
                if p.x > rect.right() - edge {
                    mv += right;
                }
                if p.y < rect.top() + edge {
                    mv += forward;
                }
                if p.y > rect.bottom() - edge {
                    mv -= forward;
                }
            }
        }
        cam.target += mv * speed;
        if keys[4] {
            cam.yaw += 1.6 * dt;
        }
        if keys[5] {
            cam.yaw -= 1.6 * dt;
        }
        if keys[6] {
            cam.pitch += 0.8 * dt;
        }
        if keys[7] {
            cam.pitch -= 0.8 * dt;
        }
        if response.dragged_by(egui::PointerButton::Secondary)
            || response.dragged_by(egui::PointerButton::Middle)
        {
            let d = response.drag_delta();
            cam.yaw -= d.x * 0.006;
            cam.pitch += d.y * 0.004;
        }
        if response.dragged_by(egui::PointerButton::Primary) {
            let d = response.drag_delta();
            let scale = cam.distance * 0.0012;
            cam.target += right * (-d.x * scale) + forward * (d.y * scale);
        }
        if response.hovered() && scroll != 0.0 {
            cam.distance *= (-scroll * 0.0018).exp();
        }
        cam.pitch = cam.pitch.clamp(0.35, 1.5);
        cam.distance = cam
            .distance
            .clamp(RtsCamera::MIN_DISTANCE, RtsCamera::MAX_DISTANCE);
        if let Some(b) = world
            .map
            .borders
            .get(1)
            .or(world.map.borders.first())
            .map(|b| b.bounds)
        {
            cam.target.x = cam.target.x.clamp(b[0], b[3]);
            cam.target.y = cam.target.y.clamp(b[1], b[4]);
        }
        let ground = world.map.height_at(cam.target.x, cam.target.y);
        cam.target.z += (ground - cam.target.z) * (dt * 8.0).min(1.0);
    }

    fn draw_minimap(&mut self, ui: &mut egui::Ui, rect: Rect, world: &WorldAsset) {
        let Some(tex) = &self.minimap else { return };
        let [tw, th] = tex.resolution();
        let max = 220.0;
        let (w, h) = if tw >= th {
            (max, max * th as f32 / tw as f32)
        } else {
            (max * tw as f32 / th as f32, max)
        };
        let map_rect = Rect::from_min_size(
            rect.right_bottom() - Vec2::new(w + 14.0, h + 14.0),
            Vec2::new(w, h),
        );
        let painter = ui.painter();
        painter.rect_filled(map_rect.expand(4.0), 6.0, PANEL);
        painter.image(
            tex.id(),
            map_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        let b = world.map.bounds();
        let to_map = |x: f32, y: f32| {
            Pos2::new(
                map_rect.left() + (x - b[0]) / (b[3] - b[0]) * w,
                map_rect.top() + (b[4] - y) / (b[4] - b[1]) * h,
            )
        };
        let c = to_map(self.camera.target.x, self.camera.target.y);
        let (forward, right) = self.camera.ground_axes();
        // rough footprint of what the camera sees
        let reach = self.camera.distance * 0.55;
        let t = self.camera.target;
        let corner = |f: f32, r: f32| {
            let p = t + forward * (f * reach) + right * (r * reach);
            to_map(p.x, p.y)
        };
        let quad = vec![
            corner(-0.6, -0.8),
            corner(-0.6, 0.8),
            corner(1.0, 1.3),
            corner(1.0, -1.3),
        ];
        painter.add(egui::Shape::convex_polygon(
            quad,
            Color32::from_white_alpha(28),
            Stroke::new(1.5, Color32::WHITE),
        ));
        painter.circle_filled(c, 3.5, ACCENT);

        let resp = ui.interact(
            map_rect,
            ui.scope_id().with("minimap"),
            egui::Sense::click_and_drag(),
        );
        if let Some(p) = resp
            .interact_pointer_pos()
            .filter(|_| resp.clicked() || resp.dragged())
        {
            let x = b[0] + (p.x - map_rect.left()) / w * (b[3] - b[0]);
            let y = b[4] - (p.y - map_rect.top()) / h * (b[4] - b[1]);
            self.camera.target.x = x;
            self.camera.target.y = y;
        }
    }

    fn pause_menu(&mut self, ui: &mut egui::Ui, rect: Rect) {
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_black_alpha(140));
        let ctx = ui.ctx().clone();
        egui::Area::new(egui::Id::unique("pause"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(8.0)
                    .inner_margin(24.0)
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new("Paused").size(28.0).strong());
                            ui.add_space(14.0);
                            if Self::big_button(ui, "Resume", true).clicked() {
                                self.paused = false;
                            }
                            ui.add_space(6.0);
                            if Self::big_button(ui, "Main menu", true).clicked() {
                                self.paused = false;
                                self.screen = Screen::Menu;
                            }
                            ui.add_space(6.0);
                            if Self::big_button(ui, "Quit game", true).clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    });
            });
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let ready = match self.screen {
            Screen::InGame => self
                .world_renderer
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|r| r.ready),
            Screen::Loading | Screen::Viewer => false,
            _ => true,
        };
        let Some(job) = self.screenshot.as_mut() else {
            return;
        };
        let shot = job.result.lock().unwrap().take();
        if let Some(image) = shot {
            let [w, h] = image.resolution();
            let bytes: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_array()).collect();
            match image::save_buffer(
                &job.path,
                &bytes,
                w as u32,
                h as u32,
                image::ColorType::Rgba8,
            ) {
                Ok(()) => println!("screenshot saved to {}", job.path.display()),
                Err(e) => eprintln!("could not save screenshot: {e}"),
            }
            self.screenshot = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if ready {
            job.frames += 1;
        }
        if job.frames >= 6 && !job.requested {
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

fn world_title(world: &WorldAsset) -> String {
    let n = &world.name;
    if n == "freeplay" {
        "Free Play".into()
    } else if let Some(m) = n.strip_prefix('m').and_then(|x| x.parse::<u32>().ok()) {
        format!("Mission {m}")
    } else if let Some(m) = n.strip_prefix('d').and_then(|x| x.parse::<u32>().ok()) {
        format!("Deluxe mission {m}")
    } else {
        n.clone()
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_loading(&ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| match self.screen {
                Screen::Menu => self.menu_screen(ui),
                Screen::Campaign => self.campaign_screen(ui),
                Screen::Mods => self.mods_screen(ui),
                Screen::Options => self.options_screen(ui),
                Screen::Loading => self.loading_screen(ui),
                Screen::InGame => self.game_screen(ui),
                Screen::Viewer => {
                    let back = self.viewer.as_mut().is_some_and(|v| v.show(ui));
                    if back {
                        self.screen = Screen::Options;
                    }
                }
            });
        self.handle_screenshot(&ctx);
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
        if let Some(gl) = gl {
            if let Some(r) = self.world_renderer.lock().unwrap().as_mut() {
                r.destroy(gl);
            }
            if let Some(v) = self.viewer.as_mut() {
                v.destroy(gl);
            }
        }
    }
}

pub fn logo(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let r = size / 2.0;
    p.circle_filled(c, r, ACCENT.gamma_multiply(0.25));
    p.circle_filled(c, r * 0.68, ACCENT.gamma_multiply(0.5));
    p.circle_filled(c, r * 0.42, Color32::from_rgb(170, 205, 255));
}

fn style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.all_styles_mut(|s| {
        s.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.6);
        s.visuals.hyperlink_color = ACCENT;
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
    });
}
