<div align="center">

# TuRTS

**A mod-first real-time strategy engine in Rust and Bevy, for the browser first.**

[![CI](https://github.com/26medias/TuRTS/actions/workflows/ci.yml/badge.svg)](https://github.com/26medias/TuRTS/actions/workflows/ci.yml)
![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange)
![Rust](https://img.shields.io/badge/rust-1.99-b7410e?logo=rust)
![Bevy 0.20](https://img.shields.io/badge/bevy-0.20-232326)
![Engine API 0.2.39](https://img.shields.io/badge/engine%20API-0.2.39-4b8bbe)
![Targets](https://img.shields.io/badge/targets-WebGPU%20%7C%20Linux-6a5acd)

![TuRTS cover](docs/assets/turts-cover.png)

[Screenshots](#screenshots) · [The game](#the-release-game-humans-against-machines) · [Progress](#progress) · [Quick start](#quick-start) · [Make a game](#make-your-own-game) · [Architecture](#architecture) · [Docs](#documentation)

</div>

**Play it now in the browser: <https://turts.leap-forward.ca>** (Chrome or Edge with WebGPU; a small test server, at most three matches at one time).

## What is TuRTS?

TuRTS is an RTS engine where **the game is a mod**. A game is a package of data files (units, orders, maps, HUD,
bots) and an optional server script. The engine has no built-in game rules: the official game uses only the public
mod API, the same API that every modder gets.

- **Authoritative server.** A headless Rust server runs the whole simulation at fixed ticks. Clients send orders and show
  what they are permitted to see. The same server runs a public match, a computer opponent or a solo game.
- **Browser first.** The main client is WebAssembly with WebGPU. A native Linux client also exists.
- **Moddable without engine code.** RON data files, a packer (`turts-pack`) that names the file and the field of each
  problem, and server scripts in [Rune](https://rune-rs.github.io/).
- **A real RTS feature set.** Gathering, production queues, construction, supply, research, a damage system with
  armour classes, fog of war, computer opponents, editable terrain and underground utilities.
- **Factory logistics in an RTS.** Drills, belts, arms (inserters) and machines that the player lays out, as in
  Factorio: a production chain that the enemy can raid.

## Screenshots

These are captures from the browser client (Humans against Machines, development builds of 2026-11-29 and 2026-11-30).

| | |
| --- | --- |
| ![Humans attack a Machine base](docs/assets/readme/battle-machine-base.jpg) | ![A humanoid robot fires next to the Machine assembler](docs/assets/readme/machine-base-robot.jpg) |
| *A Human battle tank attacks the Machine base.* | *Machine units defend the base next to the Assembler.* |
| ![Rifle infantry against a humanoid robot](docs/assets/readme/rifle-vs-humanoid.jpg) | ![MASER trooper against a robot dog](docs/assets/readme/maser-vs-dog.jpg) |
| *Rifle infantry against a humanoid robot: weapons in the hands, shots and health bars.* | *A MASER trooper against a robot dog (MASER trooper: model only, not playable yet).* |
| ![Selection panel with a portrait](docs/assets/readme/selection-panel.jpg) | ![Result screen](docs/assets/readme/result-screen.jpg) |
| *The selection panel with a portrait and health.* | *The result screen with the statistics of the match.* |

## The release game: Humans against Machines

`mods/hvm` (working title) is the game of release 1. Two factions fight for metals in a wasteland: the last human
army and the machines that replaced it. Each faction has its own economy, buildings and units, and its own 3D models
with animations, weapons in the hands, turrets that turn, build sites and wrecks. You pick a faction in the lobby and
play against the computer or against a friend. The design is in
[the design document](docs/superpowers/specs/2026-11-29-humans-against-machines-design.md); the rules are in
[the package guide](mods/hvm/README.md).

### Humans

They gather with supply trucks and need farms for food. EMP sappers stun machines and vehicles.

| | Unit | Role | Metals | Health | Weapon |
| --- | --- | --- | --- | --- | --- |
| <img src="docs/assets/readme/units/rifle_infantry.png" width="64" alt=""> | **Rifle infantry** | Basic infantry | 50 | 100 | 12 bullet, range 12 |
| <img src="docs/assets/readme/units/emp_sapper.png" width="64" alt=""> | **EMP sapper** | Anti-machine infantry: stuns frames and vehicles, turns off turrets | 80 | 90 | 32 emp, range 10 |
| <img src="docs/assets/readme/units/supply_truck.png" width="64" alt=""> | **Supply truck** | Gatherer (metal ore) | 50 | 150 | — |
| <img src="docs/assets/readme/units/battle_tank.png" width="64" alt=""> | **Battle tank** | Heavy armour | 250 | 480 | 50 shell, range 16 |
| <img src="docs/assets/readme/units/field_hq.png" width="64" alt=""> | **Field headquarters** | Command centre: trains trucks, builds the base | start | 5000 | — |
| <img src="docs/assets/readme/units/barracks.png" width="64" alt=""> | **Barracks** | Trains infantry | 150 | 900 | — |
| <img src="docs/assets/readme/units/vehicle_workshop.png" width="64" alt=""> | **Vehicle workshop** | Builds tanks | 200 | 1100 | — |
| <img src="docs/assets/readme/units/farm.png" width="64" alt=""> | **Farm** | Gives food (the Human supply) | 75 | 400 | — |
| <img src="docs/assets/readme/units/gun_turret.png" width="64" alt=""> | **Gun turret** | Base defence | 120 | 700 | 15 bullet, range 18 |

### Machines

They gather with haulers and need compute. Pylons extend the build area and give a field that makes nearby machines
stronger and repairs them.

| | Unit | Role | Metals | Health | Weapon |
| --- | --- | --- | --- | --- | --- |
| <img src="docs/assets/readme/units/humanoid_robot.png" width="64" alt=""> | **Humanoid robot** | Basic frame | 40 | 150 | 9 bullet, range 12 |
| <img src="docs/assets/readme/units/robot_dog.png" width="64" alt=""> | **Robot dog** | Fast melee hunter | 40 | 75 | 6 bite, range 0.6 |
| <img src="docs/assets/readme/units/hauler.png" width="64" alt=""> | **Hauler** | Gatherer (metal ore) | 55 | 170 | — |
| <img src="docs/assets/readme/units/sentient_tank.png" width="64" alt=""> | **Sentient tank** | Heavy armour | 230 | 520 | 42 beam, range 16 |
| <img src="docs/assets/readme/units/compute_core.png" width="64" alt=""> | **Compute core** | Command centre: trains haulers, builds the base | start | 5000 | — |
| <img src="docs/assets/readme/units/assembler.png" width="64" alt=""> | **Assembler** | Builds frames, dogs and tanks | 150 | 1000 | — |
| <img src="docs/assets/readme/units/pylon.png" width="64" alt=""> | **Pylon** | Build area and field | 30 | 200 | — |
| <img src="docs/assets/readme/units/power_plant.png" width="64" alt=""> | **Power plant** | Gives energy | 100 | 600 | — |
| <img src="docs/assets/readme/units/beam_turret.png" width="64" alt=""> | **Beam turret** | Base defence (needs energy) | 130 | 650 | 18 beam, range 18 |

Weapon values are damage per shot and range in metres. The values come from `mods/hvm/units` on `release/v1`
(2026-11-30) and change with balance work.

### Coming next (models done, rules not written yet)

<img src="docs/assets/readme/units/maser_trooper.png" width="72" alt="maser trooper" title="maser trooper"> <img src="docs/assets/readme/units/surveyor.png" width="72" alt="surveyor" title="surveyor"> <img src="docs/assets/readme/units/engineer_truck.png" width="72" alt="engineer truck" title="engineer truck"> <img src="docs/assets/readme/units/laser_air_defence.png" width="72" alt="laser air defence" title="laser air defence"> <img src="docs/assets/readme/units/fuel_refinery.png" width="72" alt="fuel refinery" title="fuel refinery"> <img src="docs/assets/readme/units/reactor.png" width="72" alt="reactor" title="reactor"> <img src="docs/assets/readme/units/salvage_lab.png" width="72" alt="salvage lab" title="salvage lab"><br>
<img src="docs/assets/readme/units/scan_drone.png" width="72" alt="scan drone" title="scan drone"> <img src="docs/assets/readme/units/attack_drone.png" width="72" alt="attack drone" title="attack drone"> <img src="docs/assets/readme/units/constructor.png" width="72" alt="constructor" title="constructor"> <img src="docs/assets/readme/units/hacker.png" width="72" alt="hacker" title="hacker"> <img src="docs/assets/readme/units/lithium_extractor.png" width="72" alt="lithium extractor" title="lithium extractor"> <img src="docs/assets/readme/units/research_node.png" width="72" alt="research node" title="research node">

MASER trooper, surveyor, engineer truck, laser air defence, fuel refinery, reactor, salvage lab; scan drone, attack
drone, constructor, hacker, lithium extractor, research node. Drones that fly, research, and the Hacker come in the
next stage of the game.

In that stage the Machines also get a **lithium chain**: Haulers bring e-waste to a Scrap depot, arms and belts that the
player lays carry it to a Lithium recycler, and arms move the lithium cells to the Assembler. Sentient tanks, drones and
the Hacker need cells. The Humans keep a classic economy and win by cutting the chain.

## Progress

The aim is **release 1**: one browser game at a public URL, moddable, and ready for a later Steam release
([decision of 2026-11-28](vault/Decisions/2026-11-28%20Finish%20line%20-%20one%20browser%20game%2C%20moddable%2C%20Steam%20later.md)).
The full specification is the larger target: [RTS-Engine-Project-Specifications.md](RTS-Engine-Project-Specifications.md).

| | Part | State |
| --- | --- | --- |
| ✅ | Authoritative server, fixed ticks, wire protocol 17 | Built |
| ✅ | Browser client (WebAssembly, WebGPU) and native client | Built |
| ✅ | Packages, packer, lockfiles, modding guide, template game | Built |
| ✅ | Server scripts (Rune 0.14.2) with budgets and fault rules | Built |
| ✅ | Economy: gathering, production, construction, supply, repair | Built |
| ✅ | Combat: damage types, armour, bonuses, stun, research effects | Built |
| ✅ | Industry: drills, belts, arms (inserters), machines; belts and arms that the player lays | Built (API 0.2.28); model-less demos `mods/forge` and `mods/showcase_industry` |
| ✅ | Fog of war, minimap, HUD, control groups, alerts, sound | Built |
| ✅ | Computer opponents (public bot profiles) | Built |
| ✅ | 3D models: animation clips, sockets, turrets, build sites, wrecks | Built |
| ✅ | Lobby with faction choice, match host, desktop solo folder | Built |
| ✅ | Match audit: every tick checked against the rules | Built |
| ✅ | Humans against Machines: 2 factions, 18 playable units and buildings | Playable; the CEO played it and signed off the Stage A demo on 2026-11-30 ("what is there works, no notes"); balance work goes on |
| ✅ | Placement help: rally on a building site, ghost of a queued building, build-zone overlay with the reason at the pointer | Built |
| ✅ | Gatherer movement at the drop-off: own gatherers pass each other and take their own place (API 0.2.35) | Built |
| ✅ | Stalemate draw: a match with no damage for a time can end as a draw; a computer army never waits for ever (API 0.2.36) | Built |
| ✅ | Ground look: blended ground layers and decoration (API 0.2.34) | Built; first pass (flat map, generated textures) |
| ✅ | Relief on the game map: plateaus, ramps, cliff faces with their own rock, vehicles that tilt on a slope (API 0.2.37, 0.2.38) | Built; tick p99 1.9 to 3.0 ms in a fight on relief |
| ✅ | Units go round buildings and standing units; a move that cannot get nearer ends with a reason | Built; figures in `docs/measurements/path2.md` |
| ⬜ | Machine lithium chain: haulers bring e-waste to a depot; arms and belts carry it to a recycler, and lithium cells to the Assembler for tanks, drones and the Hacker | Designed ([section 8](docs/superpowers/specs/2026-11-29-humans-against-machines-design.md)); next stage |
| ⬜ | Drones, research and the rest of the roster | Next stage |
| ⬜ | Final sound effects | Not started |
| ✅ | Public address (domain, TLS, public machine) | Built: <https://turts.leap-forward.ca>; the readiness probes pass through the public address |

Not in release 1 (the specification keeps them): rooms inside one server, spectators, replays as a product, saves, a
package registry, the scale milestones. The full state of each part, the measurements and the evidence are in
[docs/status.md](docs/status.md).

## Quick start

Linux (x86-64) with a GPU and Chrome or Chromium with WebGPU. macOS and Windows are not tested.

```sh
# System packages (Debian or Ubuntu)
sudo apt-get install -y pkg-config libx11-dev libasound2-dev libudev-dev libxkbcommon-x11-0 libwayland-dev libxkbcommon-dev brotli

# Rust from https://rustup.rs (rust-toolchain.toml selects the version and the wasm32 target), Python 3, Node.js 20+
git clone https://github.com/26medias/TuRTS.git
cd TuRTS
bash scripts/setup-dev.sh          # Trunk, wasm-bindgen-cli, wasm-opt; no sudo
```

**Play in the browser** through the match host (the same program as the public site). The first build takes 10 to 20
minutes:

```sh
bash scripts/mp1-play.sh --prepare /tmp/turts/play --package mods/hvm
python3 scripts/host/turts_host.py --prepared /tmp/turts/play --port 8080 \
    --game hvm "Humans against Machines" "Two factions, one wasteland." /tmp/turts/play/pack/hvm.tar
```

Open `http://127.0.0.1:8080/` in Chrome with WebGPU and press **Play against the computer**. On Linux, Chrome needs
`--enable-unsafe-webgpu --enable-features=Vulkan --use-angle=vulkan`.

**Play on the desktop** with no server to set up:

```sh
bash scripts/package-desktop.sh /path/to/turts-desktop
/path/to/turts-desktop/turts_client          # a menu of the games in games/
```

**Build each part:**

```sh
cargo build --release -p turts_server --locked          # headless server
cargo build --release -p turts_client --locked          # native client
cargo build --release -p turts_pack --locked            # packer: turts-pack
(cd crates/turts_client_web && trunk build --release)   # browser client
```

Build each Bevy binary with its own Cargo command. All the ways to play, the demo games and how to run a server
yourself: [docs/playing.md](docs/playing.md).

## Make your own game

Copy `mods/template`, change the text files, and pack it:

```sh
cp -r mods/template mods/mygame
cargo run --release -p turts_pack --bin turts-pack --locked -- mods/mygame   # prints the archive and its sha256
```

The [modding guide](docs/modding/guide.md) takes you from the template to a packed game that plays in the browser. You
change no engine code. A unit is one RON file:

```ron
(id: "rifle_infantry", name: "Rifle infantry", vision: Some((radius: 24)), footprint: Circle(radius: 0.95),
 movement: Some((speed: 3.45)),
 health: Some((max: 100)),
 weapon: Some((range: 12, range_mode: TargetSurface, cooldown_ms: 800, damage: 12, damage_type: Some("hvm:bullet"), ammo: None, targets: (slots: Enemy))),
 armour: Some((class: "hvm:infantry", flat: 0)),
 ...
)
```

Example packages: `mods/outpost` (made from the template by following the guide, with a script), and the
`mods/showcase_*` packages, one for each feature group of the API. The list of all packages is in
[docs/playing.md](docs/playing.md#the-game-packages).

## Architecture

| Crate | What it does |
| --- | --- |
| `turts_mod_api` | Content ids, package schema types, `ENGINE_API_VERSION`. No Bevy. |
| `turts_net_protocol` | Wire messages, `NET_PROTOCOL_VERSION`. No Bevy. |
| `turts_sim` | The authoritative headless simulation: ticks, movement, economy, combat, terrain. |
| `turts_mod_runtime` | Archives, manifests, lockfiles, validation, dependency resolution. |
| `turts_pack` | Loads a package into a world; the `turts-pack` binary. |
| `turts_server` | The headless host: HTTP endpoints, replication, bots, scripts, `--audit`. |
| `turts_client` | All client logic: join, replica, interpolation, presentation, input, HUD. |
| `turts_client_web` | The thin WebAssembly entry of the browser client. |

The rules that shape all code: the server computes every result; the simulation runs with no window; the engine gives
mechanisms and the mod gives policy; mods see a versioned API, never Bevy internals; heavy work stays in Rust.
Details: [CLAUDE.md](CLAUDE.md) and the [specification](RTS-Engine-Project-Specifications.md).

## Documentation

| Document | For |
| --- | --- |
| [docs/playing.md](docs/playing.md) | All the ways to play, the demo games, running a server |
| [docs/status.md](docs/status.md) | The full state of each part, with evidence and what is not built |
| [docs/modding/guide.md](docs/modding/guide.md) | Making a game package |
| [scripts/host/README.md](scripts/host/README.md) | The match host and deployment on a server |
| [RTS-Engine-Project-Specifications.md](RTS-Engine-Project-Specifications.md) | The design and the decision register |
| [docs/measurements/](docs/measurements/) | Performance and cost measurements |

## Development

The working rules are in [AGENTS.md](AGENTS.md) and [CLAUDE.md](CLAUDE.md). The checks that CI runs:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --exclude turts_server --locked
bash scripts/acceptance.sh
```

The full list is in [docs/status.md](docs/status.md#checks).

## License

The license is not chosen yet (`LicenseRef-TBD`). The 3D models, portraits and art of Humans against Machines belong
to the project owner. Third-party models in `mods/holdfast` are CC0 ([credits](mods/holdfast/assets/CREDITS.md)).
