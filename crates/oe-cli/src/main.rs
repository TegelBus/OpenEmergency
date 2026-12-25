//! `oe`: OpenEmergency command-line tools.

mod script_api;

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use oe_formats::{packed, Model};
use oe_vfs::GameInstall;

#[derive(Parser)]
#[command(
    name = "oe",
    version,
    about = "OpenEmergency tools for Emergency 4 game files"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args)]
struct GameArgs {
    /// Game folder, e.g. "C:\Program Files (x86)\Steam\steamapps\common\EMERGENCY 4 Deluxe"
    #[arg(long, env = "OE_GAME_DIR")]
    game: PathBuf,
    /// Activate an installed mod (folder name or name from e4mod.info)
    #[arg(long = "mod")]
    mod_name: Option<String>,
}

#[derive(Subcommand)]
enum Command {
    /// List the mods installed in Mods/
    Mods {
        #[arg(long, env = "OE_GAME_DIR")]
        game: PathBuf,
    },
    /// Unpack a packed file (.v3o, .pscript, ...) or pack it with --pack
    Unpack {
        input: PathBuf,
        output: Option<PathBuf>,
        /// Pack instead of unpack
        #[arg(long)]
        pack: bool,
    },
    /// Show what is inside a .v3o model
    Info { model: PathBuf },
    /// Convert a .v3o model to Wavefront .obj (opens in Blender)
    Obj {
        model: PathBuf,
        output: Option<PathBuf>,
    },
    /// Parse every model the game (and mod) would load and report problems
    Scan {
        #[command(flatten)]
        game: GameArgs,
    },
    /// Install an .e4mod package or an unpacked mod folder into Mods/
    Install {
        #[arg(long, env = "OE_GAME_DIR")]
        game: PathBuf,
        /// The package or the folder
        source: PathBuf,
    },
    /// Show what is inside a map (.e4m)
    Map {
        map: PathBuf,
        /// List the objects whose prototype contains this
        #[arg(long)]
        find: Option<String>,
    },
    /// Load a whole map with all its objects and report what's missing
    World {
        #[command(flatten)]
        game: GameArgs,
        /// Map path inside the game, e.g. Maps/freeplay.e4m
        #[arg(default_value = "Maps/freeplay.e4m")]
        map: String,
        /// Plan a route from every named vehicle to every house
        #[arg(long)]
        routes: bool,
    },
    /// Show the tree inside a prototype (.e4p)
    Proto { prototype: PathBuf },
    /// List the units that can be ordered in free play
    Units {
        #[command(flatten)]
        game: GameArgs,
    },
    /// Parse every script of the game (and mod) and report problems
    Scripts {
        #[command(flatten)]
        game: GameArgs,
    },
    /// Load a person prototype; optionally export a pose as OBJ
    Person {
        #[command(flatten)]
        game: GameArgs,
        /// Prototype path, e.g. "Prototypes/Persons/Police/policeman_m.e4p"
        prototype: String,
        /// Animation to pose (default: bind pose)
        #[arg(long)]
        anim: Option<String>,
        /// Time into the animation, ms
        #[arg(long, default_value_t = 0.0)]
        time: f32,
        /// Write the posed model to this OBJ file
        #[arg(long)]
        obj: Option<PathBuf>,
    },
    /// Load a vehicle prototype with all its parts and lights
    Vehicle {
        #[command(flatten)]
        game: GameArgs,
        /// Prototype path, e.g. Prototypes/Vehicles/01 Ambulance/rtw.e4p
        prototype: String,
    },
    /// List the script functions used by the game (and mod) scripts
    Api {
        #[command(flatten)]
        game: GameArgs,
        /// Write a Markdown report to this file instead of a summary
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Mods { game } => cmd_mods(&game),
        Command::Install { game, source } => {
            let name = GameInstall::open(game)?.install_mod(&source, &mut |_| ())?;
            println!("Installed {name}");
            Ok(())
        }
        Command::Unpack {
            input,
            output,
            pack,
        } => cmd_unpack(&input, output, pack),
        Command::Info { model } => cmd_info(&model),
        Command::Obj { model, output } => cmd_obj(&model, output),
        Command::Scan { game } => cmd_scan(&game),
        Command::Api { game, out } => cmd_api(&game, out),
        Command::Map { map, find } => match find {
            Some(f) => cmd_map_find(&map, &f),
            None => cmd_map(&map),
        },
        Command::World { game, map, routes } => cmd_world(&game, &map, routes),
        Command::Proto { prototype } => cmd_proto(&prototype),
        Command::Units { game } => cmd_units(&game),
        Command::Scripts { game } => cmd_scripts(&game),
        Command::Vehicle { game, prototype } => cmd_vehicle(&game, &prototype),
        Command::Person {
            game,
            prototype,
            anim,
            time,
            obj,
        } => cmd_person(&game, &prototype, anim.as_deref(), time, obj.as_deref()),
    }
}

