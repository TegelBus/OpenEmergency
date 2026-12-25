# Multiplayer: the plan

Built so far: steps 1 to 3 (see below): friends can play along. Not tried yet
between two homes. Step 4 (lobby, chat, handing over units) comes next.
Goal: 2 to 4 friends, each at home, play the
endless game (or challenge) of the base game or any mod together, over the
internet. No missions together at first, and no playing against each other.

## How it works

**The host computes, the others watch and give orders.** One player starts
the game and is the host. Only the host runs `App::simulate`, scripts and
incidents. Guests send orders and receive what the world looks like.

Computing the same on every PC (lockstep) would need less traffic, but every
number must then be equal on Windows, Mac and Linux. We use `f32` maths and
`HashMap`s all through the simulation, and incidents look at the camera, so
one small difference would let the games drift apart.

### Connection

- Library: [`iroh`](https://docs.rs/iroh) (1.7.0 when this was written; MIT or
  Apache-2.0; needs Rust 1.91). It connects two PCs directly through most home
  routers and falls back to a relay server when that fails. Nobody has to
  open ports.
- The host gets a **join code** to send to friends. Guests paste it.
- Tried in step 1 (`iroh` 1.7.0 on Rust 1.101):
  - `Endpoint::bind(presets::N0)` comes online in ~0.5 s and connects two
    processes — both directly and strictly through `*.relay.n0.iroh.link` over
    the internet — in ~0.2 s, for reliable streams as well as QUIC datagrams.
  - A standalone `iroh` binary is ~12 MB stripped (~16 MB unstripped).
  - `n0.computer`'s public relays are free for development, prototyping and
    hobby projects (no uptime guarantee, and they track the latest stable
    `iroh` release; self-hosting `iroh-relay` remains possible later).
  - The join code only needs the 32-byte `EndpointId` (64 hex or 52 base32
    characters), because `presets::N0` publishes relay and direct addresses
    through DNS discovery.
- Players connected directly can see each other's IP address. Say so in the
  menu, before the code is shown.
- One background thread does the network; it talks to the game over
  channels, so a slow connection never blocks a frame.

### Messages

| From | Message | When |
|---|---|---|
| guest | `Hello`: game version, protocol version, name, active mod, fingerprint of the game and mod files | on joining |
| host | `Welcome`: player number, snapshot | after the check |
| host | `Moves`: position, heading, speed, animation of what moved | about 10 per second, may get lost |
| host | `Changes`: everything else that is new, different or gone | in order, never lost |
| guest | `Order`: units, command or right-click, target, door, place | on a click |
| guest | `Call`: alarm or buy a unit, send it home | on a click |
| both | `Chat`, `Ping`, `Bye` | |

- **The snapshot is a save game.** `save.rs` already writes the whole running
  game. A busy Egmond save is 1.44 MB of JSON and 94 KB after gzip: small
  enough to send on joining and again whenever a guest has lost track.
- Guests draw about 150 ms behind the host and slide between two `Moves`.
- Measured traffic in step 2: ~40 KB/s per guest on Egmond (127 vehicles and
  ~655–750 people, running at 4× game speed and including the initial
  compressed save), well below 100 KB/s.

### Who owns what

- Each vehicle and person gets `player: u8` (0 = host). The scripts know this:
  `GetPlayerMP`, `SetPlayerMP` and `Game::IsMultiplayer` exist in
  `script_host.rs` as stubs. Mods use them already when they swap a
  person or a vehicle for another (Egmond: `ChangeClothes`, `wlfunload`).
- You give orders to your own units only; a unit can be handed over.
- Units that stand on the map from the start (all of Egmond's) belong to
  nobody. Whoever gives one orders has it, and so does whoever alarms it. It
  is free again when it stood still for two minutes without being selected,
  or when its player leaves. Somebody at an alarm desk is for all.
- The original's settings for more players (`fp_params_endless_mp.xml`,
  `freeplaybase_mp.xml`, …) are not used. Mods often change only the normal
  ones: Egmond has the original's `_mp` files, with an incident every 20
  seconds and little money. Everybody plays with the settings of the host.
- Money and score are shared at first.

### Rules for safety

- The host trusts nothing: every order is checked (does this player own the
  unit, does the unit know the command, does the target exist) and goes
  through the same `check_possible`/`check_target` as a click.
