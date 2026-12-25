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
* `e4mod.key`: 4 bytes, purpose unknown 🟡. The one in a package (`1d ed 6b be`
  for 112 Egmond) is another than after installing with the original
  ModInstaller (`ce 16 f3 a2`); OpenEmergency does not use it.

### `.e4mod` packages ✅

One file with a whole mod, read by `oe-formats/src/e4mod.rs`. All numbers are
little-endian. A *text* is a u32 length (closing zero included) and
Windows-1252 bytes.

| what | value |
|------|-------|
| magic | `45 34 4D 50 00 01 01 00 00` (`E4MP`, …) |
| text | name of the mod and of its folder in `Mods/` |
| folder | the list of contents, see below |
| u32 | `0` |
| data | the packed files |

A folder is: u32 count and the names of its folders; u32 count and for each
file a text name, u32 offset in the package, u32 unpacked size; then for every
folder its name once more and its own list.

A file is a row of blocks: u32 packed size, u32 unpacked size (at most 65535),
zlib stream. Empty files have none.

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
SRF, name, 0, 0, 0, texture.dds, 517, a, …            surface / material (a = 2: alpha makes holes, 0: solid)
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

### Skinned models (persons) ✅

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

Each `D` vertex is stored **in the space of the bone that moves it**, not in
model space. A vertex moved by two bones has a second copy in a `BP` record:
`BP, x, y, z, nx, ny, nz, vertex (1-based), bone (1-based)` — its position
and normal in the space of that second bone. To draw a pose, compute every
bone's world matrix (parent × local, the local matrices come from a `.vmo`)
and add up `weight × (bone world matrix × position in that bone's space)`.
The rest pose is the `BindPose` animation of the model's own `.vmo`.

Persons face +X (like vehicles) with +Y to their left; they are about 110
units tall.

## Animations: `.vmo` ✅

Every skinned model has a `.vmo` next to it with at least `BindPose`. Most
persons share `Models/Persons/adult_anim.vmo` (187 animations: `walk`,
`run`, `idle`, `kneeldown`, `usehose`, `treatinjured1`, `carenter`, …);
animals and special models (e.g. the paramedic team with the stretcher,
42 bones) have their own.

```
"VMOTC", u8 1, u16 animation count, u32 total frames, u32 bone count
per animation:
    name (null-terminated), 17 bytes (zero)
    u16 frames, u16 bones
    frames × 6 i32: bounding box of the pose
    frames × u32:   how long each key frame lasts (ms)
    frames × 24 bytes (zero)
    per bone: name (null-terminated), frames × 16 f32
              (row-major 4x4, relative to the parent bone)
```

Implemented in `oe-formats::vmo`, posed and skinned in `oe-assets::person`;
`oe person --anim walk --time 300 --obj walk.obj` exports a pose.

## Prototypes: `.e4p` ✅

A tree of named nodes with typed attributes (implemented in `oe-formats::e4p`):

```
file  := wstr own_path, u32 version (1), node
node  := u32 kind (1), wstr name, u32 n_children, node*, u32 n_attrs, attr*
attr  := wstr name, u32 type, value       1 = i32, 2 = f32, 4 = wstr
wstr  := u32 length, UTF-16LE (no terminator)
```

The root node is `Prototype`; its attributes include `Name`, `ModelName`
(`mod:Models/...v3o`), burned model names, `NumPassengers`, `Material`, …
Child nodes include `Children`, `Wheels` and `Doors` (each with `Child` nodes:
`Filename`, `PosX/Y/Z`, `Rotation` as 9 numbers in a string), `lights` (type,
colour, flash frequency, offset, corona texture), `commands`, `animations`,
`PhysicsObject`.

## Maps: `.e4m` 🟡

Implemented in `oe-formats::e4m`; `oe map <file>` prints a summary.

