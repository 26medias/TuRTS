# TuRTS status in detail

The short form is in the [README](../README.md#progress). This page keeps the full state of each part and the evidence of earlier work.


Release 1 is the aim. The full project specification is the larger target:
[RTS-Engine-Project-Specifications.md](../RTS-Engine-Project-Specifications.md) (version 0.9). The engine API version is
0.2.38 and the wire protocol version is 16 (`ENGINE_API_VERSION` in `crates/turts_mod_api/src/lib.rs`,
`NET_PROTOCOL_VERSION` in `crates/turts_net_protocol/src/lib.rs`).

| Part of release 1 | State | What is in the code |
| --- | --- | --- |
| The release game (Humans against Machines) | Built; **signed off by the CEO** for the Stage A demo on 2026-11-30 | Two factions through a lobby option, start sets for each faction, a script that gives an emergency reserve when a side has no gatherer, two computer profiles. On 2026-11-30: browser probes first-click and buttons pass; an agent played one match as each faction with mouse and keys (weapons in hands, turrets, shots, health bars, sites, wrecks and the result screen seen; it lost both); 40 computer matches all end with a winner (Humans 11, Machines 9 in the mixed pairings). Drones have no recipe yet. |
| Models and animation | Built | A model has a yaw, a lift, a clip range, a stride (the walk clip follows the real speed), attachments on bones with a socket for each action, a turret node that turns to the target, a muzzle node, nodes that spin, a site model and a wreck model (API 0.2.30 and 0.2.32). |
| Research effects | Built | A technology changes 12 unit values for its slot (`StatModifier`, API 0.2.31); existing units change too; the health bar of an enemy knows its real maximum (wire protocol 16). |
| Building and placement | Built | A building site takes a rally point and keeps it at completion. A queued building shows as a pale ghost at its spot for its owner. While a placement is armed, an overlay shows the ground that is not legal (unseen ground, gap pads round buildings, ground near ore, the build area) and the reason at the pointer. The placement ghost is the model of the building. From the CEO's play notes of 2026-11-30. |
| Gatherers | Built | `gatherer.pass_own_gatherers` (API 0.2.35): gatherers of one owner pass through each other on a gather order and each takes its own place round the node and the drop-off. Measured on a fixture: the longest drop trip is 1.07 times the straight line (1.35 to 1.80 before); income with 8 gatherers rises by about 24 %. Limit: more gatherers than places on the ring overlap at work for some seconds. |
| Ground | Built; first pass | Up to 4 painted ground layers on a map and decoration that the client scatters from a seed (not simulated, no clicks, hidden under fog) (API 0.2.34). The game map has tracks, aprons, rubble and about 1,500 rocks and scrap pieces from generated textures and models. The map is flat; the minimap does not show the layers. [Measurements](../docs/measurements/ground-layers.md). |
| Match audit | Built | `turts_server --audit` checks every tick of a match against the rules of the package while it runs, with research, conversions, repair and terrain; a full match of the release game under it takes about one minute. A second mode proves the shared audit states (`scripts/qa/audit_verify_reuse.sh`). [Design](../docs/superpowers/specs/2026-11-29-audit-and-replay.md), [speed](../docs/measurements/audit-speed.md). |
| The first game (Holdfast) | Built | Standard RTS screen: minimap, selection panel and command grid in a bottom band. Villagers gather timber, a Castle trains and builds, a Barracks trains three soldier types in a damage triangle. Fog of war. The computer plays it. Browser probes on 2026-11-29: first-click probes pass at 1280x720 and 1024x768; the buttons probe **fails** (F8s: the start overlay takes the first click on three buttons), see [measurements](../docs/measurements/script-runtime.md). |
| Computer opponent | Built | Public bot profiles build, gather, train, and attack in waves. With fog, a squad that sees no enemy walks to the start locations of the map that it has not explored (`search_starts`); no package needs a unit with a huge sight radius. |
| Match flow | Built | Start policies `Immediate`, `AllSeated` and `AllSeatedReady` (a ready lobby). A result for each slot: Victory, Defeat or Draw, with a reason. A surrender order and a menu row. A human who is away for more than 45 seconds (`disconnect_grace_secs`) in a match of two humans is Defeated, and a reload inside the time keeps the slot. The server can exit at the end of a match. The host page shows "Play again" and "Back to games". |
| Relief presentation (decoration on terrain, cliff walls, ramps as slopes, build overlay on terrain) | Built | API 0.2.37, presentation only: `ground.cliff`, `ground.ramps`, `ground.decoration[].terrain`, the reason keys `placement_nonflat` and `placement_terrain_refused`; `docs/measurements/terrain-presentation.md` | 
| Movement round buildings (path 2) | Built | Units go round buildings and standing units. A move ends as Done only near its goal; a move that cannot get nearer ends as Failed (blocked) within 60 s. A hidden enemy building does not shape a path. Tests: `crates/turts_pack/tests/static_path.rs` (20). Figures: `docs/measurements/path2.md`. |
| Stalemate draw and the idle army | Built | `stalemate_draw` in `match.ron` (API 0.2.36): a draw when no unit and no building of a slot took damage for N seconds, with a reason key and a warning message before it; the audit checks it. A computer squad with a patience never stays with no order (ties and a sweep of the map), found by the stall of seeds 606 and 607 of `mods/hvm`. `--stats` has `unit_types` for each slot. Guide: "A draw when nobody fights". |
| HUD | Built | Hotkey for each build and train button, hint lines for a first match, placement ghost with build-area and gap rings, alerts (idle gatherer, finished building, not enough credits, attack), notice lines, objective and message lines from scripts, control groups, F1 guide, F10 settings menu. Reports: [fog](../docs/measurements/fog-smooth.md). |
| Fog of war | Built | Authored fog, team sharing, bounded stale sightings, and a soft fog edge with a time blend on the ground and the minimap. The browser frame time of the soft edge was measured on a busy host: not slower in paired runs, but not proven on a quiet host ([fog-smooth](../docs/measurements/fog-smooth.md)). |
| Audio | Built; **placeholder content** | Music playlist with fades and result stingers, button click, voice lines with no immediate repeat, effect voice cap and range, alert sound gap. Holdfast uses placeholder drones, stingers and voice lines. The game is silent until the player turns the sound on. |
| Scripts | Built (server only) | Rune 0.14.2. Events in, operations out, bounded queries, timers, areas, messages, objectives, `Scripted` victory rule, budgets, fault rules, seeded random. [Design](../docs/superpowers/specs/2026-11-29-script-runtime-design.md), [crate cost](../docs/measurements/script-runtime-crate.md), [host cost and proof](../docs/measurements/script-runtime.md). |
| Solo play | Built (native) | `turts_client --solo` and the desktop menu start the server as a child process. A browser form with no server is not built. |
| Match host | Built; not deployed | One `turts_server` for each match, secret match token, Caddy file and systemd unit, and tests in `tests/host`. The daily report of 2026-11-28 records browser joins through the proxy on one computer. No domain, no TLS certificate and no public machine yet. |
| Modding path | Built | The guide, `mods/template`, the proof game `mods/outpost`, and `turts-pack` warnings for unlisted files, HUD gaps, bad colours and bad Format texts. |
| Public address | Built | <https://turts.leap-forward.ca>: one small machine with the match host bundle (`scripts/host/`), Caddy and a certificate; at most three matches at one time. The readiness probes pass through the public address (2026-12-01). |
| Start orders | Built | A unit can begin the match with an order, or leave its producer with one (`start_order`, `spawn_order`); Holdfast does not use them. |

Milestones of spec section 14, in short: M1, M2, M3, QA0, M4, M4b, MS and M6 are accepted; MC, MP1 and MP2 delivered
their capabilities (no acceptance by a person is recorded); the unit fog part of M5 is built. The finish line of
2026-11-28 cuts the rest from release 1: see [Not built](#not-built).

## Engine capability reports

These rows keep the evidence of earlier work. Each report states its own API and protocol version at its date.

| Capability | Verified progress | Evidence and remaining work |
| --- | --- | --- |
| Core simulation and mod content | Authoritative simulation, package loading, gathering, production, logistics, research, and combat are implemented. | Forge and Skirmish exercise these systems. Incremental payment, repair, cancellation, and safe destruction refunds pass native and browser acceptance. |
| Playable skirmish | Building, harvesting, paid mixed armies, rally points, Victory, Defeat, and restart pass browser checks. | [Normal-stat win and loss report](../docs/reports/2026-11-14-full-skirmish.md). |
| Human multiplayer | Two browser clients, public HTTPS/WSS hosting, ready lobby, colour selection, and reload recovery pass scripted checks. | [Two-player report](../docs/reports/2026-11-14-two-player-skirmish.md), [lobby report](../docs/reports/2026-11-14-ready-lobby.md), [rejoin report](../docs/reports/2026-11-14-fast-rejoin.md). A full match between two people remains unverified. |
| Presentation | Models, animations, effects, minimap, ground blending, and selected-unit portraits and health are delivered. | [Ground report](../docs/reports/2026-11-14-ground-blending.md), [selection report](../docs/reports/2026-11-14-unit-selection-panel.md). Custom shader support remains open. |
| Browser performance | All nine 400-unit High cases pass at 59.9-60.0 FPS, including fog and both zoom limits. The last 2,000-unit High check reached 28.81 FPS on an earlier build. | [Visibility measurements](../docs/measurements/shared-visibility.md), [larger-model measurements](../docs/measurements/models.md). No new 2,000-unit or hosting-capacity claim. |
| Damage system | Type tables, bonuses, optional armour curves, owner armour upgrades, automatic acquisition, Warriors, and Guard towers pass acceptance. | [Acceptance, independent review, and normal win](../docs/reports/2026-11-14-damage-system.md). |
| Operating resources | Mod-defined slot supply, exact shortage rates, weapon Disable, and periodic income pass native and browser checks. | [Acceptance and limits](../docs/reports/2026-11-15-operating-resources.md). |
| Paid work and repair | Exact incremental payment, construction cancellation, safe destruction refunds, and manual/automatic repair pass feature tests and the full browser fixture. | [Acceptance progress](../docs/reports/2026-11-15-paid-work-and-repair.md). |
| Public mod bots | Portable profiles, public Rust controllers, bounded observations, exact account coordination, shared command admission, and headless recorded/regenerated replay are implemented. | [SDK15 report](../docs/reports/2026-11-15-public-bot-foundation.md). BF8 passed at 4.906851 ms p99 before later financial/profile fixes; those fixes were not remeasured. |
| Shared visibility | Authored fog, team sharing, bounded stale sightings, hidden-target command rules, and atomic permitted human/bot state pass acceptance. | [SDK16 report](../docs/reports/2026-11-15-shared-visibility.md). Independent code-running review, native tests, full network acceptance, 60,000 measured server ticks, nine High camera cases, and scripted player probes pass. |
| Editable terrain | Plateau heights, excavation/fill, private seeded geology, persistent depletion, physical cargo, explicit unloading, permitted surface memory, raised picking, and traversable passages pass acceptance. | [M4 evidence and limits](../docs/reports/2026-11-15-terrain-work-orders.md). Fully exposed million-cell maps exceed the decoded-state guard. |
| Dense group movement (M4b) | One flock movement path with movement rules, arrive-first points, terrain work for large units, and a drag gesture for terrain work. FM1 to FM3 and the frame rate row (48.0 to 56.2 FPS, 400 detailed models) pass in the browser. The browser movement campaign passes 16 of 24 cases. | [M4b results and known limits](../docs/measurements/m4b.md#known-limits): a unit that a standing body stops can end its move far from its goal; a unit that is pushed does not always return to its place; a terrain tool button acts for the first selected unit type only. |
| Scripting language (MS) | Rune 0.14.2 was selected from measured native and Chrome-wasm runs against budgets set before the runs. | [MS report](../docs/reports/2026-11-16-scripting-selection.md), [measurements](../docs/measurements/scripting.md). The CEO declined the MPL dependency, so Rune stays selected. The production runtime was built on 2026-11-29 (see Scripts above). |
| Underground utilities (M6) | Mod-defined utility types, explicit junctions, surface ports, fixed line elevation, terrain-dependent burial with mod exposure policy, aggregate electrical supply per network, and a browser utility view. | [M6 report](../docs/reports/2026-11-16-underground-utilities.md). No water, sewage or heat model; bots do not use utilities. |

## Not built

- **Cut from release 1 by the CEO (2026-11-28; the spec keeps them, and no work starts until the CEO asks):** rooms
  inside one server, spectators, replays as a product, saves (no save exists in the engine), a package registry and index
  (M8 to M11), the scale milestones (M7 and M12), and the compiled asset pipeline (M13). Discovery by geology (the rest of
  M5) is cut except where the skirmish needs it.
- **Beyond the signed-off demo.** The CEO played Humans against Machines on 2026-11-30, gave play notes, played
  the build with the changes for them (package `game/hvm` at ade9d37c, engine 1680a047) and reported "what is there
  works, no notes on that demo". That sign-off covers what the demo has. Known gaps: drones cannot be built, the map had no relief at that date (relief came after it), the selection
  ring of a unit behind a building is hidden.
- **Holdfast art and sound are placeholders.** The models of Holdfast are third-party CC0 models
  ([credits](../mods/holdfast/assets/CREDITS.md)); its music, stingers, click and voice lines are placeholders. The fog look and the HUD skin are
  placeholders too. The release game uses the validated models of the art session (owned by the CEO); its sound set is a first mapping.
- A browser solo form with no server (the native client has solo play).
- Scripts in the browser, and script features that are out of scope for version 1: the `reveal` operation, hot reload,
  scripts shared by libraries, and a script for each unit.
- A package `DisconnectedFor` clause, the `rally` list of `rules.ron` and `ground_rally: ApplyFirst` (the packer
  refuses them as unbuilt).
- Windows and macOS builds are not tested.

## Checks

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
[the CI workflow](../.github/workflows/ci.yml). A test browser must use a new profile and `--alsa-output-device=null`.

Design and scope: [RTS Engine Project Specifications](../RTS-Engine-Project-Specifications.md). Developer setup and crate
commands: [CLAUDE.md](../CLAUDE.md). Working rules: [AGENTS.md](../AGENTS.md). Measurements:
[M2](../docs/measurements/m2.md), [M3](../docs/measurements/m3.md), [M4b](../docs/measurements/m4b.md),
[models](../docs/measurements/models.md), [scripts](../docs/measurements/script-runtime.md). Playtest guide:
[M3](../vault/M3%20Playtest%20Guide.md).
