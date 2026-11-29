# Mod-First RTS Engine — Project Specifications

Version: 0.9 • Date: November 29, 2026 • Status: architectural baseline with research-backed implementation direction

## 1. Purpose and interpretation

This document records the decisions and design direction established throughout the project discussion. It describes a Rust + Bevy RTS engine targeting browser WebAssembly first and desktop executables second, with multiplayer, comprehensive modding, mouse-and-keyboard player control, production and logistics, editable terrain, buried resources, and optional underground utility networks.

The objective is to build original games whose general capabilities must span the player-facing mechanics of traditional RTS games and industrial automation (goal: Section 3.1). StarCraft, Warcraft, Command & Conquer, Age of Empires, Supreme Commander, Factorio, Minecraft, and Cities: Skylines were used as functional references—not as sources of assets, characters, maps, branding, or proprietary content to reproduce. The mod-first approach is an architectural inspiration, not a claim that this project will reproduce any reference engine internally.

Status terms used throughout:

- **Decided:** explicitly selected or accepted direction from the discussion.
- **Baseline:** concrete architecture recommended in the discussion and retained as the working design; refinements are permitted during prototyping.
- **Open:** no final choice has been made.
- **Proposed:** additional implementation or validation detail included to make the specification actionable; not a previously approved commitment.

Terms with one meaning throughout (0.8):

- **Presentation:** the client's visual and audio output of permitted state: rendering, camera view, lighting, animation, effects, audio, overlays, and visual interpolation. Presentation does not include player input or the player interface.
- **Player input:** the keys and pointer actions of a person, and their mapping to client actions (D66). The word "input" alone means player input. The materials that a recipe, machine, or laboratory consumes are **recipe inputs**.
- **Player interface:** the player-facing layer of the client: the HUD, the screens, and the controls that a person uses (D65 to D67, D70). The word "interface" alone means the player interface. A protocol between programs is a **protocol** (for example the index protocol); the boundary for mods is the **public mod API**.

Examples illustrate what mods could do. They do not require every game to enable every system. This is an architectural specification, not a complete production schedule or a finished low-level API design. It does set the bar for the result: the goal in Section 3.1.

## 2. Decision register

| ID | Decision | Status |
| --- | --- | --- |
| D01 | Use Rust + Bevy. | Decided |
| D02 | Browser WASM online multiplayer is primary; desktop executable delivery is secondary, with native versus web-wrapper implementation open. | Decided |
| D03 | Multiplayer is a core requirement; design for native/browser interoperability. | Decided |
| D04 | The official game is a default mod on top of the engine. | Decided |
| D05 | Mods define game content and rules through the same public facilities as the default game. | Decided |
| D06 | Support a broad range of RTS mechanics, not arbitrary game genres. | Baseline |
| D07 | Include research, factories with recipe inputs and outputs, belts, and inserters. | Decided |
| D08 | Allow terrain excavation, filling, leveling, trenches, and earthworks. | Decided |
| D09 | Use a heightfield with one surface elevation per horizontal location. | Decided |
| D10 | No playable tunnels, caves, overhangs, or vertically stacked ground surfaces. | Decided |
| D11 | Store buried deposits separately from the visible surface; digging may yield resources. | Decided |
| D12 | Enable mod-defined prospecting, detectors, scanners, and research related to discovery. | Decided |
| D13 | Support underground infrastructure as networks, not traversable underground spaces. | Decided |
| D14 | Prefer simple, localized, low-computation simulation where practical. | Decided |
| D15 | Keep heavy simulation in Rust and expose a versioned mod API independent of Bevy internals. | Baseline |
| D16 | Start underground infrastructure with one logical layer and explicit connections. | Baseline |
| D17 | Store placed infrastructure at fixed elevation; later terrain edits change burial depth. | Baseline |
| D18 | Use authoritative server simulation. The networking library is lightyear (0.8, G13; evidence: `docs/measurements/m1-network-spike.md`; Section 6.10). Transport, terrain appearance, and numeric budgets remain open. The scripting language is selected (D34). | Decided / implementation open |
| D19 | Provide a default server index with a user-changeable URL and a self-hostable index protocol. | Decided |
| D20 | Servers advertise their game mod/version and provide download URLs for automatic client setup. | Decided |
| D21 | One server supports multiple independent rooms; players can create rooms and configure mod-provided rules. | Decided |
| D22 | Room creators can set player count, a short message, and an optional joining password. | Decided |
| D23 | Support creator-initiated start and automatic start when slots are filled, subject to mod policy; starting with empty slots is allowed when the mod permits it. | Decided |
| D24 | Mods decide whether and when late admission into unclaimed slots is allowed. | Decided |
| D25 | A claimed player slot belongs to that player for the entire match, including after departure; it cannot be reassigned. | Decided |
| D26 | Support open, blocked, closed, and claimed slot states; mods determine gameplay eligibility. | Decided |
| D27 | Slots represent participation and ownership, independently of spawning and starting locations. | Decided |
| D28 | Do not impose spawn radii, deadlines, resource requirements, or disconnect gameplay through the engine. | Decided |
| D29 | Target large maps, many players, tens of thousands of units, and high command rates from AI participants. Exact workload budgets require measurement. | Decided |
| D30 | Support non-player spectators, with an audience potentially numbering thousands. | Decided |
| D31 | Use separate spectator distribution infrastructure to keep viewer-dependent work away from simulation; exact deployment remains to be validated. | Baseline |
| D32 | Reuse open-source networking foundations; prefer permissive licensing suitable for future commercial distribution. | Decided |
| D33 | Libraries are publishable, reusable packages; mods and libraries may depend on other libraries. | Decided |
| D34 | Use shared sandboxed scripting plus declarative content for downloadable packages; Rust executes heavy engine operations. **Language: Rune 0.14.2** (selected by the MS milestone, 2026-11-16, `docs/reports/2026-11-16-scripting-selection.md`; the CEO retained Rune and granted no licence exception for Rhai the same day; G14 resolved). **Runtime built 2026-11-29, server side:** scripts run on the authoritative server only; a script reads the game through bounded queries and changes it through validated game operations; each call has an instruction, memory and operation budget; a fault never stops the server. Design and build record: `docs/superpowers/specs/2026-11-29-script-runtime-design.md` (API 0.2.19). | Decided (line unchanged); language: selected 2026-11-16; server runtime: Baseline (built 2026-11-29) |
| D35 | Resolve dependencies into exact version/hash lockfiles; one library version per game configuration initially, with side-by-side cache versions. | Decided |
| D36 | Seeded map-generation algorithms belong in optional libraries, not mandatory engine gameplay. | Decided |
| D37 | Use 3D assets and rendering; mods control camera, lighting, and presentation. Classic RTS view is expected, not enforced. Note (0.8): the definition of presentation in Section 1 makes this row wider: presentation now also covers audio, overlays, animation, effects, and visual interpolation. Player input and the player interface are not presentation. | Decided |
| D38 | Support very large maps and multiple maps per match, including client loading/switching. | Decided |
| D39 | Avoid arbitrary gameplay caps; practical hardware and operator budgets remain necessary. Economical small/medium hosting is a requirement. | Decided direction |
| D40 | Our server starts with SQLite; alternative servers may choose their own internals while respecting protocols. | Decided |
| D41 | Revised in 0.8 (G2) to the "server-in-process" form: saves live on a server. Solo play and local saves run against a local headless server, which is a separate process or a wasm module. `turts_client` never depends on `turts_sim`. Replays and version migration are secondary. **Form built 2026-11-29 (Baseline):** a separate child process. `turts_client --solo PACKAGE`, or the game menu of a native client started with no options, starts `turts_server` on 127.0.0.1 with free ports and stops it at exit; the server stops by itself when the client dies (`--exit-when-stdin-closes`). A wasm module stays a candidate for the browser. | Decided (revised 0.8, G2); local server form: child process, Baseline (2026-11-29) |
| D42 | Initially restore games using their exact mod versions rather than migrating to newer mods. | Decided |
| D43 | Development is agent-first; agents build and validate authoring/debug tools as concrete needs emerge. Note (0.8, G4): when tooling becomes a need, a modder-facing map or trigger editor is in scope (D71). There is still no precommitted large manual editor suite (Section 16.1). | Decided |
| D44 | First game: one-faction C&C-style test mod with three infantry types, one resource/harvester, tank, turret, command center, power station. | Decided |
| D45 | Mods can support conventional CPU-controlled opponents without GPU/model inference; external models may connect as players. | Decided |
| D46 | Reuse established RTS designs and suitable components, validating performance rather than inventing subsystems unnecessarily. | Decided |
| D47 | Conventional opponents use modular controllers, authored opening plans, reactive priorities, squad management, and small tactical state machines. | Decided |
| D48 | AI libraries provide reusable decision machinery; mods provide roles, game knowledge, priorities, and replaceable behaviors. Note (0.8, G8): the engine provides a Rust bot framework, exposed to all mods through the public mod API, before the script layer exists (Section 17.1). | Decided |
| D49 | Coordinate AI spending and unit assignments through shared priorities/reservations; recovery can interrupt an opening plan. | Decided |
| D50 | Use portable cryptographic player identities with locally held private keys and no central account dependency. | Decided |
| D51 | Recovery initially relies on the user's copied/saved private key; no central recovery service. Offer backup/import and optional encrypted export. | Decided |
| D52 | Allow an identity on multiple servers, but only one controlling session per claimed slot, with explicit session replacement. Note (0.8, G3): this rule blocks shared control of one slot by several people (Age of Empires co-op). The rule stays. A later decision can allow several sessions per slot as mod policy. | Decided |
| D53 | Provide a default package registry, independent registries, and direct package URLs; publisher keys are separate from player keys. | Decided |
| D54 | Desktop browsers with keyboard/mouse first; mobile/tablet support later; executable secondary. | Decided |
| D55 | Adopt the initial mod gameplay rules in Section 16.2. They are not engine-wide policies. | Decided |
| D56 | Adopt room administration defaults in Section 6.6, preserving permanent slot ownership. | Decided |
| D57 | Initial hosting benchmarks: 4 players/1,000 units/1 map; 8 players/5,000 units/2 maps; tens-of-thousands-unit stress scenarios. | Decided benchmark scope |
| D58 | Test small/medium matches on an initial 4-vCPU, 8-GB-RAM server allocation; measure performance and cost, not promise capacity. | Decided benchmark budget |
| D59 | User plans to grant a GCP service account so the implementation agent can provision and monitor VM tests. | Decided plan; access pending |
| D60 | Separate authoritative simulation, replicated state, and visual representations; detailed models/skeletons are not server simulation objects. | Baseline |
| D61 | Compile and validate mod assets before distribution; share resources and support rendering/animation detail levels. | Baseline; formats and tooling to validate |
| D62 | Evaluate instanced baked skeletal animation for mass infantry, rigid-part animation for vehicles, and individual animation where needed. | Baseline; implementation selected by measurement |
| D63 | Combine reusable high-level navigation with bounded local steering and localized terrain invalidation. | Baseline; navigation components remain candidates |
| D64 | Expand benchmarks to isolate rendering, animation, movement, replication, streaming, and their combined worst cases. | Baseline validation plan; thresholds open |
| D65 | Player control model: selection, control groups, smart command, and a per-unit order queue in the engine; mods give filters and defaults. A group order is accepted or refused per unit, with a reason for each refused unit (G6, option B). Seat: `ux-designer`; Second: `simulation-core-engineer`. | Decided line (G6 B); design Proposed (G16, G11) |
| D66 | Player input map on physical keys: named actions, mod default bindings, player rebinding, and the browser key-capture policy. Seat: `ux-designer`; Second: `web-platform-engineer`. | Proposed (G16, G11) |
| D67 | HUD model, line (a): the engine supplies UI widgets; mods supply layout and content (panels, tooltips, icons, cursors, command verbs). Design constraint (CEO, 2026-10-29): a mod can place any interface element at any screen position, at any size, with its own images, fonts, and cursors; the engine fixes no layout and reserves no screen region for the mod interface. Widgets are primitives (box, image, text, bar, button, list, grid, tooltip, cursor, minimap view), not a fixed HUD. Mod code does not paint pixels at run time (5.1, D15); when a mod needs a primitive the engine lacks, the engine adds it for all mods (4.3). Seat: `ux-designer`; Second: `mod-runtime-engineer`. | Decided line (G5 a) and constraint; design Proposed (G16, G11) |
| D68 | Camera controls (pan, zoom, edge scroll, bounds) in the engine; mods set constraints per D37. Refines D37. Seat: `bevy-rendering-engineer`; Second: `ux-designer`. | Proposed (G16) |
| D69 | Audio: playback, mix categories, and voice and alert limits in the engine; sound sets are mod content (extends Section 5.8). Seat: `bevy-rendering-engineer`; Second: `mod-runtime-engineer`. | Proposed (G16); formats open |
| D70 | Client shell: the split between shell-owned screens (identity, server browser, settings) and mod-owned screens (HUD, victory, score). Seats: `backend-engineer` (server side) with `ux-designer` (client side); Second: `game-designer`. | Proposed (G16) |
| D71 | Map tooling: a versioned map format in the public mod API, and an editor path when tooling becomes a need (D43 note). Seat: `world-engineer`; Second: `mod-runtime-engineer`. | Proposed (G16, G4) |
| D72 | Client-local persistence: key bindings, settings, and control groups are client-local data, not game saves (clarifies D41). Seat: `web-platform-engineer`; Second: `technical-director`. | Proposed (G16; relates to G2) |
| D73 | Order envelope: the order type is a content id in an open, engine-defined envelope, so mods can add orders without an engine change. The change goes in at the next network protocol version bump. Refines D15 and Section 6.10. Seat: `mod-runtime-engineer`; Second: `network-engineer`. | Decided line (G7 yes); design Proposed (G16) |
| D74 | Client interaction core: selection, control groups, the player input map (D66), and command composition live in a client part with no renderer dependency, which agents and bots drive headless. A T1 forbidden-edge test proves the missing edge. Seat: `technical-director`. | Proposed (G16) |