fn read_unpacked(path: &Path) -> Result<Vec<u8>> {
    let data = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    oe_formats::unpack_if_packed(data).with_context(|| format!("unpacking {}", path.display()))
}

fn cmd_mods(game: &Path) -> Result<()> {
    let game = GameInstall::open(game)?;
    let mods = game.mods();
    if mods.is_empty() {
        println!("No mods installed.");
    }
    for m in mods {
        match m.info {
            Some(i) => println!(
                "{}\n    name:    {}\n    author:  {}\n    comment: {}",
                m.folder, i.name, i.author, i.comment
            ),
            None => println!("{} (no e4mod.info)", m.folder),
        }
    }
    Ok(())
}

fn cmd_unpack(input: &Path, output: Option<PathBuf>, pack: bool) -> Result<()> {
    let data = fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    let (result, suffix) = if pack {
        if packed::is_packed(&data) {
            bail!("{} is already packed", input.display());
        }
        (packed::pack(&data), "packed")
    } else {
        if !packed::is_packed(&data) {
            bail!("{} is not packed", input.display());
        }
        (packed::unpack(&data)?, "unpacked")
    };
    let output = output.unwrap_or_else(|| {
        let mut name = input.file_stem().unwrap_or_default().to_os_string();
        name.push(format!(".{suffix}."));
        name.push(input.extension().unwrap_or_default());
        input.with_file_name(name)
    });
    fs::write(&output, result)?;
    println!("{} -> {}", input.display(), output.display());
    Ok(())
}

fn cmd_info(path: &Path) -> Result<()> {
    let model = Model::parse(&read_unpacked(path)?)?;
    println!("{}", path.display());
    println!("  version:    {}", model.version);
    println!("  vertices:   {}", model.vertices.len());
    println!(
        "  polygons:   {} ({} triangles)",
        model.polygons.len(),
        model.triangle_count()
    );
    if let Some(b) = model.collision_box {
        println!(
            "  size:       {:.2} x {:.2} x {:.2}",
            b[3] - b[0],
            b[4] - b[1],
            b[5] - b[2]
        );
    }
    for (k, v) in &model.header {
        if !k.starts_with("NUM") {
            println!(
                "  flag:       {k}{}",
                if v.is_empty() {
                    String::new()
                } else {
                    format!("={v}")
                }
            );
        }
    }
    println!("  surfaces:");
    for s in &model.surfaces {
        println!("    {:<24} {}", s.name, s.texture);
    }
    let mut extra: std::collections::BTreeMap<&str, usize> = Default::default();
    for r in &model.extra {
        *extra.entry(r.tag.as_str()).or_default() += 1;
    }
    if !extra.is_empty() {
        println!("  other records: {extra:?}");
    }
    Ok(())
}

