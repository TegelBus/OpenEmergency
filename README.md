# OpenEmergency

An open-source reimplementation of **Emergency 4** (*911: First Responders*),
written in Rust.

The goal is a modern engine that plays the original game **and its mods**
(112 Egmond, LA Mod, Bieberfelde, …) on today's computers, using the files
from your own copy of the game.

> OpenEmergency contains **no** files from the original game. You need a legal
> copy of *EMERGENCY 4 Deluxe* (e.g. from Steam or GOG).

## Status

Very early. What works today:

| Part | Status |
|---|---|
| Unpack/pack "locked" files (`.v3o`, `.pscript`) | ✅ |
| Read `.v3o` models (geometry, materials, bounds) | ✅ |
| Export models to `.obj` (Blender) | ✅ |
| Virtual file system with mod overlay and `mod:` paths | ✅ |
| List installed mods (`e4mod.info`) | ✅ |
| Script API usage report | ✅ |
| Bones, skinning, door/muscle animations | ⏳ |
| `.eft` textures | ⏳ |
| `.e4p` prototypes | ⏳ |
| `.e4m` maps | ⏳ |
| `.e4mod` packages | ⏳ |
| Renderer / model viewer | ⏳ |
| Script engine | ⏳ |

See [docs/formats.md](docs/formats.md) for everything we know about the file formats.

## Building

Install Rust from <https://rustup.rs>, then:

```sh
cargo build --release
cargo test
```

The tool ends up in `target/release/oe` (`oe.exe` on Windows).

## The `oe` tool

Point it at your game folder with `--game`, or set `OE_GAME_DIR` once:

```powershell
$env:OE_GAME_DIR = "C:\Program Files (x86)\Steam\steamapps\common\EMERGENCY 4 Deluxe"
```

```sh
oe mods                                  # list installed mods
oe scan                                  # read every model of the base game
oe scan --mod egmond                     # same, with a mod active
oe api --mod egmond --out api-egmond.md  # which script functions a mod uses
oe info  path/to/model.v3o               # what's inside a model
oe obj   path/to/model.v3o               # convert to model.obj for Blender
oe unpack path/to/model.v3o              # write model.unpacked.v3o (readable text)
oe unpack --pack path/to/model.v3o       # pack it again
```

`--mod` accepts the folder name or part of it.

## Layout

```
crates/
  oe-formats/   readers for the game's file formats
  oe-vfs/       game folder + mod overlay, case-insensitive like Windows
  oe-cli/       the `oe` command-line tool
docs/
  formats.md    file format notes
```

## Legal

OpenEmergency is an independent project, not affiliated with or endorsed by
Sixteen Tons Entertainment or any publisher of Emergency 4. File formats are
worked out by inspecting game files for interoperability. Do not commit or
share original game files or assets in this repository.

Licensed under the [GNU GPL v3 or later](LICENSE).
