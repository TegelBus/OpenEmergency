//! The OpenEmergency game shell: main menu, mods, options, loading screen
//! and the game view.

use crate::events::Difficulty;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{self, channel, Receiver};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Align2, Color32, FontId, Key, Pos2, Rect, RichText, Stroke, Vec2};
use eframe::{egui_glow, glow};
use glam::{Vec2 as V2, Vec3};
use oe_assets::{
    load_person, load_vehicle, load_world, personnel_catalog, unit_catalog, PersonAsset,
    TextureCache, UnitEntry, VehicleAsset, WorldAsset,
};
use oe_vfs::{GameInstall, InstalledMod, Vfs};
use std::collections::{HashMap, VecDeque};

#[path = "aerial.rs"]
mod aerial;
#[path = "bridge.rs"]
pub mod bridge;
use aerial::window_in_reach;
#[path = "audit.rs"]
mod audit;
#[path = "awards.rs"]
mod awards;
#[path = "boats.rs"]
mod boats;
#[path = "campaign.rs"]
mod campaign;
#[path = "crane.rs"]
pub mod crane;
#[path = "crew_panel.rs"]
mod crew_panel;
/// Traffic lights, level crossings and trains.
#[path = "crossings.rs"]
mod crossings;
#[path = "deeds.rs"]
mod deeds;
#[path = "dozer.rs"]
mod dozer;
#[path = "fear.rs"]
pub mod fear;
#[path = "film.rs"]
mod film;
#[path = "fire_plane.rs"]
pub mod fire_plane;
#[path = "fleet.rs"]
mod fleet;
#[path = "foes.rs"]
pub mod foes;
#[path = "helpers.rs"]
pub mod helpers;
#[path = "houses.rs"]
pub mod houses;
#[path = "hud_game.rs"]
mod hud_game;
#[path = "hud_modern.rs"]
mod hud_modern;
#[path = "incidents.rs"]
mod incidents;
#[path = "lessons.rs"]
mod lessons;
#[path = "net.rs"]
pub mod net;
#[path = "news.rs"]
mod news;
#[path = "play.rs"]
mod play;
#[path = "players.rs"]
pub mod players;
#[path = "rarities.rs"]
mod rarities;
#[path = "rope.rs"]
pub mod rope;
#[path = "round.rs"]
mod round;
#[path = "save.rs"]
mod save;
#[path = "sky.rs"]
mod sky;
#[path = "street.rs"]
pub mod street;
#[path = "tactics.rs"]
mod tactics;
#[path = "talk.rs"]
mod talk;
#[path = "target_menu.rs"]
mod target_menu;

use crate::actions::Action;
use crate::persons::{self, Person, Task};
use crate::script_host::{self, Commands, Constants, LoadHost, Requests, ScriptWorld, FLOOR_ID};
use crate::things;
use crate::units::{self, Vehicle};
use crate::viewer::{self, StartupArgs};
use crate::world_renderer::{FrameScene, Ring, RtsCamera, WorldDrawOptions, WorldRenderer};

pub const ACCENT: Color32 = Color32::from_rgb(47, 128, 255);
const WARN: Color32 = Color32::from_rgb(240, 190, 60);
const PANEL: Color32 = Color32::from_rgba_premultiplied(14, 18, 26, 225);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Menu,
    Freeplay,
    Multiplayer,
    Campaign,
    Saves,
    Mods,
    Options,
    Loading,
    InGame,
    Viewer,
}

struct Loading {
    /// The game's own picture for this map.
    picture: Option<egui::TextureHandle>,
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

/// How high a patient lies on the stretcher.
const STRETCHER_HEIGHT: f32 = 45.0;

/// A mod on its way into the game folder.
struct Installing {
    root: PathBuf,
    result: mpsc::Receiver<Result<String, String>>,
    /// How far a package is unpacked.
    percent: Option<Arc<AtomicU32>>,
}

pub struct App {
    gl: Option<Arc<glow::Context>>,
    game: Option<GameInstall>,
    game_error: Option<String>,
    mods: Vec<InstalledMod>,
    active_mod: Option<String>,
    vfs: Option<Arc<Vfs>>,
    /// The missions of the campaign, and those that went well before.
    campaign: Vec<campaign::CampaignMission>,
    missions_done: std::collections::BTreeSet<String>,
    /// The best result of every mission, 0..1.
    best: std::collections::BTreeMap<String, f32>,
    awards: Vec<awards::Award>,
    /// Seconds on this map.
    played: f32,
    /// Until one of the injured moans.
    moan: f32,
    /// The mission being played, and what its script keeps.
    run: Option<campaign::MissionRun>,
    state: crate::mission::MissionState,
    /// Everything the game says, by id.
    texts: Arc<campaign::Texts>,
    /// Actors a script took off the map.
    leaving: Vec<i64>,

    screen: Screen,
    message: Option<(String, Color32)>,
    /// A mod being copied into the game folder, and that game folder.
    installing: Option<Installing>,

    loading: Option<Loading>,
    world: Option<Arc<WorldAsset>>,
    world_renderer: Arc<Mutex<Option<WorldRenderer>>>,
    renderer_error: Option<String>,
    camera: RtsCamera,
    paused: bool,
    fog: bool,
    shadows: bool,
    /// Finer textures.
    sharper: bool,
    /// Being made for the whole map, from the pause menu.
    sharpen_all: bool,
    /// The player is asked whether that should be done.
    sharpen_ask: bool,
    /// Games, mods and maps that need no asking any more.
    sharpen_known: Vec<String>,
    /// 0 = as the original, 1 = enhanced, 2 = that with the best shadows
    /// and edges.
    quality: u8,
    minimap: Option<egui::TextureHandle>,

    // units
    catalog: Vec<UnitEntry>,
    unit_icons: HashMap<String, egui::TextureHandle>,
    department: usize,
    vehicles: Vec<Vehicle>,
    vehicle_assets: HashMap<String, Arc<VehicleAsset>>,
    vehicle_textures: Option<TextureCache>,
    selected: Option<u32>,
    persons: Vec<Person>,
    selected_persons: Vec<u32>,
    /// Who sits here, or whose order is carried out right now.
    player: u8,
    /// The others who play along.
    seats: Vec<players::Seat>,
    /// True while another player sits in the seat for a moment.
    borrowed_seat: bool,
    /// Supervisor lines spoken while a seat was borrowed.
    seat_comments: Vec<(String, String)>,
    /// How long units somebody has stand unused (seconds), and when to look.
    unused: HashMap<u32, f32>,
    free_wait: f32,
    /// Whatever is said now is about the city, for all who play along.
    simulating: bool,
    /// Multiplayer session over `iroh` (host or watching guest).
    net: net::Net,
    /// An order is being given.
    ordering: bool,
    personnel: Vec<UnitEntry>,
    person_assets: HashMap<String, Option<Arc<PersonAsset>>>,
    animations: oe_assets::person::AnimationCache,
    portraits: HashMap<String, egui::TextureHandle>,
    /// The used part of each unit icon and portrait (they are padded).
    icon_content: HashMap<egui::TextureId, Vec2>,
    test_unload: bool,
    commands: Option<Commands>,
    consts: Option<Constants>,
    fires: crate::fire::Fires,
    /// Seconds until the next freeplay incident.
    /// Who the player wants along in a kind of unit, by its key.
    crews: HashMap<String, Vec<String>>,
    /// How many of the chosen unit to send.
    send_count: usize,
    next_incident: f32,
    /// Seconds without any event.
    quiet: f32,
    /// Seconds since the last event of free play.
    since_incident: f32,
    /// How much more time there is between events than the game says:
    /// an index into `street::PACES`.
    pace: usize,
    /// All events there are, also those a mod turned off.
    everything: bool,
    difficulty: Difficulty,
    /// Free play until it gets too much.
    challenge: bool,
    /// What the base of the player has, by unit key.
    fleet: HashMap<String, u32>,
    last_clock: f32,
    /// Part of a point, in a challenge.
    points: f32,
    finish: Option<fleet::Finish>,
    test_ignite: bool,
    /// (test) run the rescue chain up to this stage.
    test_stage: u8,
    /// (test) "police", "hose" or "accident".
    test_scenario: Option<String>,
    /// (test) start at this time of day.
    test_time: Option<f32>,
    lamps: crate::daylight::Lamps,
    lightning: crate::daylight::Lightning,
    test_look: Option<V2>,
    /// How the hose of a person lies, from pump or hydrant.
    hose_ways: HashMap<u32, Vec<V2>>,
    /// Seconds since people last looked round for danger.
    fear: f32,
    /// The camera a test puts down itself.
    test_view: Option<RtsCamera>,
    /// Patients brought to hospital.
    rescued: usize,
    street: street::Street,
    objectives: Vec<(String, bool)>,
    /// The order menu at the mouse, and the press that may open it.
    target_menu: Option<target_menu::TargetMenu>,
    menu_press: Option<(Pos2, f64)>,
    menu_opened: bool,
    /// The pause menu shows the callouts one can start.
    choosing: bool,
    /// Models of equipment, by file name.
    tools: HashMap<String, Option<Arc<oe_assets::ModelAsset>>>,
    map_path: String,
    map_title: String,
    /// Continue this saved game once its map is loaded.
    pending_save: Option<Box<save::Save>>,
    script_events: Vec<tactics::ScriptEvent>,
    ctrl: bool,
    audio: crate::audio::Audio,
    dummies: Vec<script_host::Dummy>,
    /// The last one cut out of something: the thing and who.
    freed: Option<(i64, u32)>,
    things: things::Things,
    next_sound: i64,
    /// Seconds until script-made objects act again.
    dummy_wait: f32,
    /// Civilian prototypes of the game and mod, once looked up.
    civilians: Option<Vec<String>>,
    incident_rng: crate::particles::Rng,
    test_extinguish: bool,
    test_alarm: Option<String>,
    /// Houses the crews have been in: roof off, door open.
    open_houses: std::collections::HashSet<usize>,
    locks: houses::Locks,
    /// The locked door under the mouse: house and child.
    door_under_mouse: std::cell::Cell<Option<(i64, i64)>>,
    /// (test) how long to follow the alarmed vehicles, in seconds
    test_secs: u32,
    warned: std::collections::HashSet<String>,
    unknown: std::collections::BTreeSet<String>,
    command_icons: HashMap<String, Option<egui::TextureHandle>>,
    /// A command waiting for the player to click its target.
    targeting: Option<String>,
    /// Where a left-drag selection box started (screen position).
    drag_start: Option<Pos2>,
    /// More vehicles in the selection (box select), next to `selected`.
    group: Vec<u32>,
    /// The six unit groups of the game (filled by Ctrl+1…6 or scripts).
    groups: [Vec<u32>; 6],
    /// A help text window from a script, and how long it stays.
    help_text: Option<(String, f32)>,
    /// The freeplay mission script (`Scripts/Game/Mission/fp_freeplay.script`).
    mission: Option<oe_script::Program>,
    /// The original HUD and its state.
    hud: hud_game::HudState,
    /// 1, 2 or 3 (the speed buttons).
    game_speed: u8,
    /// The pause speed button (the game stops, the menu stays closed).
    paused_by_speed: bool,
    /// Index into `catalog` of the unit being ordered (waiting for a click).
    placing: Option<usize>,
    next_id: u32,
    sim_time: f32,
    /// Vehicles that have had it, and are about to explode.
    doomed: Vec<u32>,
    /// Where the last order went, and how long ago.
    order_marker: Option<(Vec3, f32)>,
    /// Free play: incidents happen on their own.
    freeplay: bool,
    /// Between two missions of the campaign: free play with tasks.
    round: Option<round::Round>,
    /// The one that begins when the map has been loaded.
    next_round: Option<round::Round>,
    ctx: egui::Context,
    /// Where the last incident was reported, and when.
    incident_marker: Option<(V2, f32)>,
    toast: Option<(String, f32)>,
    supervisor: film::Supervisor,
    /// A film on a texture of the world, by the texture's file name.
    projection: Option<(String, film::Player)>,
    projected: Option<(String, Arc<oe_formats::mpeg::Picture>)>,
    /// A film over the whole screen.
    scene: Option<film::Player>,
    /// The same mission once more: no film before it.
    again: bool,
    /// The view on the rallying point.
    home_view: Option<RtsCamera>,
    /// The moving background of the menu, if the game has one.
    backdrop: Option<Option<film::Player>>,
    /// What a passer-by just said.
    said: Option<talk::Said>,
    test_spawn: Vec<String>,
    test_sim: f32,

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
            campaign: Vec::new(),
            missions_done: Default::default(),
            best: Default::default(),
            awards: Vec::new(),
            played: 0.0,
            moan: 0.0,
            run: None,
            state: Default::default(),
            texts: Default::default(),
            leaving: Vec::new(),
            screen: Screen::Menu,
            message: None,
            installing: None,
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
            shadows: true,
            sharper: true,
            sharpen_all: false,
            sharpen_ask: false,
            sharpen_known: Vec::new(),
            quality: match args.classic {
                true => 0,
                // most Macs do without a graphics card of their own
                false if cfg!(target_os = "macos") => 1,
                false => 2,
            },
            minimap: None,
            catalog: Vec::new(),
            unit_icons: HashMap::new(),
            department: 0,
            vehicles: Vec::new(),
            vehicle_assets: HashMap::new(),
            vehicle_textures: None,
            selected: None,
            persons: Vec::new(),
            selected_persons: Vec::new(),
            player: 0,
            seats: Vec::new(),
            borrowed_seat: false,
            seat_comments: Vec::new(),
            unused: HashMap::new(),
            free_wait: 0.0,
            simulating: false,
            net: net::Net::from_args(&args),
            ordering: false,
            personnel: Vec::new(),
            person_assets: HashMap::new(),
            animations: Default::default(),
            portraits: HashMap::new(),
            icon_content: HashMap::new(),
            test_unload: args.unload,
            commands: None,
            consts: None,
            fires: crate::fire::Fires::empty(),
            crews: HashMap::new(),
            send_count: 1,
            next_incident: 45.0,
            quiet: 0.0,
            since_incident: 0.0,
            pace: 0,
            everything: false,
            difficulty: Default::default(),
            challenge: false,
            fleet: HashMap::new(),
            last_clock: 0.0,
            points: 0.0,
            finish: None,
            test_ignite: args.ignite,
            test_stage: args.rescue,
            test_scenario: args.scenario.clone(),
            test_time: args.time.as_deref().and_then(sky::time_of_day),
            lamps: Default::default(),
            lightning: Default::default(),
            test_look: None,
            hose_ways: HashMap::new(),
            fear: 0.0,
            test_view: None,
            rescued: 0,
            street: Default::default(),
            objectives: Vec::new(),
            target_menu: None,
            menu_press: None,
            menu_opened: false,
            choosing: false,
            tools: HashMap::new(),
            map_path: String::new(),
            map_title: String::new(),
            pending_save: None,
            script_events: Vec::new(),
            ctrl: false,
            audio: if args.screenshot.is_some() {
                crate::audio::Audio::silent()
            } else {
                crate::audio::Audio::new()
            },
            dummies: Vec::new(),
            freed: None,
            things: Default::default(),
            next_sound: 0,
            dummy_wait: 0.0,
            civilians: None,
            incident_rng: crate::particles::Rng::from_clock(),
            test_extinguish: args.extinguish,
            test_alarm: args.alarm.clone(),
            open_houses: Default::default(),
            locks: Default::default(),
            door_under_mouse: Default::default(),
            test_secs: args.sim_seconds as u32,
            warned: Default::default(),
            unknown: Default::default(),
            command_icons: HashMap::new(),
            targeting: None,
            drag_start: None,
            group: Vec::new(),
            groups: Default::default(),
            help_text: None,
            mission: None,
            hud: hud_game::HudState {
                modern: !args.classic,
                dutch: crate::glyphs::dutch(),
                ..Default::default()
            },
            game_speed: 1,
            paused_by_speed: false,
            placing: None,
            next_id: 1,
            sim_time: 0.0,
            doomed: Vec::new(),
            order_marker: None,
            freeplay: false,
            round: None,
            next_round: None,
            ctx: cc.egui_ctx.clone(),
            incident_marker: None,
            toast: None,
            supervisor: Default::default(),
            projection: None,
            projected: None,
            scene: None,
            again: false,
            home_view: None,
            backdrop: None,
            said: None,
            test_spawn: args.spawn.clone(),
            test_sim: args.sim_seconds,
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

        if let Some(v) = stored("volume").and_then(|v| v.parse::<f32>().ok()) {
            app.audio.volume = v.clamp(0.0, 1.0);
        }
        if let Some(d) = stored("dutch_names") {
            app.hud.dutch = d == "true";
        }
        if !args.classic && stored("modern_hud").as_deref() == Some("false") {
            app.hud.modern = false;
        }

        if !args.classic {
            if let Some(n) = stored("quality").and_then(|n| n.parse().ok()) {
                app.quality = n;
            }
        }
        if let Some(n) = std::env::var("OE_QUALITY")
            .ok()
            .and_then(|n| n.parse().ok())
        {
            app.quality = n;
        }
        let pace = std::env::var("OE_PACE").ok().or_else(|| stored("pace"));
        if let Some(n) = pace.and_then(|n| n.parse::<usize>().ok()) {
            app.pace = n.min(street::PACES.len() - 1);
        }
        let all = std::env::var("OE_ALL")
            .ok()
            .or_else(|| stored("all_events"));
        app.everything = all.as_deref() == Some("true");
        app.fog = stored("fog").as_deref() != Some("false");
        if let Some(all) = stored("sharpen_known") {
            app.sharpen_known = all.lines().map(String::from).collect();
        }
        app.sharper = stored("sharper").as_deref() != Some("false");
        app.shadows = stored("shadows").as_deref() != Some("false");