fn cmd_obj(path: &Path, output: Option<PathBuf>) -> Result<()> {
    let model = Model::parse(&read_unpacked(path)?)?;
    let output = output.unwrap_or_else(|| path.with_extension("obj"));
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    fs::write(&output, model.to_obj(&name))?;
    println!(
        "{} -> {} ({} triangles)",
        path.display(),
        output.display(),
        model.triangle_count()
    );
    Ok(())
}

fn open_vfs(args: &GameArgs) -> Result<(oe_vfs::Vfs, String)> {
    let game = GameInstall::open(&args.game)?;
    let active = match &args.mod_name {
        Some(name) => Some(game.find_mod(name).with_context(|| {
            let names: Vec<_> = game.mods().into_iter().map(|m| m.folder).collect();
            format!("mod {name:?} not found; installed: {names:?}")
        })?),
        None => None,
    };
    let label = active
        .as_ref()
        .map_or("base game".to_string(), |m| m.folder.clone());
    Ok((game.vfs(active.as_ref()), label))
}

fn cmd_scan(args: &GameArgs) -> Result<()> {
    let (vfs, label) = open_vfs(args)?;
    let models = vfs.files_with_extension("v3o");
    let (mut ok, mut packed_count, mut verts, mut tris) = (0usize, 0usize, 0usize, 0usize);
    let mut failures = Vec::new();
    for (key, real) in &models {
        let result = fs::read(real).map_err(anyhow::Error::from).and_then(|raw| {
            if packed::is_packed(&raw) {
                packed_count += 1;
            }
            Ok(Model::parse(&oe_formats::unpack_if_packed(raw)?)?)
        });
        match result {
            Ok(m) => {
                ok += 1;
                verts += m.vertices.len();
                tris += m.triangle_count();
            }
            Err(e) => failures.push(format!("{key}: {e:#}")),
        }
    }
    println!("Scan of {label} ({})", vfs.layer_names().join(" > "));
    println!("  models:    {} ({} packed)", models.len(), packed_count);
    println!("  parsed OK: {ok}");
    println!("  failed:    {}", failures.len());
    println!("  vertices:  {verts}, triangles: {tris}");
    for f in failures.iter().take(20) {
        println!("    {f}");
    }
    if failures.len() > 20 {
        println!("    ... and {} more", failures.len() - 20);
    }
    if !failures.is_empty() {
        std::process::exit(1);
    }
    Ok(())
}

fn cmd_api(args: &GameArgs, out: Option<PathBuf>) -> Result<()> {
    let (vfs, label) = open_vfs(args)?;
    let mut usage = script_api::ApiUsage::default();
    let mut scripts: Vec<_> = vfs.files_with_extension("script");
    scripts.extend(vfs.files_with_extension("pscript"));
    for (key, _) in &scripts {
        let data = vfs.read(key)?;
        usage.add_script(&oe_formats::modinfo::decode_text(&data));
    }
    match out {
        Some(path) => {
            fs::write(&path, usage.to_markdown(&label))?;
            println!("wrote {}", path.display());
        }
        None => {
            println!("Script API used by {label}: {} scripts", usage.files);
            println!("  base classes:     {}", usage.base_classes.len());
            println!("  static functions: {}", usage.static_calls.len());
            println!("  methods:          {}", usage.methods.len());
        }
    }
    Ok(())
}

fn cmd_map_find(path: &Path, find: &str) -> Result<()> {
    let map = oe_formats::e4m::Map::parse(&std::fs::read(path)?)?;
    let find = find.to_lowercase();
    for o in &map.objects {
        if o.prototype.to_lowercase().contains(&find) {
            let [x, y, z] = o.position;
            println!("{} \"{}\" at {x:.0} {y:.0} {z:.0}", o.prototype, o.name);
        }
    }
    for a in &map.areas {
        if a.name.to_lowercase().contains(&find) && !a.name.is_empty() {
            let at = |i: usize, f: fn(f32, f32) -> f32| {
                a.points.iter().map(|p| p[i]).reduce(f).unwrap_or(0.0)
            };
            println!(
                "area \"{}\" ({}) from {:.0} {:.0} to {:.0} {:.0}",
                a.name,
                a.class,
                at(0, f32::min),
                at(1, f32::min),
                at(0, f32::max),
                at(1, f32::max)
            );
        }
    }
    Ok(())
}

