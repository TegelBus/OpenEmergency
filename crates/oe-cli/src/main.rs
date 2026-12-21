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
        Command::Unpack {
            input,
            output,
            pack,
        } => cmd_unpack(&input, output, pack),
        Command::Info { model } => cmd_info(&model),
        Command::Obj { model, output } => cmd_obj(&model, output),
        Command::Scan { game } => cmd_scan(&game),
        Command::Api { game, out } => cmd_api(&game, out),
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
