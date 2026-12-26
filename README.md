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
game's own animations) and get back in. What units can do comes from the
game's own command scripts (and a mod's, which replace them), run by our own
script engine — so a mod's changed commands work as the mod meant them.
In Free Play buildings, cars and trees now catch fire: the fire spreads,
burns out or gets put out by fire engines and firefighters with
extinguishers, with the game's own flame and smoke effects.

| Part | Status |
|---|---|
| Main menu, mod selection, options, loading screen | ✅ |
| Finds Steam/GOG install, starts the original game | ✅ |
| Maps: terrain, ground texture, water, all objects placed | ✅ |
| Buildings, vehicles with wheels/doors, trees, props | ✅ |
| Strategy camera, minimap | ✅ |
| Sun shadows, sky, mipmapped ground, flashing blue lights | ✅ |
| Enhanced graphics (HDR, ambient occlusion, glow, filmic colour, FXAA, glossy paint, moving water, wet streets, light from fires); "Best" adds soft shadows and smooth edges, "Original look" switches it all off | ✅ |
| Sharper textures: twice as fine, made once by a small neural network on your own graphics card (pause menu → Sharpen textures) and kept for the next time | ✅ |
| Fullscreen (F11, Alt+Enter, Options or the pause menu) | ✅ |
| Order units (incl. mod units), select, drive with pathfinding | ✅ |
| Mods: overlay, `mod:` paths, case-insensitive files | ✅ |
| Textures: `.dds` (DXT1/3/5), `.png`, `.tga`, `.bmp`, `.jpg` | ✅ |
| Persons: skinned models, `.vmo` animations, crews get out/in | ✅ |
| Particles (`Emitters/*.xml`): fire, smoke, water jets | ✅ |
| Fire: fire points, materials, spreading, burning out, explosions, extinguishing | ✅ |
| Freeplay fires reported every few minutes, shown on the minimap | ✅ |
| Night and weather: street lamps, windows, headlights, rain, snow, fog, lightning | ✅ |
| Script engine: reads every base and mod `.script` (EM4's C++ dialect) | ✅ |
| Command scripts drive the units: command bar, right-click default, EmptyCar, EnterCar, MoveTo, … | ✅ |
| Equipment (extinguisher) and extinguishing commands | ✅ |
| Freeplay mission script (`fp_freeplay.script`, e.g. 112 Egmond's alarm groups) | ✅ |
| Vehicles and persons placed on the map are real units (stations, dispatch) | ✅ |
| Unit groups 1–6 | ✅ |
| The original HUD from the game's own layout files (navigator, info bar, radar) — a mod's changed HUD files are used too | ✅ |
| Modern look for that same HUD: drawn icons with names, goals you can click, nothing overlaps (Options → Modern HUD; off = the original pictures) | ✅ |
| Alarming station units of a mod via groups 1–6 (also when the target click lands on a building) | ✅ |
| Casualties: doctor treats, stretcher team lifts, ambulance takes them to hospital, through the game's (or mod's) own scripts | ✅ |
| Freeplay events, start budget, clock and scores from the game's own `Specs/fp_params_endless.xml` | ✅ |
| Police: suspects walk off or run from officers; arrest, release, bring to the car, drive to the station | ✅ |
| Fire hoses on hydrants and pump vehicles, drawn on the ground; right-click a fire with a loose hose and it is connected to the nearest one first | ✅ |
| Car accidents: free the trapped driver with the shears | ✅ |
| Passers-by and traffic from the map's own spawners and routes (base game and mods) | ✅ |
| Units keep to the streets, on the right-hand lane, and drive around parked vehicles | ✅ |
| Road markings, manhole covers and other decals from the map | ✅ |
| Road blocks: fetch, set up, pick up again; traffic stops and turns around | ✅ |
| Vehicles are damaged by fire and can be repaired | ✅ |
| Officers can hold up passers-by and cars, redirect traffic and send people away | ✅ |
| Weapons: draw, holster, shoot; flash grenade; negotiating | ✅ |
| Tow truck: load wrecks and broken-down vehicles, unload them | ✅ |
| Vertex animations: turning rotors, support legs | ✅ |
| Helicopters: fly, follow, land on free ground | ✅ |
| Mission objectives and events that scripts announce | ✅ |
| Named map objects can have commands, flags and action lists, as mods use them | ✅ |
| Script audit for any mod: `OpenEmergency --mod NAME --play freeplay --spawn RTW --sim 5 --scenario audit` lists what the engine still misses | ✅ |
| Save and load: pause menu, Load game, F5 / F9 (running orders go on after loading; also in missions) | ✅ |
| Turntable ladder: get into the basket, up, turn, fight fires from above, down; through a window and back with somebody rescued | ✅ |
| Superstructures (ladders, cranes, water cannons) are drawn; people hold their equipment | ✅ |
| Entering houses: roof off, door open, walk around walls and furniture, treat and carry out victims | ✅ |
| Bridges over water | ✅ |
| Boats: fire boat, motor boat on its transporter, landing stages | ✅ |
| Locked doors, axe and chainsaw, scouting houses | ✅ |
| Helicopter rope: let the engineer down, bring people up | ✅ |
| Rescue dogs, jump pads, dragging things out of the way | ✅ |
| Crane (lift and put down wrecks and containers), bulldozer on its truck (flatten, carry) | ✅ |
| Divers, drowning people | ✅ |
| Films (MPEG-1): before the missions, on screens in the world, and the supervisor who talks to you (a mod's clips too) | ✅ |
| The training (tutorial), from the first click to the last shot | ✅ |
| Flotsam, cars that fell into the water, breaking open doors | ⏳ |
| Sound: the map's ambience, sirens (also a mod's own siren scripts), radio calls, alarm sounds; volume in Options | 🚧 only tested with made-up sound files |
| 112 Egmond's own stretcher, with its scripts and models | ✅ |
| Campaign missions: scripts, cut scenes, briefing, win and lose, results and medals | ✅ |
| Rounds in town between the missions | ✅ |
| Working traffic lights, level crossings and trains | ✅ |
| Installing mods: `.e4mod` packages and unpacked folders (Mods screen, or `oe install`) | ✅ |

Developer tools: a model viewer (Options → Model viewer) and the `oe`
command-line tool.

## Controls

| | |
|---|---|
| Move | W A S D, arrow keys, mouse at the screen edge, or middle-drag |
| Rotate | Q / E, or right-drag |
| Tilt | R / F |
| Zoom | mouse wheel |
| All orders for a target (equipment from a vehicle, …) | hold the right mouse button on it |
| Quick save / quick load | F5 / F9 |
| Fullscreen | F11 / Alt+Enter |
| Jump | click the minimap |
| Order a unit | click it in the bar at the bottom, then click on the map |
| Select | left-click a unit, or drag a box around several (Shift adds) |
| Drive there | right-click on the map |
| Blue lights on/off | B |
| Send home | Delete |
| Commands | the bar at the bottom right shows what the selection can do; click one, then click the target |
| Default command | right-click (on the map, a vehicle or a person; the game's scripts decide) |
| Crew out | U (vehicle selected) |
| Select more persons | Shift + click |
| Unit groups | 1–6 or the group buttons; Ctrl+1–6 / Ctrl+click stores the selection |
| Order vehicles | the department buttons on the left of the bar, then a vehicle, then the map (mouse wheel: more pages) |
| Game speed | pause, 1×, 2×, 4× buttons in the bar |
| Passengers | click a seat in the info bar to let that person out |
| Radar | click/drag: look there · right-click: send the selection · camera 1–3: click to go, right-click or Ctrl+click to store · filters for fires, injured, persons, vehicles |
| Fold a part of the HUD away | the arrow tab at its top |
| Jump to the last incident | Space |
| Start a callout of your own choice (free play) | C, or in the menu |
| Menu / cancel | Esc |

See [docs/formats.md](docs/formats.md) for everything we know about the file formats.

## Download

Test versions for Windows, Mac and Linux are on the
[Releases page](https://github.com/TegelBus/OpenEmergency/releases).
For Windows, `OpenEmergency-setup.exe` installs it with a shortcut; the zip works
without installing.

For the very newest version: every push to `main` builds `OpenEmergency.exe` for Windows. Open the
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
oe install path/to/mod.e4mod             # install a mod (an unpacked folder works too)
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
oe scripts --mod egmond                  # parse every script, list command objects
```

`--mod` accepts the folder name or part of it.

## Layout

```
crates/
  oe-formats/   readers for the game's file formats
  oe-vfs/       game folder + mod overlay, case-insensitive like Windows
  oe-assets/    models + textures ready for rendering (DDS decoder)
  oe-script/    lexer, parser and interpreter for EM4's .script files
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

Licensed under the [GNU GPL v3 or later](LICENSE). The network for sharper
textures is `realesr-general-x4v3` of [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN)
([BSD 3-Clause](crates/openemergency/model/LICENSE-Real-ESRGAN)).

## On a Mac

Every build has an `OpenEmergency-macos` artifact (Apple silicon and Intel). The
app is not notarised, so the first time macOS blocks it: allow it under System
Settings → Privacy & Security → Open Anyway.

You still need your own copy of the game. The Steam client does not install
Windows games on a Mac, but Valve's SteamCMD does (`brew install --cask
steamcmd`):

```
steamcmd +@sSteamCmdForcePlatformType windows +force_install_dir ~/EM4 +login YOUR_STEAM_NAME +app_update 757210 validate +quit
```

OpenEmergency looks in `~/EM4` by itself.