fn cmd_map(path: &Path) -> Result<()> {
    let map = oe_formats::e4m::Map::parse(&fs::read(path)?)?;
    let b = map.bounds();
    println!("{}", path.display());
    println!("  version:        {:#x} / {}", map.version, map.sub_version);
    println!("  height map:     {}x{}", map.width, map.height);
    println!("  ground texture: {}", map.ground_texture);
    println!(
        "  size:           {:.0} x {:.0} m",
        (b[3] - b[0]) / 100.0,
        (b[4] - b[1]) / 100.0
    );
    println!("  prototypes:     {}", map.prototypes.len());
    println!(
        "  objects:        {} found, header says {}{}",
        map.objects.len(),
        map.object_count,
        if map.objects.len() as u32 == map.object_count {
            " (OK)"
        } else {
            " (MISMATCH)"
        }
    );
    let mut classes: std::collections::BTreeMap<&str, usize> = Default::default();
    for a in &map.areas {
        *classes.entry(a.class.as_str()).or_default() += 1;
    }
    println!("  areas:          {} {:?}", map.areas.len(), classes);
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    for o in &map.objects {
        let k = o.prototype.split('/').nth(1).unwrap_or("?").to_string();
        *kinds.entry(k).or_default() += 1;
    }
    for (k, n) in kinds {
        println!("    {k:<12} {n}");
    }
    let named: Vec<&oe_formats::e4m::MapObject> = map
        .objects
        .iter()
        .filter(|o| !o.name.eq_ignore_ascii_case("unnamed"))
        .collect();
    let km: f32 = map
        .streets
        .iter()
        .flat_map(|s| s.points.windows(2))
        .map(|w| ((w[0][0] - w[1][0]).powi(2) + (w[0][1] - w[1][1]).powi(2)).sqrt())
        .sum::<f32>()
        / 100_000.0;
    println!("  streets:        {} ({km:.1} km)", map.streets.len());
    println!(
        "  routes:         {}, {} spawners ({} on a route)",
        map.paths.len(),
        map.spawners.len(),
        map.spawners.iter().filter(|s| s.path.is_some()).count()
    );
    println!("  decals:         {}", map.decals.len());
    println!("  sound zones:    {}", map.sounds.len());
    println!("  named objects:  {}", named.len());
    if std::env::var_os("OE_LIST_NAMES").is_some() {
        for o in &named {
            println!("    {:<20} {}", o.name, o.prototype);
            if let Some(p) = o.person.filter(|p| p.state != 0) {
                println!(
                    "      state {}, life {}, reason {}",
                    p.state, p.life, p.reason
                );
            }
        }
        for a in map.areas.iter().filter(|a| !a.name.is_empty()) {
            println!("    area {:<15} {} {:?}", a.name, a.class, a.points);
        }
        for s in &map.spawners {
            println!(
                "    spawner on {:<20} every {:.0}±{:.0}s, {} kinds, e.g. {}",
                s.path.as_deref().unwrap_or("-"),
                s.interval,
                s.variation,
                s.prototypes.len(),
                s.prototypes[0].0
            );
        }
        for p in &map.paths {
            println!("    route {:<20} {} points", p.name, p.points.len());
        }
    }
    let named_areas = map.areas.iter().filter(|a| !a.name.is_empty()).count();
    println!("  named areas:    {named_areas}");
    let burning = map.objects.iter().filter(|o| !o.burning.is_empty()).count();
    let state = |s| {
        let people = map.objects.iter().filter_map(|o| o.person);
        people.filter(|p| p.state == s).count()
    };
    println!(
        "  at the start:   {burning} on fire, {} injured, {} dead",
        state(1),
        state(3)
    );
    let cameras: Vec<&str> = map.cameras.iter().map(|c| c.0.as_str()).collect();
    println!("  cameras:        {}", cameras.join(", "));
    let triggers: Vec<String> = map
        .triggers
        .iter()
        .map(|t| format!("{} {}", t.name, t.kind))
        .collect();
    println!("  triggers:       {}", triggers.join(", "));
    let talks: Vec<String> = map
        .talks
        .iter()
        .map(|t| format!("{} {}", t.0, t.1.len()))
        .collect();
    println!("  talks:          {}", talks.join(", "));
    Ok(())
}

