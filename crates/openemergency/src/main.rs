// Hide the console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod app;
mod audio;
mod constants;
mod daylight;
mod detect;
mod events;
mod fire;
mod glyphs;
mod hud;
mod ladder;
mod likeness;
mod mission;
mod names;
mod particles;
mod persons;
mod post;
mod renderer;
mod script_host;
mod sharper;
mod things;
mod units;
mod vdoors;
mod viewer;
mod world_renderer;

use std::path::PathBuf;

use eframe::egui;
use viewer::StartupArgs;

const HELP: &str = "OpenEmergency

Usage: OpenEmergency [options]

  --game <dir>         Emergency 4 folder (default: auto-detect / last used)
  --mod <name>         activate an installed mod
  --play <map>         start a map right away: freeplay, m01, d02, ...
  --load <name>        continue a saved game, e.g. quicksave
  --screen <name>      start on a menu screen: menu, campaign, mods, options
  --camera x,y,d,yaw,pitch   starting camera (cm, cm, cm, degrees, degrees)
  --spawn a,b,...      (test) order these units after loading, e.g. RTW,STW
  --sim <seconds>      (test) let this much game time pass before the first frame
  --unload             (test) then let the crews get out
  --ignite             (test) set something near the camera on fire
  --rescue N           (test) a casualty: 1 treat, 2 lift, 3 load, 4 drive home
  --time HH:MM         (test) time of day to start at
  --scenario NAME      (test) police, hose, accident, boat, diver or fireboat
                       with the ordered units;
                       audit: which engine functions the scripts miss
  --extinguish         (test) then fight that fire with the ordered units
  --alarm CMD          (test) give a mod's alarm command (to the camera spot)
  --host <file>        host multiplayer and write the join code to <file>
  --join <code|file>   join a multiplayer game by code or file
  --net-lag <ms>       (test) add network delay in milliseconds
  --net-loss <0..1>    (test) drop this fraction of movement packets
  --classic            start with the original look (no enhanced graphics)
  --viewer             open the developer model viewer
  --model <path>       (viewer) open a model, e.g. Models/Vehicles/Ambulance/itw.V3O
  --screenshot <file>  render one frame to a PNG and exit
  --size <W>x<H>       window size
  --fullscreen         start fullscreen (F11 or Alt+Enter switches)
  --no-textures        start with textures off
  --msaa <n>           anti-aliasing samples (default 4, 0 = off)
";

struct WindowArgs {
    size: Option<[f32; 2]>,
    msaa: u16,
    full: bool,
}

fn parse_args() -> Result<(StartupArgs, WindowArgs), String> {
    let mut args = StartupArgs::default();
    let mut size = None;
    let mut msaa = 4;
    let mut full = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--game" => args.game = Some(PathBuf::from(value("--game")?)),
            "--mod" => args.mod_name = Some(value("--mod")?),
            "--model" => {
                args.model = Some(value("--model")?);
                args.viewer = true;
            }
            "--viewer" => args.viewer = true,
            "--play" => args.start_map = Some(value("--play")?),
            "--screen" => args.screen = Some(value("--screen")?),
            "--camera" => {
                let v: Vec<f32> = value("--camera")?
                    .split(',')
                    .filter_map(|s| s.trim().parse().ok())
                    .collect();
                let c: [f32; 5] = v
                    .try_into()
                    .map_err(|_| "--camera expects x,y,distance,yaw,pitch")?;
                args.camera = Some(c);
            }
            "--spawn" => {
                args.spawn = value("--spawn")?
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            }
            "--sim" => args.sim_seconds = value("--sim")?.parse().map_err(|_| "bad --sim value")?,
            "--unload" => args.unload = true,
            "--ignite" => args.ignite = true,
            "--load" => args.load = Some(value("--load")?),
            "--time" => args.time = Some(value("--time")?),
            "--scenario" => args.scenario = Some(value("--scenario")?),
            "--extinguish" => args.extinguish = true,
            "--rescue" => {
                args.rescue = value("--rescue")?
                    .parse()
                    .map_err(|_| "bad --rescue value")?
            }
            "--alarm" => args.alarm = Some(value("--alarm")?),
            "--host" => args.host = Some(PathBuf::from(value("--host")?)),
            "--join" => args.join = Some(value("--join")?),
            "--net-lag" => {
                args.net_lag = value("--net-lag")?
                    .parse()
                    .map_err(|_| "bad --net-lag value")?
            }
            "--net-loss" => {
                args.net_loss = value("--net-loss")?
                    .parse()
                    .map_err(|_| "bad --net-loss value")?
            }
            "--classic" => args.classic = true,
            "--screenshot" => args.screenshot = Some(PathBuf::from(value("--screenshot")?)),
            "--fullscreen" => full = true,
            "--no-textures" => args.no_textures = true,
            "--msaa" => msaa = value("--msaa")?.parse().map_err(|_| "bad --msaa value")?,
            "--size" => {
                let v = value("--size")?;
                let (w, h) = v.split_once('x').ok_or("--size expects WxH")?;
                size = Some([
                    w.parse().map_err(|_| "bad width")?,
                    h.parse().map_err(|_| "bad height")?,
                ]);
            }
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}\n\n{HELP}")),
        }
    }
    Ok((args, WindowArgs { size, msaa, full }))
}

fn icon() -> egui::IconData {
    // A small blue emergency light, drawn in code so no asset is needed.
    let n = 64u32;
    let mut rgba = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let dx = x as f32 - 31.5;
            let dy = y as f32 - 31.5;
            let d = (dx * dx + dy * dy).sqrt() / 32.0;
            let i = ((y * n + x) * 4) as usize;
            let (r, g, b, a) = if d < 0.38 {
                (200, 225, 255, 255)
            } else if d < 1.0 {
                let t = 1.0 - (d - 0.38) / 0.62;
                (47, 128, 255, (255.0 * t.powf(0.8)) as u8)
            } else {
                (0, 0, 0, 0)
            };
            rgba[i..i + 4].copy_from_slice(&[r, g, b, a]);
        }
    }
    egui::IconData {
        rgba,
        width: n,
        height: n,
    }
}

fn main() -> eframe::Result {
    let (args, window) = match parse_args() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("OpenEmergency")
        .with_inner_size(window.size.unwrap_or([1280.0, 800.0]))
        .with_min_inner_size([800.0, 500.0])
        .with_icon(icon());
    if window.full {
        viewport = viewport.with_fullscreen(true);
    }
    let options = eframe::NativeOptions {
        viewport,
        depth_buffer: 24,
        multisampling: window.msaa,
        renderer: eframe::Renderer::Glow,
        // Screenshot/test runs must not overwrite the user's saved settings.
        persist_window: args.screenshot.is_none(),
        ..Default::default()
    };
    let screenshot = args.screenshot.is_some();
    let result = eframe::run_native(
        if screenshot {
            "OpenEmergency-test"
        } else {
            "OpenEmergency"
        },
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, args)))),
    );

    // Some graphics drivers (and virtual machines) offer no anti-aliased
    // OpenGL mode. Start again without anti-aliasing instead of failing.
    if let Err(eframe::Error::NoGlutinConfigs(..)) = &result {
        if window.msaa > 0 {
            if let Ok(exe) = std::env::current_exe() {
                let mut argv: Vec<String> = std::env::args().skip(1).collect();
                argv.extend(["--msaa".to_string(), "0".to_string()]);
                if let Ok(status) = std::process::Command::new(exe).args(argv).status() {
                    std::process::exit(status.code().unwrap_or(0));
                }
            }
        }
    }
    result
}