```
"EM3M"  u32 0x103  u32 sub_version (291; 292 adds one u8 here)
u32 ?   u32 width (513)   u32 height (513)
u16 heights[width*height]       row 0 = north (+Y)
astr ground texture             e.g. "mod:Maps/freeplay.eft"   (astr = u32 len + bytes)
u8
2 x polygon (outer border, inner camera border)
u32 object_count   u32 table_count   table_count x wstr0 (prototype paths)
object records …
```

* **Height map**: covers x, y in **[-16384, 16384] cm**, 64 cm per cell;
  `z = h * 0.06 - 1981.1875` (verified on several maps to within ~1 cm,
  mission 17 still differs).
* **Polygon**: `u32 0x102, u32 n, n x (f32 x, y, z), u32 flags, f32 bbox[6]`.
* **Objects**: each record contains `wstr0 prototype`, 4 bytes, `f32 x, y, z`,
  9 x f32 row-major rotation. The record layout around it varies per object
  type and isn't decoded yet; the loader finds objects by this pattern and
  the count matches `object_count` on every map tested. Behind the flags of a
  vehicle stand twice `f32 5000`, `u8 0, u8 1` and a `wstr0` with the name of
  the route it drives along (empty for parked ones).
  Six bytes behind that name stands another `wstr0`: the name of the person who
  is stuck in the vehicle (mostly empty).
* **Areas** (virtual objects): `…, f32 height, astr class, u8 0, polygon`.
  Classes include `Deep Water`, `Shallow Water`, `Road`, `Rails`,
  `Barricade`, `Freely accessible`, `No vehicles`, `CameraFloor`, … For
  water the polygon is the bed and `height` the depth, so the surface is at
  `z + height`.
* **Routes and streets**: `u32 kind, u32 0x102, u32 n, n x (f32 x, y, z)`.
  Kind `0x105` is a named route (`traffic_car02`, `Voet01`, `train1`; the name
  block stands in front, as for objects). Kind `0x101` is the middle of a
  street; after the points come a u32, the bounding box and `n - 1` lane
  widths (f32).
* **Spawners**: `f32 interval, f32 variation, u8 1, u8 has_path, wstr0 route,
  6 bytes, f32 x, y, z, f32 radius, u32 count, count x (wstr0 prototype,
  f32 weight)`.
* **Sound zones**: stored like streets (kind `0x101`, first byte after the
  points is 1), with a `wstr0` file name (`Audio/Ambient`) where streets have
  their widths.
* **Decals**: `wstr0 texture, f32 angle, f32 width, height, f32 x, y, z,
  u32 vertices, u32 indices, u32 triangles`, the vertices (`f32 x, y, z, u, v,
  nx, ny, nz`, already turned, relative to the position) and u16 indices.
* Coordinates are centimetres, Z up.

## Map ground textures: `.eft` ✅

```
u32 0   u32 0x101   u32 tiles_x   u32 tiles_y
u32 table[16 * 16]      data tile per cell of the global 16x16 grid (row 0 = north)
tiles of 512 x 512 px, DXT1, row-major
```

The global grid has the same extent as the height map, so each cell is
2048 x 2048 cm. Smaller maps repeat in the table. Implemented in
`oe-formats::eft`.

## Textures: `.dds`, `.png`, `.tga`, `.bmp` ✅

The base game uses DDS (DXT1, DXT3 with alpha for persons). Mods use DDS, PNG
(often 1–1.5 MB), TGA and BMP. A model names its texture (`SRF` field 5);
it lives next to the model. Names are matched case-insensitively. UV (0,0)
is the **top-left** of the image (DirectX convention).

## Model textures: `.eft` 🟡