D65, D66, D67 and D70 name the `ux-designer` seat that G11 adds to the studio roster. The G numbers refer to the CEO decisions of 2026-10-29 in the gap register (`docs/research/review-2026-10/00-gap-register.md`) section 3. In a row with a "Decided line", the CEO decided the line; the design under that line is Proposed until its milestone spec passes gate 1. "Smart command" (D65) is the order that the client picks from the target under the pointer, for example gather on a resource and move on open ground.

The earlier suggestion of chunked voxel terrain is superseded by D09–D10. Underground utility placement does not reopen the voxel or underground-navigation scope.

## 3. Product goals and boundaries

### 3.1 Goals

**Decided (0.8, G1, CEO 2026-10-29):** the goal is "Build the Ultimate RTS engine." A mod must be able to reproduce the player-facing mechanics of the reference RTS games, within the terrain exclusions of 3.2 and D10 (no underground movement, no bridges with traversable space beneath), and a person must be able to play the default game with mouse and keyboard. The reference RTS games are StarCraft, Command & Conquer, Age of Empires 2, Warcraft 3, Supreme Commander, and Factorio-style industrial RTS games. Section 14 defines "player-facing mechanics".

The engine must allow mods to build games with different combinations of combat, resource collection, construction, manufacturing, logistics, research, terrain engineering, and utility infrastructure. A mod must be able to build a traditional RTS without a factory economy, and an industrial RTS without a separate engine.

The default game must exercise the public mod API. If a mechanic requires a privileged shortcut available only to the default game, either the engine needs a reusable capability or the mechanic must be implemented through the public mod API.

The browser WASM client is the primary product and must drive compatibility, loading, memory, rendering, player input, and usability validation from the start. Desktop delivery is secondary. A wrapper such as Tauri is a possibility, not a selected implementation or a guarantee of equivalent webview capability. A native Bevy client remains another option. Desktop browsers with keyboard and mouse are the initial target. Phones/tablets and mobile controls are deferred to a later phase. Exact supported browser versions, desktop executable OS support, and minimum client hardware remain open.

Use 3D assets and 3D rendering. Mods can control camera angle, motion constraints, lighting, and other supported presentation settings through the public API. The default game uses a classic RTS camera with the camera controls of D68 (Proposed); the classic camera is not an engine restriction (D37).

### 3.2 Explicit exclusions and deferred scope

- No Minecraft-style requirement to assemble buildings block by block. Buildings remain conventional RTS structures with footprints and foundations.
- No underground movement for units, caves, tunnels, or navigable stacked terrain.
- No simulated landslides, falling terrain, or structural collapse physics in the initial scope.
- No requirement for detailed pressure-based fluid simulation or physically realistic electrical simulation by default.
- No guarantee that arbitrary native plugins can run in a browser.
- Scale ambition is tens of thousands of units, many players, large maps, high AI command rates, and potentially thousands of spectators. Initial benchmark player counts and server allocation are settled in Section 13.2. Maximum supported scale, map dimensions, engine version, tick rate, frame rate, and client hardware remain open; ambition is not measured capability.
- No production commitment to all illustrative mechanics at the first release. This does not lower the bar of Section 3.1: mouse-and-keyboard play of the default game is a requirement, not an illustrative mechanic.

Bridges with traversable space underneath would introduce multiple ground surfaces and are outside this baseline. Flying units remain a possible RTS capability; their movement and rendering rules require a separate design and do not imply navigable underground terrain.

## 4. Architecture and ownership

### 4.1 Logical modules

| Module | Responsibility |
| --- | --- |
| Simulation core | Authoritative world state, entities, orders, fixed simulation ticks, transactions, gameplay systems |
| Presentation and player interface | Presentation (Bevy rendering, camera view, audio, overlays, visual interpolation); player input and the player interface (HUD, screens, controls). Terms: Section 1. Refined by D65 to D70 and D74 (Proposed) |
| Mod runtime and API | Content registration, behavior composition, event hooks, script execution, API versioning |
| Multiplayer | Commands, authority, validation, synchronization, session compatibility |
| Terrain and geology | Heights, materials, excavation/filling, geological queries, discovery state |
| Production and logistics | Inventories, recipes, transport, transfer systems, reservations |
| Utility networks | Nodes, edges, ports, topology, selected utility simulation models |
| Headless host | Executable reusing simulation without graphics |

**Baseline:** client-side package acquisition (Section 6.5) is split. Multiplayer owns the join handshake that fetches the server advertisement and lockfile. Mod runtime and API owns the package cache, hash verification, and loading; this is the host side of the module, not the script sandbox. Both run inside the trusted client shell (Section 6.13), not inside any mod.

These are responsibility boundaries, not a finalized crate layout. The simulation may use ECS internally, but must be runnable without a window or rendering plugins. Presentation consumes simulation state; visual meshes must not become the authoritative terrain representation.

### 4.2 Entity composition

Use capabilities and components rather than separate incompatible hierarchies for RTS units, factory buildings, and infrastructure. Illustrative compositions:

| Entity | Composed capabilities |
| --- | --- |
| Worker | Movement, inventory, gathering, hauling, construction or excavation orders |
| Smelter | Recipe input/output inventories, recipe processor, optional power consumer |
| Barracks | Production queue, resource cost rules, unit-spawn output |
| Research lab | Recipe input consumption, research contribution, optional power consumer |
| Turret | Targeting, weapon, optional ammunition inventory and power requirement |
| Pump station | Surface footprint, utility ports, pump behavior, optional power consumer |

Rust structs, traits, and implementation blocks provide encapsulation where appropriate; Bevy entities remain component compositions rather than class inheritance trees. Implementation should use clean, DRY code and four-space indentation.

### 4.3 Engine mechanisms versus mod policy

**Decided governing principle:** the engine enforces simulation integrity and exposes capabilities. Mods define gameplay policy. Default gameplay behavior belongs in the default mod or an optional reusable mod module. This applies across all domains below, not only admission and spawning. Platform resource budgets, identity, access controls, and explicitly agreed slot invariants remain engine responsibilities.

| Domain | Engine mechanisms | Mod policy and content |
| --- | --- | --- |
| Entities | Lifecycle, identifiers, components, queries | Unit/building definitions and capabilities |
| Movement | Navigation, collision, formation primitives, movement categories | Speeds, terrain permissions, unit-specific traversal |
| Economy | Storage, balances, reservations, transactions | Resource types, upkeep, population rules |
| Construction | Placement, footprints, progress, occupancy | Prerequisites, worker-built versus instant placement, costs |
| Combat | Target queries, damage events, projectile support | Weapons, armor, damage types, targeting restrictions |
| Abilities | Orders, targeting, timers, effects | Spells, mana, cooldowns, buffs, transformations |
| Progression | Prerequisites, unlocks, modifiers | Technology graph, hero levels, upgrade definitions |
| Visibility | Visibility queries and fog-of-war mechanisms | Sight ranges, stealth, detection, shared vision |
| Match rules | Players, teams, lifecycle, event hooks | Factions, victory conditions, diplomacy, modes |
| Player interface | UI primitives and controlled state access | Resource displays, command panels, tooltips, screens |
| AI | Queries and command submission | Build orders, economic priorities, army behavior |

D65 to D68 and D74 refine the Player interface row. Line (a) of G5 applies (Decided, D67): the engine supplies the widgets; mods supply layout and content (D67).

### 4.4 Separate simulation, replication, and presentation representations

**Baseline:** a gameplay entity has a compact authoritative representation, a selective network representation, and a client visual representation. These need not have one-to-one component or object layouts. The server must run without visual meshes, skeleton hierarchies, animation controllers, or cosmetic particle systems. It may load compact gameplay geometry and metadata derived from assets where rules require them.

For example, a tank can be represented by footprint, position, heading, turret angle, orders, and combat state on the server; permitted properties and events on the wire; and detailed meshes, attachments, tracks, recoil, and effects on the client. Animation does not determine authoritative hit timing or damage. Gameplay-relevant aim or timing must have explicit simulation data; cosmetic playback interpolates or follows that data.

Changing animation/detail levels, hiding an offscreen object, or switching the viewed map must not change gameplay outcomes. The mod API describes presentation capabilities without exposing Bevy render internals. Research and validation details are in Sections 13.3–13.9.

## 5. Mod system

### 5.1 Three extension layers

1. **Definitions:** declarative units, buildings, recipes, resources, technologies, maps, assets, and UI data.
2. **Composition:** combine built-in behaviors such as gathering, production, transporting passengers, gaining experience, and area damage.
3. **Scripts:** event-driven rules and custom behavior that cannot be expressed with definitions and composition alone.

High-volume operations such as pathfinding, inventory processing, transport movement, and production scheduling execute in Rust. Mods must not need to run a script for every unit or every transported item every frame.

### 5.2 Public API boundary

Mods target a versioned engine API rather than Bevy entity internals, scheduler details, or rendering implementation. Stable content identifiers and controlled commands/queries should cross that boundary. Script effects enter through supported simulation operations, not unrestricted mutable access to the entire world.

The default game has no private gameplay privileges. Reusable engine features may be added when needed, but must be exposed consistently to third-party mods.

### 5.3 Runtime and packaging

The scripting language is **Rune 0.14.2**, selected by the MS milestone (2026-11-16; the CEO granted no licence exception for Rhai). The accepted initial direction is one shared sandboxed script runtime for mods and libraries, with declarative data packages allowed without scripts. **Baseline (built 2026-11-29, server side only):** a Game package lists script files (`.rn`) in `exports.scripts` and asks for the capability `scripts.server`; the server compiles them into one script instance for each match; `turts-pack` compiles them too and reports the file and the line of each error; the script files are part of the package archive and its hash, so a script holds no secret; the client does not run scripts. Scripts in libraries shared by several packages are not built (design Section 13). Design: `docs/superpowers/specs/2026-11-29-script-runtime-design.md`; modder guide: `docs/modding/guide.md`, "scripts/". Rust is the engine implementation language, not the downloadable package format. Independently executable Rust/WASM modules are deferred pending a concrete need; host WASM compilation does not provide that runtime automatically.

Native Rust dynamic libraries are not the baseline public mod format because they do not meet browser parity requirements. Content packages and portable scripts are the preferred direction.

**Decided:** servers advertise the required mod and version and provide a URL for automatic download/setup. **Baseline package documents:** two documents exist. The *package manifest* is written by the package author; Section 5.5 owns its one field list. The *server lockfile* is produced by the server's resolver; Section 5.5 defines its entries. A package manifest states dependency version constraints and never holds its own hash, size, or download URL. Exact versions, content hashes, package sizes, and download URLs live once, in the server lockfile. The server advertisement (Section 6.4) names the game mod, its version, the required engine and network protocol versions, the lockfile URL, and the lockfile hash. Dependency resolution and loading follow Section 5.5. Archive format, publisher trust, registry protocol, override semantics, and cache implementation remain open; save migration is secondary. See Section 6.5 for the joining workflow.

### 5.4 Execution controls