- Every message has a largest size and every player a largest number of
  orders per second. A broken message ends that connection, not the game.
- **Game and mod files are never sent.** Everybody needs their own copy. If
  the fingerprints differ, the guest is told what differs.

## What has to change in the code

1. **Orders apart from clicks.** `run_command` and `default_command` in
   `app.rs` act on `self.selected`, `self.group` and `self.selected_persons`,
   and `clicked_door` reads the mouse. Make an `Order { player, units, what,
   target, child, at }` and one `carry_out(order)`. Clicks, `play.rs` and the
   network all go through it. The same for alarming, buying and sending home
   (`order_unit`, the unit menu).
2. **Selection per player.** The simulation changes the selection (somebody
   gets in: deselected), and scripts call `Select()`. Keep it in a
   `Player { units selected, camera, name }`.
3. **The camera out of the simulation.** `incidents.rs`, `rarities.rs`,
   `street.rs`, `crossings.rs`, `houses.rs`, `fires.update_map_effects` and
   script calls use `self.camera` to pick places or decide what is in view.
   They have to look at the cameras of all players.
4. **Sounds, hints, speech and films as events**, so that guests get them too.
   Some belong to one player ("this unit cannot do that").
5. **A guest does not simulate.** It only moves what it was told about, and
   runs what is just for the eyes: smoke, water, weather, lights.
6. **Pause and speed** belong to the host. Loading a save sends a snapshot.

## Steps

Each step works on its own and can be released. Single player must
stay the same: run the full mission and alarm checks after each step.

1. **Orders and players** (points 1 to 3), no network yet. Test: `play.rs`
   gives orders as player 1 and player 2 in one game.
   *Done:* `players.rs`. Every unit order is an `Order` (`carry_out`) and
   every base or vehicle-panel action is a `Call` (`answer_call`: buying,
   selling, sending units with their crew, sending home, getting out, blue
   lights and stopping). `as_player` gives each player their own selection,
   unit groups, crew choices, camera, notes, help windows and supervisor
   comments; ordered vehicles and their crews (including rescue dogs) belong
   to the player who called them (`MissionState::owners`). `iroh` 1.7 was
   tested end-to-end over both direct UDP and the public internet relay.
2. **Watching along.** Join code, `Hello`, snapshot, `Moves`, `Changes`. A guest
   sees the host's city live. Test: two games on one PC, compare the
   positions of all units after five minutes, also with delay and lost
   packets added on purpose.
   *Done:* `net.rs` and `save.rs`. The Multiplayer screen (with IP privacy
   notice) and the pause menu show a 52-character base32 join code; `Hello`
   checks version, active mod and per-folder file fingerprints; `Welcome`
   sends a gzipped `Save`; `Moves` streams 10 Hz chunked QUIC datagrams into a
   150 ms guest interpolation buffer; `Changes` streams 5 Hz gzipped diffs for
   everything new, changed or gone. Tested with two Egmond games for 5 minutes
   at 80 ms lag and 15% packet loss: all 127 vehicles and 655 persons matched
   to 0.0 cm at ~40 KB/s.
3. **Playing along.** Guests give orders and alarm units; ownership. *First
   version to play with friends.*
   *Done:* a guest's `carry_out` and `answer_call` send an `Ask` to the host,
   which checks it (`guest_asks`: size, rate, is it a unit of ours, whose is
   it) and does it as that player. `News` brings back what is only for them:
   notes, speech, help, and what scripts selected. Tested with two Egmond
   games (alarm a fire engine, crew out, connect a hose, put out the fire)
   and in the base game (buy, send, crew out, send home).
4. **Finishing.** Lobby with names and colours, chat, whose unit is whose on
   the map and in the panel, coming back after a lost connection, handing
   over units, saving and going on another day.
5. **Later, if wanted.** Missions together, another player becomes host when
   the host leaves.

Step 1 is the largest: it touches the code all the rest rests on. Do it in
small commits, one point at a time.

## Known difficulties

- The host's PC does all the work, so the fastest PC should be host.
- If the host leaves, the game ends for all (until step 5); the save stays
  with the host.
- Testing on one Mac with 8 GB: two games at once is the most it can take.
  Three or four players need real friends.