        if let Some(n) = stored("difficulty").and_then(|n| n.parse::<usize>().ok()) {
            app.difficulty = Difficulty::ALL.get(n).map_or(app.difficulty, |l| l.0);
        }
        if let Some(done) = stored("missions_done") {
            app.missions_done = done.split_whitespace().map(str::to_string).collect();
        }
        // `OE_RESULTS` for tests
        let best = std::env::var("OE_RESULTS").ok();
        if let Some(best) = best.or_else(|| stored("mission_results")) {
            let one = |s: &str| {
                let (name, k) = s.split_once('=')?;
                Some((name.to_string(), k.parse().ok()?))
            };
            app.best = best.split_whitespace().filter_map(one).collect();
        }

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
        } else if let Some(name) = &args.load {
            app.load_game(&cc.egui_ctx, name);
        } else if let Some(map) = &args.start_map {
            if let Some(n) = map.strip_prefix("round").and_then(|n| n.parse().ok()) {
                app.start_round(&cc.egui_ctx, n);
                return app;
            }
            let path = if map.eq_ignore_ascii_case("freeplay") {
                "Maps/freeplay.e4m".to_string()
            } else if map.contains('/') {
                map.clone()
            } else {
                format!("Maps/{map}.e4m")
            };
            app.start_loading(&cc.egui_ctx, &path, map);
        } else if let Some(film) = args.screen.as_ref().and_then(|s| s.strip_prefix("film:")) {
            app.show_film(film);
        } else if let Some(screen) = &args.screen {
            app.screen = match screen.as_str() {
                "freeplay" => Screen::Freeplay,
                "multiplayer" => Screen::Multiplayer,
                "campaign" => Screen::Campaign,
                "saves" => Screen::Saves,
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

        let specs = vfs.read("Specs/campaign.xml").unwrap_or_default();
        self.campaign = campaign::read_campaign(&oe_formats::modinfo::decode_text(&specs))
            .into_iter()
            .filter(|m| vfs.exists(&m.map) && vfs.exists(&m.script))
            .collect();
        self.texts = Arc::new(campaign::load_texts(&vfs));
        self.load_awards(&vfs);
        self.vfs = Some(Arc::new(vfs));
        self.backdrop = None;
        self.hud.textures.clear();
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
        self.map_path = map_path.to_string();
        self.map_title = title.to_string();
        self.pending_save = None;
        self.round = self.next_round.take();
        self.freeplay = self.round.is_some() || map_path.to_lowercase().contains("freeplay");
        self.incident_marker = None;
        self.said = None;
        self.supervisor.silence();
        let progress = Arc::new(Mutex::new((0.0, "Starting".to_string())));
        let picture = loading_picture(ctx, &vfs, map_path);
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
            picture,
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
                if self.mission_of(&self.map_path).is_some() {
                    if let Some(c) = world.map.camera {
                        self.camera = crate::mission::View::from(c).camera(&world.map);
                    }
                }
                self.home_view = Some(self.camera);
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
                self.world = Some(world);
                self.paused = false;
                self.screen = Screen::InGame;
                self.start_session(ctx);
                if let Some(save) = self.pending_save.take() {
                    self.restore(*save);
                } else if self.is_hosting() {
                    // a new game: the friends who are there come along
                    self.state.together = true;
                    self.net_send_snapshot(None);
                } else if self.screenshot.is_none() {
                    let film = self.run.as_ref().map(|r| r.info.video.clone());
                    if let Some(f) = film.filter(|f| !f.is_empty() && !self.again) {
                        self.show_film(&f);
                    }
                }
                self.again = false;
                self.sharpen_all = false;
                self.sharpen_ask = self.sharper
                    && self.freeplay
                    && (self.screenshot.is_none() || std::env::var("OE_INTRO").is_ok())
                    && !self.is_guest()
                    && !self.is_hosting()
                    && self.can_sharpen()
                    && !self.sharpen_known.contains(&self.sharpen_key());
                self.paused |= self.sharpen_ask;
                self.test_run();
                if let Some(r) = self.world_renderer.lock().unwrap().as_mut() {
                    if let Some(world) = &self.world {
                        r.set_world(world.clone());
                    }
                }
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
        self.menu_film(ui, rect);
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
                        self.screen = Screen::Freeplay;
                    }
                    ui.add_space(8.0);
                    if Self::big_button(ui, "Multiplayer", has_game).clicked() {
                        self.screen = Screen::Multiplayer;
                    }
                    ui.add_space(8.0);
                    if Self::big_button(ui, "Load game", has_game).clicked() {
                        self.screen = Screen::Saves;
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

    /// `package`: an `.e4mod` file, not an unpacked folder.
    fn install_mod(&mut self, ctx: &egui::Context, package: bool) {
        let Some(game) = self.game.clone() else {
            return;
        };
        let picked = match package {
            true => rfd::FileDialog::new()
                .set_title("Mod package")
                .add_filter("Emergency 4 mod", &["e4mod", "E4MOD"])
                .pick_file(),
            false => rfd::FileDialog::new()
                .set_title("Unpacked mod folder")
                .pick_folder(),
        };
        let Some(source) = picked else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let percent = Arc::new(AtomicU32::new(0));
        self.installing = Some(Installing {
            root: game.root.clone(),
            result: rx,
            percent: package.then(|| percent.clone()),
        });
        self.message = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut progress = |done: f32| {
                let now = (done * 100.0) as u32;
                if percent.swap(now, Relaxed) != now {
                    ctx.request_repaint();
                }
            };
            let result = game.install_mod(&source, &mut progress);
            let _ = tx.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    fn poll_install(&mut self) {
        let Some(Installing { root, result, .. }) = &self.installing else {
            return;
        };
        let result = match result.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("installing stopped".to_string()),
        };
        // the player may have chosen another game folder in the meantime
        if let Some(game) = self.game.as_ref().filter(|g| &g.root == root) {
            self.mods = game.mods();
        }
        self.installing = None;
        self.message = Some(match result {
            Ok(name) => (format!("Installed: {name}"), Color32::GRAY),
            Err(e) => (format!("Could not install the mod: {e}"), WARN),
        });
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
        self.poll_install();
        let active = self.active_mod.clone();
        let installing = self.installing.is_some();
        let percent = self.installing.as_ref().and_then(|i| i.percent.as_ref());
        let percent = percent.map(|p| p.load(Relaxed));
        let message = self.message.clone();
        let mut install = None;
        let (back, choice) = Self::page(ui, "Mods", |ui| {
            ui.label(
                RichText::new(
                    "Pick the mod to play. A downloaded mod (.e4mod) can be installed right here.",
                )
                .color(Color32::GRAY),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for (text, package) in [("Install .e4mod…", true), ("Install mod folder…", false)]
                {
                    let button = ui.add_enabled(!installing, egui::Button::new(text));
                    if button.clicked() {
                        install = Some(package);
                    }
                }
                if installing {
                    ui.spinner();
                    ui.label(match percent {
                        Some(p) => format!("Installing the mod… {p}%"),
                        None => "Copying the mod…".to_string(),
                    });
                } else if let Some((text, color)) = &message {
                    ui.label(RichText::new(text).color(*color));
                }
            });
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
        if let Some(package) = install {
            let ctx = ui.ctx().clone();
            self.install_mod(&ctx, package);
        }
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
        let (mut original, mut intro) = (false, false);
        let mut viewer = false;
        let mut fog = self.fog;
        let mut shadows = self.shadows;
        let mut quality = self.quality;
        let mut full = Self::is_fullscreen(ui.ctx());
        let was_full = full;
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
            ui.checkbox(&mut full, "Fullscreen (F11 or Alt+Enter)");
            ui.horizontal(|ui| {
                for (k, name, what) in [
                    (0, "Original look", "As the game always looked."),
                    (
                        1,
                        "Enhanced",
                        "Ambient occlusion, glow, filmic colours, real water and wet streets.",
                    ),
                    (
                        2,
                        "Best",
                        "Enhanced, with soft shadows and smooth edges. For a good graphics card.",
                    ),
                ] {
                    ui.selectable_value(&mut quality, k, name)
                        .on_hover_text(what);
                }
            });
            ui.checkbox(&mut fog, "Distance fog");
            ui.checkbox(&mut shadows, "Shadows");
            ui.checkbox(&mut self.sharper, "Sharper textures")
                .on_hover_text("Uses finer textures. Make them once with the button in the pause menu; they are kept. Turning this off counts from the next map on.");
            ui.add(
                egui::Slider::new(&mut self.audio.volume, 0.0..=1.0)
                    .show_value(false)
                    .text("Sound"),
            );
            ui.checkbox(&mut self.hud.dutch, "Dutch names on the buttons");
            ui.checkbox(&mut self.hud.modern, "Modern HUD")
                .on_hover_text(
                    "The game's HUD layout in a clean modern look. Off = the original look.",
                );
            ui.add_space(16.0);
            ui.label(
                RichText::new("TIME BETWEEN INCIDENTS (ENDLESS GAME)")
                    .small()
                    .strong()
                    .color(Color32::GRAY),
            );
            ui.horizontal(|ui| {
                for (k, (name, what, _)) in street::PACES.iter().enumerate() {
                    ui.selectable_value(&mut self.pace, k, *name)
                        .on_hover_text(*what);
                }
            });
            ui.add_space(16.0);
            ui.label(
                RichText::new("WHICH INCIDENTS (ENDLESS GAME)")
                    .small()
                    .strong()
                    .color(Color32::GRAY),
            );
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.everything, false, "As the game or mod chose")
                    .on_hover_text("Many mods turn some kinds of incidents off.");
                ui.selectable_value(&mut self.everything, true, "Everything")
                    .on_hover_text(
                        "Every kind there is, also those turned off, and zombies and fireworks on any day.",
                    );
            });
            ui.add_space(16.0);
            ui.label(RichText::new("OTHER").small().strong().color(Color32::GRAY));
            original = ui
                .add_enabled(
                    game.is_some(),
                    egui::Button::new("Start the original Emergency 4"),
                )
                .clicked();
            intro = ui
                .add_enabled(game.is_some(), egui::Button::new("Watch the intro"))
                .clicked();
            viewer = ui
                .add_enabled(
                    game.is_some(),
                    egui::Button::new("Model viewer (developer tool)"),
                )
                .clicked();
        });
        self.fog = fog;
        self.shadows = shadows;
        self.quality = quality;
        if full != was_full {
            Self::set_fullscreen(ui.ctx(), full);
        }
        if choose {
            self.choose_folder();
        }
        if original {
            self.launch_original();
        }
        if intro {
            self.show_film("Video/intro.mpg");
        }
        if viewer {
            self.open_viewer(StartupArgs::default());
        }
        if back {
            self.screen = Screen::Menu;
        }
    }

    fn is_fullscreen(ctx: &egui::Context) -> bool {
        ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
    }

    fn set_fullscreen(ctx: &egui::Context, on: bool) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }

    fn loading_screen(&mut self, ui: &mut egui::Ui) {
        let rect = Self::menu_background(ui);
        let Some(loading) = &self.loading else { return };
        let (p, text) = loading.progress.lock().unwrap().clone();
        let painter = ui.painter();
        // the pictures are 1024 by 768 in a square, with a black panel
        let mut middle = rect.center();
        if let Some(t) = &loading.picture {
            let part = Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 0.75));
            painter.image(t.id(), rect, part, Color32::from_gray(45));
            let scale = (rect.width() / 1024.0).min(rect.height() / 768.0);
            let whole = Rect::from_center_size(middle, Vec2::new(1024.0, 768.0) * scale);
            painter.image(t.id(), whole, part, Color32::WHITE);
            middle = whole.min + Vec2::new(522.0, 412.0) * scale;
        }
        painter.text(
            middle - Vec2::new(0.0, 60.0),
            Align2::CENTER_CENTER,
            &loading.title,
            FontId::proportional(32.0),
            Color32::WHITE,
        );
        painter.text(
            middle - Vec2::new(0.0, 20.0),
            Align2::CENTER_CENTER,
            self.active_mod_label(),
            FontId::proportional(16.0),
            ACCENT,
        );
        let bar = Rect::from_center_size(middle + Vec2::new(0.0, 30.0), Vec2::new(480.0, 10.0));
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

    // ---- in-game ------------------------------------------------------------

    /// The units that can be ordered on this map, with their pictures.
    fn fill_catalog(&mut self, vfs: &Vfs) {
        let mission = self.mission_of(&self.map_path).map(|m| m.index);
        let mut catalog = unit_catalog(vfs, mission.or(self.round_after()));
        self.add_bought(vfs, &mut catalog);
        catalog.retain(|u| vfs.exists(&u.prototype));
        self.catalog = catalog;
        self.placing = None;
        for u in &self.catalog {
            if let Some(icon) = &u.icon {
                let img = egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize],
                    &icon.rgba,
                );
                let key = format!("{}/{}", u.department, u.key);
                let ctx = &self.ctx;
                let tex = ctx.load_texture(&key, img, egui::TextureOptions::LINEAR);
                self.icon_content
                    .insert(tex.id(), crate::hud::portrait_part(icon));
                self.unit_icons.insert(key, tex);
            }
        }
    }

    /// A map was loaded: find the units that can be ordered and reset the
    /// session state.
    fn start_session(&mut self, ctx: &egui::Context) {
        self.vehicles.clear();
        self.selected = None;
        self.seats.clear();
        self.persons.clear();
        self.selected_persons.clear();
        self.person_assets.clear();
        self.portraits.clear();
        self.crews.clear();
        self.placing = None;
        self.order_marker = None;
        self.sim_time = 0.0;
        self.vehicle_assets.clear();
        self.unit_icons.clear();
        let Some(vfs) = self.vfs.clone() else { return };
        self.vehicle_textures = Some(TextureCache::new(&vfs));
        self.run = None;
        self.state = crate::mission::MissionState::new(false);
        self.leaving.clear();
        let mission = self.mission_of(&self.map_path).map(|m| m.index);
        self.fill_catalog(&vfs);
        self.department = 0;
        {
            let mut per: Vec<(String, usize)> = Vec::new();
            for u in &self.catalog {
                match per.iter_mut().find(|(d, _)| *d == u.department) {
                    Some((_, n)) => *n += 1,
                    None => per.push((u.department.clone(), 1)),
                }
            }
            let list: Vec<String> = per.iter().map(|(d, n)| format!("{d} {n}")).collect();
            println!("units to order: {}", list.join(", "));
        }
        self.personnel = personnel_catalog(&vfs);
        self.train_crews(mission);
        for u in &self.personnel {
            if let Some(icon) = &u.icon {
                let img = egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize],
                    &icon.rgba,
                );
                let tex = ctx.load_texture(&u.id, img, egui::TextureOptions::LINEAR);
                self.icon_content
                    .insert(tex.id(), crate::hud::portrait_part(icon));
                self.portraits.insert(u.id.to_uppercase(), tex);
            }
        }

        let mut consts = Constants::new();
        let commands = Commands::load(
            &vfs,
            &mut LoadHost {
                consts: &mut consts,
            },
        );
        println!(
            "{} command scripts loaded ({} problems)",
            commands.len(),
            commands.errors.len()
        );
        self.commands = Some(commands);
        self.consts = Some(consts);
        self.fires = match &self.world {
            Some(world) => crate::fire::Fires::new(&vfs, world),
            None => crate::fire::Fires::empty(),
        };
        let mode = self.mode();
        self.street = match &self.world {
            Some(world) => street::Street::new(&vfs, world, mode),
            None => Default::default(),
        };
        self.fill_base(&vfs);
        self.set_up_round();
        let mut state = crate::mission::MissionState::new(false);
        self.set_sky(&mut state);
        self.state = state;
        self.hud.money = self.street.params.budget;
        self.things = match &self.world {
            Some(world) => things::Things::of(world),
            None => Default::default(),
        };
        self.dummies.clear();
        self.played = 0.0;
        self.objectives.clear();
        self.script_events.clear();
        self.audio.load(&vfs);
        self.next_incident = self.street.params.first_wait;
        self.since_incident = 0.0;
        println!(
            "{} objects can burn ({} fire points)",
            self.fires.objects.len(),
            self.fires.points.len()
        );
        self.rescued = 0;
        self.civilians = None;
        self.open_houses.clear();
        self.locks = self
            .world
            .as_ref()
            .map_or_else(Default::default, |w| houses::Locks::of(w));
        self.hud.menu = None;
        self.hud.layouts = None;
        self.hud.textures.clear();
        self.name_map_objects();
        self.spawn_map_actors();
        self.prepare_train();
        self.stage_crashes();
        self.hide_props();
        self.groups = Default::default();
        self.help_text = None;
        self.start_mission(&vfs);
        self.start_campaign_mission(&vfs);
        self.command_icons.clear();
        self.targeting = None;
        self.target_menu = None;
    }

    /// Test runs: order units right away and let time pass.
    fn test_run(&mut self) {
        let wanted = std::mem::take(&mut self.test_spawn);
        for (i, name) in wanted.iter().enumerate() {
            let Some(idx) = self.catalog.iter().position(|u| {
                u.name.eq_ignore_ascii_case(name) || u.key.eq_ignore_ascii_case(name)
            }) else {
                eprintln!("no unit called {name}");
                continue;
            };
            let t = self.camera.target;
            let (f, r) = self.camera.ground_axes();
            let dest = t + r * ((i as f32 - (wanted.len() as f32 - 1.0) / 2.0) * 450.0) + f * 100.0;
            self.order_unit(idx, Vec3::new(dest.x, dest.y, 0.0));
        }
        if self.test_sim > 0.0 {
            let steps = (self.test_sim * 30.0) as usize;
            for _ in 0..steps {
                self.simulate(1.0 / 30.0);
            }
            self.test_sim = 0.0;
            if std::mem::take(&mut self.test_unload) {
                let ids: Vec<u32> = self.vehicles.iter().map(|v| v.id).collect();
                for id in ids {
                    self.unload(id);
                }
                for _ in 0..30 {
                    self.simulate(1.0 / 30.0);
                }
                if let Some(v) = self.vehicles.last() {
                    self.camera.target = v.center();
                }
                let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0));
                self.select_in_rect(screen, screen, 1.6, false);
                println!(
                    "box over the screen selects {} persons and {} vehicles",
                    self.selected_persons.len(),
                    self.selected.iter().count() + self.group.len()
                );
                let out: Vec<u32> = self
                    .persons
                    .iter()
                    .filter(|p| p.on_foot())
                    .map(|p| p.id)
                    .collect();
                println!(
                    "{} persons on foot, {} still inside",
                    out.len(),
                    self.persons.len() - out.len()
                );
                self.selected_persons = out;
                self.selected = None;
                // and let them walk a few steps, like a right-click would
                if let Some(v) = self.vehicles.last() {
                    let ahead = v.transform.transform_point3(Vec3::new(-450.0, -250.0, 0.0));
                    if !self.default_command(FLOOR_ID, ahead) {
                        self.order_persons(ahead, None);
                    }
                }
                for p in &self.persons {
                    if p.in_vehicle.is_none() {
                        println!(
                            "  {} doing {} ({} queued)",
                            p.unit,
                            p.actions.current_name(),
                            p.actions.queue.len()
                        );
                    }
                }
                for _ in 0..40 {
                    self.simulate(1.0 / 30.0);
                }
            }
            if let Some(cmd) = self.test_alarm.take() {
                self.test_alarm_run(&cmd);
            }
            if self.test_stage > 0 {
                self.test_rescue_run();
            }
            if let Some(s) = self.test_scenario.take() {
                if s == "audit" {
                    self.audit_scripts();
                    std::process::exit(0);
                }
                self.test_scenario_run(&s);
            }
            if std::mem::take(&mut self.test_extinguish) {
                self.test_firefight();
            }
            // look at the last ordered unit
            if let Some(v) = self.vehicles.last() {
                for v in &self.vehicles {
                    println!(
                        "{} at ({:.0}, {:.0}) heading {:.0}° speed {:.0}, {} waypoints left",
                        v.unit,
                        v.position.x,
                        v.position.y,
                        v.heading.to_degrees(),
                        v.speed,
                        v.path.len().saturating_sub(v.next)
                    );
                }
                // or rather at the one that is selected
                let chosen = self.vehicles.iter().find(|v| Some(v.id) == self.selected);
                let c = chosen.unwrap_or(v).center();
                self.camera.target = c;
                if let Some(at) = self.test_look {
                    let wet = self.world.as_ref().and_then(|w| w.map.water_at(at.x, at.y));
                    let z = wet.unwrap_or(self.camera.target.z);
                    self.camera.target = Vec3::new(at.x, at.y, z);
                    self.camera.distance = 1100.0;
                }
                self.camera = self.test_view.unwrap_or(self.camera);
                if self.test_stage > 0 {
                    // close to the patient
                    if let Some(p) = self.persons.iter().rev().find(|p| p.is_down()) {
                        self.camera.target = p.center();
                        self.camera.distance = 750.0;
                    }
                }
            }
        }
    }

    fn vehicle_asset(&mut self, prototype: &str) -> Result<Arc<VehicleAsset>, String> {
        if let Some(a) = self.vehicle_assets.get(prototype) {
            return Ok(a.clone());
        }
        let vfs = self.vfs.clone().ok_or("no game folder")?;
        let textures = self
            .vehicle_textures
            .get_or_insert_with(|| TextureCache::new(&vfs));
        let asset = Arc::new(load_vehicle(&vfs, textures, prototype)?);
        self.vehicle_assets
            .insert(prototype.to_string(), asset.clone());
        Ok(asset)
    }

    fn toast(&mut self, text: impl Into<String>) {
        let id = text.into();
        let text = self.text(&id);
        if self.clip_of(&id).is_some() {
            self.comment(&id, text);
            return;
        }
        // long enough to read it
        let time = 3.5 + text.len() as f32 / 22.0;
        if self.simulating {
            self.net_note_toast(&text);
        }
        self.toast = Some((text, time));
    }

    /// Order a unit from the menu to drive to `dest`.
    fn order_unit(&mut self, index: usize, dest: Vec3) {
        self.order_unit_with(index, dest, None);
    }

    /// Order a unit from the menu with an optional custom crew list.
    fn order_unit_with(&mut self, index: usize, dest: Vec3, crew: Option<Vec<String>>) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let unit = self.catalog[index].clone();
        let asset = match self.vehicle_asset(&unit.prototype) {
            Ok(a) => a,
            Err(e) => {
                self.toast(format!("{} can't be used: {e}", unit.name));
                return;
            }
        };
        if unit.flies_over {
            self.order_plane(&unit, asset, dest);
            return;
        }
        let price = if self.has_base() {
            0
        } else {
            unit.price.unwrap_or(0) as i64
        };
        if price > self.hud.money {
            self.toast(format!("Not enough money for the {}", unit.name));
            return;
        }
        let to = V2::new(dest.x, dest.y);
        let nav = world.nav_for(asset.mover);
        let Some(mut start) = units::entry_point(nav, to) else {
            self.toast(if asset.mover == oe_assets::Mover::Land {
                "There is no road onto this map"
            } else {
                "There is no water for this boat"
            });
            return;
        };
        if let Some(at) = self.gate_of("arrival", &asset) {
            start = at;
        }
        // facing the way it will go
        let heading = nav
            .find_path(start, to)
            .and_then(|p| Some(*p.get(1)? - *p.first()?))
            .unwrap_or(to - start);
        let heading = heading.y.atan2(heading.x);
        // queue up behind units that are still at the entry
        let back = -V2::from_angle(heading);
        while self
            .vehicles
            .iter()
            .any(|o| o.position.distance(start) < o.half_length() + asset.size.x * 0.5 + 80.0)
        {
            start += back * (asset.size.x * 0.5 + 60.0);
        }
        self.hud.money -= price;
        self.radio_call("Spawn");
        let mut v = Vehicle::new(
            self.next_id,
            &unit.name,
            asset,
            unit.speed.unwrap_or(100.0),
            start,
            heading,
        );
        self.next_id += 1;
        v.crew = crew.unwrap_or_else(|| self.crew_of(&unit));
        v.from_base = self.has_base().then(|| unit.key.clone());
        v.transports = unit.loadspace.map_or(0, |s| s.max(0) as usize);
        v.capacity = unit
            .space
            .map_or(0, |s| s.max(0) as usize)
            .max(v.crew.len())
            .max(1);
        v.update_transform(&world.map);
        if v.flies {
            v.blue_lights = true;
            v.altitude = 700.0;
            // one that has no order to take off again stays in the air
            let lands = v.asset.commands.iter().any(|c| c.starts_with("FlyTo"));
            v.flight = Some((to, lands));
        } else if !v.drive_to(nav, to) {
            self.toast(format!("The {} can't get there", unit.name));
        }
        self.selected = Some(v.id);
        self.selected_persons.clear();
        let vid = v.id;
        if self.state.together {
            self.state.owners.insert(vid, self.player);
        }
        let drives = !v.flies && v.is_moving();
        self.vehicles.push(v);
        if drives {
            // not into others that are there, nor into the fire
            self.drive_beside(self.vehicles.len() - 1, to, true);
        }
        self.order_marker = self
            .vehicles
            .last()
            .and_then(|v| v.destination())
            .map(|d| (Vec3::new(d.x, d.y, world.map.top_at(d.x, d.y)), 0.0));
        self.create_crew(vid);
        if self.in_mission() {
            self.state.coming.push(vid);
        }
    }

    /// Run the mission script's `Start()` (freeplay: fp_freeplay.script,
    /// which a mod may replace).
    fn start_mission(&mut self, vfs: &Vfs) {
        self.mission = None;
        // that script knows the maps of free play only
        if !self.freeplay || self.round.is_some() {
            return;
        }
        let path = "Scripts/Game/Mission/fp_freeplay.script";
        let Ok(data) = vfs.read(path) else {
            return;
        };
        let text = oe_formats::modinfo::decode_text(&data);
        let program = match oe_script::Program::parse(path, &text) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("mission script: {e}");
                return;
            }
        };
        if program.has_function("Start") {
            let r = self.with_scripts(Vec3::ZERO, |_, w| program.call_function("Start", vec![], w));
            match r {
                Some(Err(e)) => eprintln!("mission script Start(): {e}"),
                Some(Ok(_)) => println!("mission script started"),
                None => {}
            }
        }
        self.mission = Some(program);
    }

    /// Things on the map with a name of their own can be used by scripts:
    /// they have commands, flags and an action list like the units.
    fn name_map_objects(&mut self) {
        let Some(world) = self.world.clone() else {
            return;
        };
        for (i, o) in world.map.objects.iter().enumerate() {
            let named = !o.name.is_empty() && !o.name.eq_ignore_ascii_case("unnamed");
            if (!named && o.commands.is_none()) || world.actors.contains(&i) {
                continue;
            }
            self.dummies.push(script_host::Dummy {
                id: crate::fire::OBJECT_ID_BASE + i as u32,
                name: o.name.clone(),
                position: Vec3::from(o.position),
                script: Default::default(),
                actions: Default::default(),
                commands: o.commands.clone().unwrap_or_default(),
                barrier: None,
                lamp: None,
            });
        }
        for (i, p) in world.pieces.iter().enumerate() {
            self.dummies.push(script_host::Dummy {
                id: crate::things::PIECE_ID_BASE + i as u32,
                name: p.name.clone(),
                position: p.transform.w_axis.truncate(),
                script: Default::default(),
                actions: Default::default(),
                commands: Vec::new(),
                barrier: None,
                lamp: None,
            });
        }
        println!("{} named map objects", self.dummies.len());
    }

    /// Vehicles and persons the map places (stations, alarm persons, …)
    /// become actors the game and its scripts can move.
    fn spawn_map_actors(&mut self) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let (mut vehicles, mut persons, mut failed) = (0, 0, 0);
        let mut ids = HashMap::new();
        for &i in &world.actors {
            let obj = &world.map.objects[i];
            let rot = oe_assets::world::rotation_from_rows(&obj.rotation);
            let ahead = rot * Vec3::X;
            let heading = ahead.y.atan2(ahead.x);
            let pos = V2::new(obj.position[0], obj.position[1]);
            let lower = obj.prototype.to_lowercase();
            if lower.contains("prototypes/persons/") {
                let Some(asset) = self.person_asset(&obj.prototype) else {
                    failed += 1;
                    continue;
                };
                let title = asset.name.clone();
                let mut p = Person::new(self.next_id, &obj.name, &title, asset, pos, heading);
                self.next_id += 1;
                p.name = obj.name.clone();
                if let Some(c) = &obj.commands {
                    p.commands = c.clone();
                }
                for flag in [helpers::HIDDEN, helpers::BLOCKED] {
                    if obj.flags.unwrap_or(0) as i64 & flag != 0 {
                        p.script.flags.push(flag);
                    }
                }
                // civilians belong to nobody
                p.selectable = p.asset.role != 1 || obj.commands.is_some();
                // the map may make a gangster of anybody
                if let Some(role) = obj.person.as_ref().and_then(|s| s.role) {
                    if role != p.role && matches!(role, 1 | 3) {
                        p.selectable &= p.role != 2 || obj.commands.is_some();
                        p.role = role;
                    }
                }
                if let Some(b) = obj.person.as_ref().map(|s| s.behaviour as i64) {
                    p.script.behaviour = b;
                    if matches!(p.role, 3 | 5) && b != 0 {
                        p.danger = foes::Danger::of_behaviour(p.role, b);
                    }
                }
                let flight = obj.flight.as_deref().and_then(|n| {
                    let mut all = world.map.paths.iter();
                    all.position(|w| w.name.eq_ignore_ascii_case(n))
                });
                if let Some(n) = flight {
                    self.state.escape.insert(p.id, n);
                }
                p.talk = obj.talk.clone();
                let pose = obj.pose.as_deref().map(str::to_lowercase);
                let pose = pose.filter(|a| {
                    !["none", "idle", "bindpose"].contains(&a.as_str())
                        && *a != p.asset.idle
                        && p.asset.has_animation(a)
                });
                p.stance = pose.map(|a| crate::names::intern(&a));
                if let Some(start) = &obj.person {
                    Self::person_as_placed(&mut p, start);
                }
                let z = obj.position[2];
                let indoors = world.house_at(pos);
                p.house = indoors.filter(|h| (h.1 - z).abs() < 120.0);
                if p.house.is_none() && z > world.map.height_at(pos.x, pos.y) + 120.0 {
                    p.ledge = Some((pos, z));
                }
                p.below = p.house.is_none() && units::is_below(&world.map, pos, z);
                street::set_strolling(&mut p, obj.route.as_deref(), &world);
                p.place(&world.map);
                p.drowning &= p.in_water;
                let id = p.id;
                self.persons.push(p);
                self.bring_dog(id);
                persons += 1;
            } else {
                let asset = match self.vehicle_asset(&obj.prototype) {
                    Ok(a) => a,
                    Err(_) => {
                        failed += 1;
                        continue;
                    }
                };
                // traffic keeps to the speed limit
                let speed = if obj.route.is_some() { 55.0 } else { 90.0 };
                let mut v = Vehicle::new(self.next_id, &obj.name, asset, speed, pos, heading);
                self.next_id += 1;
                v.name = obj.name.clone();
                if let Some(c) = &obj.commands {
                    v.commands = c.clone();
                }
                // a taxi or the helicopter of the press is nobody's to order
                let ours = obj.commands.is_some() || !v.is_civil();
                v.selectable = ours && !v.commands.is_empty();
                if let Some(c) = self.consts.as_mut() {
                    v.fit_out(c);
                }
                v.below = !v.flies && units::is_below(&world.map, pos, obj.position[2]);
                v.garage = v.selectable.then_some((pos, 0.0));
                if obj.route.is_some() && !v.flies {
                    street::put_on_route(&mut v, obj.route.as_deref(), &world);
                }
                v.update_transform(&world.map);
                ids.insert(i, v.id);
                self.vehicles.push(v);
                vehicles += 1;
            }
        }
        // some cars have somebody in them who can't get out
        for (i, obj) in world.map.objects.iter().enumerate() {
            let Some(who) = &obj.trapped else { continue };
            let id = ids.get(&i).copied();
            let id = id.unwrap_or(crate::fire::OBJECT_ID_BASE + i as u32);
            let mut all = self.persons.iter_mut();
            if let Some(p) = all.find(|p| p.name.eq_ignore_ascii_case(who)) {
                p.trapped_in = Some(id);
                p.position = V2::new(obj.position[0], obj.position[1]);
                p.hidden = true;
            }
        }
        println!(
            "map actors: {vehicles} vehicles, {persons} persons ({failed} could not be loaded)"
        );
    }

    /// The crew of a new vehicle, sitting inside it.
    fn create_crew(&mut self, vehicle: u32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let Some(vi) = self.vehicles.iter().position(|v| v.id == vehicle) else {
            return;
        };
        let crew = std::mem::take(&mut self.vehicles[vi].crew);
        let mut kept = Vec::new();
        for id in crew {
            let entry = self
                .personnel
                .iter()
                .find(|p| p.id.eq_ignore_ascii_case(&id))
                .cloned();
            let asset = entry.as_ref().and_then(|e| self.person_asset(&e.prototype));
            let (Some(entry), Some(asset)) = (entry, asset) else {
                kept.push(id);
                continue;
            };
            let v = &self.vehicles[vi];
            let mut person = Person::new(
                self.next_id,
                &entry.id,
                &entry.name,
                asset,
                v.position,
                v.heading,
            );
            self.next_id += 1;
            person.in_vehicle = Some(vehicle);
            person.place(&world.map);
            let id = person.id;
            if let Some(owner) = self.state.owners.get(&vehicle).copied() {
                self.state.owners.insert(id, owner);
            }
            self.persons.push(person);
            self.bring_dog(id);
        }
        self.vehicles[vi].crew = kept;
    }

    /// The picture of a person; somebody a script made is known by the
    /// prototype only.
    fn portrait_of(&self, p: &Person) -> Option<egui::TextureHandle> {
        let same = |u: &&UnitEntry| u.prototype.eq_ignore_ascii_case(&p.asset.prototype);
        let by_looks = || {
            let entry = self.personnel.iter().find(same)?;
            self.portraits.get(&entry.id.to_uppercase())
        };
        // somebody only the scripts know: a colleague's
        let folder = |path: &str| {
            let dir = path.rsplit('/').nth(1).unwrap_or_default();
            let dir = dir.trim_start_matches(|c: char| c.is_ascii_digit());
            dir.trim().to_lowercase()
        };
        let place = folder(&p.asset.prototype);
        let of = |u: &UnitEntry| self.portraits.get(&u.id.to_uppercase());
        let button = hud_game::service_button(p.asset.squad_type);
        let serves = |u: &&UnitEntry| Some(hud_game::dept_button(&u.department)) == button;
        // the one whose name is most like theirs
        let alike = |path: &str| {
            let file = |p: &str| p.rsplit('/').next().unwrap_or_default().to_lowercase();
            let (a, b) = (file(path), file(&p.asset.prototype));
            a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count()
        };
        let next_door = || {
            let same = self.personnel.iter().filter(serves);
            let same = same.filter(|u| folder(&u.prototype) == place && of(u).is_some());
            same.max_by_key(|u| alike(&u.prototype)).and_then(of)
        };
        let colleague = || self.personnel.iter().filter(serves).find_map(of);
        let own = self.portraits.get(&p.unit.to_uppercase());
        let own = own.or_else(by_looks);
        let own = own.or_else(|| next_door().filter(|_| p.role == 2));
        own.or_else(|| colleague().filter(|_| p.role == 2)).cloned()
    }

    fn passengers_of(&self, vehicle: u32) -> Vec<&Person> {
        self.persons
            .iter()
            .filter(|p| p.rides_in(vehicle))
            .collect()
    }

    /// Where the n-th person getting out of a vehicle stands: beside it, and
    /// not on somebody who lies there already.
    fn exit_spot(&self, vehicle: &Vehicle, n: usize, world: &WorldAsset) -> (V2, f32) {
        // not under this vehicle, nor under one next to it
        let near = vehicle.position;
        let bodies: Vec<(glam::Mat4, Vec3, Vec3)> = self
            .vehicles
            .iter()
            .filter(|v| !v.flies && v.position.distance(near) < 800.0)
            .map(|v| (v.transform.inverse(), v.asset.center, v.asset.size))
            .collect();
        let beside = |p: V2| {
            bodies.iter().all(|(to, center, size)| {
                let d = to.transform_point3(p.extend(vehicle.transform.w_axis.z)) - *center;
                d.x.abs() > size.x * 0.5 + 20.0 || d.y.abs() > size.y * 0.5 + 20.0
            })
        };
        let place = |n: usize| {
            let side = if n.is_multiple_of(2) { -1.0 } else { 1.0 };
            let along = ((n / 2) as f32 - 0.5) * 55.0;
            let local = Vec3::new(
                vehicle.asset.center.x + along,
                side * (vehicle.asset.size.y * 0.5 + 40.0),
                0.0,
            );
            let p = vehicle.transform.transform_point3(local);
            let mut spot = V2::new(p.x, p.y);
            if !world.nav_person.is_free(spot) || !beside(spot) {
                let clear = world.nav_person.nearest_where(spot, beside);
                let any = clear.or_else(|| world.nav_person.nearest_free(spot));
                spot = any.unwrap_or(spot);
            }
            (spot, vehicle.heading + side * std::f32::consts::FRAC_PI_2)
        };
        let lying: Vec<V2> = self
            .persons
            .iter()
            .filter(|p| p.is_down() && p.on_foot())
            .map(|p| p.position)
            .collect();
        units::nth_clear((0..n + 12).map(place), &lying, n).unwrap_or_else(|| place(n))
    }

    /// Run script code with the world borrowed.
    fn with_scripts<R>(
        &mut self,
        command_pos: Vec3,
        f: impl FnOnce(&mut Commands, &mut ScriptWorld) -> R,
    ) -> Option<R> {
        let world = self.world.clone()?;
        let mut commands = self.commands.take()?;
        let Some(mut consts) = self.consts.take() else {
            self.commands = Some(commands);
            return None;
        };
        let mut requests = Requests::default();
        let selected = self.selected_by_all();
        let mut fires = std::mem::replace(&mut self.fires, crate::fire::Fires::empty());
        let view = self.view();
        let texts = self.texts.clone();
        let lookup = |id: &str| texts.get(id).cloned().unwrap_or(id.to_string());
        let mut spawner = AssetSpawner {
            vfs: self.vfs.clone(),
            person_assets: &mut self.person_assets,
            vehicle_assets: &mut self.vehicle_assets,
            textures: &mut self.vehicle_textures,
            animations: &mut self.animations,
        };
        let r = {
            let mut sw = ScriptWorld {
                fires: &mut fires,
                spawner: &mut spawner,
                next_id: &mut self.next_id,
                hydrants: &self.street.hydrants,
                open_houses: &mut self.open_houses,
                mission: &mut self.state,
                view: &view,
                lookup: &lookup,
                locks: &mut self.locks,
                dummies: &mut self.dummies,
                things: &mut self.things,
                next_sound: &mut self.next_sound,
                objectives: &mut self.objectives,
                rng: &mut self.incident_rng,
                ctrl: self.ctrl,
                vehicles: &mut self.vehicles,
                persons: &mut self.persons,
                world: &world,
                consts: &mut consts,
                command_pos,
                requests: &mut requests,
                warned: &mut self.warned,
                unknown: &mut self.unknown,
                selected: &selected,
            };
            f(&mut commands, &mut sw)
        };
        self.fires = fires;
        self.commands = Some(commands);
        self.consts = Some(consts);
        self.handle_requests(requests, command_pos, 0);
        Some(r)
    }

    fn handle_requests(&mut self, requests: Requests, command_pos: Vec3, depth: u32) {
        for m in requests.messages {
            self.toast(m);
        }
        if requests.close_menu {
            self.hud.menu = None;
            // units that are there already need no more orders
            if self.state.coming.is_empty() && self.state.lesson.on {
                self.placing = self.placing.filter(|_| self.state.opened.placing.is_some());
            }
        }
        let next = requests.mission.and_then(|n| {
            let m = self.campaign.iter().find(|m| i64::from(m.index) == n)?;
            Some((m.map.clone(), self.mission_title(m)))
        });
        if let Some((map, title)) = next {
            let ctx = self.ctx.clone();
            self.start_loading(&ctx, &map, &title);
        }
        if let Some((texture, film, looped)) = requests.texture_film {
            self.film_on(&texture, &film, looped);
        }
        if let Some(f) = requests.film {
            self.show_film(&f);
        }
        for id in requests.comments {
            let text = self.text(&id);
            if text != id {
                self.comment(&id, text);
            }
        }
        if let Some(vfs) = self.vfs.clone() {
            for s in requests.sounds {
                self.audio.request(&vfs, s);
            }
            for (name, at) in requests.effects {
                self.fires.effect(&vfs, &name, at);
            }
            for id in requests.explode {
                self.blow_up(&vfs, id);
            }
            if let Some(m) = requests.music {
                self.audio.soundtrack(&vfs, &m);
            }
        }
        for (engine, wagon) in requests.couple {
            self.couple(engine, wagon);
        }
        for wagon in requests.uncouple {
            self.uncouple(wagon);
        }
        if let Some(l) = requests.music_level {
            self.audio.music_level(l);
        }
        for (id, path, speed) in requests.follow {
            self.follow_path(id, path, speed);
        }
        self.leaving.extend(requests.remove);
        self.state.quiet_zones.extend(requests.quiet_zones);
        for (id, text, at) in requests.events {
            self.show_event(id, text, at);
        }
        for (id, good, points) in requests.finished {
            self.finish_event(id, good, points);
        }
        for h in requests.help {
            // nothing to say: close the window
            // as long as it takes to read, a short radio message only briefly
            let time = 4.0 + h.len() as f32 / 8.0;
            self.help_text = (!h.is_empty()).then(|| (self.text(&h), time));
        }
        for (id, g) in requests.groups {
            if id >= 0 && g < self.groups.len() && !self.groups[g].contains(&(id as u32)) {
                self.groups[g].push(id as u32);
            }
        }
        for (id, on) in requests.select {
            if let Ok(id) = u32::try_from(id) {
                self.script_selects(id, on);
            }
        }
        if depth > 8 {
            return;
        }
        for (cmd, caller, target, child) in requests.execute {
            self.with_scripts(command_pos, |c, w| {
                c.push_actions(&cmd, caller, target, child, w)
            });
        }
    }

    /// Something explodes: an object with its fire, or a vehicle.
    fn blow_up(&mut self, vfs: &Vfs, id: i64) {
        if self.fires.explode_object(vfs, id) {
            return;
        }
        let at = u32::try_from(id).ok().and_then(|i| self.place_of(i));
        if let Some(at) = at {
            self.fires
                .effect(vfs, "explosioncar01", at.w_axis.truncate());
        }
        let made_of = self.vehicles.iter().find(|v| v.id as i64 == id);
        let made_of = made_of.map(|v| (v.center(), v.asset.material.clone()));
        if let Some((at, material)) = made_of {
            let radius = self.fires.explode_at(vfs, at, &material);
            self.hurt_beside(at, radius);
        }
        if let Some(v) = self.vehicles.iter_mut().find(|v| v.id as i64 == id) {
            v.energy = 0.0;
            v.wreck = true;
            v.smoke = None;
            v.stop();
        }
        if at.is_some() {
            self.fires.smoke(id, None);
        }
    }

    /// Something exploded there: that hurts whoever stands right next to it.
    fn hurt_beside(&mut self, at: Vec3, radius: f32) {
        for p in self.persons.iter_mut().filter(|p| p.on_foot()) {
            let near = 1.0 - p.position.distance(at.truncate()) / radius;
            if near > 0.0 && (p.transform.w_axis.z - at.z).abs() < 400.0 {
                p.health.hurt(crate::persons::MAX_LIFE * near);
            }
        }
    }

    /// Commands a unit has (from its prototype, changed by scripts).
    fn unit_commands(&self, id: u32) -> Vec<String> {
        if let Some(v) = self.vehicles.iter().find(|v| v.id == id) {
            return v.commands.clone();
        }
        // whoever lies there does nothing any more
        let p = self.persons.iter().find(|p| p.id == id && !p.is_down());
        let Some(p) = p else {
            return Vec::new();
        };
        let mut all = p.commands.clone();
        let mut open = self.street.incidents.iter();
        if p.asset.squad_type == 1
            && p.role == 2
            && open.any(|i| i.no_engineer && !i.repairs.is_empty())
            && !all.iter().any(|c| c == "Use")
        {
            all.push("Use".into());
        }
        all
    }

    /// Left-drag: a selection box like in the original. Returns true while
    /// the box takes the mouse.
    fn box_select(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: Rect,
        aspect: f32,
    ) -> bool {
        if self.placing.is_some() || self.targeting.is_some() {
            self.drag_start = None;
            return false;
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            self.drag_start = ui.input(|i| i.pointer.press_origin());
        }
        let Some(start) = self.drag_start else {
            return false;
        };
        let now = ui.input(|i| i.pointer.interact_pos()).unwrap_or(start);
        let area = Rect::from_two_pos(start, now);
        if response.dragged_by(egui::PointerButton::Primary) {
            if area.width() > 4.0 || area.height() > 4.0 {
                let p = ui.painter();
                p.rect_filled(area, 0.0, Color32::from_rgba_unmultiplied(90, 200, 120, 30));
                p.rect_stroke(
                    area,
                    0.0,
                    Stroke::new(1.5, Color32::from_rgb(110, 230, 140)),
                    egui::StrokeKind::Middle,
                );
            }
            return true;
        }
        // released: select what is inside
        self.drag_start = None;
        if area.width() < 4.0 && area.height() < 4.0 {
            return false;
        }
        let add = ui.input(|i| i.modifiers.shift);
        self.select_in_rect(area, rect, aspect, add);
        true
    }

    /// Select every unit whose middle is inside `area` (screen space).
    fn select_in_rect(&mut self, area: Rect, rect: Rect, aspect: f32, add: bool) {
        let vp = self.camera.view_proj(aspect);
        let on_screen = |w: Vec3| -> Option<Pos2> {
            let c = vp * w.extend(1.0);
            if c.w <= 0.0 {
                return None;
            }
            let n = c.truncate() / c.w;
            Some(Pos2::new(
                rect.left() + (n.x * 0.5 + 0.5) * rect.width(),
                rect.top() + (0.5 - n.y * 0.5) * rect.height(),
            ))
        };
        let persons: Vec<u32> = self
            .persons
            .iter()
            .filter(|p| p.on_foot())
            .filter(|p| on_screen(p.center()).is_some_and(|s| area.contains(s)))
            .map(|p| p.id)
            .collect();
        let vehicles: Vec<u32> = self
            .vehicles
            .iter()
            .filter(|v| !v.leaving && !self.waits_outside(v))
            .filter(|v| on_screen(v.center()).is_some_and(|s| area.contains(s)))
            .map(|v| v.id)
            .collect();
        if !add {
            self.selected_persons.clear();
            self.selected = None;
            self.group.clear();
        }
        for p in persons {
            if !self.selected_persons.contains(&p) {
                self.selected_persons.push(p);
            }
        }
        for v in vehicles {
            if self.selected.is_none() {
                self.selected = Some(v);
            } else if !self.group.contains(&v) && self.selected != Some(v) {
                self.group.push(v);
            }
        }
    }

    /// Drive to `to`, or next to it when somebody else has that spot.
    fn drive_beside(&mut self, vi: usize, to: V2, stays: bool) -> bool {
        let Some(world) = self.world.clone() else {
            return false;
        };
        let nav = world.nav_for(self.vehicles[vi].asset.mover);
        if !stays {
            return self.vehicles[vi].drive_to(nav, to);
        }
        let mut wrecks = self.lying_about();
        if self.vehicles[vi].blue_lights {
            // a crew does not park its vehicle in the fire
            const HOT: f32 = 250.0;
            let near = |p: V2| p.distance(to) < 3000.0;
            let flames = self.fires.points.iter().filter(|p| p.active());
            let flames = flames.map(|p| p.world.truncate()).filter(|p| near(*p));
            wrecks.extend(flames.map(|p| (p, HOT)));
        }
        let way = (0..5).find_map(|_| {
            let spot = self.vehicles[vi].place_beside(nav, to, &self.vehicles, &wrecks);
            if self.vehicles[vi].drive_to(nav, spot) {
                return Some(spot);
            }
            // no way there: not that one
            wrecks.push((spot, 0.0));
            None
        });
        let Some(spot) = way else {
            return self.vehicles[vi].drive_to(nav, to);
        };
        // now that it is known from where it comes: not into the others
        for _ in 0..3 {
            let Some(end) = self.vehicles[vi].better_end(nav, &self.vehicles, &wrecks) else {
                break;
            };
            if !self.vehicles[vi].drive_to(nav, end) {
                return self.vehicles[vi].drive_to(nav, spot);
            }
        }
        // on a call; at home it goes in as far as it has to
        if self.vehicles[vi].blue_lights {
            if let Some(path) = self.vehicles[vi].stop_short(nav, &world.map, &self.vehicles) {
                self.vehicles[vi].path = path;
            }
        }
        if let Some(path) = self.vehicles[vi].pull_out(nav, &self.vehicles) {
            self.vehicles[vi].path = path;
            self.vehicles[vi].next = 1;
        }
        true
    }

    /// Places and sizes of what a vehicle should not stop on: wrecks, and
    /// people who can't get out of the way.
    fn lying_about(&self) -> Vec<(V2, f32)> {
        let wrecks = self.things.list.iter();
        let wrecks = wrecks.filter(|t| !t.gone && !t.hidden && t.is_vehicle());
        let wrecks = wrecks.map(|t| (t.center().truncate(), t.radius()));
        let lying = self.persons.iter();
        let lying = lying.filter(|p| p.is_down() && p.on_foot() && p.carried_by.is_none());
        wrecks.chain(lying.map(|p| (p.position, 90.0))).collect()
    }

    /// Almost there: did others take the place in the meantime?
    fn look_for_room(&mut self) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let wrecks = self.lying_about();
        for vi in 0..self.vehicles.len() {
            let v = &self.vehicles[vi];
            let near = v.destination().map(|d| d.distance(v.position));
            let sent = v.selectable && v.blue_lights && v.actions.is_idle() && !v.leaving;
            let stays = (sent || matches!(v.actions.current, Some(Action::Move(_))))
                && !matches!(v.actions.queue.front(), Some(Action::Move(_)));
            if !stays || v.ambient || !near.is_some_and(|d| (150.0..900.0).contains(&d)) {
                continue;
            }
            let nav = world.nav_for(v.asset.mover);
            if let Some(end) = v.better_end(nav, &self.vehicles, &wrecks) {
                self.vehicles[vi].drive_to(nav, end);
            }
        }
    }

    /// The turn into its place was too sharp for a long vehicle: the last
    /// few metres go slowly, turning as it goes.
    fn squeezes_in(&mut self, vi: usize) -> bool {
        let v = &self.vehicles[vi];
        let Some(Action::Move(to)) = v.actions.current else {
            return false;
        };
        let (from, left) = (v.position, v.position.distance(to));
        if !v.selectable || v.flies || v.on_rails || v.wreck || !(80.0..600.0).contains(&left) {
            return false;
        }
        let Some(world) = self.world.clone() else {
            return false;
        };
        // a garage door is narrow, but there is a way through
        let nav = &world.nav_person;
        let steps = (left / 40.0).ceil();
        let open = (1..=steps as usize).all(|n| nav.is_free(from.lerp(to, n as f32 / steps)));
        let berth = |o: &Vehicle| v.berth(o);
        let taken = |o: &Vehicle| o.id != v.id && o.takes_up(to, berth(o));
        if !open || self.vehicles.iter().any(taken) {
            return false;
        }
        // it stopped beside its place on purpose
        let half = v.asset.size.x * 0.5;
        let on = |(at, r): &(V2, f32)| at.distance(to) < r + half;
        if v.stands_in(to, (to - from).to_angle(), &self.vehicles)
            || self.lying_about().iter().any(on)
        {
            return false;
        }
        self.vehicles[vi].shunts = Some((to, to + (to - from)));
        true
    }

    /// Is somebody about to get into this vehicle?
    fn being_boarded(&self, vi: usize) -> bool {
        let v = &self.vehicles[vi];
        let boards = |p: &Person| {
            matches!(p.task, Task::Boarding(id) if id == v.id)
                || p.actions
                    .current
                    .iter()
                    .chain(&p.actions.queue)
                    .any(|a| *a == Action::EnterCar(v.id))
        };
        let used = self.persons.iter().filter(|p| p.rides_in(v.id)).count();
        used < v.capacity
            && self.persons.iter().any(|p| {
                p.on_foot() && !p.is_down() && p.position.distance(v.position) < 2500.0 && boards(p)
            })
    }

    /// Before it drives off: those who are walking up to it get in first.
    /// Not forever, somebody may be stuck.
    fn waits_for_crew(&mut self, vi: usize, dt: f32) -> bool {
        const PATIENCE: f32 = 30.0;
        let v = &self.vehicles[vi];
        let off = matches!(
            v.actions.queue.front(),
            Some(Action::Move(_) | Action::MoveToObject(_) | Action::FlyTo(..))
        );
        if !off {
            return false;
        }
        let waits = v.for_crew < PATIENCE && self.being_boarded(vi);
        let v = &mut self.vehicles[vi];
        v.for_crew = if waits { v.for_crew + dt } else { 0.0 };
        waits
    }

    /// Parked behind the border of the map until it is called.
    fn waits_outside(&self, v: &Vehicle) -> bool {
        let map = self.world.as_ref().map(|w| &w.map);
        !v.is_moving() && map.is_some_and(|m| !m.in_sight(v.position.x, v.position.y))
    }

    /// The person or vehicle under the pointer, nearest first.
    fn pick_actor(&self, origin: Vec3, dir: Vec3) -> Option<u32> {
        let vehicle = units::pick_vehicle(&self.vehicles, origin, dir).and_then(|id| {
            let v = self.vehicles.iter().find(|v| v.id == id)?;
            (!self.waits_outside(v)).then(|| ((v.center() - origin).dot(dir), id))
        });
        let person = persons::pick_person(&self.persons, origin, dir);
        // with a jump pad in hand the house is meant, not who stands at the window
        let pad = |p: &Person| {
            let has = p.equipment & 8 != 0; // EQUIP_JUMPPAD
            has && self.selected_persons.contains(&p.id)
        };
        let brings_pad = self.persons.iter().any(pad);
        let person = person.filter(|(_, id)| {
            let mut all = self.persons.iter();
            !(brings_pad && all.any(|p| p.id == *id && p.ledge.is_some()))
        });
        let unit = match (person, vehicle) {
            (Some(p), v) if v.is_none_or(|v| p.0 <= v.0 + 60.0) => Some(p),
            (_, Some(v)) => Some(v),
            _ => None,
        };
        self.door_under_mouse.set(None);
        // persons and vehicles come before the (big) objects behind them
        // the pick spheres of houses are large: a hydrant wins
        unit.or_else(|| {
            let barriers: Vec<(u32, Vec3)> = self
                .dummies
                .iter()
                .filter(|d| d.barrier.is_some())
                .map(|d| (d.id, d.position))
                .collect();
            street::pick_hydrant(&barriers, origin, dir)
        })
        .or_else(|| street::pick_hydrant(&self.street.hydrants, origin, dir))
        .or_else(|| {
            // a house hides what lies behind it
            let thing = self.things.pick(origin, dir);
            let house = self.pick_house(origin, dir);
            let door = self.pick_door(origin, dir);
            let house = match (house, door) {
                (h, Some((t, id, child))) if h.is_none_or(|h| t < h.0) => {
                    self.door_under_mouse.set(Some((id, child)));
                    Some((t, id as u32))
                }
                (h, _) => h,
            };
            match (thing, house) {
                (Some(t), h) if h.is_none_or(|h| t.0 < h.0) => Some(t),
                (_, h) => h,
            }
        })
        .or_else(|| self.pick_object(origin, dir))
        .map(|x| x.1)
    }

    /// Take one unit into the selection, or out of it.
    fn select_also(&mut self, id: u32, on: bool) {
        self.selected_persons.retain(|p| *p != id);
        self.group.retain(|v| *v != id);
        if self.selected == Some(id) {
            self.selected = self.group.pop();
        }
        if !on {
            return;
        }
        if self.persons.iter().any(|p| p.id == id && p.on_foot()) {
            self.selected_persons.push(id);
        } else if self.vehicles.iter().any(|v| v.id == id) {
            self.group.extend(self.selected);
            self.selected = Some(id);
        }
    }

    fn selected_ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.selected.into_iter().collect();
        ids.extend(
            self.group
                .iter()
                .copied()
                .filter(|v| Some(*v) != self.selected),
        );
        ids.extend(self.selected_persons.iter().copied());
        ids
    }

    /// Step every unit's action list.
    fn run_actions(&mut self, dt: f32) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let mut execute = Vec::new();
        let mut remove = Vec::new();
        // vehicles
        for vi in 0..self.vehicles.len() {
            let v = &mut self.vehicles[vi];
            if std::mem::take(&mut v.actions.interrupted) {
                v.stop();
                v.leaving = false;
                v.flight = None;
                v.follow = None;
            }
            v.actions.elapsed += dt;
            let id = v.id;
            self.broken_off(id, |app| &mut app.vehicles[vi].actions);
            let v = &mut self.vehicles[vi];
            if let Some(Action::Extinguish(target, energy)) = v.actions.current.clone() {
                let vid = v.id;
                let from = v.transform.transform_point3(Vec3::new(0.0, 0.0, 260.0));
                let going = !v.is_moving()
                    && self
                        .fires
                        .extinguish(target, from, script_host::CANNON_RANGE, energy, dt);
                if going {
                    if let (Some(vfs), Some(to)) =
                        (self.vfs.clone(), self.fires.nearest_fire(target, from))
                    {
                        self.fires.spray(&vfs, vid, from, to, "waterjet01");
                    }
                    continue;
                }
                self.fires.stop_spray(vid);
                let v = &mut self.vehicles[vi];
                v.actions
                    .on_to_the_next(&self.fires, from, script_host::CANNON_RANGE);
            }
            let v = &mut self.vehicles[vi];
            let finished = match &v.actions.current {
                None => true,
                Some(Action::Move(_)) if v.shunts.is_some() => v.shunt(dt),
                Some(Action::Move(_)) | Some(Action::MoveToObject(_)) => !v.is_moving(),
                Some(Action::Wait(t)) => v.actions.elapsed >= *t,
                // straight in front of its place in the garage, say
                Some(Action::TurnTo(p)) if v.bucket.is_none() && !v.flies && !v.on_rails => {
                    let p = *p;
                    !v.is_moving() && v.turn_on_the_spot(p, dt)
                }
                Some(Action::TurnTo(_) | Action::TurnToObject(_)) if v.bucket.is_some() => {
                    let to = match v.actions.current {
                        Some(Action::TurnTo(p)) => Some(p),
                        Some(Action::TurnToObject(t)) => {
                            self.things.get(t as i64).map(|t| t.center().truncate())
                        }
                        _ => None,
                    };
                    to.is_none_or(|p| v.turn_on_the_spot(p, dt))
                }
                Some(Action::ReturnToBase) => false,
                Some(Action::UsePath(_)) => !self.state.followers.contains_key(&v.id),
                Some(Action::Disappear(t)) => v.actions.elapsed >= *t,
                Some(Action::FlyTo(..)) => v.flight.is_none(),
                Some(Action::HeliFollow(_)) => v.follow.is_none(),
                Some(Action::LetDownEngineer | Action::LiftWithRope(_)) => v.rope.is_none(),
                Some(Action::Install(_) | Action::InstallAt(_)) => {
                    let busy = v
                        .crane
                        .as_ref()
                        .is_some_and(|c| c.goal.is_none() && !c.at_rest());
                    v.actions.elapsed >= 3.0 && !busy
                }
                Some(Action::LayBridge(site)) => {
                    let site = *site;
                    !self.lay_bridge(vi, site, dt)
                }
                Some(Action::BasketUp) | Some(Action::BasketDown(_)) => {
                    !v.ladder.as_ref().is_some_and(|l| l.moving())
                }
                Some(Action::PickUp(t)) => {
                    let (t, dozer) = (*t, v.bucket.is_some());
                    !if dozer {
                        self.scoop(vi, t)
                    } else {
                        self.fish_out(vi, t)
                    }
                }
                Some(Action::CraneLift(t)) => {
                    let t = *t;
                    !self.crane_lift(vi, t)
                }
                Some(Action::CraneDrop(at)) => {
                    let at = *at;
                    !self.crane_drop(vi, at)
                }
                Some(Action::MoveBucket(up)) => {
                    let up = *up;
                    !self.move_bucket(vi, up)
                }
                Some(Action::Flatten(t)) => {
                    let t = *t;
                    !self.flatten(vi, t)
                }
                Some(Action::LoadUp(t)) => {
                    let t = *t;
                    !self.load_up(vi, t)
                }
                _ => true,
            };
            if !finished || self.squeezes_in(vi) {
                continue;
            }
            let v = &mut self.vehicles[vi];
            let (id, before) = (v.id, v.actions.current.take());
            // it stands straight now, on purpose; also while its door opens
            if let Some(Action::TurnTo(at)) = before {
                v.faces = Some(at);
            }
            if let Some(a) = before {
                self.has_ended(id, &a);
            }
            if self.waits_for_crew(vi, dt) {
                continue;
            }
            let v = &mut self.vehicles[vi];
            let Some(next) = v.actions.queue.pop_front() else {
                v.faces = None;
                continue;
            };
            match self.may_start(id, &next) {
                campaign::Verdict::Go => {}
                campaign::Verdict::Skip => continue,
                campaign::Verdict::Clear => {
                    self.vehicles[vi].actions.queue.clear();
                    continue;
                }
            }
            let v = &mut self.vehicles[vi];
            v.actions.elapsed = 0.0;
            match &next {
                Action::Move(p) if v.flies => v.flight = Some((*p, false)),
                Action::FlyTo(p, land) => {
                    if v.flies {
                        v.flight = Some((*p, *land));
                    } else {
                        v.drive_to(world.nav_for(v.asset.mover), *p);
                    }
                }
                Action::LetDownEngineer => self.rope_down(vi, None),
                Action::LiftWithRope(t) => self.rope_down(vi, Some(*t)),
                Action::HeliFollow(t) => v.follow = v.flies.then_some(*t),
                Action::Install(on) => {
                    v.installed = *on;
                    v.install_target = None;
                }
                Action::InstallAt(h) => {
                    v.installed = true;
                    v.install_target = Some(*h);
                }
                Action::BasketUp => {
                    if let Some(l) = &mut v.ladder {
                        let to = v
                            .install_target
                            .and_then(|h| window_in_reach(l, &v.transform, &world, h))
                            .unwrap_or_else(|| l.lookout());
                        l.goal = l.goal.or(Some(to));
                    }
                }
                Action::BasketDown(at) => {
                    let id = v.id;
                    if let Some(l) = &mut v.ladder {
                        l.goal = None;
                    }
                    self.leave_basket(id, *at);
                }
                Action::WaterCannon(on) => {
                    v.cannon = *on;
                    if !on {
                        self.fires.stop_spray(v.id);
                    }
                }
                Action::Unload(at) => self.unload_load(vi, *at),
                Action::LaunchBoat(stage) => self.launch_boat(vi, *stage),
                Action::EmptyBoat => self.empty_boat(vi),
                Action::Drop if v.is_boat() => self.bring_ashore(vi),
                Action::Drop => self.put_down(vi, None),
                Action::MoveBucket(up) => {
                    if let Some(b) = v.bucket.as_mut().filter(|b| b.down == *up) {
                        b.down = !*up;
                        b.time = 0.0;
                    }
                }
                Action::Move(p) => {
                    // not on top of another one, unless it only passes by
                    let last = !matches!(v.actions.queue.front(), Some(Action::Move(_)));
                    let near = v.position.distance(*p) < 800.0;
                    let straight = v.faces.take();
                    if let Some(facing) = straight.filter(|_| near) {
                        v.shunts = Some((*p, facing));
                    } else {
                        self.drive_beside(vi, *p, last);
                    }
                }
                Action::MoveToObject(t) => {
                    let me = self.vehicles[vi].transform.w_axis.truncate();
                    let pos = self
                        .persons
                        .iter()
                        .find(|p| p.id == *t)
                        .map(|p| p.position)
                        .or_else(|| {
                            self.vehicles
                                .iter()
                                .find(|x| x.id == *t)
                                .map(|x| x.position)
                        })
                        .or_else(|| {
                            let t = self.things.get(*t as i64);
                            let burns = self.fires.is_burning(t?.id as i64);
                            t.filter(|_| !burns).map(|t| t.center().truncate())
                        })
                        .or_else(|| {
                            // a fire: close enough for the cannon
                            let f = self.fires.nearest_fire(*t as i64, me)?;
                            let d = (me - f).truncate();
                            let keep = script_host::CANNON_RANGE * 0.6;
                            Some(f.truncate() + d.normalize_or_zero() * keep.min(d.length()))
                        });
                    if let Some(p) = pos {
                        let mover = self.vehicles[vi].asset.mover;
                        if self.vehicles[vi].flies {
                            self.vehicles[vi].flight = Some((p, true));
                        } else {
                            self.vehicles[vi].drive_to(world.nav_for(mover), p);
                        }
                    }
                }
                Action::ReturnToBase => {
                    let gate = self.gate_of("departure", &self.vehicles[vi].asset);
                    let v = &mut self.vehicles[vi];
                    let near = || units::exit_point(world.nav_for(v.asset.mover), v.position);
                    if let Some(exit) = gate.or_else(near) {
                        if v.flies {
                            v.flight = Some((exit, false));
                            v.leaving = true;
                        } else if v.drive_to(world.nav_for(v.asset.mover), exit) {
                            v.leaving = true;
                        }
                    }
                }
                Action::UsePath(p) => self.follow_path(id, *p, None),
                Action::Evacuate(h) => {
                    let me = self.vehicles[vi].position;
                    self.evacuate(me, *h);
                }
                Action::RedirectCar => {
                    // another way to where it was going
                    self.state.followers.remove(&id);
                    if let Some(to) = v.path.last().copied() {
                        v.drive_to(world.nav_for(v.asset.mover), to);
                    }
                }
                Action::UnloadPerson => {
                    self.put_down(vi, None);
                    self.lay_out(vi);
                }
                Action::Disappear(_) => self.vehicles[vi].hidden = true,
                Action::LightOn(on) => self.vehicles[vi].light_on = *on,
                Action::ExecuteCommand(cmd, target, child) => {
                    execute.push((cmd.clone(), self.vehicles[vi].id as i64, *target, *child))
                }
                Action::DeleteOwner => remove.push(self.vehicles[vi].id),
                _ => {}
            }
            self.vehicles[vi].actions.current = Some(next);
        }
        // persons
        let mut exits: HashMap<u32, usize> = HashMap::new();
        let mut put_in = Vec::new();
        for pi in 0..self.persons.len() {
            let p = &mut self.persons[pi];
            if p.role == 2 && p.is_down() != p.was_down {
                p.was_down = p.is_down();
                if p.was_down {
                    p.actions.clear();
                }
            }
            if std::mem::take(&mut self.persons[pi].actions.interrupted) {
                self.persons[pi].busy_anim = None;
                self.persons[pi].stop();
            }
            self.persons[pi].actions.elapsed += dt;
            let id = self.persons[pi].id;
            self.broken_off(id, |app| &mut app.persons[pi].actions);
            if let Some(Action::Extinguish(target, energy)) =
                self.persons[pi].actions.current.clone()
            {
                let p = &self.persons[pi];
                let pid = p.id;
                let hands =
                    p.transform
                        .transform_point3(Vec3::new(30.0, 0.0, p.asset.height * 0.55));
                let reach = if energy >= 20.0 { 900.0 } else { 520.0 };
                let going =
                    !p.is_moving() && self.fires.extinguish(target, hands, reach, energy, dt);
                if going {
                    if let Some(to) = self.fires.nearest_fire(target, hands) {
                        let d = to - hands;
                        let p = &mut self.persons[pi];
                        p.heading = d.y.atan2(d.x);
                        p.busy_anim = Some(if energy >= 20.0 {
                            "usehose"
                        } else {
                            "useextinguis"
                        });
                        if let Some(vfs) = self.vfs.clone() {
                            self.fires.spray(&vfs, pid, hands, to, "waterjet01");
                        }
                    }
                    continue;
                }
                self.fires.stop_spray(pid);
                self.persons[pi].busy_anim = None;
                self.persons[pi]
                    .actions
                    .on_to_the_next(&self.fires, hands, reach);
            }
            let working = match self.persons[pi].actions.current.clone() {
                Some(Action::Heal(t)) => self.treat(pi, t),
                Some(Action::Lift(t)) => self.lift(pi, t),
                Some(Action::Arrest(t)) => self.arrest(pi, t, dt),
                Some(Action::Fight(t, most)) => self.fight(pi, t, most, dt),
                Some(Action::UseEquipment(t, child, time)) => {
                    self.use_equipment(pi, t, child, time)
                }
                Some(Action::ScoutHouse(h)) => self.scout_house(pi, h),
                Some(Action::ScoutArea) => self.scout_area(pi),
                Some(Action::Use(t)) => {
                    let p = &mut self.persons[pi];
                    let busy =
                        p.actions.elapsed < p.actions.takes.unwrap_or(crate::actions::USE_TIME);
                    p.busy_anim = busy.then_some("useobjmid");
                    if !busy {
                        self.used(t);
                    }
                    busy
                }
                Some(Action::Pull(t)) => self.pull(pi, t),
                Some(Action::StopPulling) => self.stop_pulling(pi),
                Some(Action::DogSearch(from)) => {
                    let start = from.unwrap_or(self.persons[pi].position);
                    self.persons[pi].actions.current = Some(Action::DogSearch(Some(start)));
                    self.dog_search(pi, start, dt)
                }
                Some(Action::PlaceBarrier(at)) => self.place_barrier(pi, at, dt),
                Some(Action::Repair(v)) => self.repair(pi, v, dt),
                Some(Action::Halt(radius)) => self.halt_persons(pi, radius),
                Some(Action::Cool(t)) => self.cool(pi, t, dt),
                Some(Action::TurnBase(_)) => self
                    .ladder_of(pi)
                    .and_then(|vi| self.vehicles[vi].ladder.as_ref())
                    .is_some_and(|l| l.moving()),
                Some(Action::CannonExtinguish(t, e)) => self.ladder_cannon(pi, t, e, dt),
                Some(Action::Throw(at)) => self.throw_flash(pi, at),
                Some(Action::Negotiate(t)) => self.negotiate(pi, t),
                Some(Action::HaltVehicles(radius)) => self.halt_vehicles(pi, radius),
                Some(Action::Redirect) => self.redirect(pi),
                Some(Action::Shoot(t)) => self.shoot(pi, t),
                Some(Action::MoveToShoot(t)) => self.close_in(pi, t),
                Some(Action::CheckVictim(t)) => self.examine(pi, t),
                Some(Action::ThrowStone(at)) => self.hurl(pi, at, foes::Weapon::Stones),
                Some(Action::ThrowMolotov(at)) => self.hurl(pi, at, foes::Weapon::Molotov),
                Some(Action::SwitchAnim(a)) => {
                    // it stays in that pose until the next thing it does
                    let p = &self.persons[pi];
                    let once = p.asset.plays_once(a);
                    let long = p.asset.length(a).filter(|_| once).unwrap_or(1.0);
                    a != "none" && a != "idle" && p.actions.elapsed < long
                }
                Some(Action::PlayAnim(a, time)) => {
                    let p = &mut self.persons[pi];
                    let long = match time > 0.0 {
                        true => time,
                        false => p.asset.length(a).unwrap_or(1.0),
                    };
                    let busy = p.actions.elapsed < long;
                    if !busy {
                        p.busy_anim = None;
                    }
                    busy
                }
                _ => false,
            };
            if working {
                continue;
            }
            let finished = match &self.persons[pi].actions.current {
                None => true,
                Some(
                    Action::Move(_)
                    | Action::MoveToObject(_)
                    | Action::EnterHouse(_)
                    | Action::LeaveHouse,
                ) => !self.persons[pi].is_moving(),
                Some(Action::Wait(t)) => self.persons[pi].actions.elapsed >= *t,
                Some(Action::Ask(t)) => {
                    let (t, done) = (*t, self.persons[pi].actions.elapsed >= 2.0);
                    if done {
                        self.speak(t);
                    }
                    done
                }
                Some(Action::Dive(_)) => self.persons[pi].dive.is_none(),
                Some(Action::JumpIn(_)) => self.persons[pi].jump.is_none(),
                Some(Action::UsePath(_)) => {
                    !self.state.followers.contains_key(&self.persons[pi].id)
                }
                Some(Action::Disappear(t)) => self.persons[pi].actions.elapsed >= *t,
                _ => true,
            };
            if !finished {
                continue;
            }
            let pid = self.persons[pi].id;
            if let Some(a) = self.persons[pi].actions.current.take() {
                self.has_ended(pid, &a);
            }
            let Some(next) = self.persons[pi].actions.queue.pop_front() else {
                continue;
            };
            match self.may_start(pid, &next) {
                campaign::Verdict::Go => {}
                campaign::Verdict::Skip => continue,
                campaign::Verdict::Clear => {
                    self.persons[pi].actions.queue.clear();
                    continue;
                }
            }
            self.persons[pi].actions.elapsed = 0.0;
            match &next {
                Action::LeaveCar => {
                    if let Some(vid) = self.persons[pi].in_vehicle {
                        // a driving vehicle stops first; the crew waits for it
                        if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == vid) {
                            if v.is_moving() {
                                v.stop();
                                v.leaving = false;
                            }
                            if v.flies && v.altitude > 5.0 {
                                if v.flight.is_none_or(|f| !f.1) {
                                    v.flight = Some((v.position, true));
                                }
                                self.persons[pi].actions.queue.push_front(next);
                                continue;
                            }
                            if v.speed > 1.0 {
                                self.persons[pi].actions.queue.push_front(next);
                                continue;
                            }
                        }
                        if let Some(v) = self.vehicles.iter().find(|v| v.id == vid) {
                            let n = exits.entry(vid).or_default();
                            let way_out = if v.is_boat() {
                                boats::ashore(v, *n, &self.persons[pi], &world)
                            } else {
                                Some(self.exit_spot(v, *n, &world))
                            };
                            let Some((spot, heading)) = way_out else {
                                self.persons[pi].actions.clear();
                                self.toast("The boat has to be at a landing stage");
                                continue;
                            };
                            *n += 1;
                            let wet = v.is_boat()
                                && world.map.water_at(spot.x, spot.y).is_some()
                                && world.can_dive(spot);
                            self.use_door(vid, crate::vdoors::PERSON, spot);
                            let p = &mut self.persons[pi];
                            p.in_vehicle = None;
                            p.patient = false;
                            p.in_water = wet;
                            p.outdoors();
                            p.position = spot;
                            p.heading = heading;
                            p.place(&world.map);
                            self.dog_out(pid, vid, &world);
                        }
                    }
                }
                Action::Move(to) => {
                    // a spot in a house one can look into: through its door
                    let h = self.open_houses.iter().copied().find(|h| {
                        let h = world.houses.get(*h);
                        h.is_some_and(|h| h.contains(*to) && h.ground_entrance().is_some())
                    });
                    let h = h.filter(|h| !self.locks.houses.contains(h));
                    let p = &mut self.persons[pi];
                    if p.in_vehicle.is_none() && (h.is_none() || !p.walk_into(&world, *to, h)) {
                        p.walk_to(&world, *to);
                    }
                }
                Action::Dive(t) => {
                    let p = &mut self.persons[pi];
                    p.dive = p.in_water.then_some((0.0, t.max(5.0)));
                }
                Action::EnterHouse(h) => self.enter_house(pi, *h, &world),
                Action::LeaveHouse => self.leave_house(pi, &world),
                Action::MoveToObject(t) => {
                    let me = self.persons[pi].position;
                    // to somebody (or a fire) in a house
                    let inside = self
                        .persons
                        .iter()
                        .find(|p| p.id == *t)
                        .and_then(|p| Some((p.house?.0, p.position)))
                        .or_else(|| self.fire_in_my_house(pi, *t as i64, &world));
                    if let Some((h, at)) = inside {
                        let d = (me - at).normalize_or(V2::X) * 45.0;
                        let nav = &world.houses[h].nav;
                        let spot = if nav.is_free(at + d) { at + d } else { at };
                        self.persons[pi].walk_into(&world, spot, Some(h));
                        self.persons[pi].actions.current = Some(next);
                        continue;
                    }
                    let fire = self
                        .fires
                        .nearest_fire(*t as i64, Vec3::new(me.x, me.y, 0.0));
                    let spot = if let Some(f) = fire {
                        // stand back from the flames, within reach
                        let d = me - f.truncate();
                        let keep = 300.0f32;
                        Some(f.truncate() + d.normalize_or_zero() * keep.min(d.length()))
                    } else if let Some(v) = self.vehicles.iter().find(|v| v.id == *t) {
                        // the side of the vehicle nearest to us
                        let a = v.transform.transform_point3(Vec3::new(
                            v.asset.center.x,
                            v.asset.size.y * 0.5 + 35.0,
                            0.0,
                        ));
                        let b = v.transform.transform_point3(Vec3::new(
                            v.asset.center.x,
                            -(v.asset.size.y * 0.5 + 35.0),
                            0.0,
                        ));
                        let (a, b) = (V2::new(a.x, a.y), V2::new(b.x, b.y));
                        Some(if a.distance(me) < b.distance(me) {
                            a
                        } else {
                            b
                        })
                    } else {
                        self.persons
                            .iter()
                            .find(|p| p.id == *t)
                            .map(|p| {
                                let d = (me - p.position).normalize_or_zero();
                                p.position + d * 60.0
                            })
                            .or_else(|| {
                                let t = self.things.get(*t as i64)?;
                                Some(t.beside(me, 45.0))
                            })
                    };
                    if let Some(spot) = spot {
                        self.persons[pi].walk_to(&world, spot);
                    }
                }
                Action::EnterCar(vid) => {
                    let used = self.persons.iter().filter(|p| p.rides_in(*vid)).count();
                    if let Some(v) = self.vehicles.iter().find(|v| v.id == *vid) {
                        let reach = v.asset.size.x + if v.is_boat() { 500.0 } else { 0.0 };
                        let close = self.persons[pi].position.distance(v.position) < reach;
                        if close && used < v.capacity {
                            self.dog_in(pid, *vid);
                            let from = self.persons[pi].position;
                            self.use_door(*vid, crate::vdoors::PERSON, from);
                            self.load_patient(pid, *vid);
                            self.persons[pi].in_vehicle = Some(*vid);
                            self.persons[pi].outdoors();
                            self.persons[pi].stop();
                            self.persons[pi].in_water = false;
                            self.deselect(pid);
                        }
                    }
                }
                Action::GetEquipment(vid, equip) => {
                    let from = self.persons[pi].position;
                    self.use_door(*vid, crate::vdoors::EQUIPMENT, from);
                    self.persons[pi].equipment = *equip;
                }
                Action::SwitchAnim(a) => {
                    self.persons[pi].busy_anim = Some(*a).filter(|a| *a != "none" && *a != "idle");
                    self.persons[pi].posed = self.persons[pi].busy_anim;
                }
                Action::PlayAnim(a, time) => {
                    self.persons[pi].busy_anim = Some(*a);
                    self.persons[pi].posed = (*time <= 0.0).then_some(*a);
                }
                Action::UsePath(p) => self.follow_path(pid, *p, None),
                Action::Disappear(_) => self.persons[pi].hidden = true,
                Action::EquipWeapon(on) => {
                    let pistol = self.consts.as_mut().and_then(|c| c.get("EQUIP_PISTOL"));
                    let p = &mut self.persons[pi];
                    p.equipment = if *on { pistol.unwrap_or(0) } else { 0 };
                    // no longer aiming either
                    p.busy_anim = None;
                }
                Action::Aim(on) => self.persons[pi].aiming = *on,
                Action::SendPeople(r, to) => self.send_people(pi, *r, *to),
                Action::PickUp(id) => {
                    self.pick_up(pi, *id);
                    self.pack_up_pad(pi, *id);
                }
                Action::CallDog => self.call_dog(pid),
                Action::EnterBasket(vid) => self.enter_basket(pi, *vid),
                Action::BasketDown(at) => {
                    if let Some(v) = self.persons[pi].basket {
                        self.leave_basket(v, *at);
                    }
                }
                Action::TurnBase(t) => self.turn_ladder(pi, *t),
                Action::StopUseCannon => self.fires.stop_spray(pid),
                Action::ShowHide(hide) => self.persons[pi].hidden = *hide,
                Action::Release => self.release(pid),
                Action::PutInBase => put_in.push(pid),
                Action::JumpIn(to) => self.jump_in(pi, *to),
                Action::Evacuate(h) => {
                    let me = self.persons[pi].position;
                    self.evacuate(me, *h);
                }
                Action::PutInCar(vid) => self.load_patient(pid, *vid),
                Action::UnloadPerson => {
                    let (spot, heading) = (self.persons[pi].position, self.persons[pi].heading);
                    let ahead = spot + V2::from_angle(heading) * 70.0;
                    let house = self.persons[pi].house;
                    let nav = house.map_or(&world.nav_person, |h| &world.houses[h.0].nav);
                    let ahead = if nav.is_free(ahead) { ahead } else { spot };
                    for p in &mut self.persons {
                        if p.carried_by == Some(pid) {
                            p.carried_by = None;
                            p.house = house;
                            p.position = ahead;
                            p.place(&world.map);
                        }
                    }
                }
                Action::RemoveEquipment => {
                    self.persons[pi].equipment = 0;
                    self.persons[pi].hose = None;
                }
                Action::TurnTo(p) => {
                    let d = *p - self.persons[pi].position;
                    if d.length_squared() > 1.0 {
                        self.persons[pi].heading = d.y.atan2(d.x);
                    }
                }
                Action::TurnToObject(t) => {
                    let target = self
                        .vehicles
                        .iter()
                        .find(|v| v.id == *t)
                        .map(|v| v.position)
                        .or_else(|| self.persons.iter().find(|p| p.id == *t).map(|p| p.position))
                        .or_else(|| {
                            let t = self.things.get(*t as i64)?;
                            Some(t.center().truncate())
                        });
                    if let Some(tp) = target {
                        let d = tp - self.persons[pi].position;
                        if d.length_squared() > 1.0 {
                            self.persons[pi].heading = d.y.atan2(d.x);
                        }
                    }
                }
                Action::ExecuteCommand(cmd, target, child) => {
                    execute.push((cmd.clone(), pid as i64, *target, *child))
                }
                Action::DeleteOwner => remove.push(pid),
                _ => {}
            }
            self.persons[pi].actions.current = Some(next);
        }
        for by in put_in {
            self.put_in_base(by);
        }
        self.carry_along(&world);
        // persons inside vehicles ride along
        for p in &mut self.persons {
            if let Some(vid) = p.in_vehicle {
                if let Some(v) = self.vehicles.iter().find(|v| v.id == vid) {
                    p.position = v.position;
                    p.heading = v.heading;
                }
            }
        }
        if !remove.is_empty() {
            self.vehicles.retain(|v| !remove.contains(&v.id));
            self.persons.retain(|p| {
                !remove.contains(&p.id) && !p.in_vehicle.is_some_and(|v| remove.contains(&v))
            });
        }
        for (cmd, caller, target, child) in execute {
            self.with_scripts(Vec3::ZERO, |c, w| {
                c.push_actions(&cmd, caller, target, child, w)
            });
        }
    }

    fn person_asset(&mut self, prototype: &str) -> Option<Arc<PersonAsset>> {
        if let Some(a) = self.person_assets.get(prototype) {
            return a.clone();
        }
        let vfs = self.vfs.clone()?;
        let textures = self
            .vehicle_textures
            .get_or_insert_with(|| TextureCache::new(&vfs));
        let asset = match load_person(&vfs, textures, &mut self.animations, prototype) {
            Ok(a) => Some(Arc::new(a)),
            Err(e) => {
                eprintln!("{e}");
                None
            }
        };
        self.person_assets
            .insert(prototype.to_string(), asset.clone());
        asset
    }

    /// Let the crew of a vehicle get out.
    fn unload(&mut self, vehicle: u32) {
        // the game's own EmptyCar command, when the vehicle has it
        let has_script = self
            .unit_commands(vehicle)
            .iter()
            .any(|c| c.eq_ignore_ascii_case("EmptyCar"))
            && self
                .commands
                .as_ref()
                .is_some_and(|c| c.get("EmptyCar").is_some());
        if has_script {
            let id = vehicle as i64;
            let ok = self
                .with_scripts(Vec3::ZERO, |c, w| {
                    if c.check_possible("EmptyCar", id, w) {
                        c.push_actions("EmptyCar", id, id, 0, w);
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if !ok {
                self.toast("Nobody to get out");
            }
            return;
        }
        if !self.passengers_of(vehicle).is_empty() {
            for p in self.persons.iter_mut().filter(|p| p.rides_in(vehicle)) {
                p.actions
                    .push(crate::actions::Push::NewList, Action::LeaveCar);
            }
            return;
        }
        let Some(world) = self.world.clone() else {
            return;
        };
        let Some(vi) = self.vehicles.iter().position(|v| v.id == vehicle) else {
            return;
        };
        if self.vehicles[vi].is_moving() {
            self.vehicles[vi].stop();
        }
        let crew = std::mem::take(&mut self.vehicles[vi].crew);
        let mut kept = Vec::new();
        let mut out = 0;
        for id in crew {
            let Some(entry) = self
                .personnel
                .iter()
                .find(|p| p.id.eq_ignore_ascii_case(&id))
                .cloned()
            else {
                kept.push(id);
                continue;
            };
            let Some(asset) = self.person_asset(&entry.prototype) else {
                kept.push(id);
                continue;
            };
            let v = &self.vehicles[vi];
            // get out on both sides, spread along the vehicle
            let side = if out % 2 == 0 { -1.0 } else { 1.0 };
            let along = ((out / 2) as f32 - 0.5) * 55.0;
            let local = Vec3::new(
                v.asset.center.x + along,
                side * (v.asset.size.y * 0.5 + 40.0),
                0.0,
            );
            let p = v.transform.transform_point3(local);
            let mut spot = V2::new(p.x, p.y);
            if !world.nav_person.is_free(spot) {
                spot = world.nav_person.nearest_free(spot).unwrap_or(spot);
            }
            let heading = v.heading + side * std::f32::consts::FRAC_PI_2;
            let mut person =
                Person::new(self.next_id, &entry.id, &entry.name, asset, spot, heading);
            self.next_id += 1;
            person.place(&world.map);
            let pid = person.id;
            if let Some(owner) = self.state.owners.get(&vehicle).copied() {
                self.state.owners.insert(pid, owner);
            }
            self.persons.push(person);
            out += 1;
        }
        self.vehicles[vi].crew = kept;
        if out == 0 {
            self.toast("Nobody to get out");
        }
    }

    fn selected_vehicle_id(&self) -> Option<u32> {
        self.selected
    }

    /// Send the selected persons somewhere, or into a vehicle.
    fn order_persons(&mut self, dest: Vec3, vehicle: Option<u32>) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let ids = self.selected_persons.clone();
        if let Some(vid) = vehicle {
            let Some(v) = self.vehicles.iter().find(|v| v.id == vid) else {
                return;
            };
            let free = v.capacity.saturating_sub(v.crew.len());
            let center = v.transform.transform_point3(v.asset.center);
            let side = v.transform.transform_vector3(Vec3::Y) * (v.asset.size.y * 0.5 + 35.0);
            let spot = V2::new(center.x - side.x, center.y - side.y);
            let mut boarding = 0;
            for p in self.persons.iter_mut().filter(|p| ids.contains(&p.id)) {
                if boarding >= free {
                    break;
                }
                if p.walk_to(&world, spot) {
                    p.task = Task::Boarding(vid);
                    boarding += 1;
                }
            }
            if boarding < ids.len() {
                self.toast("Not everybody fits in");
            }
            return;
        }
        let center = V2::new(dest.x, dest.y);
        let spots = persons::formation(center, ids.len(), 50.0);
        let mut failed = false;
        for (p, spot) in self
            .persons
            .iter_mut()
            .filter(|p| ids.contains(&p.id))
            .zip(spots)
        {
            failed |= !p.walk_to(&world, spot);
        }
        if failed {
            self.toast("Can't get there on foot");
        }
        self.order_marker = Some((
            Vec3::new(dest.x, dest.y, world.map.top_at(dest.x, dest.y)),
            0.0,
        ));
    }

    fn send_selected(&mut self, dest: Vec3) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let id = self.selected;
        let Some(vi) = self.vehicles.iter().position(|v| Some(v.id) == id) else {
            return;
        };
        self.vehicles[vi].leaving = false;
        let to = V2::new(dest.x, dest.y);
        if self.being_boarded(vi) {
            let list = &mut self.vehicles[vi].actions;
            list.push(crate::actions::Push::NewList, Action::Move(to));
            self.order_marker = Some((dest, 0.0));
        } else if self.drive_beside(vi, to, true) {
            let d = self.vehicles[vi]
                .destination()
                .unwrap_or(V2::new(dest.x, dest.y));
            self.order_marker = Some((Vec3::new(d.x, d.y, world.map.top_at(d.x, d.y)), 0.0));
        } else {
            self.toast("The vehicle can't get there");
        }
    }

    /// A map may say where a department comes from and leaves to, with areas
    /// called `arrival_Ambulance` and `departure_Ambulance`; without them it
    /// is the nearest road off the map.
    fn gate_of(&self, word: &str, asset: &oe_assets::VehicleAsset) -> Option<V2> {
        if asset.mover != oe_assets::Mover::Land {
            return None;
        }
        let same = |u: &&UnitEntry| u.prototype.eq_ignore_ascii_case(&asset.prototype);
        let unit = self.catalog.iter().find(same)?;
        let name = format!("{word}_{}", unit.department);
        let areas = &self.world.as_ref()?.map.areas;
        let area = areas.iter().find(|a| a.name.eq_ignore_ascii_case(&name))?;
        let sum: V2 = area.points.iter().map(|p| V2::new(p[0], p[1])).sum();
        Some(sum / area.points.len().max(1) as f32)
    }

    fn send_vehicle_home(&mut self, id: u32) -> bool {
        let Some(world) = self.world.clone() else {
            return false;
        };
        let own = |v: &Vehicle| v.id == id && v.selectable;
        let Some(vi) = self.vehicles.iter().position(own) else {
            return false;
        };
        let gate = self.gate_of("departure", &self.vehicles[vi].asset);
        let v = &mut self.vehicles[vi];
        let nav = world.nav_for(v.asset.mover);
        let exit = gate.or_else(|| units::exit_point(nav, v.position));
        let ok = exit.is_some_and(|exit| v.drive_to(nav, exit));
        if ok {
            v.leaving = true;
        }
        self.deselect(id);
        ok
    }

    fn send_home(&mut self) {
        if let Some(id) = self.selected_vehicle_id() {
            self.call(players::CallFor::Home(id));
        }
    }

    /// Routes take into account what was moved. Only possible while nobody
    /// else looks at the world; otherwise a moment later.
    fn settle_ground(&mut self) {
        if self.things.changes.is_empty()
            && self.locks.opened.is_empty()
            && self.things.new_bridges.is_empty()
            && self.state.areas.is_empty()
        {
            return;
        }
        if let Some(world) = self.world.as_mut().and_then(Arc::get_mut) {
            for (h, child) in self.locks.opened.drain(..) {
                let house = &mut world.houses[h];
                let doors = house.doors.iter().filter(|d| d.child == child);
                let walls: Vec<_> = doors.map(|d| d.wall).collect();
                house.nav.take(&walls);
            }
            for (what, there) in self.things.changes.drain(..) {
                world.block(&what, there);
            }
            for site in self.things.new_bridges.drain(..) {
                world.lay_bridge(site);
            }
        }
        self.change_areas();
    }

    fn simulate(&mut self, dt: f32) {
        if self.is_guest() {
            return;
        }
        self.simulating = true;
        self.simulate_world(dt);
        self.simulating = false;
        self.free_units(dt);
    }

    fn simulate_world(&mut self, dt: f32) {
        self.take_away();
        self.things.advance(dt);
        self.settle_ground();
        let Some(world) = self.world.clone() else {
            return;
        };
        self.sim_time += dt;
        self.sky_step(dt);
        if let Some(vfs) = self.vfs.clone() {
            self.fires.update(&vfs, dt);
            self.bangs();
            self.fires.update_map_effects(&vfs, dt, self.camera.target);
        }
        self.incidents(dt);
        let gaps = units::gaps(&self.vehicles);
        // traffic waits for crews and for those who lie on the road
        let on_road = self.people_on_road();
        for (v, gap) in self.vehicles.iter_mut().zip(gaps) {
            // nothing holds up a parked one
            if !v.is_moving() && v.speed == 0.0 {
                v.update(dt, &world.map, gap);
                continue;
            }
            let more = [
                street::barrier_gap(v, &self.dummies),
                self.street.signals.gap(v),
                street::people_gap(v, &on_road),
            ];
            let gap = more.into_iter().flatten().chain(gap).reduce(f32::min);
            v.update(dt, &world.map, gap);
        }
        self.fly(dt);
        self.fly_planes(dt);
        self.ropes(dt);
        self.vehicles.iter_mut().for_each(|v| v.animate(dt));
        let shut: Vec<Vec3> = self
            .vehicles
            .iter()
            .filter(|v| v.door_shut)
            .map(|v| v.transform.w_axis.truncate())
            .collect();
        for at in shut {
            self.sound_at("mod:Audio/FX/Vehicles/CarDoorClose.wav", at);
        }
        self.crane_step(dt);
        self.carry_loads();
        self.crossings_step(dt);
        self.water_cannons(dt);
        units::overtake(&mut self.vehicles, &world, dt);
        self.look_for_room();
        self.update_street(dt);
        self.frighten(dt);
        self.foes(dt);
        self.cover();
        self.check_hoses();
        self.damage_vehicles(dt);
        self.smoulder(dt);
        self.turn_at_barriers();
        self.run_dummies(dt);
        self.update_health(dt);
        self.run_actions(dt);
        self.ladders(dt);
        self.hold_equipment();
        self.look_inside();
        self.drag_along();
        persons::spread(&mut self.persons, &world.nav_person, dt);
        let mut boarded = Vec::new();
        for p in &mut self.persons {
            if p.in_vehicle.is_some() || p.carried_by.is_some() {
                continue;
            }
            if p.basket.is_some() || p.aloft.is_some() || p.jump.is_some() {
                // stands still up there
                let at = p.transform;
                p.update(dt, &world.map);
                p.transform = at;
                continue;
            }
            if p.update(dt, &world.map) {
                if let Task::Boarding(vid) = p.task {
                    boarded.push((p.id, vid));
                }
            }
        }
        self.jump_pads(dt);
        for (pid, vid) in boarded {
            let Some(v) = self.vehicles.iter_mut().find(|v| v.id == vid) else {
                if let Some(p) = self.persons.iter_mut().find(|p| p.id == pid) {
                    p.task = Task::Idle;
                }
                continue;
            };
            let Some(pi) = self.persons.iter().position(|p| p.id == pid) else {
                continue;
            };
            let used = self.persons.iter().filter(|p| p.rides_in(vid)).count();
            if used < v.capacity && self.persons[pi].position.distance(v.position) < v.asset.size.x
            {
                let from = self.persons[pi].position;
                self.use_door(vid, crate::vdoors::PERSON, from);
                self.persons[pi].in_vehicle = Some(vid);
                self.persons[pi].task = Task::Idle;
                self.deselect(pid);
            } else {
                self.persons[pi].task = Task::Idle;
            }
        }
        let before = self.vehicles.len();
        let mut gone: Vec<u32> = self
            .vehicles
            .iter()
            .filter(|v| v.leaving && !v.is_moving() && v.flight.is_none())
            .map(|v| v.id)
            .collect();
        // and what they have on them
        let on = |v: &&Vehicle| v.loaded_on.is_some_and(|c| gone.contains(&c));
        let loads: Vec<u32> = self.vehicles.iter().filter(on).map(|v| v.id).collect();
        gone.extend(
            loads
                .into_iter()
                .filter(|l| !gone.contains(l))
                .collect::<Vec<_>>(),
        );
        for v in &gone {
            let inside = self.persons.iter().filter(|p| p.in_vehicle == Some(*v));
            let mut all: Vec<u32> = inside.map(|p| p.id).chain([*v]).collect();
            let thing = self.things.carried(*v).map(|t| t.id);
            all.extend(thing);
            for id in all {
                self.mission_left(id);
            }
            if let Some(t) = thing {
                self.fires.smoke(t as i64, None);
                self.fires.douse(t as i64);
                self.things.remove(t as i64);
            }
        }
        self.deliver(&gone);
        self.back_in_the_garage(dt);
        self.persons
            .retain(|p| !p.in_vehicle.is_some_and(|v| gone.contains(&v)));
        self.vehicles.retain(|v| !gone.contains(&v.id));
        if self.vehicles.len() != before {
            self.forget_gone_vehicles();
        }
        self.tidy_seats();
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
            // tests go faster than the clock
            self.supervisor_step(dt);
            self.projection_step(dt);
        }
        self.mission_step(dt);
    }

    /// (test) send everything ordered at the nearest fire, the game's way:
    /// vehicles get the right-click command, crews fetch extinguishers.
    fn test_firefight(&mut self) {
        let step = |app: &mut App, secs: f32| {
            for _ in 0..(secs * 30.0) as usize {
                app.simulate(1.0 / 30.0);
            }
        };
        let Some(target) = self
            .fires
            .objects
            .iter()
            .find(|o| self.fires.is_burning(o.id() as i64))
            .map(|o| (o.id() as i64, o.center))
        else {
            println!("nothing is burning");
            return;
        };
        let report = |app: &App, what: &str| {
            let o = app.fires.object(target.0).unwrap();
            let temps: Vec<String> = o
                .points
                .iter()
                .map(|&p| {
                    let p = &app.fires.points[p];
                    format!("{:.2}{}", p.temp, if p.active() { "*" } else { "" })
                })
                .collect();
            println!("{what}: fire points {}", temps.join(" "));
        };
        report(self, "before");
        let vehicles: Vec<u32> = self.vehicles.iter().map(|v| v.id).collect();
        for &v in &vehicles {
            self.selected = Some(v);
            self.selected_persons.clear();
            let ok = self.default_command(target.0, target.1);
            println!("vehicle {v}: right-click on the fire -> {ok}");
        }
        self.selected = None;
        // crews out, fetch extinguishers, put it out
        for &v in &vehicles {
            self.unload(v);
        }
        step(self, 3.0);
        let fire_vehicle = vehicles.first().copied();
        let crew: Vec<u32> = self
            .persons
            .iter()
            .filter(|p| p.on_foot())
            .map(|p| p.id)
            .collect();
        if let Some(fv) = fire_vehicle {
            self.selected_persons = crew.clone();
            let ok = self.run_command("GetExtinguisher", Some(fv as i64), Vec3::ZERO);
            println!("crew: GetExtinguisher -> {ok}");
            step(self, 8.0);
            let equipped = self.persons.iter().filter(|p| p.equipment != 0).count();
            println!("{equipped} persons carry something");
            let ok = self.run_command("Extinguish", Some(target.0), target.1);
            println!("crew: Extinguish -> {ok}");
        }
        for i in 1..=4 {
            step(self, 10.0);
            report(self, &format!("after {}s", i * 10));
        }
        self.selected_persons.clear();
    }

    /// (test) select whoever has the alarm command `cmd` (through the
    /// groups, as a player would) and alarm to the camera's spot.
    fn test_alarm_run(&mut self, cmd: &str) {
        let step = |app: &mut App, secs: f32| {
            for _ in 0..(secs * 30.0) as usize {
                app.simulate(1.0 / 30.0);
            }
        };
        for (g, ids) in self.groups.iter().enumerate() {
            println!("group {}: {:?}", g + 1, ids);
        }
        let g = (0..6).find(|&g| {
            self.groups[g].iter().any(|id| {
                self.unit_commands(*id)
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case(cmd))
            })
        });
        let Some(g) = g else {
            println!("no group has {cmd}");
            return;
        };
        self.select_group(g);
        let avail: Vec<String> = self.available_commands().into_iter().map(|c| c.0).collect();
        println!("group {} selected, commands: {}", g + 1, avail.join(" "));
        let to = Vec3::new(self.camera.target.x, self.camera.target.y, 0.0);
        let ok = self.run_command(cmd, Some(FLOOR_ID), to);
        println!("{cmd} -> {ok}");
        for t in 1..=self.test_secs.max(30) / 10 {
            let t = t * 10;
            step(self, 10.0);
            let out: Vec<String> = self
                .vehicles
                .iter()
                .filter(|v| v.speed > 1.0 || v.is_moving() || !v.actions.is_idle())
                .map(|v| {
                    let inside = self.persons.iter().filter(|p| p.rides_in(v.id)).count();
                    format!(
                        "{} {} ({} inside, at {:.0},{:.0} speed {:.0}, {} to go)",
                        v.name,
                        v.actions.current_name(),
                        inside,
                        v.position.x,
                        v.position.y,
                        v.speed,
                        v.path.len() - v.next
                    )
                })
                .collect();
            let walking = self.persons.iter().filter(|p| p.is_moving()).count();
            println!(
                "after {t}s: {walking} persons walking; vehicles: {}",
                out.join(", ")
            );
        }
    }

    /// Injured persons who are still out there.
    fn injured_count(&self) -> usize {
        self.persons
            .iter()
            .filter(|p| p.health.injured && !p.health.dead())
            .count()
    }

    /// A doctor at work on `target`; false when there is nothing to do.
    fn treat(&mut self, pi: usize, target: u32) -> bool {
        let me = self.persons[pi].position;
        let elapsed = self.persons[pi].actions.elapsed;
        let patient = self.persons.iter_mut().find(|p| p.id == target);
        let mut first = false;
        let going = patient.is_some_and(|p| {
            let ok = p.on_foot()
                && p.health.injured
                && !p.health.dead()
                && !p.is_pinned()
                && (p.health.life < persons::MAX_LIFE || !p.health.classified || elapsed < 2.0)
                && p.position.distance(me) < 200.0
                // a script may forbid any gain: then only a look at the patient
                && (p.health.gain > 0.0 || elapsed < 4.0);
            p.health.healing |= ok;
            first = ok && !p.health.classified;
            p.health.classified |= ok;
            ok
        });
        if first {
            self.scream(target, "Treated");
        }
        let doctor = &mut self.persons[pi];
        doctor.busy_anim = going.then_some(if doctor.is_paramedic_team() {
            "paramedictreat"
        } else {
            "treatinjured1"
        });
        going
    }

    /// Two seconds to get `target` onto the stretcher.
    fn lift(&mut self, pi: usize, target: u32) -> bool {
        let (pid, me) = (self.persons[pi].id, self.persons[pi].position);
        let busy = self.persons.iter().any(|p| p.carried_by == Some(pid));
        let Some(p) = self.persons.iter_mut().find(|p| p.id == target) else {
            self.persons[pi].busy_anim = None;
            return false;
        };
        if busy
            || !p.on_foot()
            || p.is_pinned()
            || p.health.dead()
            || p.position.distance(me) > 200.0
        {
            self.persons[pi].busy_anim = None;
            return false;
        }
        if self.persons[pi].actions.elapsed < 2.0 {
            self.persons[pi].busy_anim = Some("paramedicget");
            return true;
        }
        if let Some(p) = self.persons.iter_mut().find(|p| p.id == target) {
            p.carried_by = Some(pid);
            p.drowning = false;
        }
        self.scream(target, "Carried");
        self.persons[pi].busy_anim = None;
        false
    }

    /// The patients in this vehicle are put down beside it.
    fn lay_out(&mut self, vi: usize) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let vid = self.vehicles[vi].id;
        let mut n = 0;
        for i in 0..self.persons.len() {
            let p = &self.persons[i];
            if p.in_vehicle != Some(vid) || !p.patient || p.role == 2 {
                continue;
            }
            let (spot, heading) = self.exit_spot(&self.vehicles[vi], n, &world);
            let p = &mut self.persons[i];
            p.in_vehicle = None;
            p.patient = false;
            p.position = spot;
            p.heading = heading;
            p.place(&world.map);
            n += 1;
        }
    }

    /// The person `carrier` carries goes into `vehicle`, if there is room.
    fn load_patient(&mut self, carrier: u32, vehicle: u32) {
        let used = self
            .persons
            .iter()
            .filter(|p| p.patient && p.in_vehicle == Some(vehicle))
            .count();
        let from = self.persons.iter().find(|p| p.id == carrier);
        let from = from.map(|p| p.position);
        let room = self.vehicles.iter().any(|v| {
            // one has to stand next to it
            let reach = v.asset.size.x + if v.is_boat() { 500.0 } else { 100.0 };
            v.id == vehicle
                && from.is_some_and(|p| p.distance(v.position) < reach)
                && used < v.transports.max(v.asset.transports.max(0) as usize)
        });
        let carrying = self.persons.iter().find(|p| p.carried_by == Some(carrier));
        if let Some(at) = carrying.map(|p| p.position).filter(|_| room) {
            self.use_door(vehicle, crate::vdoors::SPECIAL, at);
        }
        for p in &mut self.persons {
            let mine = p.carried_by == Some(carrier)
                || (p.arrested_by == Some(carrier) && p.in_vehicle.is_none());
            if room && mine {
                p.carried_by = None;
                p.outdoors();
                p.stop();
                p.in_water = false;
                p.in_vehicle = Some(vehicle);
                p.patient = true;
            }
        }
    }

    /// Somebody at `from` opens a door of a vehicle.
    fn use_door(&mut self, vehicle: u32, kind: i32, from: V2) {
        if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == vehicle) {
            let near = v.transform.inverse().transform_point3(from.extend(0.0));
            v.doors.use_near(&v.asset, kind, near.truncate());
        }
    }

    /// Carried persons lie on the stretcher of whoever carries them.
    fn carry_along(&mut self, world: &WorldAsset) {
        let carriers: Vec<u32> = self.persons.iter().filter_map(|p| p.carried_by).collect();
        for p in &mut self.persons {
            p.tows = carriers.contains(&p.id);
        }
        for i in 0..self.persons.len() {
            let Some(carrier) = self.persons[i].carried_by else {
                continue;
            };
            // who falls lets go
            let able = |c: &&Person| c.id == carrier && !c.is_down();
            let place = self.persons.iter().find(able).map(|c| {
                let up = c.basket.map(|_| c.transform.w_axis.z);
                (c.position, c.heading, c.house, up, c.in_water)
            });
            let p = &mut self.persons[i];
            match place {
                Some((at, heading, house, up, wet)) => {
                    p.house = house;
                    p.position = at;
                    p.heading = heading;
                    p.in_water = wet;
                    p.place(&world.map);
                    if wet {
                        // pulled along at the surface
                        let back = V2::from_angle(heading) * 60.0;
                        p.transform.w_axis.x -= back.x;
                        p.transform.w_axis.y -= back.y;
                        continue;
                    }
                    if let Some(z) = up {
                        p.transform.w_axis.z = z;
                    }
                    p.transform.w_axis.z += STRETCHER_HEIGHT;
                }
                None => p.carried_by = None,
            }
        }
    }

    /// What vehicles that left the map took along: patients to hospital,
    /// suspects to the police station.
    fn deliver(&mut self, gone: &[u32]) {
        let (mut saved, mut arrested) = (0, 0);
        for p in &self.persons {
            if !p.patient || !p.in_vehicle.is_some_and(|v| gone.contains(&v)) {
                continue;
            }
            if p.health.injured {
                saved += 1;
            } else if p.role == 3 {
                arrested += 1;
            }
        }
        self.handed_in(saved, arrested);
    }

    /// So many patients are in hospital, so many suspects behind bars.
    fn handed_in(&mut self, saved: usize, arrested: usize) {
        if saved > 0 {
            self.rescued += saved;
            if !self.in_mission() {
                self.earn(saved as i64 * self.street.params.reward);
            }
            self.toast("The patient is on the way to hospital");
        }
        if arrested > 0 {
            self.street.arrests += arrested;
            self.toast("The suspect is on the way to the police station");
        }
    }

    /// Objects scripts made: they carry out their own commands (a mod's
    /// siren follows its vehicle this way).
    fn run_dummies(&mut self, dt: f32) {
        self.dummy_wait -= dt;
        if self.dummies.is_empty() || (self.dummy_wait > 0.0 && !self.in_mission()) {
            return;
        }
        let step = if self.in_mission() { dt } else { 0.2 };
        self.dummy_wait = 0.2;
        let mut execute = Vec::new();
        for i in 0..self.dummies.len() {
            let id = self.dummies[i].id;
            let l = &mut self.dummies[i].actions;
            if l.is_idle() {
                continue;
            }
            l.elapsed += step;
            self.broken_off(id, |app| &mut app.dummies[i].actions);
            loop {
                let l = &mut self.dummies[i].actions;
                let stopped = std::mem::take(&mut l.interrupted);
                let (elapsed, now) = (l.elapsed, l.current.clone());
                let busy = !stopped
                    && match &now {
                        Some(Action::Wait(t) | Action::Disappear(t)) => elapsed < *t,
                        Some(Action::UsePath(_)) => self.state.followers.contains_key(&id),
                        Some(Action::Glide { to, like, speed }) => {
                            // 10 is 14.4 km/h, says a script of the game
                            self.glide(id, *to, *like, *speed * step * 40.0)
                        }
                        _ => false,
                    };
                if busy {
                    break;
                }
                if let Some(a) = now {
                    self.dummies[i].actions.current = None;
                    self.has_ended(id, &a);
                }
                let Some(a) = self.dummies[i].actions.queue.pop_front() else {
                    break;
                };
                match self.may_start(id, &a) {
                    campaign::Verdict::Go => {}
                    campaign::Verdict::Skip => continue,
                    campaign::Verdict::Clear => {
                        self.dummies[i].actions.queue.clear();
                        break;
                    }
                }
                match &a {
                    Action::DeleteOwner => self.leaving.push(id as i64),
                    Action::UsePath(p) => self.follow_path(id, *p, None),
                    Action::ShowHide(hide) => self.things.show(id as i64, !hide),
                    Action::ExecuteCommand(cmd, target, child) => {
                        execute.push((cmd.clone(), id as i64, *target, *child))
                    }
                    _ => {}
                }
                if let Action::Disappear(_) = a {
                    self.things.show(id as i64, false);
                }
                self.dummies[i].actions.elapsed = 0.0;
                self.dummies[i].actions.current = Some(a);
            }
        }
        for (cmd, caller, target, child) in execute {
            self.with_scripts(Vec3::ZERO, |c, w| {
                c.push_actions(&cmd, caller, target, child, w)
            });
        }
    }

    /// One step of a thing towards `to`; false once it is there.
    fn glide(&mut self, id: u32, to: Vec3, like: Option<u32>, step: f32) -> bool {
        let Some(at) = self.place_of(id) else {
            return false;
        };
        let turned = like.and_then(|l| self.place_of(l)).unwrap_or(at);
        let from = at.w_axis.truncate();
        let left = from.distance(to);
        let k = if left > step { step / left } else { 1.0 };
        let r = glam::Quat::from_mat4(&at).slerp(glam::Quat::from_mat4(&turned), k);
        self.set_place(
            id,
            glam::Mat4::from_rotation_translation(r, from.lerp(to, k)),
        );
        k < 1.0
    }

    /// The crew answers an order over the radio.
    fn radio_call(&mut self, command: &str) {
        if let Some(vfs) = self.vfs.clone() {
            let r = self.incident_rng.next_u32();
            self.audio.call(&vfs, command, r);
        }
    }

    /// Keep the sound in step with what is on screen.
    fn update_audio(&mut self, dt: f32, paused: bool) {
        let (Some(vfs), Some(world)) = (self.vfs.clone(), self.world.clone()) else {
            return;
        };
        let target = self.camera.target;
        let here = V2::new(target.x, target.y);
        let mut files: Vec<String> = world
            .map
            .sounds
            .iter()
            .filter(|z| crate::audio::inside(&z.points, here))
            .filter(|z| self.state.quiet_zones.get(&z.file) != Some(&0.0))
            .map(|z| z.file.clone())
            .collect();
        files.extend(self.weather_sounds());
        self.audio.zones(&vfs, &files);
        self.audio.play_music(&vfs);
        // mods with their own siren scripts play them themselves
        let scripted = self
            .commands
            .as_ref()
            .is_some_and(|c| c.get("VCmdSiren").is_some());
        if !scripted {
            let on: Vec<(u32, String)> = self
                .vehicles
                .iter()
                .filter(|v| v.selectable && v.blue_lights && v.is_moving())
                .map(|v| (v.id, v.asset.prototype.clone()))
                .collect();
            self.audio.sirens(&vfs, &on);
        }
        // the ear hangs between the camera and what it looks at
        let ear = target.lerp(self.camera.eye(), 0.5);
        let (vehicles, persons, dummies) = (&self.vehicles, &self.persons, &self.dummies);
        self.audio.update(dt, ear, paused, |id| {
            let id = id as u32;
            vehicles
                .iter()
                .find(|v| v.id == id)
                .map(|v| v.center())
                .or_else(|| dummies.iter().find(|d| d.id == id).map(|d| d.position))
                .or_else(|| persons.iter().find(|p| p.id == id).map(|p| p.center()))
        });
    }

    /// Whoever is in a decontamination vehicle that stands still gets
    /// clean; those brought there come out again, for the ambulance.
    fn wash(&mut self, dt: f32) {
        const LONG: f32 = 8.0;
        let kind = self.consts.as_mut();
        let Some(kind) = kind.and_then(|c| c.get("VT_FIREFIGHTERS_DEKONP")) else {
            return;
        };
        let showers = |v: &&Vehicle| v.asset.task_type as i64 == kind && !v.is_moving();
        let there: Vec<u32> = self.vehicles.iter().filter(showers).map(|v| v.id).collect();
        for p in &mut self.persons {
            let inside = p.in_vehicle.is_some_and(|v| there.contains(&v));
            if !inside || !p.health.contaminated {
                p.washed = 0.0;
                continue;
            }
            p.washed += dt;
            if p.washed >= LONG {
                p.health.contaminated = false;
                if p.patient {
                    p.actions.clear();
                    p.actions.queue.push_back(Action::LeaveCar);
                }
            }
        }
    }

    fn update_health(&mut self, dt: f32) {
        self.wash(dt);
        let mut died = None;
        for p in &mut self.persons {
            // in an ambulance the crew keeps the patient stable
            if !p.patient && p.health.update(dt) {
                died = Some(p.id);
            }
            p.health.healing = false;
        }
        if let Some(id) = died {
            self.scream(id, "Death");
            self.toast("A casualty has died");
        }
        // now and then one of the injured who are on screen moans
        self.moan -= dt;
        if self.moan <= 0.0 {
            self.moan = 5.0 + 7.0 * self.random();
            let at = self.camera.target.truncate();
            let lies =
                |p: &&Person| p.on_foot() && !p.is_buried() && p.health.injured && !p.health.dead();
            let near = self.persons.iter().filter(lies);
            let near = near.filter(|p| p.position.distance(at) < 2500.0 && p.role != 5);
            let all: Vec<u32> = near.map(|p| p.id).collect();
            let n = (self.random() * all.len() as f32) as usize;
            if let Some(&id) = all.get(n) {
                self.scream(id, "Injured");
            }
        }
    }

    /// (test) a casualty at the camera, then the whole chain the way a
    /// player does it: doctor, stretcher, ambulance, home.
    fn test_rescue_run(&mut self) {
        let step = |app: &mut App, secs: f32| {
            for _ in 0..(secs * 30.0) as usize {
                app.simulate(1.0 / 30.0);
            }
        };
        // rather a crew with a stretcher of its own, as mods have
        let has_stretcher =
            |p: &Person| p.asset.children.iter().any(|c| c.name == "stryker_normal");
        let ambulances = || {
            self.vehicles
                .iter()
                .rev()
                .filter(|v| v.transports > 0 && v.selectable && !v.flies)
        };
        let Some(v) = ambulances()
            .find(|v| {
                self.persons
                    .iter()
                    .any(|p| p.rides_in(v.id) && has_stretcher(p))
            })
            .or_else(|| ambulances().next())
        else {
            println!("no ambulance here (use --spawn)");
            return;
        };
        let (vid, at) = (v.id, v.position + V2::new(500.0, 100.0));
        let Some(patient) = self.casualty(at) else {
            println!("no casualty could be placed");
            return;
        };
        let spot = self.persons.last().map_or(at, |p| p.position);
        let state = |app: &App, what: &str| match app.persons.iter().find(|p| p.id == patient) {
            Some(p) => println!(
                "{what}: life {}%, classified {}, carried {}, in ambulance {}",
                p.health.percent(),
                p.health.classified,
                p.carried_by.is_some(),
                p.patient
            ),
            None => println!("{what}: patient has left the map ({} rescued)", app.rescued),
        };
        state(self, "casualty");
        self.unload(vid);
        step(self, 3.0);
        let target = Vec3::new(spot.x, spot.y, 0.0);
        let crew: Vec<(u32, bool)> = self
            .persons
            .iter()
            .filter(|p| p.on_foot() && p.selectable)
            .map(|p| (p.id, p.is_paramedic_team()))
            .collect();
        for (team, what) in [(false, "doctor"), (true, "stretcher team")] {
            self.selected = None;
            self.selected_persons = crew.iter().filter(|c| c.1 == team).map(|c| c.0).collect();
            let cmds: Vec<String> = self.available_commands().into_iter().map(|c| c.0).collect();
            let ok = self.default_command(patient as i64, target);
            println!("{what} ({}): right-click -> {ok}", cmds.join(" "));
            step(self, if team { 9.0 } else { 7.0 });
            state(self, what);
            if self.test_stage == if team { 2 } else { 1 } {
                return;
            }
            step(self, 15.0);
            state(self, what);
        }
        // 112 Egmond: the team fetches a stretcher from the ambulance first
        let mod_stretcher = self
            .commands
            .as_ref()
            .is_some_and(|c| c.get("PCmdGetStretcher").is_some());
        if mod_stretcher {
            let carrier = crew.iter().map(|c| c.0).find(|id| {
                self.persons
                    .iter()
                    .any(|p| p.id == *id && has_stretcher(p) && p.on_foot())
            });
            if let Some(id) = carrier {
                self.selected_persons = vec![id];
            }
            println!(
                "mod: {} has its own stretcher: {}",
                self.vehicles
                    .iter()
                    .find(|v| v.id == vid)
                    .map_or("", |v| v.name.as_str()),
                carrier.is_some()
            );
            let button = |app: &mut App, name: &str| {
                let all = app.available_commands();
                all.iter().any(|c| c.0.eq_ignore_ascii_case(name))
            };
            println!(
                "mod: button to get the stretcher: {}",
                button(self, "PCmdGetStretcher")
            );
            for (cmd, on) in [("PCmdGetStretcher", vid), ("Lift", patient)] {
                let ok = self.run_command(cmd, Some(on as i64), target);
                println!("mod: {cmd} -> {ok}");
                step(self, 12.0);
                let wheeled = self
                    .persons
                    .iter()
                    .filter(|p| self.selected_persons.contains(&p.id))
                    .any(|p| p.script.children.get("stryker_normal") == Some(&true));
                if wheeled && std::env::var("OE_STOP").is_ok_and(|v| v == "empty") {
                    self.test_look = self
                        .persons
                        .iter()
                        .find(|p| self.selected_persons.contains(&p.id))
                        .map(|p| p.position);
                    self.test_stage = 0;
                    return;
                }
            }
            println!(
                "mod: patient on the stretcher: {}",
                self.persons.iter().any(|p| p.id == patient && p.hidden)
            );
            if std::env::var("OE_STOP").is_ok_and(|v| v == "stretcher") {
                self.test_look = self
                    .persons
                    .iter()
                    .find(|p| self.selected_persons.contains(&p.id))
                    .map(|p| p.position);
                self.test_stage = 0;
                return;
            }
        }
        let ok = self.default_command(vid as i64, target);
        println!("stretcher team into the ambulance -> {ok}");
        step(self, 15.0);
        state(self, "loaded");
        self.selected_persons.clear();
        self.selected = Some(vid);
        if self.test_stage == 3 {
            return;
        }
        println!(
            "go home -> {}",
            self.run_command("GoHome", None, Vec3::ZERO)
        );
        for _ in 0..12 {
            step(self, 10.0);
        }
        state(self, "after two minutes");
    }

    /// Freeplay: now and then something catches fire somewhere.
    fn incidents(&mut self, dt: f32) {
        if std::mem::take(&mut self.test_ignite) {
            let near = Vec3::new(self.camera.target.x, self.camera.target.y, 0.0);
            let nearest = self
                .fires
                .objects
                .iter()
                .min_by(|a, b| {
                    a.center
                        .truncate()
                        .distance(near.truncate())
                        .total_cmp(&b.center.truncate().distance(near.truncate()))
                })
                .map(|o| o.id());
            if let Some(id) = nearest {
                self.fires.ignite(id as i64, false);
                if let Some(o) = self.fires.object(id as i64) {
                    println!(
                        "set {} on fire at ({:.0}, {:.0})",
                        o.prototype, o.center.x, o.center.y
                    );
                }
            }
        }
        if !self.freeplay {
            return;
        }
        self.street_events(dt);
        self.run_incidents(dt);
        self.round_step();
        self.accounts(dt);
    }

    fn frame_scene(&mut self) -> FrameScene {
        let mut scene = FrameScene {
            open_houses: self.open_houses.clone(),
            sky: self.sky(),
            ..Default::default()
        };
        if let Some(w) = &self.world {
            scene.lightmaps = w.lightmaps.clone();
        }
        scene.film = self.projected.clone();
        scene.panes = self.lamps.panes.clone();
        scene.veils = self.lamps.veils.clone();
        let signals = &self.street.signals.lamps;
        scene.signals = signals.panes.clone();
        signals.draw(self.sim_time, &mut scene.pools, &mut scene.coronas);
        self.lamps
            .draw(self.sim_time, &mut scene.pools, &mut scene.coronas);
        self.fires.draw(&mut scene.particles);
        if self.quality > 0 {
            self.fires.glow(self.sim_time, &mut scene.pools);
        }
        scene.ribbons = self.hose_lines();
        self.draw_barriers(&mut scene);
        self.draw_bridges(&mut scene);
        self.show_hydrants(&mut scene);
        self.things.draw(&mut scene);
        for d in self.dummies.iter().filter(|d| d.lamp == Some(true)) {
            scene.rings.push(Ring {
                center: d.position,
                radius: 30.0 + 6.0 * (self.sim_time * 4.0).sin(),
                color: [1.0, 0.8, 0.2, 0.9],
            });
        }
        for &id in &self.state.highlighted {
            let thing = self.things.get(id).map(|t| (t.center(), t.radius()));
            let at = thing.or_else(|| {
                let at = self.place_of(u32::try_from(id).ok()?)?;
                Some((at.w_axis.truncate(), 60.0))
            });
            if let (Some((c, r)), Some(w)) = (at, &self.world) {
                scene.rings.push(Ring {
                    center: Vec3::new(c.x, c.y, w.map.height_at(c.x, c.y)),
                    radius: r.max(40.0) * (1.15 + 0.1 * (self.sim_time * 5.0).sin()),
                    color: [1.0, 0.9, 0.3, 1.0],
                });
            }
        }
        for v in self.vehicles.iter() {
            if v.hidden || self.waits_outside(v) {
                continue;
            }
            v.draw(&mut scene, self.sim_time, Some(v.id) == self.selected);
        }
        for p in self
            .persons
            .iter()
            .filter(|p| p.in_vehicle.is_none() && !p.hidden && !p.unseen && !p.is_buried())
        {
            p.draw(&mut scene, self.selected_persons.contains(&p.id));
        }
        if let Some((p, age)) = self.order_marker {
            let k = age / 1.2;
            scene.rings.push(Ring {
                center: p,
                radius: 60.0 + 80.0 * k,
                color: [1.0, 0.85, 0.2, 1.0 - k],
            });
        }
        scene
    }

    fn game_screen(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        self.settle_ground();
        let Some(world) = self.world.clone() else {
            self.screen = Screen::Menu;
            return;
        };

        if ui.input(|i| i.key_pressed(Key::Escape)) {
            if self.target_menu.is_some() {
                self.target_menu = None;
            } else if self.placing.is_some() {
                self.placing = None;
            } else if self.targeting.is_some() {
                self.targeting = None;
            } else {
                self.paused = !self.paused;
                self.choosing = false;
            }
        }
        if ui.input(|i| i.key_pressed(Key::C)) && self.can_choose() {
            self.choosing = !(self.paused && self.choosing);
            self.paused = self.choosing;
        }
        let aspect = rect.width() / rect.height().max(1.0);
        self.ctrl = ui.input(|i| i.modifiers.ctrl);
        // the script has the camera during cut scenes
        let watching = self.state.cut_scene || self.state.view.is_some();
        let waits = self.mission_waits();
        let dt_wall = ui.input(|i| i.stable_dt.min(0.1));
        if self.is_guest() {
            if !self.paused && !watching {
                self.update_camera(ui, &response, rect, &world);
            }
            drop(world);
            self.net_guest_step(dt_wall);
            if !self.paused && !watching {
                if let Some(world) = self.world.clone() {
                    self.handle_clicks(ui, &response, rect, aspect, &world);
                }
            }
        } else if !self.paused && !waits {
            if !watching {
                self.update_camera(ui, &response, rect, &world);
            }
            let dt = dt_wall;
            if !self.paused_by_speed {
                let k = match self.game_speed {
                    _ if watching => 1.0,
                    2 => 2.0,
                    3 => 4.0,
                    _ => 1.0,
                };
                let k = k * self.state.game_speed.unwrap_or(1.0);
                // the ground may only change while nobody holds the world
                drop(world);
                self.simulate(dt * k);
            } else {
                drop(world);
            }
            self.net_host_step(dt);
            if !watching {
                if let Some(world) = self.world.clone() {
                    self.handle_clicks(ui, &response, rect, aspect, &world);
                }
            }
        } else {
            drop(world);
            self.net_host_step(dt_wall);
        }
        let Some(world) = self.world.clone() else {
            return;
        };
        let dt = ui.input(|i| i.stable_dt.min(0.1));
        self.update_audio(dt, self.paused || self.paused_by_speed || waits);

        let renderer = self.world_renderer.clone();
        let mut camera = self.camera;
        if self.street.quake > 0.0 && !self.paused {
            // the earth shakes
            let t = self.sim_time;
            let much = 14.0 * self.street.quake.min(1.0);
            let by = Vec3::new((t * 47.0).sin(), (t * 39.0).cos(), (t * 53.0).sin() * 0.6);
            camera.target += by * much;
        }
        let opts = WorldDrawOptions {
            fog: self.fog,
            shadows: self.shadows,
            enhanced: self.quality > 0,
            high: self.quality > 1,
            sharper: self.sharper,
            sharpen_all: self.sharpen_all && self.paused,
        };
        let scene = Arc::new(self.frame_scene());
        ui.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                if let Some(r) = renderer.lock().unwrap().as_mut() {
                    r.paint(painter.gl(), &camera, aspect, opts, &scene);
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

        // top-left info (the original HUD has none)
        if self.hud.layouts.is_none() {
            let info =
                Rect::from_min_size(rect.min + Vec2::new(12.0, 12.0), Vec2::new(300.0, 62.0));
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
        }

        let bars = self.cut_scene_bars(ui, rect);
        if !bars && !waits && self.state.lesson.no_hud {
            self.lesson_windows(ui, rect);
        } else if !bars && !waits {
            if self.draw_hud(ui, rect) {
                // the original HUD; keys for groups still work
                self.group_keys(ui);
            } else {
                self.draw_minimap(ui, rect, &world);
                self.unit_bar(ui, rect);
                self.selection_panel(ui, rect);
                self.persons_panel(ui, rect);
                self.command_bar(ui, rect);
                self.group_bar(ui, rect);
            }
            self.crew_panel(ui, rect);
            self.finish_window(ui);
            self.draw_target_menu(ui, rect);
            self.help_window(ui, rect);
            self.objectives_list(ui, rect);
            self.lesson_windows(ui, rect);

            let hint = if let Some(i) = self.placing {
                format!(
                    "Click on the map where the {} should go · right-click or Esc: cancel",
                    self.catalog[i].name
                )
            } else if let Some(cmd) = &self.targeting {
                format!("{cmd}: click the target · right-click or Esc: cancel")
            } else if !self.selected_persons.is_empty() {
                "Right-click: walk there or get in · hold right on a vehicle: equipment and other orders · Shift+click: add to selection"
                    .to_string()
            } else if self.selected.is_some() {
                "Right-click: drive there · U: crew out · B: blue lights · Del: send home"
                    .to_string()
            } else {
                "Order units below · click a vehicle to select it · WASD / arrows: move · Q/E: rotate · scroll: zoom · Esc: menu".to_string()
            };
            self.played += dt;
            // what the player knows by now need not be told for ever
            let busy = self.placing.is_some() || self.targeting.is_some();
            let known = self.run.is_some() || self.round.is_some() || self.played > 180.0;
            let quiet = self.state.lesson.on || known && !busy;
            let hint = if quiet { "" } else { &hint };
            let color = Color32::from_gray(240);
            let top = self.hud_top(rect);
            // on a small screen smaller rather than over the goals
            let room = rect.width() - if top > 0.0 { 480.0 } else { 0.0 };
            let of = |px: f32| painter.layout_no_wrap(hint.into(), FontId::proportional(px), color);
            let wide = of(14.0).size().x;
            let hint = of((14.0 * room / wide.max(1.0)).clamp(9.0, 14.0));
            let at = rect.center_top() + Vec2::new(-hint.size().x * 0.5, 18.0 + top);
            if top > 0.0 && !hint.is_empty() {
                let back = Rect::from_min_size(at, hint.size());
                let back = back.expand2(Vec2::new(12.0, 3.0));
                painter.rect_filled(back, 10.0, crate::hud::theme::PANEL);
            }
            painter.galley(at, hint, color);
        }
        self.speech(ui, rect, dt);
        if self.screenshot.is_none() {
            let dt = if self.paused { 0.0 } else { dt };
            self.supervisor_step(dt);
            self.projection_step(dt);
        }
        self.supervisor_window(ui, rect);
        if let Some((t, _)) = &self.toast {
            let galley = painter.layout(t.clone(), FontId::proportional(15.0), WARN, 620.0);
            let size = galley.size();
            let y = if bars {
                rect.height() * 0.89 - size.y - 16.0
            } else {
                42.0 + self.hud_top(rect)
            };
            let at = rect.center_top() + Vec2::new(-size.x * 0.5, y);
            if t.len() > 60 {
                let back = Rect::from_min_size(at, size).expand(8.0);
                painter.rect_filled(back, 5.0, PANEL);
            }
            painter.galley(at, galley, WARN);
        }
        if self.hud_top(rect) == 0.0 {
            painter.text(
                rect.right_top() + Vec2::new(-14.0, 14.0),
                Align2::RIGHT_TOP,
                format!(
                    "{} objects · {} drawn · {} units",
                    world.stats.instances,
                    drawn,
                    self.vehicles.len()
                ),
                FontId::proportional(12.0),
                Color32::from_gray(235),
            );
        }

        if !self.paused {
            self.mission_windows(ui, rect);
            self.round_windows(ui, rect);
        }
        if self.paused && self.finish.is_none() {
            self.pause_menu(ui, rect);
            if self.sharpen_all || self.sharpen_ask {
                ui.ctx().request_repaint();
            }
        } else {
            // whoever plays on does not want to be asked now
            self.sharpen_ask = false;
            ui.ctx().request_repaint();
        }
    }

    fn pointer_ray(&self, pos: Pos2, rect: Rect, aspect: f32) -> (Vec3, Vec3) {
        let x = (pos.x - rect.left()) / rect.width() * 2.0 - 1.0;
        let y = 1.0 - (pos.y - rect.top()) / rect.height() * 2.0;
        self.camera.ray(x, y, aspect)
    }

    fn handle_clicks(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: Rect,
        aspect: f32,
        world: &WorldAsset,
    ) {
        let over_hud = ui
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|p| self.hud_covers(rect, p));
        if self.hold_for_menu(ui, rect, aspect, world, over_hud) {
            return;
        }
        if over_hud && (response.clicked() || response.secondary_clicked()) {
            return;
        }
        let guest = self.is_guest();
        if ui.input(|i| i.key_pressed(Key::B)) {
            if let Some(id) = self.selected_vehicle_id() {
                self.call(players::CallFor::BlueLights(id));
            }
        }
        if ui.input(|i| i.key_pressed(Key::Delete)) {
            self.send_home();
        }
        if ui.input(|i| i.key_pressed(Key::Space)) {
            // to the last reported incident
            if let Some((p, _)) = self.incident_marker {
                self.camera.target.x = p.x;
                self.camera.target.y = p.y;
            }
        }
        if ui.input(|i| i.key_pressed(Key::Home)) {
            self.look_home();
        }
        if !guest && ui.input(|i| i.key_pressed(Key::F5)) {
            self.quick_save();
        }
        if !guest && ui.input(|i| i.key_pressed(Key::F9)) {
            let ctx = ui.ctx().clone();
            self.quick_load(&ctx);
        }
        if ui.input(|i| i.key_pressed(Key::U)) {
            if let Some(id) = self.selected_vehicle_id() {
                self.call(players::CallFor::Unload(id));
            }
        }
        if self.box_select(ui, response, rect, aspect) {
            return;
        }
        let Some(pos) = response.interact_pointer_pos() else {
            return;
        };
        let (origin, dir) = self.pointer_ray(pos, rect, aspect);
        if response.clicked() && self.targeting.is_some() {
            let name = self.targeting.take().unwrap_or_default();
            let (ground, pos) = self.pick_spot(world, origin, dir);
            let target = self.pick_actor(origin, dir).map(|id| id as i64);
            let target = target.unwrap_or(FLOOR_ID);
            if self.aim_command(&name, target, pos) {
                self.radio_call(&name);
                if let Some(g) = ground {
                    self.order_marker = Some((g, 0.0));
                }
            }
            return;
        }
        // the lessons say what the original does: the right button sends
        let send = response.clicked()
            || (response.secondary_clicked() && self.state.lesson.on && self.placing.is_some());
        if send {
            if self.placing.is_some() {
                let p = units::pick_ground(&world.map, origin, dir);
                let Some(p) = p.filter(|p| self.may_send(*p)) else {
                    return;
                };
                if let Some(index) = self.placing.take() {
                    let unit = self.catalog[index].clone();
                    let crew = Some(self.crew_of(&unit));
                    let n = match self.has_base() {
                        true => self.send_count.min(self.at_base(&unit) as usize),
                        false => self.send_count.max(1),
                    };
                    for _ in 0..n.max(1) {
                        self.call(players::CallFor::Send {
                            unit: unit.key.clone(),
                            crew: crew.clone(),
                            to: p,
                        });
                    }
                    if n == 0 {
                        self.placing = Some(index);
                    }
                    self.send_count = 1;
                }
            } else if !self.state.lesson.hands_off {
                // Ctrl like in the original, Shift like everywhere else
                let shift = ui.input(|i| i.modifiers.shift || i.modifiers.ctrl)
                    && !self.state.lesson.one_at_a_time;
                if !shift {
                    self.group.clear();
                }
                let vehicle = units::pick_vehicle(&self.vehicles, origin, dir).and_then(|id| {
                    let v = self.vehicles.iter().find(|v| v.id == id)?;
                    Some(((v.center() - origin).dot(dir), id))
                });
                let person = persons::pick_person(&self.persons, origin, dir);
                // one of ours that a lesson says is not to be touched
                let person = person.filter(|p| {
                    let p = self.persons.iter().find(|x| x.id == p.1);
                    p.is_none_or(|p| p.selectable || p.asset.role == 1)
                });
                match (person, vehicle) {
                    (Some(p), v) if v.is_none_or(|v| p.0 <= v.0 + 60.0) => {
                        self.speak(p.1);
                        if shift {
                            let on = !self.selected_persons.contains(&p.1);
                            self.select_also(p.1, on);
                        } else {
                            self.selected_persons = vec![p.1];
                            self.selected = None;
                        }
                    }
                    (_, Some(v)) if shift => {
                        let on = !self.selected_ids().contains(&v.1);
                        self.select_also(v.1, on);
                    }
                    (_, Some(v)) => {
                        self.selected = Some(v.1);
                        self.selected_persons.clear();
                    }
                    _ => {
                        if !shift {
                            self.selected = None;
                            self.selected_persons.clear();
                        }
                    }
                }
            }
        } else if response.secondary_clicked() {
            if self.placing.take().is_some() || self.targeting.take().is_some() {
                return;
            }
            // the game's own commands decide what a right-click does
            if self.commands.as_ref().is_some_and(|c| c.len() > 0) {
                let (ground, pos) = self.pick_spot(world, origin, dir);
                let target = self.pick_actor(origin, dir).map(|id| id as i64);
                if self.default_command(target.unwrap_or(FLOOR_ID), pos) {
                    self.radio_call("MoveTo");
                    if let Some(g) = ground {
                        self.order_marker = Some((g, 0.0));
                    }
                    return;
                }
            }
            // by hand, for a game without commands
            let theirs = |id: &u32| !self.may_use(self.player, *id);
            if guest || self.selected_ids().iter().any(theirs) {
                return;
            }
            if !self.selected_persons.is_empty() {
                let vehicle = units::pick_vehicle(&self.vehicles, origin, dir);
                if let Some(p) = units::pick_ground(&world.map, origin, dir) {
                    self.order_persons(p, vehicle);
                }
            } else if self.selected.is_some() {
                if let Some(p) = units::pick_ground(&world.map, origin, dir) {
                    self.send_selected(p);
                }
            }
        }
    }

    /// The order menu along the bottom: departments and their units.
    fn unit_bar(&mut self, ui: &mut egui::Ui, rect: Rect) {
        if self.catalog.is_empty() {
            return;
        }
        let mut departments: Vec<String> = Vec::new();
        for u in &self.catalog {
            if !departments.contains(&u.department) {
                departments.push(u.department.clone());
            }
        }
        self.department = self.department.min(departments.len() - 1);
        let ctx = ui.ctx().clone();
        let mut order = None;
        egui::Area::new(ui.scope_id().with("unit_bar"))
            .fixed_pos(rect.left_bottom() + Vec2::new(14.0, -150.0))
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(8.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.set_max_width((rect.width() - 290.0).max(300.0));
                        ui.horizontal(|ui| {
                            for (i, d) in departments.iter().enumerate() {
                                let color = department_color(d);
                                let text =
                                    RichText::new(d).strong().color(if i == self.department {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_gray(170)
                                    });
                                let b = egui::Button::new(text)
                                    .fill(if i == self.department {
                                        color.gamma_multiply(0.75)
                                    } else {
                                        Color32::from_gray(35)
                                    })
                                    .corner_radius(4.0);
                                if ui.add(b).clicked() {
                                    self.department = i;
                                }
                            }
                        });
                        ui.add_space(4.0);
                        egui::ScrollArea::horizontal().show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for (i, u) in
                                    self.catalog.iter().enumerate().filter(|u| !u.1.hidden)
                                {
                                    if u.department != departments[self.department] {
                                        continue;
                                    }
                                    let key = format!("{}/{}", u.department, u.key);
                                    let active = self.placing == Some(i);
                                    ui.vertical(|ui| {
                                        let resp = match self.unit_icons.get(&key) {
                                            Some(tex) => ui.add(
                                                egui::Button::image(
                                                    egui::Image::new(tex)
                                                        .fit_to_exact_size(Vec2::splat(64.0)),
                                                )
                                                .selected(active),
                                            ),
                                            None => ui.add_sized(
                                                [72.0, 72.0],
                                                egui::Button::new(&u.name).selected(active),
                                            ),
                                        };
                                        let resp = resp.on_hover_text(format!(
                                            "{}{}",
                                            u.name,
                                            u.price
                                                .map(|p| format!(" · {p} €"))
                                                .unwrap_or_default()
                                        ));
                                        if resp.clicked() {
                                            order = Some(i);
                                        }
                                        ui.label(RichText::new(&u.name).small().strong());
                                    });
                                }
                            });
                        });
                    });
            });
        if let Some(i) = order {
            self.placing = if self.placing == Some(i) {
                None
            } else {
                Some(i)
            };
        }
    }

    /// Details and commands of the selected vehicle.
    fn selection_panel(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let Some(id) = self.selected else { return };
        let Some(v) = self.vehicles.iter().find(|v| v.id == id) else {
            self.selected = None;
            return;
        };
        let (name, title, lights, moving, speed) = (
            v.unit.clone(),
            v.asset.name.clone(),
            v.blue_lights,
            v.is_moving(),
            v.speed,
        );
        let crew = v.crew.clone();
        let capacity = v.capacity;
        let ctx = ui.ctx().clone();
        let (mut toggle, mut stop, mut home, mut unload) = (false, false, false, false);
        egui::Area::new(ui.scope_id().with("selection"))
            .fixed_pos(rect.left_top() + Vec2::new(12.0, 86.0))
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(8.0)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ui.set_width(276.0);
                        ui.label(RichText::new(&name).size(18.0).strong());
                        ui.label(RichText::new(&title).small().color(Color32::GRAY));
                        ui.label(if moving {
                            format!("Driving · {:.0} km/h", speed / units::SPEED_SCALE)
                        } else {
                            "Waiting for orders".to_string()
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            toggle = ui
                                .button(if lights {
                                    "Blue lights off"
                                } else {
                                    "Blue lights on"
                                })
                                .clicked();
                            stop = ui.add_enabled(moving, egui::Button::new("Stop")).clicked();
                            home = ui.button("Send home").clicked();
                        });
                        ui.add_space(6.0);
                        ui.label(format!("Crew {}/{}", crew.len(), capacity));
                        ui.horizontal_wrapped(|ui| {
                            for c in &crew {
                                match self.portraits.get(c) {
                                    Some(t) => {
                                        ui.add(portrait(t, 34.0)).on_hover_text(c);
                                    }
                                    None => {
                                        ui.label(RichText::new(c).small());
                                    }
                                }
                            }
                        });
                        unload = ui
                            .add_enabled(!crew.is_empty(), egui::Button::new("Crew out (U)"))
                            .clicked();
                    });
            });
        if toggle {
            self.call(players::CallFor::BlueLights(id));
        }
        if stop {
            self.call(players::CallFor::Stop(id));
        }
        if home {
            self.call(players::CallFor::Home(id));
        }
        if unload {
            self.call(players::CallFor::Unload(id));
        }
    }

    fn command_icon(&mut self, ctx: &egui::Context, icon: &str) -> Option<egui::TextureHandle> {
        if let Some(t) = self.command_icons.get(icon) {
            return t.clone();
        }
        let tex = self.vfs.as_ref().and_then(|vfs| {
            let path = format!("UI/Game/Icons/Commands/{icon}_normal.dds");
            let data = vfs.read(&path).ok()?;
            let t = oe_assets::texture::decode_texture(&data, &path).ok()?;
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [t.width as usize, t.height as usize],
                &t.rgba,
            );
            let tex = ctx.load_texture(format!("cmd/{icon}"), img, egui::TextureOptions::LINEAR);
            Some((tex, crate::hud::content_of(&t)))
        });
        let tex = tex.map(|(tex, c)| {
            self.icon_content.insert(tex.id(), c);
            tex
        });
        self.command_icons.insert(icon.to_string(), tex.clone());
        tex
    }

    /// The commands the selected units can do right now (EM4's command bar).
    fn available_commands(&mut self) -> Vec<(String, String)> {
        let ids = self.selected_ids();
        if ids.is_empty() || self.commands.is_none() {
            return Vec::new();
        }
        let mut names: Vec<String> = Vec::new();
        for id in &ids {
            for c in self.unit_commands(*id) {
                if !names.iter().any(|n| n.eq_ignore_ascii_case(&c)) {
                    names.push(c);
                }
            }
        }
        let mut out = Vec::new();
        for name in names {
            let Some(icon) = self
                .commands
                .as_ref()
                .and_then(|c| c.get(&name))
                .and_then(|d| d.icon.clone())
            else {
                continue;
            };
            let possible = ids.iter().any(|id| {
                let caller = *id as i64;
                self.unit_commands(*id)
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case(&name))
                    && self
                        .with_scripts(Vec3::ZERO, |c, w| {
                            c.get(&name).is_some_and(|d| d.engine_allows(caller, w))
                                && c.check_visible(&name, caller, w)
                                && c.check_possible(&name, caller, w)
                        })
                        .unwrap_or(false)
            });
            if possible {
                out.push((name, icon));
            }
        }
        out
    }

    /// Select the units of group `g` (what is still around).
    fn select_group(&mut self, g: usize) {
        let ids = self.groups[g].clone();
        // show what the group can do, not the vehicle menu
        self.hud.menu = None;
        self.hud.page = 0;
        self.selected = None;
        self.group.clear();
        self.selected_persons.clear();
        self.targeting = None;
        for id in ids {
            if self
                .persons
                .iter()
                .any(|p| p.id == id && p.in_vehicle.is_none())
            {
                self.selected_persons.push(id);
            } else if self.vehicles.iter().any(|v| v.id == id) {
                if self.selected.is_none() {
                    self.selected = Some(id);
                } else {
                    self.group.push(id);
                }
            }
        }
        if self.selected_ids().is_empty() {
            self.toast(format!("Group {} is empty", g + 1));
        }
    }

    fn assign_group(&mut self, g: usize) {
        self.groups[g] = self.selected_ids();
        self.toast(format!(
            "Group {} set ({} units)",
            g + 1,
            self.groups[g].len()
        ));
    }

    /// The six group buttons, like the original; Ctrl+click or Ctrl+1…6
    /// stores the selection, 1…6 calls it back.
    fn group_keys(&mut self, ui: &egui::Ui) {
        const KEYS: [Key; 6] = [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
        ];
        let typing = ui.ctx().egui_wants_keyboard_input();
        for (g, k) in KEYS.iter().enumerate() {
            if !typing && ui.input(|i| i.key_pressed(*k)) {
                if ui.input(|i| i.modifiers.command) {
                    self.assign_group(g);
                } else {
                    self.select_group(g);
                }
            }
        }
    }

    fn group_bar(&mut self, ui: &mut egui::Ui, rect: Rect) {
        self.group_keys(ui);
        let mut clicked = None;
        let ctx = ui.ctx().clone();
        egui::Area::new(ui.scope_id().with("groups"))
            .fixed_pos(rect.left_bottom() + Vec2::new(12.0, -176.0))
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(6.0)
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (g, members) in self.groups.iter().enumerate() {
                                let filled = !members.is_empty();
                                let text =
                                    RichText::new(format!("{}", g + 1))
                                        .strong()
                                        .color(if filled {
                                            Color32::WHITE
                                        } else {
                                            Color32::from_gray(120)
                                        });
                                let b = egui::Button::new(text).min_size(Vec2::new(30.0, 26.0));
                                let r = ui.add(b).on_hover_text(if filled {
                                    "Select this group (Ctrl+click: store the selection)"
                                } else {
                                    "Empty group (Ctrl+click: store the selection)"
                                });
                                if r.clicked() {
                                    clicked = Some((g, ui.input(|i| i.modifiers.command)));
                                }
                            }
                        });
                    });
            });
        if let Some((g, store)) = clicked {
            if store {
                self.assign_group(g);
            } else {
                self.select_group(g);
            }
        }
    }

    fn help_window(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let Some((text, left)) = self.help_text.as_mut() else {
            return;
        };
        *left -= ui.input(|i| i.stable_dt).min(0.1);
        if *left <= 0.0 {
            self.help_text = None;
            return;
        }
        let text = text.clone();
        let mut close = false;
        egui::Area::new(ui.scope_id().with("help"))
            .fixed_pos(rect.center_top() + Vec2::new(-260.0, 90.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0, ACCENT))
                    .corner_radius(8.0)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ui.set_max_width(520.0);
                        ui.label(RichText::new(text).color(Color32::WHITE));
                        if ui.small_button("OK").clicked() {
                            close = true;
                        }
                    });
            });
        if close {
            self.help_text = None;
        }
    }

    fn command_bar(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let cmds = self.available_commands();
        if cmds.is_empty() {
            if self.selected_ids().is_empty() {
                self.targeting = None;
            }
            return;
        }
        let ctx = ui.ctx().clone();
        let icons: Vec<_> = cmds
            .iter()
            .map(|(_, icon)| self.command_icon(&ctx, icon))
            .collect();
        let size = 52.0;
        let cols = 5usize;
        let rows = cmds.len().div_ceil(cols);
        let width = cols as f32 * (size + 4.0) + 20.0;
        let height = rows as f32 * (size + 4.0) + 20.0;
        let mut clicked = None;
        let targeting = self.targeting.clone();
        egui::Area::new(ui.scope_id().with("commands"))
            .fixed_pos(rect.right_bottom() - Vec2::new(width + 12.0, height + 150.0))
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(8.0)
                    .inner_margin(10.0)
                    .show(ui, |ui| {
                        egui::Grid::new("cmdgrid")
                            .spacing([4.0, 4.0])
                            .show(ui, |ui| {
                                for (i, ((name, _), icon)) in cmds.iter().zip(&icons).enumerate() {
                                    let active = targeting.as_deref() == Some(name.as_str());
                                    let r = match icon {
                                        Some(t) => ui.add(
                                            egui::Button::image(
                                                egui::Image::new(t)
                                                    .fit_to_exact_size(Vec2::splat(size)),
                                            )
                                            .selected(active)
                                            .frame(active),
                                        ),
                                        None => ui.add_sized(
                                            [size, size],
                                            egui::Button::new(RichText::new(name).small())
                                                .selected(active),
                                        ),
                                    };
                                    if r.on_hover_text(name).clicked() {
                                        clicked = Some(name.clone());
                                    }
                                    if (i + 1) % cols == 0 {
                                        ui.end_row();
                                    }
                                }
                            });
                    });
            });
        if let Some(name) = clicked {
            let self_exec = match (&self.commands, &mut self.consts) {
                (Some(c), Some(k)) => c.get(&name).is_some_and(|d| d.self_execute(k)),
                _ => false,
            };
            if self_exec {
                self.targeting = None;
                self.run_command(&name, None, Vec3::ZERO);
            } else if self.targeting.as_deref() == Some(name.as_str()) {
                self.targeting = None;
            } else {
                self.targeting = Some(name);
            }
        }
    }

    /// Who is selected on foot.
    fn persons_panel(&mut self, ui: &mut egui::Ui, rect: Rect) {
        if self.selected_persons.is_empty() {
            return;
        }
        let chosen: Vec<(String, String, bool)> = self
            .persons
            .iter()
            .filter(|p| self.selected_persons.contains(&p.id))
            .map(|p| (p.unit.to_uppercase(), p.title.clone(), p.is_moving()))
            .collect();
        if chosen.is_empty() {
            self.selected_persons.clear();
            return;
        }
        let ctx = ui.ctx().clone();
        let mut stop = false;
        // under the vehicle panel when both are selected
        let top = if self.selected.is_some() { 330.0 } else { 86.0 };
        egui::Area::new(ui.scope_id().with("persons"))
            .fixed_pos(rect.left_top() + Vec2::new(12.0, top))
            .show(&ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(8.0)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ui.set_width(276.0);
                        if chosen.len() == 1 {
                            ui.label(RichText::new(&chosen[0].1).size(18.0).strong());
                            ui.label(if chosen[0].2 {
                                "On the way"
                            } else {
                                "Waiting for orders"
                            });
                        } else {
                            ui.label(
                                RichText::new(format!("{} persons", chosen.len()))
                                    .size(18.0)
                                    .strong(),
                            );
                        }
                        ui.horizontal_wrapped(|ui| {
                            for (unit, title, _) in &chosen {
                                if let Some(t) = self.portraits.get(unit) {
                                    ui.add(portrait(t, 44.0)).on_hover_text(title);
                                }
                            }
                        });
                        ui.add_space(4.0);
                        stop = ui.button("Stop").clicked();
                    });
            });
        if stop {
            for p in self.persons.iter_mut() {
                if self.selected_persons.contains(&p.id) {
                    p.stop();
                }
            }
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
        let lesson = &self.state.lesson;
        let (no_moving, no_zoom, no_turning) =
            (lesson.no_moving, lesson.no_zoom, lesson.no_turning);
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
            if rect.contains(p) && !response.dragged() && self.drag_start.is_none() {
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
        if no_moving {
            mv = Vec3::ZERO;
        }
        cam.target += mv * speed;
        let (yaw, pitch) = (cam.yaw, cam.pitch);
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
        // left-drag draws the selection box
        if response.dragged_by(egui::PointerButton::Secondary)
            || response.dragged_by(egui::PointerButton::Middle)
        {
            let d = response.drag_delta();
            cam.yaw -= d.x * 0.006;
            cam.pitch += d.y * 0.004;
        }
        if no_turning {
            (cam.yaw, cam.pitch) = (yaw, pitch);
        }
        if response.hovered() && scroll != 0.0 && !no_zoom {
            cam.distance *= (-scroll * 0.0018).exp();
        }
        cam.pitch = cam.pitch.clamp(0.35, 1.5);
        cam.distance = cam
            .distance
            .clamp(RtsCamera::MIN_DISTANCE, RtsCamera::MAX_DISTANCE);
        if !self.state.lesson.past_borders {
            cam.stay_within(world.map.bounds(), rect.width() / rect.height().max(1.0));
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
        // own units, and every fire (blinking)
        for v in self.vehicles.iter().filter(|v| !self.waits_outside(v)) {
            painter.circle_filled(
                to_map(v.position.x, v.position.y),
                2.5,
                Color32::from_rgb(90, 160, 255),
            );
        }
        let (wanted, places) = self
            .street
            .on_the_map(&self.persons, &self.vehicles, &self.fires);
        let told = self.script_events.iter().filter_map(|e| e.at);
        for at in wanted.into_iter().chain(places).chain(told) {
            let p = to_map(at.x, at.y);
            painter.circle_filled(p, 4.0, Color32::from_rgb(255, 210, 60));
            painter.circle_stroke(p, 6.0, Stroke::new(1.0, Color32::BLACK));
        }
        let blink = (self.sim_time * 3.0).sin() > -0.3;
        for o in &self.fires.objects {
            if blink && self.fires.is_burning(o.id() as i64) {
                let p = to_map(o.center.x, o.center.y);
                painter.circle_filled(p, 4.5, Color32::from_rgb(255, 70, 30));
                painter.circle_stroke(p, 6.5, Stroke::new(1.0, Color32::from_rgb(255, 200, 80)));
            }
        }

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
                        if self.choosing && self.can_choose() {
                            self.callout_list(ui, rect.height());
                            return;
                        }
                        if self.sharpen_all {
                            self.sharpen_progress(ui);
                            return;
                        }
                        if self.sharpen_ask {
                            self.sharpen_question(ui);
                            return;
                        }
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new("Paused").size(28.0).strong());
                            ui.add_space(14.0);
                            if Self::big_button(ui, "Resume", true).clicked() {
                                self.paused = false;
                            }
                            ui.add_space(6.0);
                            let can_save = self.can_save();
                            if Self::big_button(ui, "Save game", can_save).clicked() {
                                self.save_new();
                                self.paused = false;
                            }
                            if self.can_choose() {
                                ui.add_space(6.0);
                                if Self::big_button(ui, "Start a callout", true).clicked() {
                                    self.choosing = true;
                                }
                            }
                            if self.sharper && self.can_sharpen() {
                                ui.add_space(6.0);
                                let r = Self::big_button(ui, "Sharpen textures", true);
                                let r = r.on_hover_text(
                                    "Makes the textures of this map finer, all at once. The first time takes a while; they are kept.",
                                );
                                self.sharpen_all = r.clicked();
                            }
                            ui.add_space(6.0);
                            let full = Self::is_fullscreen(&ctx);
                            let name = if full { "Window" } else { "Fullscreen" };
                            if Self::big_button(ui, name, true).clicked() {
                                Self::set_fullscreen(&ctx, !full);
                            }
                            ui.add_space(6.0);
                            if Self::big_button(ui, "Main menu", true).clicked() {
                                self.stop_net("left the game");
                                self.paused = false;
                                self.screen = Screen::Menu;
                            }
                            ui.add_space(6.0);
                            if Self::big_button(ui, "Quit game", true).clicked() {
                                self.stop_net("quit the game");
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            self.pause_multiplayer_ui(ui);
                        });
                    });
            });
    }

    /// Which textures these are: finer ones are made for each game, mod and
    /// map apart.
    fn sharpen_key(&self) -> String {
        let of = self.active_mod.as_deref().unwrap_or_default();
        format!("{of}|{}", self.map_path.to_lowercase())
    }

    /// Can the graphics card do it?
    fn can_sharpen(&self) -> bool {
        let r = self.world_renderer.lock().unwrap();
        r.as_ref().is_some_and(|r| r.can_sharpen())
    }

    /// Before the first game on a map: make its textures finer?
    fn sharpen_question(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.set_width(420.0);
            ui.label(RichText::new("Sharper textures?").size(28.0).strong());
            ui.add_space(14.0);
            ui.label(
                RichText::new(
                    "Your graphics card can make the textures of this map twice as fine. \
                     It happens once and takes about 5 to 20 minutes; after that they are kept. \
                     You can stop at any time.",
                )
                .size(16.0),
            );
            ui.add_space(14.0);
            if Self::big_button(ui, "Yes, start", true).clicked() {
                self.sharpen_ask = false;
                self.sharpen_all = true;
            }
            ui.add_space(6.0);
            if Self::big_button(ui, "Later", true).clicked() {
                self.sharpen_ask = false;
                self.paused = false;
            }
            ui.add_space(6.0);
            if Self::big_button(ui, "Don't ask again", true).clicked() {
                self.sharpen_ask = false;
                self.paused = false;
                self.sharpen_known.push(self.sharpen_key());
            }
            ui.add_space(8.0);
            ui.label(RichText::new("It is always in the pause menu too (Esc).").small());
        });
    }

    /// How far the finer textures are.
    fn sharpen_progress(&mut self, ui: &mut egui::Ui) {
        let r = self.world_renderer.lock().unwrap();
        let progress = r.as_ref().and_then(|r| r.progress);
        drop(r);
        ui.vertical_centered(|ui| {
            ui.set_width(380.0);
            ui.label(RichText::new("Sharper textures").size(28.0).strong());
            ui.add_space(14.0);
            let (share, ready) = progress.map_or((0.0, false), |p| (p.share, p.ready));
            let able = self.can_sharpen();
            let key = self.sharpen_key();
            if ready && !self.sharpen_known.contains(&key) {
                self.sharpen_known.push(key);
            }
            ui.add(egui::ProgressBar::new(share).show_percentage());
            ui.add_space(6.0);
            let left = progress.and_then(|p| p.left).map(|s| (s / 60.0).ceil());
            let text = match left {
                _ if !able => "This graphics card cannot do it.".to_string(),
                _ if ready => "Done. They are kept for the next time.".to_string(),
                Some(n) if n > 1.0 => format!("About {n:.0} minutes to go"),
                Some(_) => "Less than a minute to go".to_string(),
                None => "Looking what is there already".to_string(),
            };
            ui.label(text);
            ui.add_space(14.0);
            let name = if ready || !able {
                "Resume"
            } else {
                "Stop for now"
            };
            if Self::big_button(ui, name, true).clicked() {
                self.sharpen_all = false;
                self.paused = !ready && able;
            }
        });
    }

    /// Callouts can be started by hand in free play, by whoever runs the game.
    fn can_choose(&self) -> bool {
        self.freeplay && !self.is_guest() && !self.in_mission() && self.finish.is_none()
    }

    /// Everything that can happen: a click lets it happen now.
    fn callout_list(&mut self, ui: &mut egui::Ui, height: f32) {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Start a callout").size(28.0).strong());
        });
        ui.add_space(10.0);
        let mut chosen = None;
        egui::ScrollArea::vertical()
            .max_height((height - 260.0).max(120.0))
            .show(ui, |ui| {
                for e in self.street.params.all_events() {
                    // the mod's own words, and which one of the game it is
                    let title = self.event_title(&e.title);
                    let text = format!("{title}\n{}", crate::events::plain_name(e.tag));
                    let button = egui::Button::new(RichText::new(text).size(15.0))
                        .wrap()
                        .min_size(Vec2::new(520.0, 44.0));
                    if ui.add_sized(Vec2::new(520.0, 44.0), button).clicked() {
                        chosen = Some(e);
                    }
                }
            });
        ui.add_space(10.0);
        ui.vertical_centered(|ui| {
            if Self::big_button(ui, "Back", true).clicked() {
                self.choosing = false;
            }
        });
        let Some(event) = chosen else { return };
        self.choosing = false;
        self.paused = false;
        // where it happens is left to chance: not every place will do
        match (0..5).find_map(|_| self.announce(&event)) {
            Some(at) => {
                self.camera.target.x = at.x;
                self.camera.target.y = at.y;
            }
            None => self.toast("That cannot happen on this map right now"),
        }
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        self.guest_test();
        if self.guest_still_watching() {
            ctx.request_repaint();
            return;
        }
        let ready = match self.screen {
            Screen::InGame => self
                .world_renderer
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|r| r.ready),
            Screen::Loading => std::env::var("OE_SHOT_LOADING").is_ok(),
            Screen::Viewer => false,
            _ => true,
        };
        let ready = ready && self.pressed();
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