fn cmd_proto(path: &Path) -> Result<()> {
    let p = oe_formats::e4p::Prototype::parse(&fs::read(path)?)?;
    fn show(n: &oe_formats::e4p::Node, depth: usize) {
        let pad = "  ".repeat(depth);
        println!("{pad}[{}]", n.name);
        for (k, v) in &n.attrs {
            println!("{pad}  {k} = {v:?}");
        }
        for c in &n.children {
            show(c, depth + 1);
        }
    }
    println!("{}", p.path);
    show(&p.root, 0);
    Ok(())
}

fn cmd_scripts(args: &GameArgs) -> Result<()> {
    let (vfs, label) = open_vfs(args)?;
    let mut files: Vec<(String, std::path::PathBuf)> = vfs
        .files()
        .into_iter()
        .filter(|(k, _)| k.starts_with("scripts/") && k.ends_with(".script"))
        .map(|(k, p)| (k.to_string(), p.to_path_buf()))
        .collect();
    files.sort();
    let (mut ok, mut bad, mut objects) = (0, 0, 0);
    for (key, _) in &files {
        let data = vfs.read(key)?;
        let text = oe_formats::modinfo::decode_text(&data);
        match oe_script::Program::parse(key, &text) {
            Ok(p) => {
                ok += 1;
                objects += p.objects().len();
            }
            Err(e) => {
                bad += 1;
                println!("  {key}: {e}");
            }
        }
    }
    println!("{ok} scripts parsed, {bad} failed, {objects} objects ({label})");
    Ok(())
}

fn cmd_units(args: &GameArgs) -> Result<()> {
    let (vfs, label) = open_vfs(args)?;
    let units = oe_assets::unit_catalog(&vfs, None);
    println!("{} units ({label})", units.len());
    for u in &units {
        println!(
            "  {:<16} {:<12} {:>6} {:>5}  {}{}",
            u.department,
            u.name,
            u.price.map(|p| p.to_string()).unwrap_or_default(),
            u.speed.map(|p| p.to_string()).unwrap_or_default(),
            u.prototype,
            if vfs.exists(&u.prototype) {
                ""
            } else {
                "  (missing)"
            }
        );
    }
    Ok(())
}

fn cmd_person(
    args: &GameArgs,
    prototype: &str,
    anim: Option<&str>,
    time: f32,
    obj: Option<&std::path::Path>,
) -> Result<()> {
    let (vfs, _) = open_vfs(args)?;
    let mut textures = oe_assets::TextureCache::new(&vfs);
    let mut anims = Default::default();
    let p = oe_assets::load_person(&vfs, &mut textures, &mut anims, prototype)
        .map_err(anyhow::Error::msg)?;
    println!("{} ({})", p.name, p.model.path);
    println!("  {} bones, height {:.1}", p.bones.len(), p.height);
    let names = p.animation_names();
    println!("  {} animations: {}", names.len(), names.join(", "));
    let animation = match anim {
        Some(a) => Some(
            p.animation(a)
                .ok_or_else(|| anyhow::anyhow!("no animation {a}"))?,
        ),
        None => None,
    };
    if let Some(path) = obj {
        let pose = p.pose(animation, time, true);
        let surfaces = p.skin(&pose);
        let mut out = String::new();
        let mut base = 1;
        for (s, verts) in p.model.surfaces.iter().zip(&surfaces) {
            for v in verts {
                out += &format!("v {} {} {}\n", v[0], v[1], v[2]);
            }
            for t in s.indices.chunks(3) {
                out += &format!("f {} {} {}\n", t[0] + base, t[1] + base, t[2] + base);
            }
            base += verts.len() as u32;
        }
        std::fs::write(path, out)?;
        println!("  wrote {}", path.display());
    }
    Ok(())
}

