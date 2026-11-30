# Play TuRTS

This page has all the ways to play the games of this repository. The short form is in the [README](../README.md#quick-start).


**Linux and WebGPU.** Chrome on Linux does not offer a WebGPU adapter by default. The play script starts Chrome with
`--enable-unsafe-webgpu --enable-features=Vulkan --use-angle=vulkan`. If you open a printed URL in a Chrome that you
start yourself, use the same flags, or the game does not start.

## The match host: the way that the public site works

The match host is a small Python 3 program. It shows a landing page with one card for each game and two buttons,
"Play against the computer" and "Play with a friend". For each match it starts one `turts_server` process, and it
stops that process when the match ends. [scripts/host/README.md](../scripts/host/README.md) has the design, the options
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
[scripts/host/README.md](../scripts/host/README.md) ("Deploy on a server in three commands").

## The desktop folder: no server, no web address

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

## The older demo scripts (still work)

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
[package guide](../mods/skirmish/README.md).

**Common controls.** Click a unit or drag a box to select. Right-click the ground to move. Move the camera with the
arrow keys or the screen edge, and zoom with the mouse wheel. The keys of Holdfast are in
[mods/holdfast/README.md](../mods/holdfast/README.md).

### Quarry Ridge: dig a passage for a mixed army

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

## Run a server yourself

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

## The game packages

| Package | Role | What it is |
| --- | --- | --- |
| `hvm` | **The release game** (working title: Humans against Machines) | Two factions, Humans and Machines, picked on the landing page. Gather metals, build, train infantry and vehicles, destroy the enemy command centre. 41 models with turrets that turn, weapons in the hands, walk clips, build sites and wrecks; portraits, HUD images, sounds. The computer plays both factions. The rules are in the package: [guide](../mods/hvm/README.md), [design](../docs/superpowers/specs/2026-11-29-humans-against-machines-design.md). `hvm_rules` is the earlier rules-only form of it. |
| `holdfast` | The first release game; now a test and demo game | A short castle skirmish for one person against the computer, or two people. Build up, hold the first attack, destroy the enemy castle. Fog of war. About 8 to 15 minutes. [Guide](../mods/holdfast/README.md) |
| `outpost` | The scripted proof game | Made from the template by following the modding guide. Two resources, three fighting units in a triangle, two key buildings, and a script: hold the hill in the middle for 180 seconds to win. [Guide](../mods/outpost/README.md) |
| `template` | The start for modders | The smallest complete game, with a small script. Copy it. [Guide](../mods/template/README.md) |
| `skirmish` | Older package; test and demo | The first playable skirmish. It stays as a test fixture. [Guide](../mods/skirmish/README.md) |
| `quarry_ridge`, `terrain_stockyard_ridge`, `quarry`, `terrain_stockyard`, `utility_yard` | Demo packages | Terrain work, and underground power lines (press U). [quarry](../mods/quarry/README.md), [terrain_stockyard](../mods/terrain_stockyard/README.md), [utility_yard](../mods/utility_yard/README.md) |
| `forge`, `base`, `stockyard`, `muster` | Demo packages | A factory with belts and a press; a harvester economy; timber only, for the public bot interface ([guide](../mods/stockyard/README.md)); a larger development scene with an in-game guide (F1) |
| `showcase_bots`, `showcase_combat`, `showcase_economy`, `showcase_factions`, `showcase_industry`, `showcase_research` | Showcase packages | One small package for each feature group of the API (bots, combat, economy, factions, industry, research effects). |
| `acme`, `cedar`, `haul`, `visibility_probe` | Test packages | Used by the tests. |

All 25 packages pack with the current `turts-pack`.

In the menu client the result screen, the failure screen and the lost-connection screen have a "Back to menu" button. It
stops the local server and shows the menu again in the same window and process, so you can start another game.
(`--solo` has no menu: those screens keep the "Reload" button, which starts the program again.)