/// A unit picture at a given height, keeping its shape.
fn portrait(t: &egui::TextureHandle, height: f32) -> egui::Image<'_> {
    let [w, h] = t.resolution();
    let width = height * w as f32 / h.max(1) as f32;
    egui::Image::new(t).fit_to_exact_size(Vec2::new(width, height))
}

fn department_color(name: &str) -> Color32 {
    let n = name.to_lowercase();
    if n.contains("fire") || n.contains("brand") {
        Color32::from_rgb(200, 40, 40)
    } else if n.contains("police") || n.contains("politie") {
        Color32::from_rgb(40, 90, 210)
    } else if n.contains("ambulance") {
        Color32::from_rgb(220, 180, 30)
    } else {
        Color32::from_rgb(90, 130, 90)
    }
}

/// What the game or the mod shows while this map is loaded.
fn loading_picture(ctx: &egui::Context, vfs: &Vfs, map: &str) -> Option<egui::TextureHandle> {
    let name = map.rsplit(['/', '\\']).next()?.split('.').next()?;
    let file = format!("UI/Game/Loading/bg_{name}.dds");
    let t = oe_assets::decode_texture(&vfs.read(&file).ok()?, &file).ok()?;
    let size = [t.width as usize, t.height as usize];
    // whatever is transparent in it is meant to be black
    let pixels = t.rgba.as_chunks::<4>().0.iter();
    let pixels = pixels.map(|c| {
        let k = |v: u8| (v as u16 * c[3] as u16 / 255) as u8;
        Color32::from_rgb(k(c[0]), k(c[1]), k(c[2]))
    });
    let image = egui::ColorImage::new(size, pixels.collect());
    Some(ctx.load_texture("loading", image, egui::TextureOptions::LINEAR))
}