fn cmd_vehicle(args: &GameArgs, prototype: &str) -> Result<()> {
    let (vfs, _) = open_vfs(args)?;
    let mut textures = oe_assets::TextureCache::new(&vfs);
    let v = oe_assets::load_vehicle(&vfs, &mut textures, prototype).map_err(anyhow::Error::msg)?;
    println!("{} ({})", v.name, v.prototype);
    println!("  size {:?} center {:?}", v.size, v.center);
    for p in &v.parts {
        let t = p.local.w_axis;
        let b = p.model.bounds.map(|v| v.round() as i32);
        println!(
            "  {:?} {:?} {} at ({:.0}, {:.0}, {:.0}), from {:?} to {:?}",
            p.kind,
            p.name,
            p.model.path,
            t.x,
            t.y,
            t.z,
            &b[..3],
            &b[3..]
        );
        for a in &p.model.animations {
            println!(
                "    animation {} ({} frames, {:.0} ms)",
                a.name,
                a.frames.len(),
                a.duration()
            );
        }
    }
    for l in &v.lights {
        println!(
            "  light {:?} color {:08x} freq {:?} at {:?}",
            l.light.kind, l.light.color, l.light.flash.frequency, l.position
        );
    }
    Ok(())
}

/// (test) A plan of every house that can be entered.
fn show_houses(world: &oe_assets::world::WorldAsset) {
    for (n, h) in world.houses.iter().enumerate() {
        println!(
            "house {n} {} floor {:.0} (street {:.0}) {:?}",
            world.map.objects[h.object].prototype,
            h.floor,
            world
                .map
                .height_at(h.footprint.center.x, h.footprint.center.y),
            h.entrance
        );
        let mark = |p: glam::Vec2| h.nav.cell_of(p);
        let door = h.entrance.and_then(|e| mark(e.door.truncate()));
        let back = h.entrance.and_then(|e| mark(e.back));
        for y in (0..h.nav.height).rev() {
            let row: String = (0..h.nav.width)
                .map(|x| match Some((x, y)) {
                    c if c == door => 'D',
                    c if c == back => 'o',
                    _ if h.nav.cost[y * h.nav.width + x] != 0 => '.',
                    _ => '#',
                })
                .collect();
            println!("  {row}");
        }
    }
}

/// Can the units of the map get to every house?
fn check_routes(world: &oe_assets::world::WorldAsset) -> Result<()> {
    let at = |o: &oe_formats::e4m::MapObject| glam::Vec2::new(o.position[0], o.position[1]);
    let objects = &world.map.objects;
    let houses: Vec<_> = objects
        .iter()
        .filter(|o| o.prototype.to_lowercase().contains("houses/"))
        .collect();
    let units = world.actors.iter().map(|&i| &objects[i]).filter(|o| {
        o.prototype.to_lowercase().contains("/vehicles/")
            && !o.name.is_empty()
            && !o.name.eq_ignore_ascii_case("unnamed")
    });
    for u in units {
        let (mut direct, mut any, mut far) = (0, 0, 0.0f32);
        for h in &houses {
            direct += world.nav.connected_path(at(u), at(h)).is_some() as usize;
            if let Some(p) = world.nav.find_path(at(u), at(h)) {
                any += 1;
                far = far.max(p.last().map_or(0.0, |e| e.distance(at(h))));
            }
        }
        println!(
            "{:<16} {direct}/{} houses directly, {any} in the end (stops within {:.0} m)",
            u.name,
            houses.len(),
            far / 100.0
        );
    }
    Ok(())
}

