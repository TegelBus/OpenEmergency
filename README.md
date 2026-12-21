# OpenEmergency

An open-source reimplementation of **Emergency 4** (*911: First Responders*),
written in Rust.

The goal is a modern engine that plays the original game **and its mods**
(112 Egmond, LA Mod, Bieberfelde, …) on today's computers, using the files
from your own copy of the game.

> OpenEmergency contains **no** files from the original game. You need a legal
> copy of *EMERGENCY 4 Deluxe* (e.g. from Steam or GOG).

## Status

Pre-alpha. You can start **Free Play** or any campaign mission's map, with or
without a mod, order emergency vehicles (the game's and the mod's), send
them anywhere on the map, let their crews get out and walk around (with the
game's own animations) and get back in. There are no missions or fires yet.

| Part | Status |
|---|---|
| Main menu, mod selection, options, loading screen | ✅ |
| Finds Steam/GOG install, starts the original game | ✅ |
| Maps: terrain, ground texture, water, all objects placed | ✅ |
| Buildings, vehicles with wheels/doors, trees, props | ✅ |
| Strategy camera, minimap | ✅ |
| Sun shadows, sky, mipmapped ground, flashing blue lights | ✅ |
| Enhanced graphics (HDR, ambient occlusion, glow, filmic colour, FXAA, glossy paint); can be switched off for the original look | ✅ |
| Order units (incl. mod units), select, drive with pathfinding | ✅ |
| Mods: overlay, `mod:` paths, case-insensitive files | ✅ |
| Textures: `.dds` (DXT1/3/5), `.png`, `.tga`, `.bmp`, `.jpg` | ✅ |
| Persons: skinned models, `.vmo` animations, crews get out/in | ✅ |
| Particles, fire, smoke, night and weather | ⏳ |
| Unit commands (extinguish, treat, arrest, …), helicopters, boats | ⏳ |
| Script engine (missions, mod scripts) | ⏳ |
| `.e4mod` packages | ⏳ |

Developer tools: a model viewer (Options → Model viewer) and the `oe`
command-line tool.

## Controls

| | |
|---|---|
| Move | W A S D, arrow keys, mouse at the screen edge, or left-drag |
| Rotate | Q / E, or right-drag |
| Tilt | R / F |
| Zoom | mouse wheel |
| Jump | click the minimap |
| Order a unit | click it in the bar at the bottom, then click on the map |
| Select a vehicle | left-click it |
| Drive there | right-click on the map |
| Blue lights on/off | B |
| Send home | Delete |
| Crew out | U (vehicle selected) |
| Select more persons | Shift + click |
| Walk there / get in | right-click on the map / on a vehicle |
| Menu | Esc |

See [docs/formats.md](docs/formats.md) for everything we know about the file formats.

## Download

Every push to `main` builds `OpenEmergency.exe` for Windows. Open the
[Actions tab](https://github.com/TegelBus/OpenEmergency/actions/workflows/build.yml),
click the newest green run and download **OpenEmergency-windows**. Unzip it
anywhere and run `OpenEmergency.exe`; it finds a Steam or GOG install by
itself, or lets you choose the folder.

## Building

Install Rust from <https://rustup.rs>, then:

```sh
cargo build --release
cargo test
```

This builds two programs in `target/release/`:

* `OpenEmergency` (`OpenEmergency.exe`): the game.
* `oe` (`oe.exe`): command-line tools.

`OpenEmergency --help` lists options such as `--mod`, `--play freeplay` and
`--screenshot` (render one frame to a PNG, used for testing).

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
oe map path/to/freeplay.e4m              # what's inside a map
oe world --mod egmond                    # load a whole map and report what's missing
oe proto path/to/itw.e4p                 # print a prototype's tree
```

`--mod` accepts the folder name or part of it.

## Layout

```
crates/
  oe-formats/   readers for the game's file formats
  oe-vfs/       game folder + mod overlay, case-insensitive like Windows
  oe-assets/    models + textures ready for rendering (DDS decoder)
  oe-cli/       the `oe` command-line tool
  openemergency/  the game (egui + OpenGL): menus, world renderer, model viewer
docs/
  formats.md    file format notes
```

## Legal

OpenEmergency is an independent project, not affiliated with or endorsed by
Sixteen Tons Entertainment or any publisher of Emergency 4. File formats are
worked out by inspecting game files for interoperability. Do not commit or
share original game files or assets in this repository.

Licensed under the [GNU GPL v3 or later](LICENSE).