fn world_title(world: &WorldAsset) -> String {
    let n = &world.name;
    if n == "freeplay" {
        "Free Play".into()
    } else if n == "campaign" {
        "In town".into()
    } else if let Some(m) = n.strip_prefix('m').and_then(|x| x.parse::<u32>().ok()) {
        format!("Mission {m}")
    } else if let Some(m) = n.strip_prefix('d').and_then(|x| x.parse::<u32>().ok()) {
        format!("Deluxe mission {m}")
    } else {
        n.clone()
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        self.press(input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let switch = ctx.input_mut(|i| {
            let f11 = i.consume_key(egui::Modifiers::NONE, Key::F11);
            f11 || i.consume_key(egui::Modifiers::ALT, Key::Enter)
        });
        if switch {
            Self::set_fullscreen(&ctx, !Self::is_fullscreen(&ctx));
        }
        self.poll_loading(&ctx);
        self.net_poll(&ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let film = self.scene_screen(ui);
                match self.screen {
                    _ if film => {}
                    Screen::Menu => self.menu_screen(ui),
                    Screen::Freeplay => self.freeplay_screen(ui),
                    Screen::Multiplayer => self.multiplayer_screen(ui),
                    Screen::Campaign => self.campaign_screen(ui),
                    Screen::Saves => self.saves_screen(ui),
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
                }
            });
        if self.screen != Screen::InGame {
            self.audio.stop_all();
        }
        self.handle_screenshot(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.read_only_settings {
            return;
        }
        if let Some(g) = &self.game {
            storage.set_string("game_dir", g.root.display().to_string());
        }
        storage.set_string("volume", self.audio.volume.to_string());
        storage.set_string("modern_hud", self.hud.modern.to_string());
        storage.set_string("dutch_names", self.hud.dutch.to_string());
        storage.set_string("quality", self.quality.to_string());
        storage.set_string("pace", self.pace.to_string());
        storage.set_string("all_events", self.everything.to_string());
        storage.set_string("fog", self.fog.to_string());
        storage.set_string("shadows", self.shadows.to_string());
        storage.set_string("sharper", self.sharper.to_string());
        storage.set_string("sharpen_known", self.sharpen_known.join("\n"));
        let done: Vec<&str> = self.missions_done.iter().map(|m| m.as_str()).collect();
        let level = Difficulty::ALL.iter().position(|l| l.0 == self.difficulty);
        storage.set_string("difficulty", level.unwrap_or(1).to_string());
        storage.set_string("missions_done", done.join(" "));
        let best = self.best.iter().map(|(m, k)| format!("{m}={k:.4}"));
        storage.set_string("mission_results", best.collect::<Vec<_>>().join(" "));
        storage.set_string("active_mod", self.active_mod.clone().unwrap_or_default());
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        self.stop_net("closed window");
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

/// Lets scripts load persons and vehicles (`Game::CreatePerson`, …) while
/// the rest of the app is borrowed by the script world.
struct AssetSpawner<'a> {
    vfs: Option<Arc<Vfs>>,
    person_assets: &'a mut HashMap<String, Option<Arc<PersonAsset>>>,
    vehicle_assets: &'a mut HashMap<String, Arc<VehicleAsset>>,
    textures: &'a mut Option<TextureCache>,
    animations: &'a mut oe_assets::person::AnimationCache,
}

impl script_host::Spawner for AssetSpawner<'_> {
    fn person(&mut self, prototype: &str) -> Option<Arc<PersonAsset>> {
        if let Some(a) = self.person_assets.get(prototype) {
            return a.clone();
        }
        let vfs = self.vfs.clone()?;
        let textures = self.textures.get_or_insert_with(|| TextureCache::new(&vfs));
        let asset = load_person(&vfs, textures, self.animations, prototype)
            .map_err(|e| eprintln!("{e}"))
            .ok()
            .map(Arc::new);
        self.person_assets
            .insert(prototype.to_string(), asset.clone());
        asset
    }

    fn vehicle(&mut self, prototype: &str) -> Option<Arc<VehicleAsset>> {
        if let Some(a) = self.vehicle_assets.get(prototype) {
            return Some(a.clone());
        }
        let vfs = self.vfs.clone()?;
        let textures = self.textures.get_or_insert_with(|| TextureCache::new(&vfs));
        let asset = Arc::new(
            load_vehicle(&vfs, textures, prototype)
                .map_err(|e| eprintln!("{e}"))
                .ok()?,
        );
        self.vehicle_assets
            .insert(prototype.to_string(), asset.clone());
        Some(asset)
    }
}