fn cmd_world(args: &GameArgs, map: &str, routes: bool) -> Result<()> {
    let (vfs, label) = open_vfs(args)?;
    let start = std::time::Instant::now();
    let world = oe_assets::load_world(&vfs, map, &|_, _| {}).map_err(anyhow::Error::msg)?;
    if routes {
        return check_routes(&world);
    }
    if let Some(out) = std::env::var_os("OE_NAV") {
        // (test) where vehicles can drive, as a picture
        let n = &world.nav;
        let mut pgm = format!("P5 {} {} 255\n", n.width, n.height).into_bytes();
        for y in (0..n.height).rev() {
            pgm.extend((0..n.width).map(|x| match n.cost[y * n.width + x] {
                0 => 0,
                c if c < 10 => 255,
                _ => 130,
            }));
        }
        fs::write(out, pgm)?;
        println!("nav origin {:?} cell {}", n.origin, n.cell);
    }
    if std::env::var_os("OE_HOUSES").is_some() {
        show_houses(&world);
    }
    let s = &world.stats;
    println!(
        "{map} ({label}) loaded in {:.1}s",
        start.elapsed().as_secs_f32()
    );
    println!("  objects:            {}", s.objects);
    println!("  drawn instances:    {}", s.instances);
    println!(
        "  prototypes:         {} ({} missing)",
        s.prototypes, s.missing_prototypes
    );
    println!(
        "  models:             {} ({} missing)",
        s.models, s.missing_models
    );
    println!("  skinned (skipped):  {}", s.skinned_skipped);
    if std::env::var_os("OE_LIST_MISSING").is_some() {
        for m in &s.missing {
            println!("  missing: {m}");
        }
    }
    println!("  without model:      {}", s.invisible);
    println!(
        "  ground texture:     {}",
        world
            .ground
            .as_ref()
            .map_or("missing".to_string(), |g| format!(
                "{}x{} tiles",
                g.tiles_x, g.tiles_y
            ))
    );
    let free = |n: &oe_assets::nav::NavGrid| {
        let cells = n.cost.iter().filter(|c| **c != 0).count();
        cells as f32 * n.cell * n.cell / 10_000.0
    };
    println!(
        "  water:              {:.0} m2 for boats, {:.0} m2 for ships",
        free(&world.nav_boat),
        free(&world.nav_ship)
    );
    // stretches of road that nobody can get to: something stands across them
    let nav = &world.nav;
    let main = nav.reachable(nav.near_road(glam::Vec2::ZERO));
    let mut cut = Vec::new();
    let mut roads = 0;
    for (i, reached) in main.iter().enumerate() {
        let p = nav.center(i % nav.width, i / nav.width);
        if nav.is_road(p) {
            roads += 1;
            if !reached {
                cut.push(p);
            }
        }
    }
    let share = cut.len() as f32 * 100.0 / roads.max(1) as f32;
    let mut places: Vec<glam::Vec2> = Vec::new();
    for p in &cut {
        if places.iter().all(|q| q.distance(*p) > 1500.0) {
            places.push(*p);
        }
    }
    let places: Vec<_> = places.iter().map(|p| (p.x as i32, p.y as i32)).collect();
    println!("  roads cut off:      {share:.1}% {places:?}");
    println!(
        "  landing stages:     {} ({} with a road)",
        world.stages.len(),
        world.stages.iter().filter(|s| s.road.is_some()).count()
    );
    println!(
        "  diving areas:       {}, reachable at {:?}",
        world.dive_areas.len(),
        world.dive_spots()
    );
    println!(
        "  minimap:            {}",
        if world.minimap.is_some() { "yes" } else { "no" }
    );
    Ok(())
}
