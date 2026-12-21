# Emergency 4 file formats

What we know so far, worked out by looking at the files of a legally owned
copy of *EMERGENCY 4 Deluxe* (Steam) and the *112 Egmond Modification 2.1*.
Emergency 3 uses the same formats.

Status: ✅ understood and implemented · 🟡 partly understood · ❌ unknown

## Engine

The game runs on Trinigy **Vision 7.1** (`vision71.dll`, `vBase71.dll`).
Rendering uses OpenGL; `Data/Scripts/startup.script` checks for GLSL,
fragment shaders, pbuffers and VBOs.

## Folder layout

```
EMERGENCY 4 Deluxe/
  Em4.exe, ModInstaller.exe, em4.cfg
  Data/                 base game
    Maps/               *.e4m + *.eft (ground texture) + *.dds (minimap)
    Models/             *.v3o, grouped as Houses/Objects/OpenHouses/Persons/Vehicles
    Prototypes/         *.e4p, same grouping
    Scripts/            startup.script, Game/Command/*.script, Game/Mission/*.(p)script
    Specs/              *.xml (campaign, freeplay parameters, audio, animations…)
    Units/, Audio/, Textures/, UI/, Lang/, Video/, Emitters/, Fonts/, Speech/
  Mods/<mod name>/      installed mods, same layout as Data/ plus e4mod.info/.key
```

## Mods ✅

* A mod folder overrides any `Data/` file with the same path. Only one mod is
  active at a time.
* Paths in scripts and prototypes look like `mod:Prototypes/Vehicles/x.e4p`:
  the active mod first, then `Data/`.
* Paths are **case-insensitive** (Windows), and mods depend on that.
* Mods can add top-level folders that the base game does not have
  (e.g. `Objects/`, `Supervisor/` in 112 Egmond).
* `e4mod.info`: UTF-16 XML, `<e4mod><mod name="" author="" comment="" /></e4mod>`.
* `e4mod.key`: 4 bytes, purpose unknown 🟡 (`ce 16 f3 a2` for 112 Egmond).
* `.e4mod` package (made by ModInstaller): ❌ not analysed yet. It is not a zip.

Implemented in `oe-vfs`.

## Packed files ✅

Used by `.v3o` models and `.pscript` mission scripts, in the base game and in mods.
The editor calls them "locked". Not encrypted: a 20-byte header plus zlib.

| offset | type | value                                  |
|--------|------|----------------------------------------|
| 0      | u32  | magic `0x1337C0D3`                     |
| 4      | u32  | version `1`                            |
| 8      | u32  | unpacked size                          |
| 12     | u32  | `0`                                    |
| 16     | u32  | `0xECC83F2C` in every file seen        |
| 20     | …    | zlib stream                            |

`.pscript` files end with a zlib *sync flush* rather than a final block, so a
decoder must accept a stream without an end marker when the size matches.
Implemented in `oe-formats::packed`.

## Models: `.v3o` 🟡

Unpacked, a model is text exported by Vision's 3ds Max exporter (`vMax 4.7.2`).

```
[VNUM=1.43]
// <OPTIONS> exporter settings as comments
[NUMSURFACES=1] [NUMVERTICES=1183] [NUMBLENDVERTS=0] [NUMPOLYGONS=876]
[NUMBONES=0] [NUMMUSCLEANIMS=0] [NUMMUSCLEFRAMES=0]
[SKELETAL] [BLENDED] [MUSCLE] [MUSCLE_USE_NORMALS]   optional flags
SRF, name, 0, 0, 0, texture.dds, 517, …               surface / material
D, x, y, z, nx, ny, nz, u, v, ?, ?, ?, ?              vertex
P, 3, i1, i2, i3, 0, 0, 0, 0, surface, …              polygon (21 fields)
BOX, minx, miny, minz, maxx, maxy, maxz
N, cx, cy, cz, radius
CBOX, minx, miny, minz, maxx, maxy, maxz              floats
```

* Positions are integers in **1/100 units**, normals in **1/256**, UVs in **1/1024**.
* Polygon vertex indices and the surface number (field 9) are **1-based**.
* Z is up.
* Texture names may be `.dds`, `.tga`, `.png` or `.bmp` (mods use all of them).
* Doors, wheels and other parts are separate models centred on their own
  origin; their place on the vehicle comes from the `.e4p` prototype.
* Not decoded yet: `M`/`A` (muscle/morph animations, e.g. opening doors), the
  4 trailing vertex ints and most `SRF` flags. The parser keeps them so
  nothing is lost.

### Skinned models (persons) 🟡

Models with `[SKELETAL]` (and usually `[BLENDED]`) have one `K` record per bone:

```
K, name, parent, next_sibling, first_child,
   minx, miny, minz, maxx, maxy, maxz,      bone-space bounds (1/100)
   16 ints: 4x4 matrix, 16384 = 1.0          identity in every file seen
   8 ints (zero),
   n, then n pairs of (vertex index 1-based, weight; 1024 = 1.0)
```

`parent`, `next_sibling` and `first_child` are 1-based positions in the list
of `K` records (0 = none). The first bone is `anchor`.

Each `D` vertex is stored **in the space of the bone that owns it**, not in
model space. `BP` records (`NUMBLENDVERTS`) hold the second position of
vertices shared between two bones: position, normal, vertex number, bone.
Because the bind matrices are identity, the skeleton's rest pose is not in
the model; it has to come from the animation files (`.vmo`). Until those are
decoded, persons can't be drawn correctly.

Implemented in `oe-formats::v3o`; `oe obj` exports to Wavefront OBJ.

## Prototypes: `.e4p` 🟡

Binary. Starts with a length-prefixed UTF-16 string holding the prototype's
own path (`mod:Prototypes/Vehicles/Ambulance/itw_door01.e4p`). The rest
(model reference, children, lights, commands, physics) is still to be mapped.

## Maps: `.e4m` ❌

Binary, magic `EM3M` (shared with Emergency 3), followed by version-like
fields. Each map comes with a large `.eft` ground texture and a `.dds` minimap.

## Textures: `.dds`, `.png`, `.tga`, `.bmp` ✅

The base game uses DDS (DXT1, DXT3 with alpha for persons). Mods use DDS, PNG
(often 1–1.5 MB), TGA and BMP. A model names its texture (`SRF` field 5);
it lives next to the model. Names are matched case-insensitively. UV (0,0)
is the **top-left** of the image (DirectX convention).

## Textures: `.eft` 🟡

DXT/S3TC data in a custom container. Reverse engineered by the community:
[LibEFT / EFTXplorer](https://github.com/FuzzyQuils/libeft). Still to be ported.

## Scripts: `.script` / `.pscript` 🟡

Plain-text, C++-like language. Commands derive from `CommandScript`, use
static APIs like `Game::`, `Mission::`, `Audio::`, `System::` and wrapper
objects like `Person`, `Vehicle`, `GameObject`. Mission `.pscript` files are
packed and contain the source wrapped in a generated `namespace`.

Use `oe api --game <dir> [--mod <name>] --out api.md` to list every function
the scripts of the game and a mod use. That list is the to-do list for the
OpenEmergency script engine.

## Specs: `.xml` ✅

Ordinary XML.