Model textures can also be `.eft` (a different layout from map ground
textures). Reverse engineered by the community:
[LibEFT / EFTXplorer](https://github.com/FuzzyQuils/libeft). Not ported yet.

## Scripts: `.script` / `.pscript` 🟡

Plain-text, C++-like language. Commands derive from `CommandScript`, use
static APIs like `Game::`, `Mission::`, `Audio::`, `System::` and wrapper
objects like `Person`, `Vehicle`, `GameObject`. Mission `.pscript` files are
packed and contain the source wrapped in a generated `namespace`.

Use `oe api --game <dir> [--mod <name>] --out api.md` to list every function
the scripts of the game and a mod use. That list is the to-do list for the
OpenEmergency script engine.

### What the engine does (`crates/oe-script`)

- The dialect is C++ without templates: `object Name : CommandScript { … }`,
  structs, enums, `const char X[] = "…"`, switch with fall-through, C casts.
  The original compiler accepts some sloppy code (`< =` with a space, a
  constructor with a different name than its object, local function
  declarations); we accept it too. `oe scripts` parses all 88 base scripts and
  116 of 117 scripts of 112 Egmond (the one failure has a real typo in it).
- Command objects: the constructor calls `SetIcon`, `SetValidTargets`,
  `SetRestrictions`, `SetPriority`, …; we record those calls as settings.
  `CheckPossible(Caller)` decides whether the icon shows, `CheckTarget(Caller,
  Target, childID)` whether a target is valid, and `PushActions(Caller,
  Target, childID)` queues the unit's actions.
- A mod's command with the same object name replaces the base game's.
- Actions (`PushActionMove`, `PushActionLeaveCar`, `PushActionEnterCar`,
  `PushActionTurnTo`, `PushActionWait`, `PushActionReturnToBase`,
  `PushActionExecuteCommand`, …) take `ACTION_NEWLIST` (0), `ACTION_APPEND`
  (1) or `ACTION_INSERT` (2) and are carried out by the engine, not by script.
- The right-click command is the highest `SetPriority` command whose
  `CheckTarget` accepts what was clicked; the floor is target id 0.
- Constants: `VT_*` values are the `TaskType` of the matching base prototype
  (rtw 24, nef 21, stw 17, tlf 8, …), so they always match the user's files.
  Unknown flag families (`RESTRICT_*`, `EQUIP_*`, …) get their own bits.
- A game function we don't have yet logs one line ("… is not supported yet")
  and returns a harmless default (false, 0, an invalid object).

## Map object names and commands ✅

Each object record in an `.e4m` starts with its editor name: `u32 len`,
UTF-16 name, `u16 0`, a bounding box (6 floats), a few bytes, a UTF-16 group
string (e.g. `TEC`), then the prototype path, 4 bytes and the 12-float
transform. Shortly after the transform comes the idle animation name
(`u32 len`, ASCII, 0) and the object's own command list: `u32 count`, then
`count` × (`u32 len`, ASCII name, 0). These replace the prototype's commands:
112 Egmond's dispatch persons ("alarm", "alarm2", …) carry the alarm
commands this way. Virtual objects (named areas such as "park") have the same
name block in front of their class string.

Vehicles placed on the map with a name, and all persons, are actors: the
game and its scripts move them (Egmond's fire stations hold vehicles named
"tas", "ovd", … that the alarm scripts send out).

## Light and weather ✅

Near the end of an `.e4m`, without a header: five floats 0..1 (rain, fog,
storm, snow, lightning), the fog colour as three bytes RGB, and the light
picture as `u32 len`, ASCII, 0 (`Textures/Timegradients/….tga`).

Such a picture is 64x128: from top to bottom one day, midnight to midnight;
from left (shade) to right (full sun) how much light a surface gets. A clear
noon is about 68 to 179.

The editor also has a time of day for each map; where it is stored is not
known yet. Free play uses `starttime` of `fp_params_*.xml`, missions the
`StartTime` in `campaign_params.xml` (of the free play before them), or noon.
`TimeSpeedFactor` 1 is a minute per second here, which is a guess;
`Game::SetTimeSpeed` counts in times real time, as the scripts' comments show.

## Fire ✅

- `Specs/materials.xml` (UTF-16): `<material name combustion maxtemp burntime
  chargetime cooling heatres force forceradius explode>`.
- Houses and objects list `[FireChild]` nodes under `[Children]` (also in
  child prototypes): `PosX/Y/Z`, `InnerRadius`, `OuterRadius`, `Material`,
  and `[SmallFire]` / `[LargeFire]` children with an `Effect` name, a
  position and `RotX` (a turn around the vertical axis, so flames face out
  of the wall). A vehicle without fire children burns as a whole
  (`carburns01`), with the root's `Material`.
- Our model of it: a point takes in heat from burning points within their
  `OuterRadius` (scaled by `force`, three times faster inside one object) and
  catches fire at `combustion`. It reaches full strength over `chargetime`
  and is burned out after `burntime` (materials with `explode` go up after a
  while and set the surroundings alight). Water lowers the fire by
  `energy / cooling` per second; `energy` is what the scripts pass to
  `PushActionExtinguish` (extinguisher 12.5, hose 20, TLF 25, …).

## Effects: `Emitters/*.xml` ✅

UTF-16 XML: `<effect>` with `<layer>`s. Per layer: `birthrate` (per second),
`maxparticles`, `radius` and `center` (spawn box), `speed start end
variation` (absolute), `direction x y z vx vy vz` (vx… = random spread),
`gravity`, `rotation`, `size start end`, `lifetime time variation`,
`blending mode` (0 added, 1 blended), `TexName`, `delay`, and curves over the
particle's life: `colorRed/Green/Blue/Alpha`, `newsize`, `newspeed`
(`numValues`, `scale`, `v0`…).

## Units: `Units/Vehicles/<department>/<NNNname>/` ✅

Every unit the player can order has a folder under `Units/Vehicles`, one
folder per department (`Ambulance`, `Fire Department`, `Police`, `TEC`;
mods can add their own). The number in front of the folder name sorts the
order menu. Each folder holds:

* `unit.xml` (UTF-16): `<unit id="...">` with a `<campaign>` and a
  `<freeplay>` block. Both name the `prototype` (`.e4p`) and give `price`,
  `speed`, `space`, `loadspace`, `count` and the crew (`personnel`).
* `big.dds` (128x128 DXT3), `icon_*.dds` (32x64) and `browser_*.dds`:
  menu pictures (`on`, `ov` = hover, `cl` = clicked, `dis` = disabled).

`Units/Personnel/<department>/<NNNname>/unit.xml` defines the crew types
(`FIREFIGHTER`, `DOCTOR`, `PARAMEDICS`, …) with `<prototypes>` per upgrade
level, `price` and `space`. A vehicle's `<personnel>` lists the crew types
it can carry, `<defaultcount>` how many come with it. Portraits:
`portr_<variant>_on.dds` (64x32).

Vehicles are modelled facing +X; the steering wheels are the ones whose
`Child` has `VehicleWheel Steering`. Lights in prototypes (`lights/light`):
`offset "x, y, z"`, `color` (ARGB int), `flashfreq` (flashes/s),
`flashoffs` (phase), `coronasize`, `lighttype`: 1 = rear/brake light,
2 = blue light, 3 = headlight, 8/9 = indicators (left/right). Mods put
light bars on vehicles as `Children` prototypes with their own lights.
`lightvis` says when a light is on: 0 always, 1 at night, 2 on some nights
(windows). With `radiate` the picture `lightmap` (`Textures/Lightmaps`) is
thrown on what is below, stretched between the four `[points]`; the first two
are the side of the lamp. `[polydata]` with `polygon = 1` holds
`[litpolygon]`s: faces that light up in `litpolycolor`.

Note: the `Rotation` of a `Child` in a prototype is stored transposed
compared to the rotation of an object in a map (`.e4m`). With the wrong
one, side doors stand wide open.

## Specs: `.xml` ✅

Ordinary XML.

## Vertex animation in `.v3o` (`M` and `A`)

`M, fly12, 67` starts frame 12 of animation `fly`, 67 ms long. The `A, vertex,
x, y, z, nx, ny, nz` lines after it move vertices: the vertex counts from 1, the
offset is from where the model has the vertex (not from the previous frame), in
1/100 cm, and the normal is in 1/256. Vertices without a line stay in place.
Helicopters have `start`, `fly`, `stop` and `still`; vehicles with support legs
have `…support_out` and `…support_in`.

## Houses that can be entered (`Prototypes/OpenHouses`)

The prototype's own model is the floor. `[Children]` is the furniture,
`[Walls]` and `[Ceiling]` hold more `[Child]` parts; the ceiling is what
disappears when somebody is inside. A `[Child]` in `[Doors]` has a `[Door]`
with `AxisX/Y/Z`, `OpenAngle` in degrees and `Entrance` = 1 for the way in.
When that door is high above the street it is a window for the ladder.
The files hold no map of the rooms: OpenEmergency works out where one can
walk by cutting the wall and furniture models at knee and chest height.

## Superstructures in `.e4p`

`[Superstructures]` holds moving equipment, with names the engine knows:
`base`, `l1` … `l4`, `basket` and `cannon` for a turntable ladder, `cannon` for
a water cannon.

## Water, boats and divers

- `Specs/terrain.xml` (UTF-16) says for every terrain class which movers may be
  there: `<terrain name="Deep Water"> <boat value="1.0"/> … </terrain>`. Movers
  are car, truck, offroad, track, boat, ship, diver, airplane, civilian, squad,
  squadcar, helilanding, animal, virtualfloor and traffic. Boats may be in
  `Shallow Water`, `Deep Water` and `Diver`, ships in the last two, divers in
  the water only in `Diver`.
- `TerrainClass` of a vehicle prototype: 0 car, 1 truck, 2 offroad, 3 track,
  4 rails, 5 boat, 6 ship, 8 airplane, 9 civilian, 10 squad.
- Landing stages are map objects whose prototype has bit 14 (16384) in `Flags`.
  Scripts get them by number (`FindLandingStage`, `IsInLandingStage`) together
  with a place: in the water when the last argument is positive, on land when
  it is negative. The first argument asks for one a transporter can reach.
- The boat on a transporter is made of its superstructures called `FMB…`; they
  disappear while the boat is in the water.
- `<hidden value="1"/>` in a `unit.xml`: the unit is not in the menu, something
  else brings it (the motor boat).
- Some things that are no persons have bones too (the fire boat, for its radar).
  Their `.vmo` has no `BindPose`; the first animation starts at rest.

## Object `Flags` ✅

Bits of `Flags` in object, vehicle and house prototypes; the script constants
`OF_…` have the same values (all of them: `crates/openemergency/src/constants.rs`).

| Bit | Flag | Bit | Flag |
|---|---|---|---|
| 0 | person enclosed | 11 | recoverable |
| 1 | locked | 12 | flotsam |
| 2 | usable | 13 | hidden |
| 3 | bulldozable | 15 | carryable by bulldozer |
| 4 | transportable | 16 | has fire extinguisher |
| 5 | pullable | 17 | has shears |
| 6 | accessible | 18 | has chainsaw |
| 7 | coolable | 19 | has hose |
| 8 | shootable | 20 | has jump pad |
| 9 | cutable | 21 | has road block |
| 10 | usable with megaphone | 22, 23 | has flash grenade, fire axe |

A map keeps the flags of every object of its own, so that the editor can lock
one villa. They follow the transform: `u32, f32, u32 n, n × u32 child ids,
u32`, the idle animation (`u32 len`, ASCII, `0`), the commands (`u32 count`,
strings like that), `i32 -1, u32 0, u32 1, u32 n, n × u32 child ids, u8`,
`u32 flags`.

Doors in `[Doors]` have an `ID` for scripts and an `ActionType`: 1 to 3 on
vehicles, 16 to 18 in houses, where 17 is a locked door.

## Crane and bulldozer

The crane is made of superstructures: a base that turns, an `arm`, telescopic
parts `arm2`, `arm3`… and a hook. The support legs are vertex animations whose
names start with `support` and end in `_out` and `_in`.

The bulldozer (`VT_THW_FGRR_RL`) comes on a truck (`VT_THW_FGRR_TRL`) whose
model shows it as part `rl`; the prototype is a hidden unit. Its bucket has the
animations `laydown`, `pickup` and `bulldoze`.
