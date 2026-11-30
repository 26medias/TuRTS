# TuRTS

![TuRTS — The Ultimate RTS concept cover](docs/assets/turts-cover.png)

[Concept art](docs/assets/turts-concept-art.png) · [Transparent title](docs/assets/turts-title.png)

[Social media kit](docs/assets/social/README.md) · [Download social images](docs/assets/social/turts-social-kit.zip)


TuRTS is a mod-first real-time strategy engine built with Rust and Bevy. It has an authoritative headless server, a
browser (WebAssembly) client, and a native client. A game is a package: data files, and an optional script that the
server runs. The browser client is the primary product.

**Release 1** (CEO, 2026-11-28, [decision](vault/Decisions/2026-11-28%20Finish%20line%20-%20one%20browser%20game%2C%20moddable%2C%20Steam%20later.md)):
one browser game at a public URL, moddable by data packages (and now by scripts), and compatible with a later Steam
release. Today the game, the match host and the modding path are built. The release game is **Humans against
Machines** (`mods/hvm`, working title): two factions with their own 3D models, against the computer or another
person. The public address is **not deployed**. The CEO played it on 2026-11-30 and gave play notes; the engine and the package changes for those notes are in, and the sign-off of the player check is still open.

[Install](#install) · [Build](#build) · [Play](#play) · [The games](#the-games) · [Make a game](#make-your-own-game) · [Status](#status) · [Not built](#not-built) · [Check](#check)

## Install

These steps are used on Linux (x86-64) with an NVIDIA GPU. macOS and Windows are not tested.

1. System packages (Debian or Ubuntu):

   ```sh
   sudo apt-get update
   sudo apt-get install -y pkg-config libx11-dev libasound2-dev libudev-dev libxkbcommon-x11-0 libwayland-dev libxkbcommon-dev brotli
   ```

2. [rustup](https://rustup.rs). `rust-toolchain.toml` selects the Rust version (1.99.1), clippy, rustfmt and the
   `wasm32-unknown-unknown` target.
3. Python 3, Node.js 20 or later, and Google Chrome or Chromium with WebGPU.
4. The source and the build tools (Trunk, `wasm-bindgen-cli`, `wasm-opt`, and profiling tools), without `sudo`:

   ```sh
   git clone https://github.com/26medias/TuRTS.git
   cd TuRTS
   bash scripts/setup-dev.sh
   ```

   The script also runs `rustup update stable`.

## Build

Run these from the repository root. Build each Bevy binary with its own Cargo command.

```sh
cargo build --release -p turts_server --locked          # headless server: target/release/turts_server
cargo build --release -p turts_client --locked          # native client:   target/release/turts_client
cargo build --release -p turts_pack --locked            # packer:          target/release/turts-pack
(cd crates/turts_client_web && trunk build --release)   # browser client:  crates/turts_client_web/dist
```

You do not need these commands to play: the play commands below build what they need.

## Play

**Linux and WebGPU.** Chrome on Linux does not offer a WebGPU adapter by default. The play script starts Chrome with
`--enable-unsafe-webgpu --enable-features=Vulkan --use-angle=vulkan`. If you open a printed URL in a Chrome that you
start yourself, use the same flags, or the game does not start.

### The match host: the way that the public site works

The match host is a small Python 3 program. It shows a landing page with one card for each game and two buttons,
"Play against the computer" and "Play with a friend". For each match it starts one `turts_server` process, and it
stops that process when the match ends. [scripts/host/README.md](scripts/host/README.md) has the design, the options
and the steps for a server with a domain name.

On this computer (the first command builds the server, the packer, the browser client and the package into a folder
that you choose; the first build in a fresh clone takes 10 to 20 minutes):

```sh
bash scripts/mp1-play.sh --prepare /tmp/turts/play --package mods/holdfast
python3 scripts/host/turts_host.py --prepared /tmp/turts/play --port 8080 \
    --game holdfast "Holdfast" "A short castle skirmish." /tmp/turts/play/pack/holdfast.tar
```

Open `http://127.0.0.1:8080/` in a Chrome with WebGPU. Press "Play against the computer". For "Play with a friend",
open the link that the page gives in a second browser tab: each tab is one player, and both press Ready. Repeat
`--game` to list more games. The host answers on this computer only until you give it a domain name and run it behind
Caddy.

To put the host on a server with a domain name, make the server bundle and run one install script there:
`bash scripts/host/package-host.sh /tmp/turts-host`, copy `/tmp/turts-host.tar.gz` to a fresh Debian or Ubuntu server,
and run `./install.sh play.example.org` as root. The steps, the update, the Caddy version and the proof are in
[scripts/host/README.md](scripts/host/README.md) ("Deploy on a server in three commands").

### The desktop folder: no server, no web address

The native client plays alone against the computer. It starts the headless server as a child process on 127.0.0.1,
joins it, and stops it when you leave. If the client dies, the server sees the end of its standard input and stops by
itself.

```sh
bash scripts/package-desktop.sh /path/to/turts-desktop   # builds and makes the folder; --no-build uses the built binaries
/path/to/turts-desktop/turts_client                       # no options: a window with a menu of the games in games/
/path/to/turts-desktop/turts_client --solo games/holdfast.tar   # or play one package directly
```

The folder holds `turts_client`, `turts_server`, `games/holdfast.tar`, `games/outpost.tar` and a `README.txt` that lists
the system libraries. Copy it to another Linux computer and run it. Put more game packages (`.tar` from `turts-pack`) in
`games/` and the menu lists them. Sound is off at the start; press F10 in a match for the settings menu. Windows and
macOS are not tested. This is the D41 solo form (child process, Baseline, 2026-11-29). Local saves are not built.

### The older demo scripts (still work)

Each demo uses two commands. The first builds the server, the package and the browser client into a folder that you
choose. The second starts a local server and opens the game in a separate Chrome window with a new, empty profile. Your
own Chrome profile is not used. Click the game once to start. Close the window or press Ctrl+C to stop. Each start is a
new match. After you change the source, run `--prepare` again: `--prepared` refuses a folder that does not match the
source.

```sh
bash scripts/mp1-play.sh --prepare /tmp/turts/quarry_ridge --package mods/quarry_ridge
bash scripts/mp1-play.sh --prepared /tmp/turts/quarry_ridge --package mods/quarry_ridge
```

To play another package, replace `quarry_ridge` in both commands. These two commands start no computer opponent. The
Skirmish demo has one:

```sh
bash scripts/skirmish-play.sh --prepare /tmp/turts/skirmish
bash scripts/skirmish-play.sh --prepared /tmp/turts/skirmish
```

Select your castle, click **Build Barracks**, and click free ground near the castle. Send a villager to a timber stand
with a right-click. Train Crossbowmen and Swordsmen in the Barracks, then right-click an enemy to attack. The first
computer attack starts after 180 seconds. More controls, and two human players on one computer (`--human`):
[package guide](mods/skirmish/README.md).

**Common controls.** Click a unit or drag a box to select. Right-click the ground to move. Move the camera with the
arrow keys or the screen edge, and zoom with the mouse wheel. The keys of Holdfast are in
[mods/holdfast/README.md](mods/holdfast/README.md).

#### Quarry Ridge: dig a passage for a mixed army

`mods/quarry_ridge`: 24 small Walkers, 12 large Crawlers, and a ridge with a narrow opening. Use the two `mp1-play.sh`
commands above.

1. Drag a box round all your units and right-click the far side of the ridge. The Walkers go through the opening. The
   Crawlers wait.
2. Select the Walkers, click **Dig**, and drag an area. Start the drag on the low ground at the foot of the ridge, and
   drag over the ridge round the opening. The area is lowered to the height where the drag started. Marked cells show
   what changes. Right-click or Esc cancels.
3. When the passage is wide enough, the waiting Crawlers go on with their first order.
4. Select all units and send the group back through the passage.

**Fill** raises ground up to the height where the drag starts. A tool button acts for the first selected unit type
only: select the Crawlers alone to dig with them. Their tool is slower and also digs iron.

`mods/terrain_stockyard_ridge` is the same exercise with Porters (small) and Carriers (large). Its tools are **Scraper**
(small units), **Borer** (large units) and **Leveler** (fill).

### Run a server yourself

```sh
cargo build --release -p turts_server --locked
(cd crates/turts_client_web && trunk build --release)
RUN_DIR="$(mktemp -d)"
cp -a mods/forge "$RUN_DIR/forge"
cargo run --release -p turts_pack --bin turts-pack --locked -- "$RUN_DIR/forge"
cat > "$RUN_DIR/server.ron" <<EOF
(
    game_package: "$RUN_DIR/forge.tar",
    http_listen: "127.0.0.1:7000",
    ws_listen: "127.0.0.1:7001",
    public_url: "http://127.0.0.1:7000",
    tick_hz: 20,
    static_dir: "$PWD/crates/turts_client_web/dist",
)
EOF
target/release/turts_server "$RUN_DIR/server.ron"
```

Open `http://127.0.0.1:7000/?server=http%3A%2F%2F127.0.0.1%3A7000&ws=ws%3A%2F%2F127.0.0.1%3A7001` in a Chrome with
WebGPU, or join with the native client:

```sh
target/release/turts_client --server http://127.0.0.1:7000 --ws ws://127.0.0.1:7001 --player-id 1
```

`turts_server --help` lists the options and the configuration fields (for example `--computer-slot`, `--bot`,
`--slot-option` (a lobby choice of a slot, API 0.2.27), `--exit-at-match-end`, `--max-speed`, `--script-log`, `--exit-when-stdin-closes`, and the `server.ron` fields
`disconnect_grace_secs`, `match_seed` and `start_policy`). `turts_client --help` lists the client options
(`--solo`, `--slot-option` with `--solo`, `--headless`, and the test hooks).

## The games

| Package | Role | What it is |
| --- | --- | --- |
| `hvm` | **The release game** (working title: Humans against Machines) | Two factions, Humans and Machines, picked on the landing page. Gather metals, build, train infantry and vehicles, destroy the enemy command centre. 41 models with turrets that turn, weapons in the hands, walk clips, build sites and wrecks; portraits, HUD images, sounds. The computer plays both factions. The rules are in the package: [guide](mods/hvm/README.md), [design](docs/superpowers/specs/2026-11-29-humans-against-machines-design.md). `hvm_rules` is the earlier rules-only form of it. |
| `holdfast` | The first release game; now a test and demo game | A short castle skirmish for one person against the computer, or two people. Build up, hold the first attack, destroy the enemy castle. Fog of war. About 8 to 15 minutes. [Guide](mods/holdfast/README.md) |
| `outpost` | The scripted proof game | Made from the template by following the modding guide. Two resources, three fighting units in a triangle, two key buildings, and a script: hold the hill in the middle for 180 seconds to win. [Guide](mods/outpost/README.md) |
| `template` | The start for modders | The smallest complete game, with a small script. Copy it. [Guide](mods/template/README.md) |
| `skirmish` | Older package; test and demo | The first playable skirmish. It stays as a test fixture. [Guide](mods/skirmish/README.md) |
| `quarry_ridge`, `terrain_stockyard_ridge`, `quarry`, `terrain_stockyard`, `utility_yard` | Demo packages | Terrain work, and underground power lines (press U). [quarry](mods/quarry/README.md), [terrain_stockyard](mods/terrain_stockyard/README.md), [utility_yard](mods/utility_yard/README.md) |
| `forge`, `base`, `stockyard`, `muster` | Demo packages | A factory with belts and a press; a harvester economy; timber only, for the public bot interface ([guide](mods/stockyard/README.md)); a larger development scene with an in-game guide (F1) |
| `showcase_bots`, `showcase_combat`, `showcase_economy`, `showcase_factions`, `showcase_industry`, `showcase_research` | Showcase packages | One small package for each feature group of the API (bots, combat, economy, factions, industry, research effects). |
| `acme`, `cedar`, `haul`, `visibility_probe` | Test packages | Used by the tests. |

All 25 packages pack with the current `turts-pack`.

In the menu client the result screen, the failure screen and the lost-connection screen have a "Back to menu" button. It
stops the local server and shows the menu again in the same window and process, so you can start another game.
(`--solo` has no menu: those screens keep the "Reload" button, which starts the program again.)

The folder holds `turts_client`, `turts_server`, `games/holdfast.tar`, `games/outpost.tar` and a `README.txt` that lists
the system libraries. Copy it to another Linux computer and run it. Put more game packages (`.tar` from `turts-pack`) in
`games/` and the menu lists them. Sound is off at the start. Windows and macOS are not tested. This is the D41 solo form
(child process, Baseline, 2026-11-29); local saves are not built.

## Make your own game

[docs/modding/guide.md](docs/modding/guide.md) takes a modder from a copy of `mods/template` to a packed game that
plays in the browser. You write text files and, if you want, a script. You change no engine code. The packer
`turts-pack` checks the package and prints each problem with the file and the field. The script language is Rune. A
script runs on the server only. Its design is
[docs/superpowers/specs/2026-11-29-script-runtime-design.md](docs/superpowers/specs/2026-11-29-script-runtime-design.md).

## Status

Release 1 is the aim. The full project specification is the larger target:
[RTS-Engine-Project-Specifications.md](RTS-Engine-Project-Specifications.md) (version 0.9). The engine API version is
0.2.35 and the wire protocol version is 16 (`ENGINE_API_VERSION` in `crates/turts_mod_api/src/lib.rs`,
`NET_PROTOCOL_VERSION` in `crates/turts_net_protocol/src/lib.rs`).

| Part of release 1 | State | What is in the code |
| --- | --- | --- |
| The release game (Humans against Machines) | Built; played by the CEO on 2026-11-30, **sign-off open** | Two factions through a lobby option, start sets for each faction, a script that gives an emergency reserve when a side has no gatherer, two computer profiles. On 2026-11-30: browser probes first-click and buttons pass; an agent played one match as each faction with mouse and keys (weapons in hands, turrets, shots, health bars, sites, wrecks and the result screen seen; it lost both); 40 computer matches all end with a winner (Humans 11, Machines 9 in the mixed pairings). Drones have no recipe yet. |
| Models and animation | Built | A model has a yaw, a lift, a clip range, a stride (the walk clip follows the real speed), attachments on bones with a socket for each action, a turret node that turns to the target, a muzzle node, nodes that spin, a site model and a wreck model (API 0.2.30 and 0.2.32). |
| Research effects | Built | A technology changes 12 unit values for its slot (`StatModifier`, API 0.2.31); existing units change too; the health bar of an enemy knows its real maximum (wire protocol 16). |
| Building and placement | Built | A building site takes a rally point and keeps it at completion. A queued building shows as a pale ghost at its spot for its owner. While a placement is armed, an overlay shows the ground that is not legal (unseen ground, gap pads round buildings, ground near ore, the build area) and the reason at the pointer. The placement ghost is the model of the building. From the CEO's play notes of 2026-11-30. |
| Gatherers | Built | `gatherer.pass_own_gatherers` (API 0.2.35): gatherers of one owner pass through each other on a gather order and each takes its own place round the node and the drop-off. Measured on a fixture: the longest drop trip is 1.07 times the straight line (1.35 to 1.80 before); income with 8 gatherers rises by about 24 %. Limit: more gatherers than places on the ring overlap at work for some seconds. |
| Ground | Built; first pass | Up to 4 painted ground layers on a map and decoration that the client scatters from a seed (not simulated, no clicks, hidden under fog) (API 0.2.34). The game map has tracks, aprons, rubble and about 1,500 rocks and scrap pieces from generated textures and models. The map is flat; the minimap does not show the layers. [Measurements](docs/measurements/ground-layers.md). |
| Match audit | Built | `turts_server --audit` checks every tick of a match against the rules of the package while it runs, with research, conversions, repair and terrain; a full match of the release game under it takes about one minute. A second mode proves the shared audit states (`scripts/qa/audit_verify_reuse.sh`). [Design](docs/superpowers/specs/2026-11-29-audit-and-replay.md), [speed](docs/measurements/audit-speed.md). |
| The first game (Holdfast) | Built | Standard RTS screen: minimap, selection panel and command grid in a bottom band. Villagers gather timber, a Castle trains and builds, a Barracks trains three soldier types in a damage triangle. Fog of war. The computer plays it. Browser probes on 2026-11-29: first-click probes pass at 1280x720 and 1024x768; the buttons probe **fails** (F8s: the start overlay takes the first click on three buttons), see [measurements](docs/measurements/script-runtime.md). |
| Computer opponent | Built | Public bot profiles build, gather, train, and attack in waves. With fog, a squad that sees no enemy walks to the start locations of the map that it has not explored (`search_starts`); no package needs a unit with a huge sight radius. |
| Match flow | Built | Start policies `Immediate`, `AllSeated` and `AllSeatedReady` (a ready lobby). A result for each slot: Victory, Defeat or Draw, with a reason. A surrender order and a menu row. A human who is away for more than 45 seconds (`disconnect_grace_secs`) in a match of two humans is Defeated, and a reload inside the time keeps the slot. The server can exit at the end of a match. The host page shows "Play again" and "Back to games". |
| HUD | Built | Hotkey for each build and train button, hint lines for a first match, placement ghost with build-area and gap rings, alerts (idle gatherer, finished building, not enough credits, attack), notice lines, objective and message lines from scripts, control groups, F1 guide, F10 settings menu. Reports: [fog](docs/measurements/fog-smooth.md). |
| Fog of war | Built | Authored fog, team sharing, bounded stale sightings, and a soft fog edge with a time blend on the ground and the minimap. The browser frame time of the soft edge was measured on a busy host: not slower in paired runs, but not proven on a quiet host ([fog-smooth](docs/measurements/fog-smooth.md)). |
| Audio | Built; **placeholder content** | Music playlist with fades and result stingers, button click, voice lines with no immediate repeat, effect voice cap and range, alert sound gap. Holdfast uses placeholder drones, stingers and voice lines. The game is silent until the player turns the sound on. |
| Scripts | Built (server only) | Rune 0.14.2. Events in, operations out, bounded queries, timers, areas, messages, objectives, `Scripted` victory rule, budgets, fault rules, seeded random. [Design](docs/superpowers/specs/2026-11-29-script-runtime-design.md), [crate cost](docs/measurements/script-runtime-crate.md), [host cost and proof](docs/measurements/script-runtime.md). |
| Solo play | Built (native) | `turts_client --solo` and the desktop menu start the server as a child process. A browser form with no server is not built. |
| Match host | Built; not deployed | One `turts_server` for each match, secret match token, Caddy file and systemd unit, and tests in `tests/host`. The daily report of 2026-11-28 records browser joins through the proxy on one computer. No domain, no TLS certificate and no public machine yet. |
| Modding path | Built | The guide, `mods/template`, the proof game `mods/outpost`, and `turts-pack` warnings for unlisted files, HUD gaps, bad colours and bad Format texts. |
| Start orders | Built | A unit can begin the match with an order, or leave its producer with one (`start_order`, `spawn_order`); Holdfast does not use them. |

Milestones of spec section 14, in short: M1, M2, M3, QA0, M4, M4b, MS and M6 are accepted; MC, MP1 and MP2 delivered
their capabilities (no acceptance by a person is recorded); the unit fog part of M5 is built. The finish line of
2026-11-28 cuts the rest from release 1: see [Not built](#not-built).

### Engine capability reports

These rows keep the evidence of earlier work. Each report states its own API and protocol version at its date.

| Capability | Verified progress | Evidence and remaining work |
| --- | --- | --- |
| Core simulation and mod content | Authoritative simulation, package loading, gathering, production, logistics, research, and combat are implemented. | Forge and Skirmish exercise these systems. Incremental payment, repair, cancellation, and safe destruction refunds pass native and browser acceptance. |
| Playable skirmish | Building, harvesting, paid mixed armies, rally points, Victory, Defeat, and restart pass browser checks. | [Normal-stat win and loss report](docs/reports/2026-11-14-full-skirmish.md). |
| Human multiplayer | Two browser clients, public HTTPS/WSS hosting, ready lobby, colour selection, and reload recovery pass scripted checks. | [Two-player report](docs/reports/2026-11-14-two-player-skirmish.md), [lobby report](docs/reports/2026-11-14-ready-lobby.md), [rejoin report](docs/reports/2026-11-14-fast-rejoin.md). A full match between two people remains unverified. |
| Presentation | Models, animations, effects, minimap, ground blending, and selected-unit portraits and health are delivered. | [Ground report](docs/reports/2026-11-14-ground-blending.md), [selection report](docs/reports/2026-11-14-unit-selection-panel.md). Custom shader support remains open. |
| Browser performance | All nine 400-unit High cases pass at 59.9-60.0 FPS, including fog and both zoom limits. The last 2,000-unit High check reached 28.81 FPS on an earlier build. | [Visibility measurements](docs/measurements/shared-visibility.md), [larger-model measurements](docs/measurements/models.md). No new 2,000-unit or hosting-capacity claim. |
| Damage system | Type tables, bonuses, optional armour curves, owner armour upgrades, automatic acquisition, Warriors, and Guard towers pass acceptance. | [Acceptance, independent review, and normal win](docs/reports/2026-11-14-damage-system.md). |
| Operating resources | Mod-defined slot supply, exact shortage rates, weapon Disable, and periodic income pass native and browser checks. | [Acceptance and limits](docs/reports/2026-11-15-operating-resources.md). |
| Paid work and repair | Exact incremental payment, construction cancellation, safe destruction refunds, and manual/automatic repair pass feature tests and the full browser fixture. | [Acceptance progress](docs/reports/2026-11-15-paid-work-and-repair.md). |
| Public mod bots | Portable profiles, public Rust controllers, bounded observations, exact account coordination, shared command admission, and headless recorded/regenerated replay are implemented. | [SDK15 report](docs/reports/2026-11-15-public-bot-foundation.md). BF8 passed at 4.906851 ms p99 before later financial/profile fixes; those fixes were not remeasured. |
| Shared visibility | Authored fog, team sharing, bounded stale sightings, hidden-target command rules, and atomic permitted human/bot state pass acceptance. | [SDK16 report](docs/reports/2026-11-15-shared-visibility.md). Independent code-running review, native tests, full network acceptance, 60,000 measured server ticks, nine High camera cases, and scripted player probes pass. |
| Editable terrain | Plateau heights, excavation/fill, private seeded geology, persistent depletion, physical cargo, explicit unloading, permitted surface memory, raised picking, and traversable passages pass acceptance. | [M4 evidence and limits](docs/reports/2026-11-15-terrain-work-orders.md). Fully exposed million-cell maps exceed the decoded-state guard. |
| Dense group movement (M4b) | One flock movement path with movement rules, arrive-first points, terrain work for large units, and a drag gesture for terrain work. FM1 to FM3 and the frame rate row (48.0 to 56.2 FPS, 400 detailed models) pass in the browser. The browser movement campaign passes 16 of 24 cases. | [M4b results and known limits](docs/measurements/m4b.md#known-limits): a unit that a standing body stops can end its move far from its goal; a unit that is pushed does not always return to its place; a terrain tool button acts for the first selected unit type only. |
| Scripting language (MS) | Rune 0.14.2 was selected from measured native and Chrome-wasm runs against budgets set before the runs. | [MS report](docs/reports/2026-11-16-scripting-selection.md), [measurements](docs/measurements/scripting.md). The CEO declined the MPL dependency, so Rune stays selected. The production runtime was built on 2026-11-29 (see Scripts above). |
| Underground utilities (M6) | Mod-defined utility types, explicit junctions, surface ports, fixed line elevation, terrain-dependent burial with mod exposure policy, aggregate electrical supply per network, and a browser utility view. | [M6 report](docs/reports/2026-11-16-underground-utilities.md). No water, sewage or heat model; bots do not use utilities. |

## Not built

- **The public address.** The match host runs on one computer. There is no domain, no TLS certificate and no
  public machine.
- **Cut from release 1 by the CEO (2026-11-28; the spec keeps them, and no work starts until the CEO asks):** rooms
  inside one server, spectators, replays as a product, saves (no save exists in the engine), a package registry and index
  (M8 to M11), the scale milestones (M7 and M12), and the compiled asset pipeline (M13). Discovery by geology (the rest of
  M5) is cut except where the skirmish needs it.
- **A person has not played the release game to its end.** The player check of Humans against Machines by a
  person is open. Known gaps in it: drones cannot be built, the map has no relief, one computer match in a batch did not end (a stalemate; no rule ends it yet), the selection
  ring of a unit behind a building is hidden.
- **Holdfast art and sound are placeholders.** The models of Holdfast are third-party CC0 models
  ([credits](mods/holdfast/assets/CREDITS.md)); its music, stingers, click and voice lines are placeholders. The fog look and the HUD skin are
  placeholders too. The release game uses the validated models of the art session (owned by the CEO); its sound set is a first mapping.
- A browser solo form with no server (the native client has solo play).
- Scripts in the browser, and script features that are out of scope for version 1: the `reveal` operation, hot reload,
  scripts shared by libraries, and a script for each unit.
- A package `DisconnectedFor` clause, the `rally` list of `rules.ron` and `ground_rally: ApplyFirst` (the packer
  refuses them as unbuilt).
- Windows and macOS builds are not tested.

## Check

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo check --workspace --exclude turts_server --exclude turts_script --target wasm32-unknown-unknown --locked
cargo test --workspace --exclude turts_server --locked
CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true cargo test -p turts_server --release --locked
bash scripts/boundary.sh
bash scripts/acceptance.sh
python3 -B tests/host/test_turts_host.py
```

Run the server tests in release: their debug build takes hours. The browser suites and their exact steps are in
[the CI workflow](.github/workflows/ci.yml). A test browser must use a new profile and `--alsa-output-device=null`.

Design and scope: [RTS Engine Project Specifications](RTS-Engine-Project-Specifications.md). Developer setup and crate
commands: [CLAUDE.md](CLAUDE.md). Working rules: [AGENTS.md](AGENTS.md). Measurements:
[M2](docs/measurements/m2.md), [M3](docs/measurements/m3.md), [M4b](docs/measurements/m4b.md),
[models](docs/measurements/models.md), [scripts](docs/measurements/script-runtime.md). Playtest guide:
[M3](vault/M3%20Playtest%20Guide.md).