The runtime must provide bounded script execution, controlled host capabilities, and useful errors. Scripts should respond to events such as production completion, research completion, discovery, and match lifecycle changes. The exact instruction, memory, and event budgets were open. **Baseline (built 2026-11-29; the numbers are the design's, refine them by measurement):** events in version 1 are `match_started`, `unit_spawned`, `unit_destroyed`, `production_completed`, `construction_completed`, `research_completed`, `node_depleted`, `outcome_changed`, `timer`, `area_entered`, `area_left` and `operation_refused` (a discovery event does not exist: discovery is not built); a call has 4,000 instructions plus 40 for each event, 16 MiB of memory growth, 256 operations and 64 queries; a fault drops the operations of the call and restores the state; three faults switch the script off, and a match whose rule is `Scripted` with no built-in defeat then ends as a Draw. Measured cost: `docs/measurements/script-runtime-crate.md` and `docs/measurements/script-runtime.md` (a shared computer, so upper bounds; no benchmark-machine figure).

Multiplayer sessions must verify compatible gameplay mods and versions. Cosmetic-only differences require an explicit distinction rather than assuming that an asset or UI mod cannot affect gameplay.

### 5.5 Libraries, publishing, and dependencies

**Decided:** libraries are first-class publishable/loadable packages using the same package system and script runtime as mods. A game mod selects content and composes optional libraries; both can depend transitively on other libraries. Libraries export functions, definitions, and explicitly registered behavior. Importing a library must not silently activate gameplay; the consumer registers or instantiates its behavior. Mutable state is isolated per match even when immutable code/assets are cached.

**Baseline:** a package manifest declares nine fields. They are: namespaced identity, version, package kind, engine API compatibility, dependency version constraints, exports/entry points, execution context (server, client, shared), requested capabilities, and license metadata. Resolve before a match starts. Reject missing/incompatible dependencies and cycles with actionable diagnostics. Then produce an immutable server lockfile. The lockfile lists every package, the root game mod included. Each entry holds seven fields. They are: package identity, exact version, content hash over the exact downloaded package bytes, package size, download URLs in preference order, execution context, and engine API compatibility. The client fetches the lockfile from the URL in the server advertisement and verifies it against the advertised hash. The lockfile entry is authoritative; a package whose manifest disagrees with its entry is a load error. Clients acquire the server's locked set rather than independently selecting newer compatible releases. Start with one version per library per configuration; caches and separate server configurations may retain several versions. Dependency order does not substitute for explicit simulation scheduling constraints. The concrete resolver, registry/publishing API, packaging format, and optional-dependency semantics remain implementation choices.

### 5.6 Seeded generation libraries

**Decided:** map-generation algorithms are optional libraries. The engine supplies seeded random streams, bulk terrain/material operations, queries, placement, and serializable map state. Libraries choose landscapes, deposits, vegetation, and optional start/accessibility policies. Mods can select, configure, combine, or replace generators; handcrafted maps require none.

Record seed, parameters, generator/dependency versions, and relevant engine compatibility together; a seed alone is insufficient for reproducibility. Do not give clients the data needed to regenerate secret deposits when secrecy is required. Server-generated permitted map state is the baseline approach in that case. Scripts should orchestrate bulk engine operations rather than requiring per-cell interpreted processing.

### 5.7 Registries and publishing

**Decided:** operate a default package registry, support independently hosted compatible registries, and allow direct package URLs. Registries provide discovery, metadata, and version listings; package bytes may be delivered by separate static hosting/CDNs. Players joining a server receive its exact locked package set automatically without manually configuring the originating registries.

Publisher signing keys are distinct from player identity keys. Automated publishing must not require a developer's player private key. Package signatures and hashes do not by themselves guarantee trustworthy behavior; the runtime sandbox remains required. Registry API, namespace ownership/conflict handling, signature formats, publisher enrollment/rotation, and trust UX remain implementation choices.

### 5.8 Compiled 3D asset pipeline

**Baseline:** mods provide standard model/animation sources plus metadata describing clips/states, material slots, attachment points, bounds, and separate gameplay footprints. glTF is the preferred interchange candidate; exact supported features and compiled formats remain open. Package publishing/build tools produce validated runtime assets rather than depending on expensive ad hoc optimization during a match.

The pipeline should support mesh optimization, levels of detail, texture compression, animation preparation, shared-resource deduplication, and machine-readable diagnostics. Preserve named turret pivots, weapon sockets, and other referenced nodes through optimization. Validate the compiled output against the pinned client importer, not only against the source format. An extension accepted by a glTF validator is not automatically supported by the chosen Bevy version.

Record compiler/version/settings and source-content hashes so compiled assets can be cached and associated with exact locked packages. Keep gameplay data independent of cosmetic quality variants. Tooling should report mesh/material counts, skeleton sizes, clip counts, texture memory estimates, and unsupported features; numeric budgets and warning/rejection policies remain to be measured. Agents should receive actionable structured errors and create representative test scenes through the same public workflow as third-party mods.

Candidate tools: [gltfpack](https://meshoptimizer.org/gltf/) for mesh/animation optimization and [Khronos glTF Validator](https://github.com/KhronosGroup/glTF-Validator) for format validation. Neither supplies the complete engine-specific asset pipeline.

## 6. Simulation and multiplayer

### 6.1 Shared simulation principles

Use fixed simulation ticks independent of rendering. Clients issue orders; authority validates and applies them. Headless operation enables repeatable scenarios, replay/debug tooling, and performance measurement.

Rust and ECS do not by themselves guarantee determinism or performance. Deliberate scheduling, randomness, and mutation rules remain useful for correctness and reproducible server tests; full deterministic client synchronization is not required by the selected authority model.

### 6.2 Authoritative server simulation

**Decided:** the server computes authoritative movement, combat, economy, terrain, and other simulation results. Clients submit validated commands and present permitted state. Selective replication, client interpolation, and immediate player-input acknowledgement are the baseline. The networking library is lightyear (D18, G13, Section 6.10); the transport remains open. Full deterministic client lockstep is not the chosen multiplayer architecture. Repeatable server scenarios remain useful for debugging but cross-platform full-world determinism is not required for synchronization.

**Decided (0.8, G9):** replays are a command log (Section 6.11). So the server simulation must be deterministic for one server build. The same server binary, the same locked package set, the same initial state, and the same command log give the same simulation results (invariant 15). This is a same-build server requirement only. It does not require cross-platform determinism, and it does not introduce client lockstep. Owner: `simulation-core-engineer`.

Economical small/medium hosting is a core requirement. Authority does not imply broadcasting all state or all entities every tick. Reuse proven RTS simulation techniques and compatible open-source infrastructure. StarCraft-style lockstep performance cannot be used as direct evidence of authoritative server hosting cost.

WebSocket is the transport in use since M1 (measured in `docs/measurements/m1-network-spike.md`, P1 to P8); WebTransport and WebRTC are candidates subject to library and browser validation. See Section 6.10. The networking crate is selected (G13); the transport is not.

### 6.3 State requiring synchronization

The chosen model must cover unit orders and outcomes, inventory and balance changes, production, research, terrain edits, geological depletion, utility topology and operating state, and mod-generated events. Discovery information must be scoped to the appropriate player or team.

**Decided (revised 0.8, G2, D41):** saves are server-side. Solo play and local saves run against a local headless server, which is a separate process or a wasm module; `turts_client` never depends on `turts_sim`. The form of the local server for the native client is a child process (Baseline, built 2026-11-29: `turts_client --solo` and the game menu; see D41). Server-hosted matches against bots are compatible with this scope. Key bindings, settings, and control groups are client-local data, not game saves (D72, Proposed). **Baseline save contract:** preserve authoritative state, slot ownership, and the exact server lockfile. Reconnection restores a player to their claimed slot; late joining can claim an eligible unclaimed slot only when permitted by the mod. Those behaviors are decided; snapshot/catch-up and crash recovery remain implementation work. Replay storage/offering is optional server functionality and secondary. Initially load exact mod versions rather than requiring migration; archive availability and engine-version compatibility still need handling. Browser package caches are not local game saves.

### 6.4 Discovery and hosting topology

**Decided:** the client connects to a configurable index that lists servers. Ship a default index operated by the project, but allow users to change its URL and communities to operate their own compatible index.

A server is dedicated to a game mod; it hosts multiple rooms rather than a single match. The working refinement is one exact mod/dependency set per server, with room-specific settings. **Baseline:** the server advertisement is the document a server publishes. It names the game mod, its version, the required engine and network protocol versions, the server lockfile URL, and the lockfile hash. The server lockfile is frozen for the server's lifetime unless an explicit versioned mechanism replaces it. Hosting unrelated game mods within one server has not been requested.

| Layer | Responsibility |
| --- | --- |
| Index | Discover servers and advertise compatible game offerings |
| Server | Publish the server advertisement, list rooms, authorize room creation, supervise matches |
| Room | Own configuration, creator/admin identity, access settings, slots, lifecycle |
| Match instance | Run isolated simulation for that room |
| Package host | Deliver mod/map packages; may be separate static hosting or CDN |
| Spectator distribution | Buffer and distribute permitted match state independently of player admission |

**Baseline operational design:** registration with expiring heartbeats, direct connection, and saved servers independent of index availability. An index outage must not terminate established matches. Listing metadata can include endpoint, mod/version, engine compatibility, region, occupancy, and spectator availability. Revalidate against the actual server advertisement on connection; the listing can be stale.

A room may exist before simulation and persist afterward for results or rematches. Room management and simulation need separate lifecycles. Separate worker processes per active match are a **recommendation**, not a selected deployment requirement. The aim is fault and resource isolation. World sharding across machines is not selected.

### 6.5 Automatic mod acquisition and admission preparation

**Decided user experience:** selecting a server/room should download and set up missing required mods without manual download or installation steps. The server supplies the content URLs; it need not serve package bytes itself.

**Baseline workflow:** fetch the server advertisement and lockfile → verify the advertised engine and network protocol versions against the client (the server's resolver has already proved each locked package's engine API compatibility) → compare the local cache against the locked hashes and list the missing packages whose execution context is client or shared → download each missing package and verify its hash before extraction → load an isolated session profile → complete admission/loading → obtain initial state and catch up if the match is running. The client never resolves versions itself; it takes the server's locked set (Section 5.5, D35). The client does not download server-only packages.

Use exact package hashes in addition to version strings. Permit side-by-side versions in the cache so joining one server does not break another; one version per library per configuration (D35). Packages must use the supported portable mod runtime, not arbitrary native installation scripts. Hash verification proves identity/integrity, not publisher trust. Sandbox downloaded scripts, constrain extraction and execution, and apply capability limits. Player identity and separate publisher keys are settled in Sections 6.13 and 5.7; detailed signature verification and publisher trust policy remain implementation work.

For browser clients, setup uses browser-managed storage; content delivery must support HTTPS and appropriate cross-origin access. Storage eviction and download failures require recoverable behavior. Incompatible engine requirements must yield a clear error; mod setup does not silently replace the client executable.

**Baseline:** the server lockfile is frozen at server level (Section 6.4); freeze each room's rule configuration for the running match unless an explicit versioned mechanism supports changing it. Download/setup and slot admission are separate phases; temporary reservations, loading timeouts, and the exact claim boundary require design so content preparation does not accidentally consume permanent slots.

### 6.6 Rooms, creators, and configuration

**Decided:** players can create rooms, choose player count, set a short message such as “Noobs only,” set an optional joining password, and configure rules exposed by the mod. The engine must not hardcode a specific RTS rule list.

**Baseline:** mods declare a settings schema with types, defaults, ranges, choices, labels, and validation. The client generates configuration controls; the server validates all submissions. Example settings such as teams, map, starting resources, research speed, and victory conditions are mod options, not universal requirements. Hosting limits constrain resource use without inventing gameplay rules.

Password checks occur server-side; passwords are not exposed in directory results. Protected rooms may remain listed. Unlisted invitations are an optional **proposal**, not a decided feature. Spectator access is a separate permission so a private match is not accidentally public.

The creator administers the room but does not supply the authoritative simulation host. Their departure must not inherently terminate a dedicated-server match. **Decided administration defaults:**

| Situation | Behavior |
| --- | --- |
| Creator leaves the lobby | Transfer administration to another connected human; close after a timeout if none remain |
| Creator disconnects during play | Match continues and their claimed slot stays theirs |
| Rule changes | Creator can edit before start; during-play changes require explicit mod support |
| Adding bots | Creator selects mod-provided bots for unclaimed lobby slots |
| Removing participants | Creator may remove participants before start; during-play moderation belongs to server operators |
| Everyone disconnects | Apply server-configured pause/save/shutdown policy; retain slot ownership on restoration |

Room administration is independent of player-slot ownership and does not grant control of another player's units. Transfer selection, timeout values, and exact permission messages remain implementation details. None of them may reassign an already claimed player slot during that match.

### 6.7 Match start and late admission

**Decided capabilities:** a creator may start a game, or it may start automatically when player slots are joined. A match may begin with empty slots. Mods determine which start policies/configurations are valid and whether late joining is permitted. The engine supplies lifecycle hooks and validated operations rather than universal minimum-player or auto-fill rules.

A short automatic-start countdown and optional readiness toggles were **suggestions only**. Neither is mandatory engine gameplay. Required clients must complete technical initialization before participating; the loading barrier and failure handling are implementation concerns.

Late admission can claim an eligible unclaimed slot, up to the room's configured capacity. It cannot replace a departed player. An empty slot need not remain eligible forever: the mod can block or close it for any supported gameplay reason. There is no built-in late-join deadline.

### 6.8 Slot state, identity, and ownership contract

**Decided:** a slot represents participation and ownership independently of a spawn location, faction, base, territory, or initial units. Those associations, if any, are defined by the mod. A slot may be claimed without creating anything in the world.

| State | Engine contract |
| --- | --- |
| Open | Unclaimed; eligible for a claim when room/match admission is permitted by the mod |
| Blocked | Unclaimed; unavailable until the mod reopens or permanently closes it |
| Closed | Unclaimed and permanently unavailable for the remainder of this match |
| Claimed | Owned by one player for the entire match, whether connected or disconnected |

Permitted match-time transitions: open ↔ blocked; open/blocked → closed; open → claimed through validated atomic admission. Closed and claimed are terminal for the match. Connectivity is a separate property: disconnecting, leaving, or reconnecting does not alter ownership. Room-admin privileges do not bypass this invariant. Lobby edits before match initialization require their own lifecycle semantics and cannot reset ownership in a running match.

The engine authenticates identity, prevents simultaneous duplicate claims, records ownership, and restores the correct player on reconnect. Use portable cryptographic identity as defined in Section 6.13; display names alone are insufficient. Spectating does not claim a player slot.

**Mod-owned policy:** whether joining is permitted, when unclaimed slots become open/blocked/closed, what joining creates or assigns, and how a disconnected player's entities behave. Queries for nearby entities, terrain, occupancy, or ownership are available but optional.

**Explicitly rejected as engine rules:** spawn exclusion radii, mandatory predefined start positions, nearby-building thresholds, resource availability requirements, spawn reservation zones, automatic late-join cutoffs, expansion-priority rules, and automatic AI takeover. These may exist in the default mod or optional mod modules. No human replacement or slot recycling is allowed within the match, even if a mod changes what happens to the disconnected player's assets.

### 6.9 Scale, command processing, and replication

**Decided ambition:** large maps with many players, tens of thousands of units, high APM from AI participants, and spectators potentially numbering thousands. These are target workloads, not measured capabilities. Exact simultaneous commander count and concentration of units remain open.

**Selected authority model / baseline replication:** authoritative commands and selective state replication. Interest is based on gameplay authorization and information needs, not only camera position. Off-screen owned units, production status, alerts, and minimap data may still be required; hidden enemy/deposit state must respect mod visibility policy.

Use reliable validated orders, prioritized movement updates, batched economy/research changes, versioned terrain chunk data, and compact transport/production representations. Do not assume every unit, belt item, or field must be transmitted every simulation tick. Spatial filtering is less effective when a large battle is visible to everyone; test that case explicitly.

**Proposed platform controls:** budgets for commands per tick, affected entities, pathfinding work, edits, script execution, observations, and queued work. Packet size is not a sufficient cost measure. Support group orders, batching, and persistent intentions. AI models operate asynchronously through controlled observation and command facilities; inference must not block the simulation tick. Budget values remain open and do not prescribe game balance or human-versus-AI rules.

### 6.10 Open-source networking reuse

**Decided:** reuse an existing open-source foundation rather than rebuilding transport/replication machinery from scratch. Favor permissive licensing compatible with potential commercial distribution; inspect pinned dependencies and required notices before shipping.

Shortlist recorded from the discussion:

| Candidate | Rationale | Status |
| --- | --- | --- |
| [Lightyear](https://github.com/cBournhonesque/lightyear) | Bevy-oriented transport and replication integration; current examined architecture uses Replicon | **Selected (0.8, G13)**, pinned `=0.31.0` |
| [Bevy Replicon](https://github.com/simgine/bevy_replicon) | Server-authoritative replication and visibility control | Not selected; comparison record |
| [Naia](https://github.com/naia-lib/naia) | Rust/native/WASM networking and protocol/replication facilities | Not selected; comparison record |

**Decided (0.8, G13):** the networking library is lightyear. Evidence: `docs/measurements/m1-network-spike.md` (lightyear 0.31.0, messages only, WebSocket; items P1 to P8 pass, including P1 licences permissive and P8 a wasm client in headless Chrome; the spike gate review kept lightyear). M1 to M3 are built on it. The transport remains open (Section 6.2).

The examined repositories expose permissive MIT/Apache licensing, but exact version compatibility and dependency licensing must be verified for each version change. No cited library establishes the target performance envelope. Transport reliability, serialization, and replication can be reused; game-specific relevance, authority, mod schemas, and simulation costs still require engine work.

**Baseline mod protocol design:** engine-defined message envelopes, stable content IDs, validated mod schemas, supported field types, visibility declarations, and bounded payloads. Downloading a mod that defines a unit or property must not require recompiling the engine client. Do not expose library-specific or Bevy-internal types as the public mod protocol.

### 6.11 Spectators and distribution

**Decided:** support non-player viewers. **Baseline proposal:** simulation publishes a bounded feed to a separate spectator service, which handles viewer connections and can distribute through additional relays. Audience growth must not create one additional feed or expensive query stream per viewer on the match server.

Use periodic checkpoints plus sequenced state changes and presentation events; an event-only stream is insufficient unless viewers reproduce a complete deterministic simulation. A joining viewer loads matching content, receives a checkpoint, and catches up. Relays may maintain read-only state and filter it by viewer needs. Replay retention, seek, and exact transport remain open.

**Decided (0.8, G9):** a replay is the command log of a match, with the exact server lockfile and the initial state. A server simulation re-simulates it with the same server build (Section 6.2) and publishes the result as a spectator feed. The re-simulation runs outside `turts_client` (a headless server process or a wasm module, as for D41); `turts_client` never depends on `turts_sim`.

Slow viewers, full relay buffers, and relay failure must not block match simulation. Export has a nonzero fixed cost; the goal is approximately bounded simulation-server work as the audience grows, not literally zero overhead. Relay provisioning and bandwidth must scale separately.

Viewer permissions and information policy belong to the mod/room configuration within server access controls. Possible modes include omniscient, delayed, or player-perspective views; none is universal gameplay. When delay or restricted perspective is selected, enforce it before unauthorized information reaches the viewer. Viewing must not consume or claim a player slot.

### 6.12 Multiple maps per match

**Decided:** a match can contain several maps (for example separate planets), including very large maps, with client loading and switching between them. This does not create stacked navigable terrain within a map.

**Baseline design:** match-level players, slots, configuration, lifecycle, and cross-map operations; map-local terrain, geology, entities, spatial queries, navigation, and visibility. Mods decide which progression, resources, and networks span maps. Use explicit map identifiers and cross-map references/transfers. Stream map/region presentation and permitted state so browsers need not keep every map fully resident.

Leaving a map changes the client's view, not automatically its simulation. Unobserved factories/combat may still affect the match. Sleeping or simplified simulation needs explicit semantics preserving gameplay. Map-level work isolation is a performance opportunity, not a commitment to distributed world sharding. Exact streaming, transfers, and inactive-map execution remain implementation work.

### 6.13 Server implementation and identity

**Decided:** our initial server uses SQLite. Third-party compatible servers may choose different databases and internal architectures; the required boundary is protocol behavior, not a prescribed persistence engine. Storage must not dictate the public gameplay API.

**Decided:** portable cryptographic identity independent of a central account service or server index. The trusted client generates and holds a key pair; a stable player identifier is derived from its public key. Display names are mutable labels, not authentication. Servers verify proof of key possession using a fresh challenge and signatures, then establish authenticated sessions. Use established authentication components and a reviewed protocol; algorithm, challenge/session binding, encoding, and wire details remain engineering choices.

Private keys never go to game servers, logs, or mod scripts. Keep signing and identity storage in the trusted client shell, outside the mod runtime. Store identity locally; browser storage alone is not a durable backup. At account creation offer copying/downloading the private key, explain recovery consequences, and support import in another browser/device. A password-encrypted export may also be offered. Recovery initially depends entirely on the user's saved key: losing every copy loses access to that identity; possessing the key permits impersonation. There is no central recovery service. Device enrollment and key rotation are deferred implementation topics.

Servers bind claimed slots, permissions, and saves to the verified identity and retain their own authorization and ban policies. Using the same identity across servers is linkable; a key proves continuity, not a unique human, since a user can generate another identity. Restoring a key restores identity access, not a local copy of server-owned saves.

**Decided session policy:** an identity may connect to multiple servers, but each claimed slot has at most one active controlling session. A second connection to that slot must explicitly replace the first; prevent simultaneous controllers. Exact takeover UX, session revocation, and spectator-session behavior remain implementation details.

## 7. Resources, production, and logistics

### 7.1 Resource representations

| Kind | Examples | Representation and behavior |
| --- | --- | --- |
| Abstract balance | Credits, gold, research points | Player/team-owned amount without physical location |
| Physical item | Ore, ammunition, machine parts | Stored in inventories, on transport systems, or in the world |
| Network quantity | Electricity, water, heat | Distributed according to the selected network model |

Mods may use any combination. A traditional RTS may use global balances; an industrial game may require physical deliveries; a hybrid may combine credits with local ammunition supplies.

### 7.2 Inventories and transactions

The engine provides capacity checks, filters, reservations, transfers, and consistent accounting. Mods define accepted items, capacities, access rules, and costs. Concurrent producers or haulers must not consume or reserve the same stock twice.

Different production policies are valid: charge when queued, reserve then charge when processing starts, or consume over time. Cancellation, refunds, interrupted production, output blockage, and destruction policies must be explicit rather than accidental side effects.

### 7.3 Production and factories

Recipes define recipe inputs, outputs, processing duration, eligible machines, and optional operating conditions such as power. The engine schedules execution and handles recipe input/output transactions. Shared primitives should support item production, unit production, and research contribution without assuming identical queue semantics.

### 7.4 Belts and inserters

Belts require item movement, lanes where enabled, junctions, occupancy, and backpressure. Mods define speed, connections, appearance, and permitted items. Inserters transfer between compatible endpoints with mod-defined reach, rate, filters, and stack size.

Baseline performance direction: use a specialized compact transport representation rather than assuming every belt item is a full ECS entity updated individually. Keep simulation and rendering separate. Exact belt segment representation, junction fairness, and update scheduling require benchmarks and design work.

### 7.5 Hauling and utility integration

Provide delivery requests, reservations, and routing primitives for worker or vehicle hauling. Mods define priorities and allocation policy. Factories and weapons may connect to utilities, but power consumption is not mandatory for every production entity.

## 8. Research and progression

Research is a prerequisite graph, not necessarily a strict tree: one technology may require several earlier technologies. Technology definitions are separate from player/team research state.

Mods define costs, prerequisites, research facilities, progression rate, and effects. Effects may unlock recipes, units, buildings, abilities, detectors, or numerical modifiers. Laboratories may consume physical items or abstract balances and may require power.

Research cancellation, parallel research, exclusive branches, repeatable technologies, team sharing, and modifier stacking are **open policies**, not fixed engine rules. Their APIs should be designed when concrete default-game needs are established.

## 9. Terrain representation and editing

### 9.1 Chosen model

The world has one ground-surface elevation at each horizontal location. Units cannot enter excavated underground volumes or stand on overlapping traversable ground surfaces. Excavation lowers the surface; filling raises it. Buildings are separate RTS entities, not terrain blocks.

Baseline implementation direction: a regular grid divided into chunks, with integer height steps and independent visual presentation. Grid resolution, vertical step size, smooth versus stepped rendering, and map dimensions remain open. Smooth rendering must not conceal movement or placement rules from the player.

### 9.2 Supported terrain operations

- Excavate individual cells or designated areas.
- Lower ridges or portions of a mountain to create a passage.
- Dig trenches and open pits.
- Add ground to form dirt walls or embankments.
- Level a site for construction.
- Extract resources from removed material when the mod permits it.

Expose operations as work orders that workers or machines can execute over time. Mods may also permit instant edits for creative modes, abilities, or map editing. Costs, range, tool requirements, hardness, and allowed materials are mod rules.

### 9.3 Authoritative edit transaction

Baseline sequence: request work → validate permissions, occupancy and costs → advance work → commit material removal/addition and associated resource accounting → invalidate dependent regions → update presentation.

Terrain is edited in simulation state, not by manipulating the visible mesh. Excavation and its resource yield must be committed consistently so the same removed material cannot be awarded twice. Filling consumes or otherwise accounts for material according to the mod’s policy.

### 9.4 Dependent systems

| System | Required response to terrain change |
| --- | --- |
| Navigation | Re-evaluate affected traversability, slopes, routes, and clearance |
| Placement | Re-evaluate footprints, flatness, and foundation validity |
| Visibility/combat | Refresh affected line-of-sight or firing obstruction data |
| Surface logistics | Re-evaluate support and connection rules for belts/pipes |
| Underground utilities | Recalculate burial depth and detect exposure or conflicts |
| Rendering | Update affected chunk geometry and associated visuals |

Avoid rebuilding the entire map after each edit. Batch and localize work where possible, while ensuring gameplay cannot exploit stale navigation or placement results. The precise scheduling and consistency rules are open implementation work.

### 9.5 Access and foundations

Deep pits need ramps or another mod-supported access method for ordinary units. Traversal limits may differ by unit type. Trenches can block some units while allowing others. Buildings need explicit slope, flatness, and foundation requirements. Digging under a structure may be forbidden, invalidate it, or trigger a mod-defined consequence; the engine should not silently pick one policy.

## 10. Geology, extraction, and discovery

### 10.1 Compact geological columns

Below each surface location, store material intervals rather than a full voxel volume. An example column contains 3 m of soil, then 5 m of rock, then a 3 m iron-bearing interval, followed by bedrock. Removing the upper layers exposes the next material without creating a subterranean space.

Baseline conceptual data: current surface elevation, remaining material intervals or equivalent depletion representation, and separate per-player/team knowledge. Geological coordinates must remain anchored to a stable world datum or otherwise account for edits; repeatedly measuring immutable deposits relative to the changing surface would incorrectly move them.

Filling adds material above existing remaining geology. It must not regenerate previously mined ore. Placed material has explicit provenance or yield rules sufficient to prevent unintended placement/extraction resource loops.

### 10.2 Prospecting mechanics supported by the API

| Mechanic | Possible mod behavior |
| --- | --- |
| Exploratory digging | Reveal material only when exposed |
| Prospecting drill | Sample below one location |
| Basic detector | Report approximate presence within a radius |
| Advanced scanner | Estimate material, depth, and extent |
| Research upgrades | Improve range, resolution, accuracy, or material coverage |

The engine provides geological queries and discovery records. Mods define equipment, operating costs, timing, uncertainty, and presentation. Random digging remains a valid discovery strategy when the game permits it.

### 10.3 Information secrecy

Actual geology and player knowledge are distinct. A UI overlay must not reveal undiscovered data. If competitive secrecy is required, authoritative hosting must also withhold hidden deposit data; hiding it only visually is insufficient. This requirement influences the multiplayer decision in Section 6.

## 11. Underground infrastructure

### 11.1 Representation

Underground infrastructure is a network of nodes and connections with optional spatial routes, fixed elevations, capacity, and operating state. It is not an excavated void, underground room, or navigable level. No underground unit navigation or terrain-volume meshing is required.

Begin with one logical underground layer. Depth/elevation metadata may support burial checks or gradient-sensitive rules without introducing multiple playable floors or a full multilayer underground editor.

### 11.2 Placement and connectivity

- Routes crossing in plan view do not connect automatically.
- Explicit compatible junctions establish connections.
- Different utilities may share a corridor if mod rules permit it.
- Surface buildings connect through defined ports.
- Route validation can inspect burial, clearance, terrain material, and placement conflicts.
- Initial elevation is derived from requested burial depth or route placement rules; once placed, it remains fixed unless explicitly relocated.

If terrain is lowered, a pipe becomes shallower or exposed. If terrain is raised, it becomes more deeply buried. Infrastructure does not automatically follow the moving surface. Mods decide whether exposure is allowed, damages the line, removes it, or requires repair.

### 11.3 Utility behavior

| Utility example | Suitable possible model |
| --- | --- |
| Electricity | Aggregate supply and demand per connected network |
| Water | Capacity-limited distribution with optional pumps |
| Sewage | Optional directional/gradient constraints |
| Heat | Supply, consumption, optional losses |
| Communications | Connectivity or capacity requirements |

Share topology and common mechanisms without assuming all utilities are interchangeable. A generic graph does not itself solve fluid distribution, pressure, congestion, or losses. Each supported simulation model needs explicit semantics. Initial scope should favor simple models; detailed physical behavior is optional future work.

### 11.4 Visualization and scheduling

Provide an inspection/placement mode that fades terrain and shows colored routes, junctions, building ports, and operational information. Mods define colors, symbols, and labels. A fully rendered underground environment is unnecessary.

Update connectivity when topology changes. Simulate utility operation at a suitable fixed cadence independent of rendering. Exact cadence and models remain open; lower update frequency must not introduce inconsistent resource accounting.

## 12. Cross-system invariants

These are baseline correctness requirements derived from the agreed mechanics:

1. The default game and external mods use the same supported gameplay API.
2. Terrain, inventories, deposits, research, and networks have authoritative simulation state independent of visuals.
3. Removing terrain cannot award its resources more than once.
4. Adding material cannot recreate depleted geological deposits.
5. Reservations and transfers cannot double-spend shared stock.
6. A change in terrain must notify every affected dependent system.
7. Underground infrastructure cannot create a second playable surface.
8. Network crossing and network connection are distinct operations.
9. Discovery state is separate from geological truth and scoped to the correct player/team.
10. Multiplayer compatibility includes gameplay mod versions and content, not merely engine version.
11. Claimed player slots cannot be reassigned or reopened during a match, including after departure.
12. Player slots do not inherently require spawn locations or world entities.
13. Mods determine admission and gameplay eligibility; the engine enforces identity, atomic transitions, access controls, and budgets.
14. Spectators do not claim player slots, and viewer backpressure must not stall simulation.
15. On one server build, a replay of a match's command log, with the same server lockfile and initial state, reproduces the match (0.8, G9). Test: the M11 replay check (Section 14).

## 13. Performance strategy

Prefer bounded work and compact representations: geological intervals instead of voxels, networks instead of underground scenes, localized terrain invalidation, compact belt storage, and event-driven scripting. Expensive work belongs in optimized Rust systems rather than per-object script callbacks.

Measure browser and native builds using representative mixed workloads. A scene with many stationary units is insufficient: include path requests, congested belts, production completion, terrain edits, visibility updates, and utility changes. Browser compatibility, memory, startup payload, script overhead, and network traffic all need budgets.

Initial workload and server-allocation budgets are agreed in Section 13.2. Numeric latency, bandwidth, and other acceptance thresholds remain **open** and must be set before performance claims or maximum world sizes are promised. ECS, Rust, or WASM alone does not establish a supported scale. Browser threading and graphics assumptions must be validated against the actual deployment matrix.

### 13.1 Reuse and economic hosting

**Decided:** assemble established RTS techniques and suitable reusable components; do not rebuild mature infrastructure without a concrete need. Evaluate licensing and integration before selection. Published proprietary-engine techniques can inform implementation without providing reusable source code.

**Baseline candidates to benchmark:** cache-friendly storage; event-driven wakeups; scheduled work; spatial indexes; hierarchical/group navigation and route reuse; localized terrain invalidation; compact transport lines; batched transactions; delta replication, quantization and interpolation; independent map/task parallelism with controlled shared state; per-package script profiling; lightweight room management and bounded spectator export. These are techniques to validate, not guarantees or a requirement to use every technique in every subsystem.

Avoid arbitrary player/map/entity caps, but enforce technical capacity and operator budgets. Finite hardware still has limits. Define small, medium, and stress workloads as benchmark scenarios rather than universal gameplay restrictions. Measure tick time including tail latency, memory, bandwidth, and hosting cost; include concentrated battles, mixed industry, multiple maps, terrain edits, bot commands, and multiple rooms. Keep automated performance regressions. Initial workloads and hardware allocation are agreed below; exact acceptance thresholds remain open.

Architectural references researched during discussion:
- [Planetary Annihilation architecture](https://www.forrestthewoods.com/blog/tech_of_planetary_annihilation_chrono_cam/): authoritative multi-planet simulation, changed-property replication, spectator distribution; adopting ChronoCam/replay history is not required.
- [Factorio belt optimization](https://www.factorio.com/blog/post/fff-176): compact transport lines and gap-based item movement.
- [Factorio independent transport groups and wakeups](https://www.factorio.com/blog/post/fff-364): parallel independent work and event-driven inactivity.
- [Deterministic simulation presentation](https://media.gdcvault.com/gdceurope2016/presentations/Salz_David_Deterministic_Simulation.pdf): lockstep background, not the selected synchronization design.

### 13.2 Initial hosting benchmarks and GCP testing

**Decided benchmark scope; these are test workloads, not engine or mod limits:**

| Scenario | Workload |
| --- | --- |
| Small | 4 players, 1,000 total units, one map |
| Medium | 8 players, 5,000 total units, two maps |
| Stress | Tens of thousands of units, concentrated battles, multiple maps, high command rates |

For small and medium matches use an initial allocation of **4 vCPUs and 8 GB RAM**. Measure actual CPU, memory, bandwidth, simulation latency, and hosting cost. These are agreed evaluation conditions, not a demonstrated performance guarantee. GCP machine family/CPU, region, disk, tick rate, run duration, player/bot mix, map dimensions, and pass/fail thresholds still need implementation-time specification for comparable results. Do not infer that multiple medium rooms fit this allocation until measured.

**Decided plan:** the user will grant a GCP service account so the implementing agent can set up and monitor VM tests. Credentials/access have not yet been supplied or verified in this discussion; no VM has been provisioned by this specification update. The implementation should use the granted project and permissions for reproducible deployment, load generation, telemetry, result collection, and test-resource cleanup. Record machine configuration and workload/package versions with results. Concrete cloud cost limits, VM lifetime, and provisioning parameters remain to be set when access is provided.

### 13.3 Research status and evidence boundary

The research recorded in this revision inspected published primary-source engineering articles, Bevy animation/instancing example code, Detour crowd header structures, and candidate-library documentation. No project benchmark, integration prototype, or full dependency audit was executed as part of this research. Published demonstrations establish techniques and reference implementations, not this engine's supported unit count or browser performance. Candidate repositories must be evaluated at pinned, mutually compatible versions before adoption.

### 13.4 Large-scale rendering and animation

**Baseline:** reuse meshes/materials, batch compatible objects, spatially organize render instances, and choose visual detail by projected size and visibility. A mod-controlled camera makes fixed-distance assumptions insufficient. Keep separate budgets for geometry, animation, shadows, transparent effects, and resource uploads.

| Content | Recommended path to evaluate |
| --- | --- |
| Buildings | Shared static meshes, with animated moving parts where required |
| Tanks and harvesters | Instanced geometry, independent turret/part transforms, suitable track/wheel material animation |
| Mass infantry | Instancing with baked skeletal clips/bone palettes evaluated on the GPU |
| Close-up or complex units | Flexible individual animation when required and affordable |
| Distant units | Simplified meshes, reduced animation detail, optional mod-appropriate strategic icons |

GPU skinning does not remove CPU animation-controller or transform-hierarchy work. [Bevy's Many Foxes example](https://bevy.org/examples/stress-tests/many-foxes/) shares model/animation assets while setting up individual animation players and transitions. It is a baseline to profile, not proof of mass-battle performance.

For the mass-animation path, evaluate precomputed clip bone transforms stored in GPU-readable data, with per-instance clip/time/speed/blend state. [NVIDIA's animated-crowd implementation](https://developer.nvidia.com/gpugems/gpugems3/part-i-geometry/chapter-2-animated-crowd-rendering) documents animation textures, instancing, variation, and LOD. Its historical native benchmark numbers must not become browser promises. Bone-palette baking is distinct from baking every vertex of every frame; compare memory, blending, attachments, and procedural pose needs before choosing a format. Do not force all units onto one animation path.

[Bevy's custom-instancing example](https://bevy.org/examples/shaders/custom-shader-instancing/) recommends built-in batching first and disables standard frustum culling because instance transforms are not represented by the base mesh bounds. A production implementation therefore needs correct spatial batch/per-instance bounds and visibility handling. Validate shadows, picking, attachments, animated bounds, and detail transitions alongside draw throughput. Copying a demonstration shader is not a complete crowd renderer.

Effects must have bounded emission, lifetime, distance/detail, and simultaneous-instance costs. Cosmetic effects may be reduced under load without changing combat. [Hanabi](https://github.com/djeedai/bevy_hanabi) is a GPU-particle candidate whose documented WASM path requires WebGPU. WebGPU as a requirement versus an additional WebGL fallback remains **open**; a fallback would need a compatible effects path and its own testing. No minimum browser/GPU capability is selected by this revision.

### 13.5 Simulation work reduction and visibility

**Baseline:** optimize frequently accessed data layout and reduce unnecessary work before relying on threading. Use spatial indexes for bounded local queries; sleep inactive production systems with explicit wake-up conditions; schedule strategic decisions and other suitable work independently of the rendering cadence. Gameplay accounting and temporal semantics must remain correct when systems sleep or use different update rates. Prevent per-unit/per-item script callbacks from becoming the default high-volume execution model.

[Factorio's optimization report](https://www.factorio.com/blog/post/fff-421) describes idle roboport wakeups and incrementally maintained radar coverage. These support evaluating event-driven inactivity and incremental visibility updates. Simple coverage counters do not by themselves implement terrain occlusion, stealth, or arbitrary mod sight rules; dirty-region invalidation must respect the actual visibility model.

[Factorio's transport-group parallelization](https://www.factorio.com/blog/post/fff-364) demonstrates both independent-group opportunities and shared-state/wakeup complications. Parallel tasks must have explicit ownership and synchronization boundaries. Rendering visibility cannot decide whether authoritative factories, combat, or movement run.

### 13.6 Navigation, steering, and terrain changes

**Baseline:** separate long-range routing from local motion. Evaluate hierarchical region/portal routes, cached/shared paths or flow fields for appropriate group destinations, and bounded-neighbour local avoidance. Flow fields share route guidance; they do not solve formations, congestion, deadlocks, or unique orders automatically. Avoid all-pairs nearby-unit queries.

[bevy_flowfield_tiles_plugin](https://github.com/BlondeBurrito/bevy_flowfield_tiles_plugin) is a Rust candidate with tiled cost/integration/flow fields, caching, and asynchronous route requests. Its documentation explicitly leaves steering to the game. Assess sparse residency, actor-radius classes, mutable terrain, cache growth, task integration, and compatibility before adoption; do not assume its full-world initialization strategy fits extremely large maps.

[Recast/Detour](https://github.com/recastnavigation/recastnavigation) is an implementation reference and possible component, not a selected backend. The inspected [Detour crowd header](https://recastnav.com/DetourCrowd_8h_source.html) separates path corridors, proximity queries, local boundaries, neighbour lists, and steering parameters. Bounded local data structures are useful patterns, not evidence that its crowd controller handles our stress workload unchanged. Dynamic obstacle support must not be confused with arbitrary terrain deformation support.

Queue path requests and cap per-tick work with explicit pending states. Version affected navigation regions after terrain edits; asynchronous results must be checked for staleness before use. Rebuild/invalidate locally, with defined temporary movement behavior while updates are pending. Bound route caches and invalidation work. These details must preserve valid movement rather than allowing units to traverse stale blocked terrain. Test shared destinations, unique destinations, repeated order changes, chokepoints, mixed footprints, and edits during movement.

### 13.7 Compact replication and large-world residency

**Baseline:** transmit permitted gameplay properties and meaningful state changes, not skeleton poses or individual cosmetic particles. Interpolate visual movement between snapshots; suppress unchanged data and prioritize updates within bandwidth budgets. Apply authorization/fog-of-war filtering before distance/detail filtering. Preserve offscreen owned-unit status, alerts, and other required information. Large battles visible to everyone remain the critical case where spatial interest offers little relief.

[Planetary Annihilation's published architecture](https://www.forrestthewoods.com/blog/tech_of_planetary_annihilation_chrono_cam/) is a reference for authoritative multi-planet state and changed-property curves. [Lightyear's examined README](https://github.com/cBournhonesque/lightyear/blob/main/README.md) documents Replicon-based world replication, browser transport support, interpolation, customizable serialization, and bandwidth priorities. These facilities do not supply our mod schemas or visibility policy. Do not assume whole-world client prediction/rollback is needed for a large authoritative RTS.

Illustrative bandwidth arithmetic, not a measured wire format: 5,000 units × 16 payload bytes × 10 updates/s = 800,000 bytes/s per receiving client before overhead. Measure actual encoded payloads, initial snapshots, resynchronization, and multi-client fan-out.

Treat coordinate precision, storage residency, navigation residency, and simulation scheduling as separate problems. Use explicit map/chunk identifiers, chunked data, streamed presentation assets, and independently tracked active simulation work. Rendering one map need not retain all other maps' visual resources. Unviewed maps continue gameplay where required.

[big_space](https://github.com/aevyrie/big_space) is a candidate for integer-grid/local-coordinate floating-origin rendering. It addresses large-coordinate precision, not automatic world streaming or economical simulation. Exact coordinate representation, chunk dimensions, streaming budgets, and loading behavior remain open. Avoid full-world allocation merely because coordinate ranges permit a huge world.

### 13.8 Benchmark expansion and acceptance evidence

Retain the agreed hosting workloads and allocation in Section 13.2. Add the following prototype scenarios; these are validation cases, not maximum mod limits or performance promises.

| Scenario | Required evidence |
| --- | --- |
| 1,000 / 5,000 / 10,000 animated units, then larger stress cases | Separate animation/controller CPU, render preparation, GPU frame time, memory and draw counts |
| Concentrated battle with shadows and effects | Worst-case visible cost, transparent overdraw and effect-budget behavior |
| Mixed models/materials/animations from several packages | Batching and memory behavior with representative mod diversity |
| Shared versus unique destinations; repeated commands; chokepoints | Path request latency, queue depth, movement/congestion outcomes and CPU cost |
| Terrain edits while units move | Local rebuild cost, stale-result rejection and correct movement |
| Idle and active factories/belts; multiple active maps | Wake-up correctness and simulation cost independent of the camera |
| Eight clients viewing a large battle; joins/reconnects | Per-client/aggregate bandwidth, serialization/fan-out cost and snapshot spikes |
| Map switching and distant coordinates | Streaming peaks, visual precision, bounded resident assets and continued offscreen gameplay |
| Combined combat, industry, edits, scripts and networking | Interaction costs and correctness beyond isolated subsystem results |

Use representative meshes, skeletons, textures, materials, effects, and camera views; a cube-only scene is insufficient. Record content hashes, dependency versions, browser/graphics backend, client CPU/GPU, server machine configuration, tick/update rates, and scenario parameters. Test a documented modest desktop/laptop client as well as a stronger GPU; exact hardware and frame-rate targets remain open.

Measure server tick distribution including p95/p99 and spikes, client CPU/GPU frame times, memory peaks, download/streaming sizes, bandwidth, and hosting cost. Set concrete pass/fail thresholds before claiming supported capacity. A headless GCP run cannot validate browser rendering; browser crowd throughput cannot validate server simulation. No benchmark was run for this document update.

### 13.9 Reuse and prototype selection gates

Start from stock Bevy shared assets/batching and representative animated scenes, profile the CPU and GPU separately, then compare the baked/instanced path where it addresses demonstrated costs. Keep room for an RTS-specific renderer without committing to unnecessary custom infrastructure. Navigation, particles, floating-origin support, and replication candidates remain replaceable behind engine-owned APIs.

Before selecting dependencies, pin a mutually compatible stack; inspect required licenses/notices; verify WASM and headless applicability; and test the required behavior with our scenarios. Final animation format, crowd renderer, navigation backend, WebGPU/fallback policy, update cadence, numeric budgets, and client minimums remain engineering decisions. Sources above document techniques or inspected candidate behavior, not a complete code audit or an endorsement of untested capacity.

## 14. Validation milestones

These milestones organize implementation risk and coverage of the goal in Section 3.1. They are not a committed delivery schedule. **Decided (0.8, G10, CEO 2026-10-29):** the order below, from the gap register (`docs/research/review-2026-10/00-gap-register.md`) section 4. The order follows dependencies. The content of each milestone after M3 is direction for its milestone spec and is Proposed until that spec passes gate 1. The token budget of the order is recorded in the gap register, not in this document.

**Player check (0.8, G10, G12).** Each milestone with a client has a check that a person can fail from the pixels with mouse and keyboard, with one exception: M7 is a budget check, red when a measured number is over its budget. QA0 and MS have no client and no player check. For M6 and M8 to M13, the producer writes the player check in the spec of that milestone before its gate. The `player` agent runs each player check, and a person runs it too; a person signs off (G12). When a milestone spec does not give an "Acceptance evidence" item, the producer writes it in that spec before gate 1.

**Release 1 finish line (CEO, 2026-11-28; Decided).** Three points. (1) A person opens a public URL in Chrome and plays one complete skirmish, alone against a bot or with a friend. (2) A modder makes a new game as a package with the public mod API and a written guide, with no engine edit (data, and since 2026-11-29 scripts). (3) Nothing blocks a later Steam release: the native client plays the same server and the same packages. The CEO also decided that the specs and the plans do not bind the build; the order of the table below stays as the full plan and does not bind release 1. Record: `vault/Decisions/2026-11-28 Finish line - one browser game, moddable, Steam later.md`. **State on 2026-11-29** (from the code and the reports; the README has the status table). *Done:* M1, M2, M3, QA0, M4, M4b, MS (language selected; server runtime built, D34), M6; MC, MP1 and MP2 delivered their capabilities, with no recorded acceptance by a person; the unit fog of war part of M5 (API 0.2.16). *Cut from release 1* (the rows stay in the table; no work until the CEO asks): MB as a milestone (the proof game `mods/outpost`, made from the guide, is the mod proof), M7 and M12 (scale), M8 (registry, index), M9 to M11 (rooms, slots, spectators, replays, saves), M13 (compiled assets), and the geological discovery part of M5. *Open for release 1:* the public address (a domain, a TLS certificate and one machine are not set up), the readiness probes of `docs/qa/cold-play.md` on the release game `mods/holdfast` (the buttons probe fails), and the final art and sound (placeholders; the CEO decided on 2026-11-29 that final 3D assets will come later from a 3D asset generator).

Terms of this section, one meaning each (source: gap register section 5, items 1 to 3):

- **Player-facing mechanics** (Section 3.1): what a player sees, controls, and is told: selection, orders, HUD, camera, feedback, and match flow. Internal rules alone are not player-facing mechanics.
- **Blind playtest:** a tester has only the build, the in-game guide, and the pixels. The test fails when the tester cannot find an object, an action, or a reason, or when 60 s pass with no sign of progress.
- **Completeness gate:** a CI check over a coverage matrix of the CORE items of the gap register. Each milestone spec must map each in-scope item to a named acceptance test and have a "Player path" section; the check also tests the dependency order.
- **Pixels-only driver:** a browser test driver that uses only pointer events, key events, and screenshots. Test bridges (for example `turts_ui`, `turts_move`) belong to the test oracle only.
- **QA0 fixture:** the fixture data of the completeness gate (`qa-lead` probe C1 in the gap register). The gate must be green on it and red on M1 to M4 as they stand.
- **Arrive as a group:** at rest, no two units overlap on screen, and every unit stands near the target.

M1 to M3 are done. Their acceptance column did not include a player check.

| Order | Milestone | Demonstration | Acceptance evidence | Acceptance a player can fail |
| --- | --- | --- | --- | --- |
| Done | M1 — Shared foundation | Browser client, authoritative headless server, one mod-defined unit | Browser joins a match and presents server results; secondary executable interoperability follows its selected packaging approach | None (done before 0.8) |
| Done | M2 — Mod API | Default mod plus alternative economy mod | Traditional global-balance economy and physical-item economy work without privileged default-game code | None (done before 0.8) |
| Done | M3 — Industrial loop | Mine → belt → factory → inserter → ammunition turret → research upgrade | Recipe inputs/outputs remain consistent under congestion, interruption, and cancellation | None (done before 0.8) |
| 0 | QA0 — Instrument and schema groundwork | The completeness gate and the pixels-only test driver go into CI before any new milestone is gated. Fix the two `turts-pack` validation defects. Open the schema for additive growth. Replace the "dependencies not supported at M1" refusal with a real library check. | Completeness gate in CI; driver/oracle split in CI | No client, no player check. CI gate: the completeness gate is red on M1 to M4 as they stand and green on the QA0 fixture |
| 1 | MC — Player control and client foundation | Player input map on physical keys, browser capture and focus, click, box, shift and type selection, control groups, camera pan, zoom, edge scroll and minimap click, order queue with stop, hold, attack and attack-move, selection and status visuals, health bars, refusal reasons, event and alert channel (including machine-problem alerts), team colours. HUD items: selection panel, command card and build menu, tooltips, production queue with progress bar, resource bar (D67). The minimap itself, with minimap click. Gather orders. The order envelope and per-unit group results (D65, D73). Flat-ground group movement: destination spreading, local avoidance, clean arrival, unreachable fallback. No terrain. | The producer sets it in the MC spec | Blind playtest: a tester with only the build completes the M3 industrial demo with mouse and keyboard; 40 units sent to one point arrive as a group |
| 2 | MP1 — Playable skirmish (Section 16.2) for two people | Lifts the three M3 validation rules that make 16.2 impossible. Construction with a placement ghost, power, damage and armour, engineer repair, rally, charge-over-time payment, teams, the match lifecycle and an outcome per slot, a victory and defeat screen, a minimal two-slot lobby (team, colour, ready). Automatic targeting; visible attack, hit, and death effects; cancel and refund of production and construction. On flat ground: MP1 does not include terrain (G15). | The producer sets it in the MP1 spec | Two people finish a match with mouse and keyboard; both build, power, and fight; both see the result screen |
| 3 | MP2 — First bot | A Rust bot framework exposed to all mods (G8, Section 17.1) drives a slot. Remembered sightings for bots and humans alike. | The producer sets it in the MP2 spec | A person finishes a match against a bot that builds at least one new building, trains units, and attacks at least once. This asks more than Section 17 ("competent enough for initial testing"); the MP2 spec resolves the difference |
| 4 | M4 — Terrain and geology | Excavate ore-bearing ridge and use opened passage. The draft is kept and amended per the gap register (section 4, row 4). | Correct resource yield, depleted deposits stay depleted, navigation updates locally | Ridge demo blind playtest |
| 5 | M4b — Group movement on terrain | Collision, push, chokes, slopes, cliff edges. Before any M7 or M12 number. | The producer sets it in the M4b spec | A group crosses the ridge passage without stacking or walking through walls |
| 6 | M5 — Discovery, with unit fog of war | Hidden deposit, exploratory digging, research-unlocked scanner; unit fog of war and last-seen state for humans and bots alike. Needs teams (MP1). | Each player sees only permitted knowledge; the networking model respects secrecy goals | A unit that fog hides from one player is absent from the screen of that player, while the other player sees it |
| 7 | MS — Scripting selection spike | Selects the scripting language and measures it on both targets. It does not build the full runtime. | For each candidate language, on both targets: script call cost per tick at a stated unit count, wasm download size added, and memory added; compared with the budgets the MS spec sets before the spike runs | No client, no player check. The decision is recorded with the measured numbers; the row is red when no candidate meets the budgets or when a number is missing |
| 8 | MB — Genre breadth | A StarCraft-like second mod from the public mod API only. Needs MP1, M5, M4b and MS. | The producer sets it in the MB spec | A person plays the StarCraft-like mod with mouse and keyboard through a blind playtest, and the modder built it with no engine edit |
| 9 | M6 — Underground utilities | Utility routes, surface ports, crossings, underground overlay | Crossings do not accidentally connect; terrain edits alter burial without moving infrastructure | The producer writes the player check in the M6 spec before its gate |
| 10 | M7 — Integrated workload | Combat, factories, belts, edits, utilities, scripts on both targets; fog on; player input latency measured | Measured performance against agreed budgets; no accounting or synchronization failures | p99 player input latency and bandwidth with fog on, recorded against the budgets (gap register F9) that the M7 spec sets; the row is red when a budget is over |
| 11 | M8 — Discovery and automatic setup | Alternate index, advertised mod, missing dependencies, side-by-side versions; main menu, profile, key-binding store | Join works without manual installation; bad/incompatible content fails cleanly | The producer writes the player check in the M8 spec before its gate |
| 12 | M9 — Multi-room lifecycle | Multiple rooms, password, creator settings, manual/automatic start; per-slot settings in depth, pause, speed, results | Isolated configuration and state; server validation; start policies supplied by mods | The producer writes the player check in the M9 spec before its gate |
| 13 | M10 — Slots without spawn assumptions | Identity first; start with empty slots, late claim, block/reopen/close, disconnect/reconnect; saves | Atomic ownership; no recycling; a test mod claims slots without spawning entities | The producer writes the player check in the M10 spec before its gate |
| 14 | M11 — Spectator isolation | Many simulated viewers, late viewer, slow/failing relay; defeated players observe; replays as a command log (G9) | Checkpoint catch-up works; player-slot counts unchanged; simulation cost stays within export budget; replay test: a replay of a command log reproduces the match on the same build (invariant 15) | The producer writes the player check in the M11 spec before its gate |
| 15 | M12 — AI and worst-case scale | Tens of thousands of units, concentrated battles, high-rate AI commands; the bot exists since MP2 | Measured CPU/memory/bandwidth; bounded work and fair technical admission under stress | The producer writes the player check in the M12 spec before its gate |
| 16 | M13 — Compiled assets and animated crowds | Representative default/mod assets through validation, compilation, shared rendering and animation detail paths | Browser CPU/GPU timings, correct culling/shadows/attachments/picking, bounded effects, and reproducible assets; compare stock and specialized paths | The producer writes the player check in the M13 spec before its gate |

Run the early rendering/navigation probes from Section 13.8 alongside foundation work; their position in this table does not defer performance validation until all other milestones are complete.

Representative combined scenario: workers excavate an ore-bearing ridge; belts carry ore to a factory; inserters supply a turret; a lab unlocks a detector; an army uses the opened passage; underground power or water serves the production site. Excavation over a buried line triggers the selected exposure policy.

Additional proposed validation: locked transitive libraries and conflict diagnostics; seeded generator reproducibility; two-map switching with activity continuing off-screen; server save/restart using exact package versions; agent-readable diagnostic scenarios. These extend the milestone list. A playable default mod against a conventional bot is no longer an extension: it is MP2.

## 15. Open decisions and dependencies

| Topic | What must be decided | Why it matters |
| --- | --- | --- |
| Game scale | Initial workloads and 4-vCPU/8-GB test budget settled; acceptance thresholds, detailed scenario mixes, map dimensions and ultimate capacity remain open | Determines measurable performance claims |
| Presentation | 3D/mod control and compiled-asset direction settled; select importer features, animation formats, crowd path, camera/lighting API (camera controls: D68, Proposed), audio (D69, Proposed; built as Baseline on 2026-11-29: music playlists with stingers, a button click, voice-line variety, effect voice limits; guide "Sound and music") and terrain appearance. The art and the sound of the release game are placeholders (CEO, 2026-11-29) | Determines asset compatibility, readability and rendering cost |
| Platform matrix | Desktop browsers/keyboard/mouse first; mobile later settled. WebGPU requirement versus WebGL fallback, exact browsers, minimum client hardware and executable OS targets remain open | Defines graphics capabilities and validation requirements |
| Navigation and residency | Select routing/steering components, region invalidation, coordinate representation, sparse storage and streaming budgets | Large coordinate ranges alone do not establish scalable worlds |
| Networking | Settled: authoritative server (D18) and the library, lightyear `=0.31.0` (D18, G13; evidence `docs/measurements/m1-network-spike.md`). The library choice is closed. Still open: transport (WebSocket in use; WebTransport and WebRTC candidates), schemas and update policies | Drives bandwidth, secrecy, hosting and reconnect implementation |
| Scripts | Language: Rune 0.14.2, selected by MS (2026-11-16). Server-side runtime, sandbox, budgets and determinism on one build: Baseline, built 2026-11-29 (design `docs/superpowers/specs/2026-11-29-script-runtime-design.md`; costs in `docs/measurements/script-runtime.md`). Open: scripts in the browser client (not planned: native/WASM consistency does not arise while no client runs a script), scripts in libraries, hot reload, budgets measured on a benchmark machine | Defines mod ergonomics and safety/performance boundaries |
| Player input | Input map on physical keys, default bindings, rebinding, browser key-capture policy (D66, Proposed) | A person must play the default game with mouse and keyboard (Section 3.1) |
| HUD | Decided line, design open: engine widgets, mod layout and content (G5 a, D67), under the D67 constraint (free placement, mod images and fonts, no pixel painting by mod code). Open: the widget set, the mod schema, image formats and size limits, the image reference form (D67 design, Proposed). Built since (Baseline, 2026-11-29): a widget set and a mod schema for the HUD (`interface/` in `docs/modding/guide.md`; `crates/turts_mod_api/src/interface.rs`); the design rows stay Proposed | Mods give the player interface without engine edits |
| Order model | Decided line, design open: per-unit acceptance of group orders with per-unit reasons (G6 B, D65); order type as a content id in an open envelope (G7, D73). Open: the queue, the envelope fields, and the protocol bump (D65, D73 design, Proposed) | Mods add orders; a group order does not fail for one unit |
| Fog of war | Unit fog of war and last-seen state for humans and bots (M5). Built (Baseline): authored fog, team sharing and bounded stale sightings (API 0.2.16, `docs/reports/2026-11-15-shared-visibility.md`), and a soft fog edge on the client (2026-11-29, `docs/measurements/fog-smooth.md`). Geological discovery is not built. Still no decision register row (needs decision: add one); Section 4.3 Visibility row and Section 13.7 hold the current text | Bandwidth figures without fog are an upper bound; players must see different things |
| Solo play | Form of the local headless server for solo play and local saves: a separate process or a wasm module (D41, revised 0.8, G2). Native client: a child process, built 2026-11-29 (Baseline); a wasm module for the browser stays open. Local saves are not built | A person wants to start a skirmish alone |
| WebGL fallback | Whether the browser client needs a WebGL fallback beside WebGPU; owner `web-platform-engineer`. See also the Platform matrix row | A person cannot play a game that does not start in a normal browser |
| Genre breadth beyond 16.2 | CORE player items of the reference games with no milestone yet. Heroes, spells with a target cursor, neutral creeps and shops: `game-designer` (mod policy) with `simulation-core-engineer` (engine mechanism). Strategic zoom: `bevy-rendering-engineer` (D68). Blueprints: `simulation-core-engineer`. Avatar control on keys: `web-platform-engineer` until the `ux-designer` seat exists (D66). The producer places each after MB | The goal names these games (Section 3.1) |
| Terrain grid | Horizontal resolution, vertical steps, chunk size, slope rules | Determines edit precision, navigation, memory, visuals |
| Production API | Express mod-selected reservations, payment, refunds and blocked outputs; do not impose one universal policy | Preserves accounting and mod freedom |
| Mod packaging | Concrete format/resolver, registry API and namespaces, overrides, trust, cache; registry topology and dependency locks settled. Open formats: content hash algorithm, identifier format, version scheme and constraint syntax, package kind values (including a cosmetic-only kind, Section 5.4), initial capability names | Required for a usable ecosystem |
| Utility scope | Initial network types and simulation models | Prevents a generic graph from hiding unresolved simulation work |
| Persistence | Server saves settled; solo play and local saves against a local headless server (D41, revised 0.8; native form: child process, Baseline 2026-11-29); client-local data (D72, Proposed); replays as a command log (G9); serialization, recovery and reconnect implementation open; migration secondary | Determines restoration contracts |
| Tools | Agent-first workflow settled; create tools iteratively from observed authoring/debug needs; a map or trigger editor when tooling becomes a need (D43 note, D71, Proposed) | Enables verifiable autonomous development |
| Default game | Roster and basic rules settled; names/art, numeric balancing, timings, placement constraints and edge cases remain. The release game is `mods/holdfast` (2026-11-28; placeholder art and sound), not the roster of Section 16.2 | Constrains the first playable release |

Additional open implementation choices: authentication protocol and key/session encoding; index API/versioning; content trust and caching; loading reservations and claim boundaries; room worker isolation; exact administration transfer/timeout behavior; spectator feed format and deployment; dynamic mod-state serialization. Portable identity and room-administration defaults are settled. The ownership and gameplay-policy decisions above are settled and should not be treated as open merely because implementation remains to be designed.

## 16. Agent-first development and initial game

### 16.1 Development workflow

**Decided:** AI development agents are expected to build the engine and mods. Tooling should emerge from their real implementation, testing, debugging, and profiling needs. Agents should track missing capabilities and create/test tools while building the game. Do not precommit to a large manual editor suite. When tooling becomes a need, a modder-facing map or trigger editor is in scope (D43 note, G4; D71, Proposed).

**Proposed initial foundations:** headless scenario execution, machine-readable API/package schemas, structured diagnostics, state inspection, and performance reports. These are recommendations, not a selected tool stack. Runtime game bots are separate from development agents.

### 16.2 First playable default mod

**Decided:** a simple C&C-style game to validate basic mechanics, with original content and one faction:

| Content | Initial scope |
| --- | --- |
| Human infantry | Rifleman, anti-vehicle soldier, engineer |
| Resource | One type collected from ore fields |
| Harvester | One gathering vehicle type |
| Armor | One tank type |
| Defense | One turret type |
| Base | Command center |
| Power | Electric/power station |

**Decided rules for this default mod only:**

| Mechanic | Initial behavior |
| --- | --- |
| Engineer | Repairs buildings and vehicles |
| Harvesting | Harvester collects ore and delivers it to the command center for credits |
| Command center | Produces units and manages building construction |
| Construction | Pay credits, select a valid site, then construction progresses over time |
| Electricity | Power stations supply electricity; insufficient power slows production and disables turrets |
| Combat orders | Move, attack, attack-move, stop, hold, and automatic targeting (stop and hold added in 0.8; CEO decision of 2026-10-29 on the gap register finding F3) |
| Victory | Last player or team with a surviving command center wins |
| Starting assets | One command center, one harvester, and enough credits to establish power |

These policies are mod-owned and replaceable, not mandatory engine rules. Concentrating production/delivery in the command center avoids additional initial building types. Dedicated barracks, factories, and refineries may be added later. Names/art, statistics, timings, costs, repair accounting, construction restrictions, power-shortage multiplier, and simultaneous-destruction edge cases remain to be specified during implementation. Industry, research, excavation, utilities, and multiple-map demonstrations may be separate follow-on scenarios; their engine scope remains intact.

**Note (0.8, G10):** MP1 (Section 14) is the milestone for this mod. MP1 lifts the three M3 validation rules that block it (gap register F5). The rules are in `crates/turts_mod_runtime/src/content_m3_validation.rs`: "weapons must be static", "a unit with health requires removal", and "a unit with a queue cannot be removed". With these rules, a tank cannot fire and a command center cannot be destroyed, so the victory rule above cannot fire. MP1 adds construction, power, damage, repair, and the match lifecycle.

## 17. Conventional AI opponents

**Decided:** mods must be able to offer basic conventional CPU-controlled opponents for playable games and manual testing. They need no GPU, LLM, or other model inference and need only be competent enough for initial testing. External model-based opponents remain possible through the player protocol.

### 17.1 Engine, library, and mod responsibilities

**Decided architecture:** reusable modular controllers, authored opening plans, reactive priorities, and small tactical state machines. Libraries provide the decision machinery; mods provide game knowledge, unit/building roles, economic requirements, strategic priorities, and composition targets. Mods may replace the entire opponent or reuse selected pieces. The engine does not prescribe a strategy and a universal bot is not expected to infer arbitrary mechanics automatically.

**Decided (0.8, G8):** the engine provides a Rust bot framework that is exposed to all mods through the public mod API. The default mod gets no private bot path (Section 5.2). The framework is the decision machinery until the script layer exists (D34, MS); libraries and mods still supply game knowledge, roles, and priorities (D48). Owner: `ai-engineer`. Milestone: MP2.

**Baseline execution integration:** bots run on the authoritative server through bounded observation and validated command facilities. Normal movement, targeting, combat, and other high-volume order execution remain in engine systems. Strategic decisions need not run every simulation tick. Exact scheduling and resource budgets require benchmarks. This architecture requires no GPU, model inference, training, or sophisticated search.

### 17.2 Controller composition

| Controller | Responsibility |
| --- | --- |
| Opening/strategy | Follow mod-authored opening plans and conditional priorities; allow recovery to override the opening |
| Economy/construction | Maintain mod-defined income and operating conditions, replace losses, propose construction |
| Production | Fill mod-defined desired army composition subject to prerequisites and available resources |
| Squad/task management | Allocate units to scouting, defense, assembly and attack missions |
| Tactical state machines | Assemble, move, attack, defend, regroup or retreat based on mod-supplied conditions |
| Shared coordinator | Resolve competing spending requests and unit assignments using priorities, budgets/reservations, and pending tasks |

**Decided:** coordination is essential. Economy, production, and construction must not independently spend the same resources or issue conflicting assignments. A destroyed harvester can trigger recovery rather than leaving an opening script blindly pursuing its next step. Controller requests ultimately pass through the engine's transaction and command validation mechanisms.

For the first mod, the accepted behavioral direction is to maintain power and harvesting, replace harvesters, produce an army, defend, scout as needed, gather squads, attack, and recover. Exact thresholds, composition, tactical sophistication, and difficulty settings remain mod implementation choices.

### 17.3 Knowledge, profiles, and diagnostics

Baseline recommendation: use ordinary command validation and visibility-limited observations, with remembered past sightings distinct from current enemy truth. Any special knowledge or economic advantages must be explicit mod policy. Detailed observation/memory API, difficulty design, named profiles, and bot registration remain open; creators selecting mod-provided bots for unclaimed lobby slots is decided.

Proposed development aids: pending-task inspection, rejected-command reasons, decision traces, and headless bot scenarios. Testing controllers with privileged world-edit access are distinct from ordinary opponents. A single balanced profile is a proposed first implementation; support for additional profiles must not force all mods to use the same strategies.

### 17.4 Participants and slots

Creators may assign mod-provided bots to unclaimed lobby slots. Bot controller identity and runtime representation remain implementation details; human-owned match slots must not be recycled. Lobby removals are pre-match administration and do not reopen claimed slots in a running match. Optional temporary control of a disconnected human's assets remains mod policy; no automatic human-to-bot takeover is imposed.

## 18. Next design step

The core product decisions let prototypes start, but before 0.8 they did not cover player control. Settled: identity/recovery, registry topology, browser-first delivery with the desktop executable secondary (D02, D54), initial mod rules, administration defaults, bot architecture, the networking library (G13), and hosting benchmarks. Not yet designed: the player control model, player input, HUD, camera controls, audio, client shell, map tooling, client-local persistence, the order envelope, and the client interaction core (D65 to D74; D65, D67 and D73 carry a decided line, the rest are Proposed). The next step for release 1 follows the finish line in Section 14 (CEO, 2026-11-28): the public address, the readiness probes on the release game, and the final art; the order of the Section 14 table is the full plan. The research-backed baseline now separates simulation/network/render data, introduces compiled assets, and specifies scalable animation, navigation, work reduction, and residency directions (Sections 4.4, 5.8 and 13.3–13.9). Build early browser crowd and navigation probes with representative content, compare stock and specialized paths, and test the combined workload. The scripting language was selected through the MS spike (G14; Rune, 2026-11-16). Select the browser graphics baseline through these prototypes; define measurable acceptance thresholds. Implement the public mod API against the first playable mod (Section 16.2) until a person can play it with mouse and keyboard (Section 3.1). GCP VM setup/monitoring can proceed when the promised service-account access and concrete test configuration are available. Terrain precision, serialization, scheduling, dependency selection, and numeric budgets remain engineering selections to validate, not universal gameplay policies.

Reference designs: [Blizzard's original StarCraft AI documentation](https://classic.battle.net/scc/faq/aiscripts.shtml), [StarCraft II authored build options](https://news.blizzard.com/en-gb/article/10053042/patch-2-0-4-now-live), and [OpenRA bot module documentation](https://docs.openra.net/en/release/traits/). OpenRA's modular approach is an architectural reference, not a decision to import its code or require its engine. The original C&C team/trigger approach informs squad missions; it is not assumed to describe every C&C title. Code reuse requires separate dependency/license evaluation.

### Revision history

- **0.1:** initial architecture through terrain, geology, and underground infrastructure.
- **0.2:** configurable discovery, automatic mods, multi-room servers, creator settings, late admission, permanent slot ownership, slots independent of spawning, mod-owned gameplay policy, scale targets, networking shortlist, and spectator distribution. Rejected slot recycling and engine-imposed spawn eligibility rules; retained implementation recommendations as nonfinal.

- **0.3:** publishable libraries and dependency locks; shared scripting direction; library-owned seeded generation; browser-first 3D presentation; multiple large maps; authoritative economical hosting and established-technique reuse; server-owned SQLite/persistence boundaries; agent-first tools; initial C&C-style roster; conventional bot requirement with detailed design still proposed.
- **0.4:** accepted modular conventional opponent architecture, authored openings and reactive recovery, game knowledge supplied by mods, shared resource/unit coordination, and tactical state machines. Retained identity, profiles, knowledge APIs, difficulty, and other integration specifics as open or baseline proposals.

- **0.5:** portable identity and user-key recovery; one controller per claimed slot; registries and separate publisher keys; desktop-browser-first device scope (D54); validated default-mod rules; room administration; initial small/medium/stress benchmarks and 4-vCPU/8-GB allocation; planned user-provided GCP service account for VM setup/monitoring.
- **0.6:** incorporated researched asset compilation, scalable rendering/animation, simulation work reduction, hierarchical/shared navigation plus local steering, compact replication, coordinate/residency separation, candidate components and primary-source links. Expanded browser/server and combined-workload benchmarks; retained unselected libraries, graphics fallback policy and numeric targets as open. No prototype or benchmark results are claimed.

- **0.7:** merge of the studio's 2026-10-26 revision onto 0.6: two package documents named, the package manifest (field list owned by 5.5) and the server lockfile (one entry per package, hashes live there only); the 6.5 workflow takes the server's lockfile instead of resolving versions, checks execution context, and verifies hashes before extraction; side-by-side versions named as a cache property (D35); client-side acquisition split between multiplayer and mod runtime (4.1); open manifest formats listed in Section 15; 6.4 names the server advertisement. The studio agents found the original defects in the first gate review of 6.5.

- **0.8:** records the CEO decisions of 2026-10-29 on the full spec review against the goal "Build the Ultimate RTS engine" (gap register `docs/research/review-2026-10/00-gap-register.md`, decisions G1 to G16). G1: the goal sentence in 3.1, with the terrain exclusion clause (Decided). G2: D41 reopened in the "server-in-process" form; `turts_client` never depends on `turts_sim`. G3: note on D52 (shared control). G4: note on D43 and 16.1 (editor when tooling becomes a need). G5 to G7 and G16: new decision register rows D65 to D74 with seats; D65, D67, and D73 carry a decided line (G6, G5, G7) and a Proposed design; the other rows are Proposed. Invariant 15 (replay on one build). Section 16.2 order list adds stop and hold (CEO decision, 2026-10-29). D67 design constraint: free placement of mod interface elements with mod images and fonts, no pixel painting by mod code, line (a) kept (CEO decision, 2026-10-29). Section 15 rows for solo play, WebGL fallback, and genre breadth beyond 16.2. G8: Rust bot framework for all mods (D48 note, 17.1). G9: replays as a command log, with a same-build server determinism requirement (6.2, 6.11). G10 and G15: the milestone order in Section 14 (QA0, MC, MP1, MP2, M4, M4b, M5, MS, MB, M6, M7, M8 to M13; M1 to M3 done), each row with a client has an acceptance a person can fail, M7 is a budget check, QA0 and MS have no player check; MP1 has no terrain. G11 and G12 are roster and process decisions, recorded in the gap register; Section 14 records the G12 sign-off by a person. G13: lightyear selected (D18, 6.2, 6.10, 15); the transport stays open. G14: the scripting language stays Open until the MS spike. Text fixes: one meaning each for "presentation", "input", and "interface" (Section 1); lower-bar sentences in 1, 3, 14 and 18 rewritten; the delivery wording in 18 that contradicted D02 removed; Section 15 rows for player input, HUD, order model, and fog of war; Section 16.2 note on MP1.

- **0.9 (2026-11-29):** records the release 1 finish line (CEO, 2026-11-28) in Section 14, and the build state of 2026-11-29. The scripting language is Rune and the server-side script runtime is built (D34, 5.3, 5.4, 15: Baseline, built 2026-11-29; D18 no longer lists the scripting language as open). The native solo form (D41) was already recorded. Section 15 notes for fog of war, HUD, audio and the default game. No Decided line changed its meaning.

---

Source of record: the project conversation and the user's request to incorporate the subsequent large-scale 3D/RTS research. Version 0.9 adds the release 1 finish line (CEO, 2026-11-28) and the build state of 2026-11-29. Version 0.8 adds the CEO decisions of 2026-10-29 on the full spec review. Version 0.7 preserves prior decisions and records the research recommendations as a working baseline, with unresolved choices explicitly identified. Linked primary sources support techniques and candidate behavior; they do not establish this project's capacity. Test budgets are not measured guarantees; no benchmarks, cloud access verification, or resource provisioning were performed by this update.
