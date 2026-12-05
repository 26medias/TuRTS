# Make your first game

This guide shows how to make a new game as a data package. You write text files.
You change no engine code. You use the public mod API only. A game can also have a script: a small
program that the server runs during the match (see "scripts/" in the reference).

You will copy `mods/template`, change it, pack it with `turts-pack`, and play it in the browser
against the computer. `mods/outpost` is a finished example. The author made it by following this guide.

## Contents

Part 1, the first game:

- [0. What you need](#0-what-you-need)
- [1. Copy the template](#1-copy-the-template)
- [2. Rename the package](#2-rename-the-package)
- [3. Change a unit's numbers](#3-change-a-units-numbers)
- [4. Add a second fighting unit](#4-add-a-second-fighting-unit)
- [5. Change the map](#5-change-the-map)
- [6. Change the bot](#6-change-the-bot) (and the computer on a map with fog of war)
- [7. Pack it](#7-pack-it)
- [8. Play it](#8-play-it) (in the browser, with no server, with two bots)
- [9. Run many matches fast](#9-run-many-matches-fast)
- [10. Going further: what `mods/outpost` adds](#10-going-further-what-modsoutpost-adds)

Part 2, the reference (one section for each file kind):

- [manifest.ron](#manifestron), [units/](#units), [production/](#production), [orders/](#orders),
  [resources/](#resources), [nodes/](#nodes), [combat.ron](#combatron), [Damage in one tick](#damage-in-one-tick), [Combat mechanisms of API 0.2.26](#combat-mechanisms-of-api-0226),
  [Research effects](#research-effects-api-0231)
- [Logistics that a player builds](#logistics-that-a-player-builds-api-0228) (drill, belt, arm: `mods/showcase_industry`),
  [Ground survey, props, site look and wreck](#ground-survey-props-site-look-and-wreck-api-0228)
- [interface/](#interface) (with hints, the placement ghost, alerts and notices), [input/](#input),
  [maps/](#maps), [match.ron](#matchron), [bots/](#bots), [visuals/](#visuals), [assets/](#assets),
  [Sound and music](#sound-and-music), [effects/](#effects)
- [scripts/](#scripts) (events, queries, operations, limits, faults, the seed, messages and objectives)

Part 3, when something goes wrong:

- [Common mistakes](#common-mistakes): the real messages of `turts-pack`
- [Checks the packer does not make](#checks-the-packer-does-not-make)

Read these pages for detail. This guide does not repeat them:

- [Damage and armour](damage.md): the combat table, armour curves, upgrades.
- [Weapon range](../mod-api/weapon-range.md): `Centre`, `Surface`, and `TargetSurface`.
- [Map environment](../mod-api/environment.md): `environment` and `ground.overlay` of a map.
- [Lobby start policies](../mod-api/lobby.md): the `start` field of `match.ron`.

## 0. What you need

- The `turts-pack` program (the packer). It checks a package and writes the archive.
- The `turts_server` program (the host) and the browser page (a `dist` folder).
- A Chrome with WebGPU for the browser game.

Build them as the README says in "Run a server yourself" (`cargo build --release -p turts_server --locked`,
`cargo run --release -p turts_pack --bin turts-pack --locked -- DIR`, and `trunk build --release`
in `crates/turts_client_web`). A prepared folder has `bin/turts-pack`, `bin/turts_server`, and `dist/`.

The engine API version is the constant `ENGINE_API_VERSION` in `crates/turts_mod_api/src/lib.rs`
(0.2.26 now). Your `manifest.ron` field `engine_api` is a range, for example
`"^0.2.15"`. The packer refuses a range that admits an older API than a feature you use (see
"Common mistakes").

## 1. Copy the template

    cp -r mods/template mods/mygame

The template is the smallest complete game. It has one Headquarters, one Worker, one ore node,
one Barracks, one Fighter, a computer opponent, a HUD, key bindings, one map, and a win rule.

| File or folder | What it holds |
| --- | --- |
| `manifest.ron` | The package id, the API range, and the list of every file in the game. |
| `units/` | Units and buildings. One file for each. |
| `production/` | What a producer can make: cost, time, output. |
| `orders/` | What the player can tell a unit to do, and what a right-click means (`rules.ron`). |
| `resources/`, `nodes/` | Money, items, and the deposits on the map. |
| `combat.ron` | The damage table. |
| `interface/hud.ron` | The screen: buttons, text, bars, the result box. |
| `input/bindings.ron` | The keys. |
| `maps/` | The one map: size, start units, deposits, start money. |
| `match.ron` | The rule that ends the match. |
| `bots/` | The computer opponent. |
| `visuals/` | The shape (and optional model) of each unit and node. |
| `assets/` | The image, model, and sound files, and their ids. |

## 2. Rename the package

A package id uses only the characters a-z, 0-9 and _ (the packer says so).
Every reference to a thing in your package starts with the package id and a colon, for example
`template:fighter`. Change the id and every prefix:

    cd mods/mygame
    sed -i 's/^    id: "template",/    id: "mygame",/' manifest.ron
    sed -i 's/^    title: "Template Game",/    title: "My Game",/' manifest.ron
    grep -rl 'template:' . | xargs sed -i 's/template:/mygame:/g'
    grep -rn 'emplate' .

The last command must show only text that a player sees. The template shows the bot name `"Template opponent"`
in `bots/opponent.ron` and its own `README.md`. Change them by hand.
Also change the text of `objective` in `interface/hud.ron` when your rules change.

Pack at once to check the rename (section 7).

## 3. Change a unit's numbers

Open `units/fighter.ron`. Change `health: Some((max: 100))` to `max: 160`, and `damage: 12` to `damage: 20`.
Pack and play. The other numbers in this file:

- `weapon.range`: reach in world units. `range_mode: TargetSurface` adds the target's radius.
- `weapon.cooldown_ms`: time between shots.
- `movement.speed`: world units each second.
- `acquire.range` and `acquire.leash`: how far an idle unit looks for an enemy, and how far it chases.

How units go round buildings (engine rule, no field to write; since 2026-12-01). A unit with `movement: None` (a building, a
construction site, a resource node) is a static body. A unit that walks goes round it: on a map with no `terrain` block the engine
searches a path round the static bodies of the owner that the owner can see, when a straight line to the goal passes through one; on a map
with `terrain` the path field has the static bodies in it. A body that the owner cannot see (fog of war) is not in the path until the owner sees it.
A unit goes through a gap between two bodies, or between a body and a cliff, when the gap is at least its footprint diameter; a gap that is
exactly as wide as the unit is open. A unit on Hold is a static body on a map with no `terrain` block only; on a map with `terrain` it is a
holder of a passage (the others wait at the mouth). A unit that stands in the way (an enemy unit, an own unit on Hold) is gone round: the unit
slides along it. A move ends as Done only when the unit is within two goal areas of its goal (a goal area is the disc that holds the units of the order,
about 1.7 footprint radii for one unit). When no path exists round the static bodies (the goal is inside a ring of buildings), the unit
walks to the nearest point and the order fails with the reason `blocked` after about 2 seconds; a gather trip waits and tries again, and keeps its cargo.
A move also fails with `blocked` when the cost of its path to the goal has not fallen for 20 seconds and no own unit near it has made progress in the last 5 seconds (a unit that
standing bodies hold); a crowd that queues at a gap is not stuck while its units still move on. A long way round a wall is progress. An order that has made no progress for 60 seconds far from its goal fails with `blocked` also when the units near it move.
When the terrain alone shuts the way, the unit waits and keeps its order, so that a dig can open the way (design 2026-11-24, rule 5).
Place buildings with a gap of at least the diameter of your widest unit if you want a passage between them.

Production numbers are in `production/train_fighter.ron` (`duration_ms`, `costs`).
Start money is in the map (`slot_economy`).

## 4. Add a second fighting unit

A new unit appears in many places. Use this list. The packer finds some mistakes and not others.

1. Copy `units/fighter.ron`, `visuals/fighter.ron`, and `production/train_fighter.ron` to new names.
   Change `id` and `name` in each file, and the names inside the production and visual files.
2. List all three files in `manifest.ron` (`units`, `visuals`, `production`).
   **A file that is not listed is not part of the game.** The packer prints a warning for it and still succeeds. Read the warnings.
3. Add the recipe to the producer: `recipes` in `units/barracks.ron`.
4. Add the unit to the `units` list of each order it can take (`orders/move.ron`, `stop.ron`, `attack.ron`).
5. If the unit uses a new armour class or damage type, add it to `combat.ron`.
6. For the computer: add the unit to a role, add a recipe binding, and add a production target in `bots/opponent.ron`.
7. Pack. Fix the first problem that the packer prints. Pack again.

To rename a unit (for example `fighter` to `lancer`), rename its three files, then change every use:

    mv units/fighter.ron units/lancer.ron
    mv visuals/fighter.ron visuals/lancer.ron
    mv production/train_fighter.ron production/train_lancer.ron
    grep -rl -i fighter . | xargs sed -i 's/fighter/lancer/g; s/Fighter/Lancer/g'

Also change the manifest file names (the `sed` above does it). A producer with more than two recipes needs a larger
`max_items` and a taller box in the `BuildMenu` list of `interface/hud.ron` (`mods/outpost` uses 3).

The `outpost` package has three fighting units; open `mods/outpost/units/` to see them.

## 5. Change the map

The map file is `maps/duel.ron`. A game package exports exactly one map.
Change `size`, move the `placements`, and add `nodes`. Rules the packer checks:

- Every placed circle fits inside the map.
- `owner_slot` must be a real slot. The message for slot 7 was `owner slot must be below 2, got 7`.
- A deposit may not overlap a placed unit.
- A balance in `slot_economy` must be a `Balance` resource.

If you rename `maps/duel.ron`, change `exports.maps` in the manifest. The file name and the map `id` can differ.

Slot 0 is the human. Slot 1 is the computer. Give each slot a Headquarters (the unit named in `match.ron`).

## 6. Change the bot

The file `bots/opponent.ron` has four parts:

- `controllers`: the four stock controllers `engine:opening`, `engine:economy`, `engine:production`, `engine:squads`.
  Copy them as they are. The packer refuses another name and lists the right ones (see "Common mistakes").
- `knowledge.roles`, `orders`, `recipes`: names for your units, your orders, and your production recipes.
- `knowledge.opening`, `recovery`, `production`: what the bot builds first, what it repairs, and how many of each unit it keeps.
- `knowledge.squads`: when the army attacks (`min_units`).

`start_when: HumanPresent` makes the bot wait until a person joins. Use `MatchRunning` for a bot-against-bot match.
Change the numbers in `production` and run a match to see the result.

### The computer on a map with fog of war

A computer player sees what a person in its slot sees. On a map with fog (`visibility` in the map file) it does not see
the enemy base at the start. Do not give a unit a huge sight radius to fix this. Use the same method as the standard
computer players of StarCraft and Age of Empires 2: the map lists its start locations, and the army walks to them.

1. In the map file, write the start locations in `visibility` (one for each slot, inside the map, with a slot below the
   slot count). A person reads the same fact from the map. It shows no live unit.

       visibility: Some((cell_size: 2.0, sharing: OwnSlot,
           start_locations: [(slot: 0, pos: (x: 18.0, y: 48.0)), (slot: 1, pos: (x: 110.0, y: 48.0))])),

2. In the bot file, write `search_starts: true` in the squad rule of the army (the default is `false`):

       (key: "main_army", role: "army", min_units: 12, anchor_role: "home", attack_order: "attack", move_order: "move",
        defend_radius: 18.0, assemble_radius: 10.0, priority: 50, search_starts: true)

The rule works so. When the squad has `min_units` units and sees no enemy and remembers no enemy, it uses `move_order`
to walk to the nearest enemy start location that this slot has not explored. The distance is from the `anchor_role`
unit. A location is explored when the sight of the slot has covered its cell once. Then the squad takes the next
nearest one. When it sees an enemy it attacks, as before. Two locations at one distance are ranked by their
coordinates, never by slot number. A map with no fog needs neither field: every unit is seen already.
Both fields need `engine_api` `^0.2.19`.

### Timber stands out of sight (a map with fog of war)

A `Gather` goal (in `recovery` or `opening`) sends each idle unit of its role to the nearest stand in sight that has something left.
When no stand in sight has anything left, it sends the unit to the nearest *remembered* stand: a stand that the slot saw
before, and last saw with something in it. A person does the same: resource nodes do not move, so a person remembers
where the trees are. Nothing in the package changes: the `Gather` row is the same.

- The memory is the knowledge of the slot (its own sight, and the sight that `sharing` gives it). The amount of a remembered
  stand is the amount that the slot last saw. The bot never reads the live amount of a stand that its slot does not see.
  A stand that the slot never saw is not in the memory, and the engine refuses a gather order on it (`target_invalid`).
- The engine rule, for every package on a map with fog: a gather order may name a stand that the slot saw before. The unit
  walks there. The gather cycle goes on while the stand is out of sight: the unit carries its load to a receiver and walks
  back. The cycle stops only when the stand is empty and the slot knows it. A unit that arrives sees the live stand. If the
  stand is empty, the memory goes (the slot sees the cell again) and the unit takes the next stand that its slot knows.
- An order for a remembered stand is refused with `node_depleted` only when the slot last saw it empty. It is never refused
  because of the live amount of a stand out of sight: that would tell the slot what it cannot see.
- A map with no fog has no memory and no change: every stand is in sight.
- Not done: the computer does not look for stands that it has not seen. When every stand that it knows is empty and other stands
  stand in the fog, its workers stay idle. Put enough timber in sight of each start location, or write a map with more stands
  near the start.

### A computer that plays a little differently each match (API 0.2.23)

Without a `variation`, a computer plays the same match every time: the same data and any seed give the same end tick.
Shipped computer players vary (StarCraft, Age of Empires 2, Warcraft 3): they change the time of a build step and the size of
the army that attacks, and they pick among equal targets by chance. Write the same in the profile, in `bots/opponent.ron`:

    variation: (start_delay_ms: 6000, squad_size_percent: 20, choose_ties: true),

- `start_delay_ms`: each stock controller waits a time between 0 and this many milliseconds before its first proposal. The
  time is counted while the bot is active. The most is 120000 (two minutes).
- `squad_size_percent`: the `min_units` of each squad rule changes by up to this many percent, up or down, and stays at 1 or
  more. A larger army attacks later, a smaller one earlier. The most is 50.
- `choose_ties`: when two targets of a squad, or two nodes of a gather goal, have an equal rank, the seed chooses. Without it the
  controller chooses nothing for that step (a unit identifier never decides).

All three fields are optional and the default is no variation. `variation` is optional and needs `engine_api` `^0.2.23`. The
packer refuses a value over the limit (`variation.start_delay_ms: must be at most 120000 (two minutes)`). A seeded draw decides each
difference, so one seed is one match: the same seed gives the same match two times, on the same build. The seed is the third value of
`--bot SLOT,PROFILE,SEED`. With `--computer-slot` the seed is `match_seed` of `server.ron`, or a random one from the operating system.
On a scratch copy of `mods/holdfast` with this `variation` (and `engine_api: "^0.2.23"`), the Holdfast bot against itself ended on six different
ticks for the seeds 1 to 6 (21680, 16101, 16267, 14249, 24283, 23291), and the same seeds gave the same ticks again. With no
`variation` every seed gave 16096. The shipped `mods/holdfast` has a `variation` (`start_delay_ms: 30000, squad_size_percent: 18, choose_ties: true`) since 2026-11-29.
To balance a game, run many seeds (see "Run many matches fast").

### What the computer can do with the stock controllers (API 0.2.29)

All of this is data in `bots/opponent.ron`. The controllers are the same four. A game gives names and numbers; the engine gives
the decision machinery and never reads a rule of a game. Every new field has a default, so a profile of an older API
loads and plays as before. `mods/showcase_bots` shows each feature in the smallest match (read its README first). Each field needs
`engine_api` `^0.2.29`. Every order of the computer goes through the same checks as the order of a person, and it reads only what its
slot sees (the fog audit of the bot tests runs each tick).

#### Research

A recipe binding of the kind `Research` names a technology. Its actor role is a role of research stations (units with `research`).
Its order is an order with `behaviour: Produce` and `target: Content` (a person researches with the same order; see `mods/forge/orders`).
The goal `Research` goes in `opening` or `recovery`:

    roles:   [(key: "labs", units: ["mygame:lab"], requires: [Research]), ...],
    orders:  [(key: "research", order: "mygame:order_research", actor_role: "labs"), ...],
    recipes: [(key: "sharper", recipe: "mygame:sharper", actor_role: "labs", order: "research", kind: Research), ...],
    opening: [(key: "upgrade", priority: 40, action: Research(recipe: "sharper")), ...],

The computer orders the technology when a station is free, the slot has not researched it, and the balance pays for it. The
coordinator refuses an order that the balance cannot pay and the goal asks again at the next decision, so the order of
priorities decides what the computer buys first. It asks once: when the slot has the technology the goal stays quiet, and a
station that works is not given a second order. Research costs go through the same reservations as unit costs, so research and
production cannot spend the same stock. The packer checks that the recipe is a technology, that the station lists it, and that a
unit goal (`EnsureUnits`, `EnsureSupply`, a production target) does not use a `Research` binding.
Not done: the computer does not save money for a technology (no reservation before the order). Put the research goal at a higher
`priority` than the unit goals only if you want it to be bought first when both are affordable.

#### Where the computer builds (placement rules)

Without a rule, the computer asks the engine about points on rings around its builder (the nearest first) and builds on the first
point that the engine allows. The engine decides: footprint, build area, resource nodes, other buildings, and sight are all
checked by the same placement check that a person's order meets. A rule only chooses where to ask. Write it in the recipe binding
of a `Construct` recipe:

    (key: "barracks", recipe: "mygame:build_barracks", actor_role: "builders", order: "build", kind: Construct,
     placement: (around: Role(role: "pylons", reach: 8.0), avoid_nodes: 4.0)),
    (key: "tower", recipe: "mygame:build_tower", actor_role: "builders", order: "build", kind: Construct,
     placement: (around: Role(role: "home", reach: 10.0), toward: Enemy, keep_apart: [(role: "defenses", distance: 5.0)])),
    (key: "outpost", recipe: "mygame:build_outpost", actor_role: "builders", order: "build", kind: Construct,
     placement: (around: Field(resources: ["mygame:crystal"], covered_by: "bases", radius: 20.0))),

- `around` (default `Actor`) says where the candidate points lie. `Actor`: rings around the builder. `Role(role, reach)`: rings around each
  own unit of the role, up to `reach` from it (use the role of the units that carry a `build_area`, and a pylon grid works: the
  points lie inside the grid). `Field(resources, covered_by, radius)`: rings around the nearest resource nodes of those resources that
  have something left and that no own unit of the role `covered_by` stands within `radius` of. This is the site of a second base.
  Nodes in sight and remembered nodes both count (the slot's own knowledge).
- `toward` (default `Nothing`) ranks the points. `Nothing`: nearest to the builder first. `Enemy`: nearest to an enemy start
  location first (the public start locations of the map; with none, as `Nothing`). `Field(...)`: nearest to the nearest uncovered
  field first; with no uncovered field the rule gives no site. `around: Role` and `toward: Field` together make a forward pylon.
- `avoid_nodes`: drop a point nearer than this to a resource node that the slot sees. `keep_apart`: drop a point nearer than
  `distance` to an own unit of `role` (use the role of the same building for a spread).
- At most 96 points are asked about; the engine's answer for each point costs one query of the controller's quota, so a rule that
  drops bad points early saves quota. Ties are ranked by the distance to the nearest enemy start (the farther point first, "behind" the base; a map with no start
  place skips this step), then by coordinates, never by a unit identifier. Before 2026-12-01 a tie went to the smaller x at once, so on a map that mirrors about its
  middle line the west base built behind its core and the east base in front of it, where its next building stands. Two bases that mirror each other now choose mirror points.
  The same tie rule holds for the three fields that `around: Field` keeps, and for a recipe with no `placement` rule: its ring points (nearest ring first; four on the
  axes, then four diagonals) tie inside a ring and the point farther from the enemy start goes first. The default ring now asks the engine for the enemy start places
  once (one query of the quota); the order of the points did not change for a map with no start place.
- The packer checks that every role and resource exists, that each distance is a finite number, and that a rule is only on a `Construct`
  recipe. The field `recipes[n].placement` needs `engine_api` `^0.2.29`.
- *Open sites.* `open_sites_per_slot` in `match.ron` is the most unfinished building sites that a slot may have at one time (a
  `Construct` order over it is refused). A constructor with fewer `concurrent_sites` holds the extra order until a site finishes.
  The computer never keeps a second order for the same goal, so a held order is not a problem for it.
- *The spot of a held order (release 1, API 0.2.33).* A held order takes its spot at once, as a site does. A `Construct` order on the spot of a held
  order of the same slot, or inside its `placement.gap`, is refused with `site_blocked` or `site_near_building`. Without this a second order
  waited behind the first one, found its spot built over when the first started, and stopped the queue of the constructor. The orders of other slots do not
  count, so a refusal never shows the held orders of another player. The client shows a held order at its spot from the moment the server accepts it:
  a pale blue model of the building (the model of the output unit, if its visual has one) and a dashed ring, for the owner only, until the site
  starts or the order is gone. No field to write: it uses the `model` of the visual of the output unit. The look differs from the green and the red of the placement ghost. (The economy audit models the
  hold since the audit of 2026-11-29: the placement of a held order is the operation phase `Construction`, which runs before the movement of its tick.)

#### Conditions on a goal

A goal in `opening` or `recovery` may have `when: [ ... ]`. The goal acts only when every condition holds:

    (key: "expand", priority: 30, action: EnsureUnits(role: "outposts", count: 1, recipe: "outpost"),
     when: [RoleAtLeast(role: "workers", count: 6), StockAtLeast(resource: "mygame:metal", amount: 100)]),

- `RoleAtLeast(role, count)` and `RoleBelow(role, count)`: the completed own units of the role.
- `StockAtLeast(resource, amount)`: the slot balance (a `Balance` resource) that is not reserved.
- `FieldBelow(resources, near_role, radius, below)`: the nodes of those resources within `radius` of an own unit of `near_role`
  hold less than `below` together (the amount that the slot sees now, or saw last). It is the rule "the home field runs dry, so expand".
  With no unit of the role it does not hold.

With a `Field` placement and a `when`, a package says when to build a second base (or a forward pylon) and where. A goal with a
condition that does not hold proposes nothing, so it costs no quota. Needs `engine_api` `^0.2.29`.

#### Workers between resources, and supply with the work in progress

A `Gather` goal sends every idle unit of its role to the nearest stand of its resource. Two goals for one role would fight over
the same idle units, so API 0.2.29 adds a target:

    (key: "harvest_crystal", priority: 95, action: Gather(role: "workers", resource: "mygame:crystal", order: "gather", workers: Some(3)),
     when: [RoleAtLeast(role: "outposts", count: 1)]),
    (key: "harvest_ore", priority: 90, action: Gather(role: "workers", resource: "mygame:ore", order: "gather")),

- `workers: Some(n)` keeps `n` units of the role on this resource. A unit counts when its current order is a gather order at a stand of
  the resource (a stand that the slot sees). Idle units fill the gap first, the ones nearest to a stand. When too few units are idle,
  one unit at a time moves from a resource whose goal has no target, or has more units than its target. A goal with a target at its
  number moves nobody. So two goals with targets, or one with and one without, split one kind of worker between two resources.
  Give the goal with a target a higher `priority` than the goal without one: the coordinator gives an idle unit to the higher one.
- Several kinds of gatherer need no new field: one `Gather` goal for each role and resource (see `knowledge.roles`). Several resources
  of one kind (food and fuel) are several `Gather` and `EnsureSupply` goals.
- `EnsureSupply(..., include_pending: true)` counts the work in progress: the units in production add to what is used, the buildings
  under construction add to what is provided. The computer then orders the next farm or pylon before the limit is reached, and it may have more
  than one in progress. The packer needs `engine_api` `^0.2.29`. In `mods/showcase_bots` the food limit was short for 18 ticks without it and for 0 ticks with it
  (headroom 1, seed 42, 2,600 ticks; `cargo test -p turts_server the_computer_builds_supply`).
- Extension point: a hard supply limit or a recipe requirement (other engine work in progress) will give the controllers a reason for a
  refusal. The controllers do not read one yet: the coordinator's refusal reasons stay the diagnostic (`RejectedProposal`).

#### Army composition by counters

The production controller keeps the targets of `knowledge.production`. A counter rule raises one target with what the slot has seen of the enemy:

    roles: [(key: "riders", units: ["mygame:rider"]), (key: "lancers", units: ["mygame:lancer"]), ...],
    production: [(key: "lancers", role: "lancers", count: 1, recipe: "lancer", priority: 45), ...],
    counters: [(key: "vs_riders", seen_roles: ["riders"], per: 2, target: "lancers", add: 1, max_add: 5)],

- For every `per` enemy units of the `seen_roles` that the slot has seen, the target `target` grows by `add`; the rule adds `max_add` at the most.
  With the rule above and 6 riders seen the target `lancers` is 1 + 3 = 4. A target with no rule reads nothing and costs no query.
- *What counts as seen.* The enemy units in the sight of the slot now, and the enemy units that the slot remembers from its own earlier sight
  (the memory of the map with fog). A unit counts once, even if it is in both. A unit that died out of sight stays in the memory; a unit
  that the slot never saw is not counted. A role may list the units of any package of the game (the enemy faction's unit types). This is
  the fairness rule of the bot interface: the computer learns nothing that a person in its slot could not learn, and the bot tests check
  the sight of its observations in every tick.
- The coordinator's cap for the target follows the same count (the host reads the same facts), so two controllers cannot over-order it.
- Not done: a counter rule only raises a target. It does not lower another target, and a rule does not age out old sightings. Lower the
  authored `count` of the other targets if the army should shift, not only grow.
- Needs `engine_api` `^0.2.29`. `mods/showcase_bots`: six enemy Riders stand in the sight of the computer; after 1,700 ticks it had 3 Lancers
  with the rule and 1 without (`cargo test -p turts_server the_computer_trains_the_counter`).

#### Retreat and the stall breaker (squads)

Two optional fields of a squad rule (API 0.2.29). Without them a squad waits for `min_units` and fights on, as before.

    (key: "main_army", role: "army", min_units: 24, anchor_role: "home", attack_order: "attack", move_order: "move",
     defend_radius: 18.0, assemble_radius: 10.0, priority: 50, search_starts: true,
     patience_secs: 480, patience_min_units: 4,
     retreat: Some((enemy_radius: 16.0, strength_percent: 50, regroup_secs: 40)))

- `retreat`: the strength of a side is the health of its armed units within `enemy_radius` of the centre of the squad (own: the squad; enemy:
  the armed enemy units and buildings in sight). When the own strength times 100 is below the enemy strength times `strength_percent`, the squad
  walks to its anchor with `move_order` and does not attack again before `regroup_secs` have passed. Only what the slot sees counts: an
  enemy that the squad does not see does not make it turn back. A tower counts, so a small army does not walk into a tower alone.
- `patience_secs`: the stall breaker. After this many seconds of waiting (from the start of the match, and from the end of each attack or
  retreat) a squad with at least `patience_min_units` units (default 1) attacks with what it has. This ends the stall of two computer
  players that have no stock left, each waiting for a size that it cannot reach. An attack that the patience starts is the last
  resort: it never retreats.
- Proof on Holdfast (a scratch copy with these two fields, `engine_api` `^0.2.29`, `start_when: MatchRunning`, bot against bot, seeds
  (s, s + 100) for s = 1 to 64, release build, `--max-speed`, 60,000 ticks at the most): without the fields 63 of 64 matches ended
  (no result: seed 58); with `patience_secs: 480, patience_min_units: 4` and the `retreat` above, all 64 ended (63 different end ticks,
  9,410 to 43,698). The first try with the retreat that also stopped a patient attack left seed 45 without a result: a squad of four
  walked into an enemy tower, turned back, waited, and did it again; that is why a patient attack does not retreat.
  The shipped `mods/holdfast` is unchanged.
- Ties and the sweep (API 0.2.36, no new field). A tie never leaves a squad with no order. Two remembered enemy units at one point have
  an equal rank, and the same destination: the squad takes it. (Before 0.2.36 it took none. Two supply trucks stood on one spot of the
  `mods/hvm` map, seeds 606 and 607, and a computer army of 20 units stayed at home from tick 39,301 for ever.) Two equal visible targets
  need a seeded choice: a rule with `patience_secs` above 0 always lets the seed choose; a rule with no patience still refuses unless the
  profile has `variation.choose_ties: true`, as before.
  A squad rule with `patience_secs` above 0 also never stays with no order. When it has nothing in sight, nothing remembered and no enemy
  start location left to search, it sweeps the map, one point at a time: first the places where it remembers enemy buildings and units (any
  type, a neutral unit never), then the enemy start locations (also the explored ones), then a lattice of points over the box of those points,
  two steps wider on each side (the step is the larger of `defend_radius` and two times `assemble_radius`, and at least 8; the lattice has at
  most 256 points). The nearest point that the squad has not visited comes first. A point is visited when a unit comes within
  `assemble_radius` of it, when all the units stand with no order two seconds after the order, or after 90 seconds. When every point is visited
  the round starts again. It uses `move_order` and reads only what the slot knows. A rule with no patience keeps its old behaviour.
  Proof (2026-11-30, release build, a scratch copy of `mods/hvm` at ade9d37c with `start_when: MatchRunning`, `--max-speed`): seeds 606 and 607
  with the Machines in slot 0 stood at tick 45,000 with 46 entities and no end (the last order change was at tick 39,301); with the repair the
  match ends at tick 38,879. Seeds (s, s + 1) for s = 101, 202, 303, 404, 505, 606, in both faction orders: 12 of 12 ended, between tick 13,279
  and tick 38,879.

#### Terrain work and logistics: not built (a design note)

The computer does not dig, level, strip-mine, lay belts or route a utility. What I traced (2026-11-29):

- The host already carries a terrain order: `BotTarget::TerrainWork` (`crates/turts_bot/src/types.rs:164`) goes through the verifier
  (`crates/turts_server/src/bots/observation.rs:972`: tool, actor tools and elevation range are checked) and becomes an ordinary
  `TerrainWork` order (`crates/turts_server/src/actors.rs:515`). No stock controller proposes it (a search of `crates/turts_bot/src/controllers` finds no use).
- A bot can read the terrain that its slot knows (`Query::Terrain`, at most 256 cells for each query, with `Unknown`, `Remembered` and `Current` cells).
- "Dig a passage when the path to the enemy start is blocked" needs one fact that a bot cannot read: whether B is reachable from A for a
  movement class. Pathfinding and movement classes are engine rules. A controller that worked it out from elevations would copy the engine's rules
  into a library (a defect, D48). The engine mechanism is a public query `Reachability(from, to, movement class)` over the terrain that the slot
  knows, answering `Reachable`, `Blocked` or `NotObserved`, and the same for utilities. After it exists, the goal is small: `TerrainWork(role, tool, cells,
  target_elevation)` for a declared rectangle, proposed while a `Query::Terrain` row differs from the target, and a `when` condition `PathBlocked(...)`.
- A goal for a declared rectangle only (a trench line at fixed cells) needs no new query. It was not built in this pass because no shipped package asks for it:
  the Humans against Machines design (section 3) needs the engineer to dig by player order.
- Logistics (belts, arms, utilities): bots do not use utilities (`README.md`, "Underground utilities (M6)"). The design needs the same kind of engine
  query (a connected-network fact) and an engine rule for what a computer may route. Not started.

## 7. Pack it

Copy the package to a scratch folder first. The packer writes `DIR.tar` next to `DIR`.

    S=$(mktemp -d)
    cp -a mods/mygame "$S/mygame"
    turts-pack "$S/mygame"

On success it prints the archive path and the hash and exits with 0:

    /tmp/tmp.XXXX/mygame.tar sha256:<64 hexadecimal digits>

On the first problem it prints `package/file: field: message` on stderr, writes no archive, and exits with 2.
The same files always give the same bytes and the same hash.

## 8. Play it

Write a `server.ron` next to the archive:

    (
        game_package: "/path/to/mygame.tar",
        http_listen: "127.0.0.1:7000",
        ws_listen: "127.0.0.1:7001",
        public_url: "http://127.0.0.1:7000",
        tick_hz: 20,
        static_dir: "/path/to/dist",
    )

Start the host with the computer in slot 1:

    turts_server server.ron --computer-slot 1

Open this address in a Chrome with WebGPU (use a new profile, and mute it if you test):

    http://127.0.0.1:7000/?server=http%3A%2F%2F127.0.0.1%3A7000&ws=ws%3A%2F%2F127.0.0.1%3A7001

Click the page ("Click to play"). You are slot 0. The first player takes slot 0. `--computer-slot` needs a package with exactly one bot profile (`exports.bots`).
`turts_server --help` lists all options. `--bot SLOT,PROFILE,SEED` (for example `1,mygame:opponent,42`) picks a profile by name.

### Play it with no server and no browser

A player can start your game from the desktop client: `turts_client --solo mygame.tar` (the argument is the archive, or the package folder).
Or put `mygame.tar` in the `games/` folder of the desktop folder that `scripts/package-desktop.sh` makes, start `turts_client` with no options,
and press "Play against the computer" in the menu. The menu shows the `id` and `version` of your manifest. The client starts
`turts_server --computer-slot 1` as a child process for the player, so the package needs exactly one bot profile. The client writes the start policy `Immediate` into
its `server.ron`, so the `start` of `match.ron` does not matter. Without a `victory` rule the match never ends. Nothing new is written in the package for this.

### Watch two bots

To watch a match with no browser, start two bots (set `start_when: MatchRunning` in a scratch copy):

    turts_server server.ron --bot 0,mygame:opponent,1 --bot 1,mygame:opponent,2 --tick-log ticks.log --max-speed --exit-at-match-end

`--tick-log` writes `tick,wall_ns,unit_id,x,y` for each unit and tick. When a match ends, the host stops the tick
(the last tick in the log is the end). A unit id that stops appearing is a unit that died. Without `--max-speed` the match runs
at the clock rate of `tick_hz`. Do not use `--economy-log` for long runs: it wrote 1.1 GB for one 86 second match at 20 ticks each second. Use `--audit` instead (see "Check a match with the audit"): it checks in the host process and writes no file.
Do not use `--run-ticks` to stop a match that has a result: the tick counter stops at the end of the match, so a `--run-ticks` above the end tick never ends the server.

## 9. Run many matches fast

To balance a game, run many bot-against-bot matches. Two options make this fast:

- `--max-speed` runs the ticks with no wait for the clock. The tick logic is the same: a paced and an unpaced
  match with the same bots and seeds end on the same tick with the same outcomes. The host refuses this option
  when a slot has no bot, because a player could join that slot.
- `--exit-at-match-end` writes the final `--stats` file and exits with 0 when the match is over.

Both are off by default. Both bots need `start_when: MatchRunning` (see section 6). Copy the package to a scratch
folder first, so that no `.tar` file comes into `mods/`:

    S=$(mktemp -d)
    cp -a mods/outpost "$S/outpost"
    sed -i 's/start_when: HumanPresent/start_when: MatchRunning/' "$S/outpost/bots/opponent.ron"
    turts-pack "$S/outpost"
    cat > "$S/server.ron" <<EOF
    (
        game_package: "$S/outpost.tar",
        http_listen: "127.0.0.1:7000",
        ws_listen: "127.0.0.1:7001",
        public_url: "http://127.0.0.1:7000",
        tick_hz: 20,
    )
    EOF
    time turts_server "$S/server.ron" --bot 0,outpost:opponent,1 --bot 1,outpost:opponent,2 \
        --max-speed --exit-at-match-end --stats "$S/stats.json"
    cat "$S/stats.json"

In a real run on one machine (a release build, 2026-11-29) the match ended at tick 5,277 (264 seconds at 20 ticks each
second) and the server exited with 0. The result is in the stats file:

- `match_state`: `"running"` or `"over"`.
- `match_end_tick`: the tick of the end (`null` while the match runs). The tick counter stops there.
- `match_outcomes`: one record for each slot with `outcome` (`Victory`, `Defeat` or `Draw`), `reason` and `tick`.
  The three fields are `null` until the slot is decided.
- `unit_types` (API 0.2.36 build): one row for each owner that has an entity: `{"slot": 1, "alive": {"hvm:hauler": 7, ...},
  "under_construction": {"hvm:assembler": 1}}`. `alive` counts each unit type id; a building that is still a construction site counts in
  `under_construction` and not in `alive`. The neutral owner is slot 255. The server builds it once a second with the rest of the line. Use it to
  read a match that does not end: `jq -c '.unit_types[]' "$S/stats.json"` tells who is left, and with `--tick-log` where.

For `mods/outpost` the file held `"match_end_tick":5277`, slot 0 `Defeat` (`KeyUnitsLost`) and slot 1 `Victory`
(`OpponentsDefeated`). The package has a script (see "A scripted match" below). To read it for many seeds, run the server again for each seed (one match at a time; two
servers at one time need two different port pairs in two `server.ron` files):

    for SEED in 1 2 3; do
        turts_server "$S/server.ron" --bot 0,outpost:opponent,$SEED --bot 1,outpost:opponent,$((SEED + 100)) \
            --max-speed --exit-at-match-end --stats "$S/stats-$SEED.json" 2>/dev/null
        jq -c '{end: .match_end_tick, outcomes: [.match_outcomes[].outcome]}' "$S/stats-$SEED.json"
    done

The runs gave the end ticks 4,727, 6,948 and 5,899 (slot 0 won the first two, slot 1 the third): the outpost bot has a `variation`
(section 6), so each seed gives a different match. A profile with no `variation` gives the same match for every seed.

To test one bot against a side that does nothing, add a second profile with no goals, list it in `exports.bots`,
and start it with `--bot 0,mygame:idle,1`. Its one controller finds no squad rule, so it proposes no order:

    (id: "idle", name: "Idle side", decision_ms: 1000, start_when: MatchRunning,
     controllers: [(key: "squads", factory: "engine:squads", config: Null,
                    quota: (queries: 1, candidates: 8, rows: 8, proposals: 1))],
     knowledge: ())

On `mods/holdfast` (a map with fog) the Holdfast bot against this side ended at tick 9,219 with Victory for the Holdfast bot and Defeat for the idle side (4.9 seconds of wall time, `--max-speed`). Each `--stats` file also makes a private file `<stats path>.sessions.jsonl` next to it. Do not use `--economy-log`
here: it is about 1 GB for 86 seconds of a match.

### Record a match and replay it

`--record PATH` writes the match record: the inputs of the match and a state hash for each second. `--replay PATH` runs the match
again from the record, with no client, no bot and no script, and compares. Use the same build, the same package and the same
`server.ron` for both. Example with the Holdfast bot against itself (both profiles have `start_when: MatchRunning` in the scratch copy):

    turts_server "$S/server.ron" --bot 0,holdfast:opponent,1 --bot 1,holdfast:opponent,2 \
        --max-speed --exit-at-match-end --record "$S/match.rec"
    turts_server "$S/server.ron" --replay "$S/match.rec"

The match ended on tick 16096 (13 minutes of play) in 4.6 seconds. The record had 277 KB (the economy log of such a match is gigabytes). The
replay took 3.8 seconds, printed `replay equals the record: 16096 ticks, 805 checks, end tick 16096, state hash sha256:...` and exited
with 0. Change one command in the record (a target point, or remove a `Produce` command) and the replay exits with 1 and says where:
`the replay differs at tick 7240: state hash ..., the record says ...`. The tick is the first check after the change: a check is every 20
ticks (one second), at the end tick of the match, and at the tick of `--run-ticks`.

What the record holds: a header (hash of the package, tick rate, match id, teams, the owner of each slot), one line for each tick with
an input (slot claims, forfeits of the host, the operations of the script, the commands of players and bots) and the checks. A check holds
the SHA-256 of the full audited state and of the match statistics, the end tick and the outcome of each slot. Orders that the engine gives (start orders, spawn
orders, the order of a rally on a resource node) are not in the record: the replay derives them from the package and the state. The record
holds the commands of every player: it is private test evidence. A package with terrain needs the same `terrain_seed_file` in both runs.
The replay refuses a record of another package (hash) or another tick rate.

**A bot match that repeats.** The private terrain seed of a package with terrain draws on the operating system when `server.ron` has neither
`terrain_seed_file` nor `match_seed`: the flock takes the coin of a tie (a standing body dead ahead) from it, so two runs of one bot match then play
two different games. Write `match_seed: Some(1)` in `server.ron` (or a `terrain_seed_file`) and two runs of the same package with the same `--bot`
seeds write the same record, line for line but the header (the header holds a random `match_id`). A `terrain_seed_file` wins over `match_seed`.
`match_seed` gives the script seed itself, and the terrain seed as a SHA-256 hash of it. The terrain seed is only as private as `match_seed`: on a public server keep `server.ron` private, or write no `match_seed`. The provenance file holds the terrain seed that a run used.

### Check a match with the audit

**Check a match while it runs: `--audit`.** `turts_server server.ron --bot ... --max-speed --exit-at-match-end --audit` checks the match in the
host process. A second thread runs the validator of `turts_audit` (`StreamValidator`, the same rules as the file audit) on each record, so a
match of any length needs no log file. At the first record that breaks a rule the host prints `turts_server: AUDIT FAILED: record N (in the tick
after tick T): <reason>` on stderr and exits with code 1. At the end of the match it prints `turts_server: AUDIT OK: N records, T ticks, K technologies, C conversions` and exits
with its normal code (`K` counts the `ResearchCompleted` events and `C` the `UnitConverted` events that the audit checked). Full matches of the packages of this repository, on the machine of the audit lane (2026-11-30, release build): `showcase_economy` 10,007 ticks, `showcase_combat` 1,099,
`showcase_factions` 911, `showcase_bots` 3,305 (cautious) and 3,454 (default), `outpost` 5,277, and `holdfast` 37,645 ticks (1,594,120 records; 164 s of wall time with the audit on since 2026-11-30, about 20 minutes before, and a file of about 32 GB if it were written): all `AUDIT OK`. With `--economy-log PATH` too the file
holds the records that the thread checked, and `audit_log` gives the same verdict on the file. A package with terrain is checked too (since 2026-11-30, lane audit6): the columns of the
map are in the first record, and a later record has them only as the list of the columns that a step changed (`mods/showcase_industry` and `mods/quarry` play under `--audit`; the file of a match is
small; a log from before, with the columns in every state, validates as before). Not supported by `--audit`: a lobby match whose sight inputs are not final at the first record. A state that two records
share (the engine hands the state that an operation ends in to the operation that starts next, and a command and its operation hold the same two) is in the text once, as `"same_as_state": place`
(`turts_audit::LogElider`), and the audit builds a new state of the world only when the world was written. `TURTS_AUDIT_VERIFY_REUSE=1` builds a new state at each reuse too and stops the host when they differ
(slow; use it to check an engine change). The validator sees the same bytes as the file: the host only builds the records and moves them into a queue, up to 6 coder threads write each record as a JSON line and read it back,
and the validator thread takes the records in order (with `--economy-log` it also writes those bytes). The memory is bounded (64 records wait for a coder). The catalog of the package is in the first record only
(`turts_audit::read_jsonl` puts it back in the other records; an older log that has it in each record validates as before). `turts_server` uses the jemalloc allocator
(`tikv-jemallocator`), because the host and the coders allocate and free on different threads. The full match of `mods/hvm` (32,161 ticks, 979,706 records) took 1,087 s before this and 140.7 s now
(`docs/measurements/audit-speed.md`); with the shared states of lane audit6 the match of `mods/hvm` (humans against machines) took 2.3 to 2.6 times less time (package `9b04198a`, 15,398 ticks, 555,763 records: 78.1 s before, 33.5 s after, exclusive lock; the first measurement, package `8ed352bc`, 26,087 ticks: 136.8 s and 53.3 s; both in `docs/measurements/audit-speed.md`). **Limit:** the audit reuses a state while no change tick of Bevy moved, so a write with no change tick (`bypass_change_detection`, a sparse set, a non-send resource, a cell in a component or resource) is not seen unless `TURTS_AUDIT_VERIFY_REUSE=1` is on; `bash scripts/qa/audit_verify_reuse.sh` runs the audit tests of `turts_server` with it, and CI runs the same, and `crates/turts_checks/tests/change_ticks.rs` keeps such writes out of `turts_sim` (spec section 12.2).

**Repair in the audit.** A `Behaviour::Repair` order and an automatic repair (`repairer.auto_range`) are checked: the audit refuses or accepts a repair order for the unit, the target and
the filters by itself, follows each approach (the unit walks to the stand-off point of the reach and stops in reach), and checks that the repair works only in reach (`crates/turts_audit/src/repair_rules.rs`;
the table of the rules is in the module text). Nothing in a package changes. A site that is not paid over time is also checked for its health ramp (the maximum of the owner, after research).

**The audit follows research (API 0.2.31, `crates/turts_audit/src/stats.rs`).** A slot that finished a technology with `StatModifier` effects plays with other
values than the base values of the package, so each rule of the audit that reads one of the 12 stats reads the value of the slot at that moment. The audit builds its own table of each slot
from the technologies of the catalog record of the log and from the set of finished technologies, and it checks that set: it grows only by a `ResearchCompleted` event that the audit
checked (a station of the slot that lists the technology, the prerequisites held, the job at the head of the queue and gone after). The audit shares one thing with the engine: the
arithmetic of `turts_mod_api::stats::StatTable` (additions first, then the summed percents, one rounding). It never reads the table of the engine. Each rule reads the table of the
state before the operation that uses the stat, so a technology that completes in a tick applies from the next operation. The engine order of a tick (`SimSet` in `plugin.rs`) is: commands, income, orders,
movement, gather, production (which completes the research first, then the producers: `run_production` calls `run_research` before the queues), acquire, repair, combat. So the movement and the gather step of
the tick of a completion use the old value, and the repair, the combat and a unit that finishes in the same production step use the new one. A job that a command queues in the tick in which `fast_drill`
completes has the time and the cost of before (the commands come first); a job of the next tick has the new ones.

| Stat | What the audit checks | An engine that is wrong here is stopped with |
| --- | --- | --- |
| `MoveSpeed` | no unit moves more than its speed in one tick (the speed of its owner, never above 100); a slowed unit moves at most its share | `unit N moved X in one tick; its limit is Y` |
| `SightRadius` | the Start basis that decides which units a slot sees (hidden bodies in a group spread, a target that an order loses) uses the radius of the owner of each source | an order that the engine refuses or accepts against the audit |
| `MaxHealth` | a new unit has the maximum of its owner; a research moves the health of the units of the slot (the rule of the table above); a conversion moves the health of the converted unit (below); a repair, a heal, a field and a site stop at the maximum | `has health X after a change of its table; the rule gives Y` |
| `WeaponRange` | a shot is fired from inside the reach of the owner of the weapon; a conversion needs the target in that reach; the approach point of an attack order is on the ring of that reach | `fired at unit N from X; its reach is Y` |
| `WeaponCooldown` | after a shot the weapon waits the cooldown of its owner (the ceiling of the milliseconds in ticks) | `fired and waits N ticks; its cooldown ... is M ticks` |
| `ProductionTime`, `RecipeCost` | a new job (a production job, a site) has the time and the cost of the producer or constructor of its owner; a refusal for funds uses that cost | `Produce changed state outside the catalog-derived job` |
| `SupplyProvided` | the supply totals of each slot are the sum over its units, with the amount of the owner | `operating live contributions or totals differ` |
| `BuildRadius` | a site is inside the build area (radius plus the build radius of the owner) of a finished unit of its slot | `accepted order ... should be refused as SiteOutOfArea` |
| `GatherRate` | the budget of one gather tick (`floor((carry + rate) / (scale x ticks each second))`, the rest is the new carry) and the amount that a gatherer takes (no more than the budget, the node and the room) | `the carry went X to Y but the rate gives Z` |
| `CarryAmount` | the capacity of a new inventory; a research or a change of owner moves it (never below what it holds); no other operation changes a capacity | `has the carry capacity X but the rule gives Y` |
| `RepairRate` | a repair heals the amount of the rate of its source | `repair health differs from capped fractional healing` |

The audit checks `MoveSpeed` and `WeaponRange` with an upper bound (a unit that moves slower, or fires from closer than its range, is legal), so an engine that gives less than the table is not found
there. `crates/turts_server/tests/engine_audit_research.rs` runs a scripted match of `mods/showcase_research` with all 12 technologies and, for each stat, the same match with an engine fault
(`TURTS_ENGINE_FAULT=wrong_move_speed` and the like, feature `test-probes`): the audit stops each one. Not checked yet: the research of a construction that was held for lack of room (its site is
placed in the phase `Construction`, where the audit checks the accounting only), a player `Repair` order or
the walk of an automatic repair (the audit does not accept the behaviour `Repair` yet: an `order_repair` of a player stops the audit with `has an invalid behavior/target policy pair`; a medic that stands
next to its target repairs with no walk and is checked).

**What the audit checks in the combat phase.** The audit does not run a second combat simulation. It checks invariants that no engine choice can change
(`crates/turts_audit/src/combat_rules.rs`): a weapon never fires while its unit is stunned or has its weapon disabled (`StatusApplied` events) or has no
source (`powered_by`, `DisableWeapon`); a stunned unit never moves and a slowed unit moves at most its share of the speed; a producer never advances a job while it has no source
(`powered_by`, `StopProduction`); the damage that a hit applied is the damage of the table (base, bonus, cell, curve, armour, minimum, and the health); a conversion needs its channel time with the target in
the reach of the converter; a field repair never gives more health than the maximum; all damage of one tick lands together (see "Damage in one tick": no shot changes health, no shot comes after the
damage landed, and the health after the damage is the health of the start less the sum of the hits). A package that uses these mechanisms is checked with no new field. The replay (`--record`, `--replay`) also hashes the
status effects, the units without a source, the channels of conversions and the survey state, which the audit log does not carry.

`--economy-log PATH` writes the audit log (about 0.85 MB for each tick of a Holdfast match). The audit (`turts_audit`) validates it:
`cargo run -p turts_audit --example audit_log -- PATH` prints `AUDIT OK` or the first rule that failed. The audit accepts the orders that the
engine gives (a command with the origin `Engine`: start orders, spawn orders, the follow order of a rally on a resource node), a
`Surrender` order, a forfeit of the host (a human who did not come back), the end of the match (an operation of the phase `Outcome`), and the
automatic engagement of a unit that has an `acquire` capability and no order (the shape of the change: the acquired target, the move target and the move
rows; the replay decides which enemy the unit picks). A scripted match can still fail the audit in two places that the model does not cover yet: an order
that an accepted order does not clear a stale failure from, and the movement dispatch of a script order (`order_units` with a move order). It checks that an outcome change is recorded, that a result is never changed or removed, and that the end tick is the tick of the change. It does
not decide whether the victory rule holds: the replay does that.

**A scripted match.** A package with a script runs it in this mode, with the same ticks. Pace and seed do not change the result: the same package, the same seed
(`match_seed` in `server.ron`, or the one that the stats file reports) and the same orders end on the same tick with the same outcomes, with the
clock or with `--max-speed`. Two more fields are in the stats file: `match_seed` and `script` (`calls`, `faults`, `disabled`, `pending_events`, and `errors`: the tick, the kind, the file,
the line and the text of each fault). `reason` of an outcome that a script gave is `{"Scripted":"hill_held"}`; after three faults it is `"ScriptFault"`.
`mods/outpost` has the rule "hold the hill for 180 seconds" (3 minutes alone on the hill; a unit of the other team in it stops the count and the count starts again from 0). A bot does not hold the hill by itself, so a hill match needs the side that you test to move a unit there. A command script does
that (`--command-script`: a JSON list of orders at fixed ticks; unit 4 is the worker of slot 0 and unit 8 the worker of slot 1 on this map). With the idle profile above for both slots:

    [{"tick": 5, "slot": 0, "envelope": {"order": "outpost:order_move", "units": [4], "target": {"Point": {"x": 28.0, "y": 18.0}}, "queue": "Replace", "group": 0}}]

    turts_server "$S/server.ron" --bot 0,outpost:idle,1 --bot 1,outpost:idle,2 --command-script "$S/hill.json" \
        --max-speed --exit-at-match-end --stats "$S/stats.json"
    jq -c '{end: .match_end_tick, outcomes: [.match_outcomes[] | [.outcome, .reason]]}' "$S/stats.json"

The result was `{"end":3662,"outcomes":[["Victory",{"Scripted":"hill_held"}],["Defeat",{"Scripted":"hill_held"}]]}`: 5 ticks to give the order, about 100 ticks to walk,
3,600 ticks (180 seconds) to hold, and the tick of the event. Slot 1 against the same idle side gives the mirror result. The opponent bots of Outpost against each other end on a tick between 4,700 and 7,000
by a key building (seeds 1 to 8: 4,727 to 6,948) (`OpponentsDefeated` and `KeyUnitsLost`).
`docs/measurements/script-runtime.md` has the table. To see the same seed give the same match, give a script that uses `game.random` (for example `game.end_match_reason(game.random(2), "coin")` in a timer)
and run it with `match_seed: Some(1)` and `Some(3)`: the winner differs between the seeds, and not between two runs of one seed.

## 10. Going further: what `mods/outpost` adds

`mods/outpost` differs from the skirmish in rules that a player sees:

- **Two resources.** Ore becomes credits. Crystal becomes gems. Archers and Riders cost gems. The crystal nodes are in the middle of the map.
- **Three fighting units in a triangle.** Lancer beats Rider, Rider beats Archer, Archer beats Lancer (damage 2 times).
- **A second key building.** You lose when you lose your Headquarters or your Signal beacon.
- **A script** (`scripts/main.rn`). A team that has a unit in the circle in the middle of the map, with no enemy unit in it, for 180 seconds wins ("Hill held"). An objective line
  shows the hold time, a message line comes every 75 seconds, and a kill pays a bounty. The two key buildings stay the built-in defeat of `match.ron` (`Scripted(defeat: [...])`).
  The HUD has the two list widgets for the lines (`script_objectives`, `script_messages`).

To add a second resource, change these files (the packer then finds a missing one, because each is a reference):

1. `resources/crystal.ron` (an `Item`) and `resources/gems.ron` (a `Balance`). List both in `exports.resources`.
2. `nodes/crystal_patch.ron` with `item: "outpost:crystal"`, and `visuals/crystal_patch.ron` with `target: Node(...)`. List both.
3. `units/hq.ron`: a second `drop_off.rules` row `(item: "outpost:crystal", effect: Convert(balance: "outpost:gems", per_item: 1))`.
4. `units/worker.ron`: add the item to `inventory.accepts` and to `gatherer.items`.
5. The map: add `nodes` of the new type.
6. The bot: add a `Gather` row to `knowledge.recovery` for the new resource.
7. The HUD: show the new balance, for example `Format("Credits: {0}   Gems: {1}", [Balance("outpost:credits"), Balance("outpost:gems")])`.
8. A recipe cost can name both: `costs: [(resource: "outpost:credits", amount: 40, source: SlotBalance), (resource: "outpost:gems", amount: 10, source: SlotBalance)]`.

To change the win rule, edit `match.ron` (see the `match.ron` section). Add the new key unit to the map for both slots.
Tell the player: the `objective` text of the HUD is plain text. The engine does not make it from the rule.

---

# Reference: one section for each file kind

In each section: what the file is for, the fields that matter, an example copied from a real package,
and the error text that the packer gives for the likely mistake. Error texts are the real output of `turts-pack`.
Where the packer gives no error for a mistake, the section says so.

Every file is RON text. An unknown field is an error, and the message offers the right name when it is close.
A reference to another thing is `package:name`. A `Some(...)` value that is optional in the engine is often required
in the file: write `None` (see `units`).

A long `(allowed: ...)` list in a message is shortened to `(allowed: ...)` in this guide. The packer prints the whole list.

## manifest.ron

What it is for: names the package and lists every file of the game. The packer reads only the files that you list.

Fields: `id` (a-z, 0-9, _), `title` (optional, API 0.2.22: the name that the game menu, the lobby and the match host show; 1 to 60 characters; without it they show the id), `version`, `kind` (`Game` or `Library`), `engine_api` (a range), `dependencies`, `exports`,
`context` (`Server`, `Client`, or `Shared`), `capabilities` (write `[]`; the one known capability is `scripts.server`, see "scripts/"), `license`.
In `exports` these keys are required, even when empty: `units`, `maps`, `visuals`, `resources`, `nodes`, `production`.
Optional keys: `orders`, `interface`, `input`, `assets`, `combat`, `match`, `bots`, `scripts`, `visual_effects`, `recipes`,
`technologies`, and the terrain and utility keys. A game exports exactly one map.

```ron
(
    id: "template",
    title: "Template Game",
    version: "0.1.0",
    kind: Game,
    engine_api: "^0.2.22",
    dependencies: {},
    exports: (
        units: ["units/hq.ron", "units/worker.ron", "units/barracks.ron", "units/fighter.ron"],
        maps: ["maps/duel.ron"],
        visuals: ["visuals/hq.ron", "visuals/worker.ron", "visuals/barracks.ron", "visuals/fighter.ron", "visuals/ore_patch.ron"],
        resources: ["resources/credits.ron", "resources/ore.ron"],
        nodes: ["nodes/ore_patch.ron"],
        production: ["production/train_worker.ron", "production/train_fighter.ron"],
        orders: ["orders/move.ron", "orders/stop.ron", "orders/attack.ron", "orders/gather.ron", "orders/produce.ron", "orders/rules.ron"],
        interface: ["interface/hud.ron"],
        input: ["input/bindings.ron"],
        assets: ["assets/assets.ron"],
        combat: ["combat.ron"],
        match: ["match.ron"],
        bots: ["bots/opponent.ron"],
        scripts: ["scripts/main.rn"],
    ),
    context: Shared,
    capabilities: ["scripts.server"],
    license: "LicenseRef-TBD",
)
```

The template has a script, so it asks for the capability `scripts.server`; it has a `title`, so it asks for API 0.2.22. A game without a script keeps
`capabilities: []` and no `scripts` key. A game without a `title` keeps the older `engine_api` that it had.

The match host (`scripts/host/turts_host.py`) takes the title of a game from `--game NAME TITLE DESCRIPTION PACKAGE.tar`; with an empty TITLE it reads
the `title` of the package. `--games-file FILE` reads the same facts from a JSON file (`{"games": [{"name", "title", "description", "package"}]}`, the package
path relative to the file). The server bundle (`scripts/host/package-host.sh`) carries the release games; to add your game to a bundle, add its name to `RELEASE_GAMES` in
`scripts/package_lib.sh` and a line `name<TAB>one-line description` to `scripts/host/games.tsv`. No schema field changes: a package needs nothing new for the host.

Likely mistakes and the real messages:

    template/manifest.ron: exports.units: exported file `units/hqq.ron` is not in the archive
    manifest.ron: missing field `nodes` at line 20 column 5
    manifest.ron: unknown field `licence` at line 24 column 5; did you mean `license`? (allowed: id, title, version, kind, engine_api, dependencies, exports, context, capabilities, license)

A `.ron` file that exists but is not listed in `exports` is not an error. The packer prints one warning for it and exits with 0:

    template: units/spare.ron is not listed in exports and is not part of the game

The game ignores the file. A file that is not a `.ron` file (README, images, sounds, fonts, models) gets no warning.

## units/

What it is for: one file for each unit or building. A capability exists when its field is present.

Fields: `id`, `name`, `footprint: Circle(radius: R)`. These five must be written, with `None` when unused:
`movement`, `inventory`, `gatherer`, `drop_off`, `producer`.
Optional: `health`, `weapon` (`range`, `range_mode`, `cooldown_ms`, `damage`, `damage_type`, `ammo`, `targets`),
`armour` (`class`, `flat`), `acquire` (`range`, `leash`), `removal`, `constructor`, `placement`, `build_area`, `repairer`, and more.
A unit with no `health` cannot be killed. A key unit of the win rule needs `health`.

```ron
(
    id: "fighter", name: "Fighter", footprint: Circle(radius: 0.55),
    movement: Some((speed: 4.0)),
    inventory: None, gatherer: None, drop_off: None, producer: None,
    health: Some((max: 100)),
    weapon: Some((range: 6.0, range_mode: TargetSurface, cooldown_ms: 800, damage: 12,
        damage_type: Some("template:bullet"), ammo: None, targets: (slots: Enemy))),
    armour: Some((class: "template:body", flat: 0)),
    acquire: Some((range: 12.0, leash: 16.0)),
    removal: Some((by_command: true, contents: Destroy)),
)
```

**A gather rate that is not whole (API 0.2.20).** `gatherer.gather_per_second` takes whole items each second. For a finer rate write
`gather_per_second_milli` instead: thousandths of an item each second, so `1500` is 1.5 items each second and `333` is a third. Write one
of the two fields, not both:

```ron
gatherer: Some((items: ["template:wood"], gather_per_second_milli: Some(1500), unload_per_second: 10, interaction_range: 0.8)),
```

The server pays the rate tick by tick and keeps the exact remainder, so no income is lost or invented: after any number of ticks the
total is the rate times the time, rounded down once (a unit that gathers for 10,000 ticks at 20 ticks a second with `1500` takes
exactly 750 items). The engine
keeps the remainder only while the unit gathers; a trip to the drop-off starts the count again, as it does for a whole rate. The
field needs `engine_api: "^0.2.20"`. `unload_per_second` stays whole. Messages:

    template/units/worker.ron: gatherer.gather_per_second_milli: write `gather_per_second` or `gather_per_second_milli`, not both
    template/units/worker.ron: gatherer.gather_per_second_milli: must be positive
    template/manifest.ron: engine_api: `gatherer.gather_per_second_milli` needs engine api 0.2.20; `^0.2.19` admits 0.2.19

**Gatherers that pass through each other (API 0.2.35).** By default the gatherers of one owner are bodies like any own units: they steer
round each other, push each other and wait for each other. At a wide drop-off or a node, a crowd of them drives to the same point, queues
there and shakes (one step forward, one step to the side), and the model of the unit turns with the shake. Write
`pass_own_gatherers: true` in the `gatherer` of a unit type to change this for that type:

```ron
gatherer: Some((items: ["template:wood"], gather_per_second: 2, unload_per_second: 20, interaction_range: 2.5, pass_own_gatherers: true)),
```

While two gatherers of the same owner are both on a gather order (any stage of the cycle except Idle) and both have the field, they do
not collide: no separation, no push, no stop. They still collide with every other body (buildings, units of another owner, own units that
are not gatherers or that have no gather order). Each such gatherer also takes its own place on the ring round its node or drop-off: the free
place nearest to the line from the target to the gatherer, on one lattice of equal angles. It drives straight to that place and works when
it is in `interaction_range`. No place is a queue: when a ring has no free place for the gatherer (more gatherers than places), it takes the place
with the most room and overlaps the others there; it does not wait. A node of `radius: 2.5` with gatherers of `radius: 2.0` and
`interaction_range: 2.5` holds about 10 places, of which the near half can be reached in a straight line. A gatherer that leaves
its gather order (a Move or a Stop) is a body again, and the normal separation pushes it apart from the gatherers that it overlaps.

The place is chosen from the geometry and the arrival order at the target (the nearest gatherer chooses first); the unit id decides
nothing. Without the field nothing changes: a package that does not write it moves its gatherers exactly as before. In `mods/hvm`
(measured with 4 and 8 supply trucks, 180 s, on the fixture package `crates/turts_pack/tests/fixtures/gather` that holds the numbers of the trucks of `mods/hvm`: `crates/turts_pack/tests/gather_approach.rs`) the field takes the longest trip to the
drop-off from 1.8 times the straight line to 1.07, the largest number of shakes in one trip from 23 to 4, and raises the income by 7 to 24 percent.
The field needs `engine_api: "^0.2.35"`; the packer refuses an older requirement with
`engine_api: \`gatherer.pass_own_gatherers\` needs engine api 0.2.35; \`^0.2.34\` admits 0.2.34`.

**A building that shoots and trains (API 0.2.20).** A unit can have `producer` and `weapon` together: a Town Center or a
fortress with a bow that also trains units. The two do not share state. The weapon keeps its own cooldown and ammo; the
producer keeps its queue; one does not stop the other. The unit also keeps `constructor` beside them. The rule "at most one
work capability" still holds for every other pair: `weapon` beside `gatherer`, `machine`, `research`, `extractor`,
`inserter` or `conveyor` is refused, and so is `producer` beside those. The pair needs `engine_api: "^0.2.20"`; a package that
says `^0.2.19` or lower gets `\`weapon beside producer\` needs engine api 0.2.20`. An armed building with `movement: None`
shoots what is in `weapon.range`; give it `acquire` to make it pick targets on its own, as a tower does. A `Stop` or
`Hold` order does not cancel its queue. A manual `SetEnabled` order that switches the unit off stops the weapon and the queue.

**Where a new unit appears (`producer.spawn_offsets`).** The list gives the points, as offsets from the producer, where a new unit may appear. The
engine tries first the offset that faces the rally point (the middle of the map unless the player sets a rally point), then the others in the order of
the list; the first one that is free wins. Offsets that face the rally point alike (for example every offset when the rally point is straight north, or
the two sides of the line to it) are ranked by how much they face the middle of the map. When the rally point is the producer itself, the middle of the map is
the direction. Only then the order of the list decides. So a producer in the east of a map and one in the west at the mirror point send their units the same way
(toward the middle), for any list, rally point and blocked offset. Before 2026-12-01 the first offset of the list won on both sides, and a
base on the far side of a mirror map had its new units appear behind it. No new field and no change of the API version: a package that lists its offsets
`(+x, +y, -y, -x)` now sees the units of an east base appear on its west side.

Likely mistakes and the real messages:

    template/units/fighter.ron: unknown field `helth` at line 5 column 5; did you mean `health`? (allowed: ...)
    template/units/hq.ron: missing field `movement` at line 10 column 1
    template/units/hq.ron: producer.recipes[0]: unknown reference `template:train_wrker` (allowed: template:train_fighter, template:train_worker)
    template/units/hq.ron: producer.recipes[0]: content id `train_worker` must have exactly one `:`
    template/manifest.ron: exports.visuals: unit `template:fighter` has no visual; add a file under visuals/ for it and list the file in exports.visuals

## production/

What it is for: one recipe. A producer makes a unit for a cost in a time. A building that a unit places uses the same file kind.

Fields: `id`, `name`, `output_unit`, `duration_ms`, `costs` (each: `resource`, `amount`, `source: SlotBalance`),
`payment` (`ChargeOnQueue`, `ReserveThenCharge`, `ChargeOverTime`), `cancel_refunds` (`queued`, `running`, `output_blocked`).
The producer lists the recipe in its `producer.recipes`. A cost can name more than one resource (see `mods/outpost/production/train_archer.ron`).

```ron
(
    id: "train_fighter", name: "Train Fighter", output_unit: "template:fighter", duration_ms: 4000,
    costs: [(resource: "template:credits", amount: 50, source: SlotBalance)],
    payment: ChargeOnQueue,
    cancel_refunds: (queued: (numerator: 1, denominator: 1), running: (numerator: 1, denominator: 2), output_blocked: (numerator: 1, denominator: 2)),
)
```

A recipe can have a key: `hotkey: Some("key_train_fighter")`. The text is the name of an action of `input/bindings.ron`.
When the player selects a producer that has the recipe, the key trains the unit (the same order as the button). When the
player selects a constructor that has the recipe, the key starts the placement of the building (the same as the button). The key works
for the first unit of the selection. The key and the button agree: while the button of the recipe is dim (a missing building or research,
a full queue, not enough resources), the key starts nothing, and the player gets the reason of the button as a notice
("Field headquarters: Gun turret - Needs: Barracks"). A click on the dim button starts nothing and gives the same notice. The server still checks each order that goes out. A button with `hotkey_label: true` shows the key, for example `Crossbowman [X]`. The key shows in a short form of four characters or fewer
(`Del` for `Delete`, `Bksp`, `PgUp`, `PgDn`, `Ins`, `Esc`, `Spc`; `C+Q` for `Ctrl+Q`) so that it fits a small button. The settings page keeps the full name.
A button with no label shows the key alone (`[Del]`). A word of the text that is wider than the button (an estimate of 0.6 em for each letter, from the width of the
button in pixels and its font size) is cut with `...`, so the label never leaves the button. A button with a width of `Fill` or `Fit` is not cut.
Each recipe has its own action, so the default keys are unique, as for every action. A recipe with no `hotkey` keeps only its button.
Shipped RTS games use one of two ways: a fixed key for each button place (StarCraft II grid keys), or a key for each unit
(Age of Empires II). The engine uses a key for each recipe, because the mod then keeps the same key when it moves the button.

```ron
(id: "train_soldier", name: "Crossbowman", output_unit: "holdfast:soldier", duration_ms: 10000, hotkey: Some("key_train_soldier"), ...)
```

Likely mistakes and the real messages:

    template/production/train_fighter.ron: output_unit: unknown reference `template:figther` (allowed: template:barracks, template:fighter, template:hq, template:worker)
    template/production/train_fighter.ron: costs[0].resource: unknown reference `template:credit` (allowed: template:credits, template:ore)
    template/production/train_fighter.ron: missing field `costs` at line 5 column 1

### Economy mechanisms (API 0.2.25)

`mods/showcase_economy` shows each mechanism in the smallest match; its README says what to look at. Each mechanism is a capability of the
engine for every package. The policy (which resource, how many, which building) is in your files.

**A hard unit limit: `BlockStart`** (G3). A supply resource (`kind: Supply`) is "provided" by units (`provides`) and "used" by units
(`consumes`). By default a producer that has no rule makes the unit and the slot is then short. A producer with `BlockStart` does not
start the job instead:

    producer: Some((recipes: [...], queue_capacity: 5, spawn_offsets: [...],
        when_short: [(resource: "mygame:food", effect: BlockStart)]))

The job stays first in the queue, with its payment kept, until the output fits. "Fits" means: what the slot uses, plus what the units of the
running jobs of the other producers of the slot will use, plus the output of this job, is at most what the slot provides. Two producers
cannot both start into the last free place. A recipe whose output uses none of that resource always starts, so a producer that also makes
the provider cannot lock itself. Shipped RTS games do the same (StarCraft II "supply blocked", Age of Empires II population cap).
`BlockStart` applies to `producer` only (the packer refuses it on a weapon or a constructor). It reads the live totals, so a farm that
finishes, or a unit that dies, lets the job start on the same tick. The order between two producers that compete is their physical order
(the same rule as for the other operating work); the unit id never decides.

The player sees the job state `supply_blocked` in the job list (`ItemField::State`). The text is `states["supply_blocked"]` plus the
resource name, for example `Not enough: Food`. The state key is new in 0.2.25. The bot interface shows the job as
`WorkState::SupplyBlocked(resource)`. Wire protocol 15 carries `RecordState::SupplyBlocked`.

**A recipe that needs a building or a technology: `requires`** (G11). A recipe lists the units or technologies that the owner needs first:

    (id: "train_fighter", ..., requires: ["mygame:armory"])

A unit counts when the owner has a finished one that is alive (a site does not count; a unit of another slot does not count). A
technology counts when the owner has researched it. The server refuses a queued job (`Produce`) and a placement (`Construct`) with the
reason `prerequisites_missing`. The build menu shows the entry disabled; its `Item(Reason)` is `reasons["prerequisites_missing"]` (default
`Needs`) and the name of the first missing unit or technology, for example `Needs: Armory`. The notice line of a refused order has the same words (the wire refusal names no prerequisite, so the client finds the name from the order it sent and from its replica), and it starts with the name of the order: `Train fighter - Needs: Armory`. A job that is already queued is not checked again:
if the Armory dies later, the queued Fighter still trains. The packer refuses an entry that is neither a unit nor a technology, the output of
the recipe itself (the first one could never be made), and a name that appears twice. The bot interface shows the missing entries in
`CostQuote.missing` (the answer of `Query::Affordability`) and refuses a building place (`Query::Placement`) that lacks them. The shipped
bot controller for units does not ask first: it proposes, and the server refuses until the building exists.

**Upkeep: a cost for each period while a unit lives** (G13). A unit type lists what its owner pays:

    upkeep: [(resource: "mygame:credits", amount: 1, period_ms: 5000, when_short: [DisableWeapon])],

`resource` is a `Balance`. The engine keeps one group for each slot, unit type and upkeep row: the number of live units, the tick of the next
payment, and whether the last payment failed. In each period it takes `count x amount` from the slot balance in one payment (exact integers; one
ledger write for the whole group, no write for each unit and no work for each unit on a tick). The clock of a group starts on the first tick after
its first unit joins and restarts when the group has no unit. A unit that joins later pays from the next period of the group. When the balance
cannot pay the whole sum, the whole group is short: its `when_short` effects apply to every unit of the group, the payment is tried again on each
tick, and a late payment starts a new period (no backfill). No unit is chosen to pay or to fall short, so the unit id decides nothing. Effects are a
closed list: `DisableWeapon` (the weapon neither fires nor acquires, as `WhenShort` `Disable` on a weapon) and `StopProduction` (the jobs of a
producer do not advance and it shows a hold). The packer needs a weapon for `DisableWeapon`, a producer for `StopProduction`, a positive amount and
period, a `Balance` resource, and one row for each resource. The movement of a unit is not slowed and no damage is done over time (not in 0.2.25).
Shipped RTS games use a continuous flow that stalls (Supreme Commander) or a pool that blocks new units (supply); a periodic group payment is the
cheap form that keeps exact integer accounting. At 1,000 immobile units the mean tick was 4.0 to 4.4 ms with and without upkeep; the difference
(about plus or minus 0.25 ms) is below the noise between two runs (`cargo test --release -p turts_pack --test lane_e_econ -- --ignored --nocapture
upkeep_cost`). The audit checks each payment (`UpkeepPaid` event): the group is due, the amount is the units times the upkeep, the balance could pay.

**A building that needs a source in range: `powered_by`** (G15). A unit lists the source units that it needs:

    powered_by: Some((sources: ["mygame:pylon"], range: 10.0, when_unpowered: [DisableWeapon])),

The unit works only while its owner has a finished, living unit of a listed type within `range` (centre to centre). Once at the start of each
tick the engine does one pass over the units: it collects the sources and the units that need one, and tests the distances, so a catalog with no
`powered_by` pays nothing. The effects are the same closed list as for upkeep. A unit with no source in range stops at once, and works again on the
tick that a source is in range again (a new Pylon, or a Pylon that is built nearer). A destroyed source counts as gone on the next tick. A source
does not need a source itself (no chains). A site is not a unit that works, and a site of a source does not count.

**Ports that join by themselves: `auto_join`** (G8). A utility type (`utilities/*.ron`, API 0.2.18) can say how close two ports must be:

    (id: "power_line", ..., exposure: Operate, auto_join: Some(12.0), ...)

Ports of this utility type that one owner has, and whose port points (unit position plus the port offset) are at most 12 world units apart (inclusive), are one
network with no route order and no segment. The join is transitive: a chain of ports, each within the radius of the next, is one network. A route
still joins ports that are farther apart, and a route and the radius together give the union. Ports of two owners never join. The unit id
decides nothing: the networks are found by position (a sweep over the port points sorted by x), so the same units in any creation order give the same
networks. The packer needs a finite radius above 0 and at most 64 (the largest segment length). A computer player and a new player get power or
fuel with no line drawing; the explicit routes of `mods/utility_yard` work as before. The cost is one sort and one sweep over the ports of each
(slot, utility) pair that has `auto_join`, once a tick, after the utility pass that already visits every port; a utility type with no `auto_join` pays nothing.
Shipped RTS games do this with a coverage radius (StarCraft II Pylon power field, Command and Conquer power plants that power the base): the field is the join rule here.

## Logistics that a player builds (API 0.2.28)

What it is for: a drill, a belt and an arm are units like any other. A constructor can build them, a player lays them from an empty map,
and the match runs them in the same way as the ones that a map places (`mods/forge`). `mods/showcase_industry` is the example: one
builder, 200 credits, an ore vein and a target drone. The player lays a drill, an arm, a belt, a press and a turret; the turret kills the drone.
Factorio and Satisfactory do the same: you drag a belt, turn a part with a key, and each piece has a price. A part is placed when you click, and not
before it finds its neighbours.

**What you write.**

- A recipe in `production/` whose `output_unit` has `extractor`, `inserter` or `conveyor`, and a constructor that lists it in `constructor.buildings`.
  Before API 0.2.28 the packer refused this (`construction of extractors, inserters, and conveyors is not supported in this engine build`).
  The recipe costs and `cancel_refunds` work as for a building: each belt piece is its own site with its own cost, and a cancel gives back the
  `running` share. Give the constructor enough `concurrent_sites` and `queue_capacity` for a long belt: a drag of 40 pieces is 40 orders.
- `placement: Some((gap: 0.0, ...))` on the units of the line. A `gap` of exactly 0 lifts the least gap that the packer asks for (the largest
  mobile diameter plus 0.2), so that belt pieces, arms and machines can touch. Between two buildings the larger `gap` still counts: a belt
  beside a house keeps the gap of the house. A `gap` between 0 and the least is refused as before.
- A drill needs `inventory` and `extractor` as always. The engine binds it to the nearest node in `extractor.interaction_range` of its edge. A
  drill with no such node is refused (`target_invalid`) and costs nothing.
- An arm (`inserter`) takes from the unit at `reach` behind it and gives to the unit at `reach` in front of it. A belt piece or an arm is placed with a
  facing; with no facing the order is refused (`target_invalid`). An arm that is placed before its neighbours is not an error: it
  looks for its two ends every fifth tick until it has both (a map arm and an arm of a destroyed neighbour do the same).
- `engine_overrides: [(name: "rotate", bindings: [Key(code: "KeyR", mods: [])])]` in `input/bindings.ron` binds the engine action `rotate`.
  It has no default key, because any key can clash with a key of your game. A recipe that makes a belt piece or an arm needs a game that binds it.

**What the player does.** Choose a belt in the build menu, press and drag along the ground, and release: one order for each piece, along the
longer side first, with one corner (the piece at the corner faces the second leg). `rotate` turns the next piece or arm before the click. A drill
ghost snaps to the nearest ore node. The ghost shows the side as an arrow, and each piece of a drag in the green or red of `world.placement`.
One drag lays at most 60 pieces (the server takes 64 orders in a burst).

**How the belt joins.** A line is a chain. The piece after the last piece of a line is the cell that the last piece faces. When a piece is finished
it joins the line that leads into it and the line that it leads into, so the order in which the sites finish does not matter. A piece that
faces the middle of another line, or that no piece faces, is a line of its own: items do not cross from one line to another by themselves.
Use an arm to move items from one line to another. Two belts that cross do not connect. Removing a piece (`removal`) splits the line.

**API version.** A package that uses any of these needs `engine_api: "^0.2.28"`. The version table names them:
`constructor builds a drill, an arm or a belt`, `placement.gap: 0.0` and `engine action rotate`. With `^0.2.24` the packer says
`constructor builds a drill, an arm or a belt needs engine api 0.2.28; ^0.2.24 admits 0.2.27`.

**The audit.** `--economy-log` and `turts_audit` check a match that builds a line. The audit has its own copy of the rule (a belt piece or an
arm needs a facing; a drill needs a node in reach), and it takes the drill, arm and belt operations of a map with terrain.

## Ground survey, props, site look and wreck (API 0.2.28)

`mods/showcase_industry` shows each of these. They are rules or presentation that any package can use; none is built for one game.

### Ground survey (`vision.survey`, G9)

What it is for: a deposit below the ground that a player must find. Civilization (a geologist or prospector) and Stellaris (a survey ship) show a hidden
resource to the owner only. The engine keeps the geology private (`terrain` with `generation`, section "maps/"); a survey moves one cell of it into
the knowledge of one slot.

```ron
(id: "surveyor", ..., vision: Some((radius: 10.0, survey: Some((radius: 6.0, duration_ms: 3000)))), ...)
(id: "ore_seam", ..., placed_removal: NoYield, survey_marker: Some((colour: "#ffcc33", label: "Ore seam")))
```

- A unit with `vision.survey` that **stands still** for `duration_ms` reveals the cells within `radius` of itself to **its owner's slot**. A move
  starts the count again at the new place. A unit scans without an order, and each place once; move it to scan another place. A site does not scan.
  `radius` is at most 64 units and `duration_ms` at most 600,000 (the packer refuses 0 and larger values: `vision.survey.radius`).
- A terrain material with a `survey_marker` is a deposit. A surveyed cell shows each buried layer of such a material below the natural top of its column:
  `bottom` and `top` are elevation steps of the datum, not heights above the surface, so a surface that moves does not move the deposit. A dug cell
  shows what is left, and a filled cell does not show the fill. Layers of a material with no marker are never shown. `colour` is `#RRGGBB` and `label`
  has 1 to 32 characters.
- Privacy. The server sends the survey view to the slot that surveyed, and to no other slot. A client of another slot gets no record, so a modified
  client cannot read a deposit that it did not find. The names of the materials are public (the terrain dictionary); the place of a deposit is not.
  Discovery belongs to the slot. A team that shares knowledge is a rule for a later API.
- The view rides the snapshot and the delta of the slot (wire protocol 15, `records.surveys`). A delta holds it only on a tick where it changed.
- The player sees a faint square on each surveyed cell and a ring with a column in the marker colour on each deposit cell.
- A computer player reads the same finds with the query `Query::Deposits(DepositQuery { material })` (`turts_bot`): one row for each surveyed cell
  with at least one layer, in cell order. A slot that surveyed nothing gets an empty page. The stock bot controllers do not survey (a bot recipe is `Produce` or
  `Construct`); a controller of your own can send a surveyor with an ordinary move order.
- Needs `engine_api: "^0.2.28"`. The version table names `vision.survey` and `terrain material survey_marker`.

### A work prop (`work_prop`, G16)

What it is for: the scanner that stands on the ground while a surveyor works; a drill bit at a node while a worker gathers. It is presentation only.

```ron
(target: Unit("showcase_industry:surveyor"), shape: Capsule(radius: 0.4, height: 1.2),
 work_prop: Some((when: Survey, prop: (shape: Cuboid(x: 0.9, y: 0.9, z: 0.5), colour: "#ffcc33"), offset: 1.1)))
```

`when` is `Survey` (the prop stands beside the unit while it scans, `offset` units along the x axis of the map) or `Gather` (the prop stands at the node
while the unit takes from it). A prop is a plain `Capsule` or `Cuboid`; a glTF prop is not built yet. The client reads the own slot's records only, so it
never shows a prop for a unit that it may not see.

### The site look (`site`)

A building under construction was the finished model with fewer health points. With `site: Some((stage: Some((shape: ..., colour: "#c9b27c")), outline: true))`
the client draws a stage that rises from 15 percent of its height to the whole as the site progresses, and a ring in the team colour around the footprint.
The stage and the ring go away when the site completes. The stage stands on the ground where the site is, also on a hill (API 0.2.32).

**A model for the site (API 0.2.32).** `site: Some((model: Some((asset: "hvm:human_build_site_glb", scale: 8.0, lift: 1.5))))` shows a model (a foundation with scaffolding)
in place of the stage. `scale`, `yaw_deg` and `lift` mean what they mean in the model of a unit, and the pack check fits the scaled model to the footprint of the unit
and wants its lowest point on the ground (`site.model.bounds`, `site.model.pivot`). How shipped games do it: the scaffold stands for the whole build and goes away at the end.
Here it stands whole until 85 percent, then sinks into the ground by its own height, while the finished model of the unit rises out of the ground as the build goes. The plain
`stage` shows until the model is loaded.

### The wreck (`wreck`)

`wreck: Some((prop: (shape: Cuboid(x: 1.2, y: 1.2, z: 0.3), colour: "#3a3a3a"), secs: 20))`: a unit of this visual that dies leaves the prop for `secs`
seconds (1 to 600) at the place where it died. A wreck has no rule: it does not block a unit, it holds no resource and it is not a unit. The client
places it when its death presentation releases the death of the unit (the same moment as the `death` effect); the server knows nothing of it.

**A model for the wreck (API 0.2.32).** `wreck: Some((prop: (...), secs: 30, model: Some((asset: "hvm:human_wreck_glb", scale: 4.0, lift: 0.8))))` draws a model in place of the
plain `prop` when the model is loaded (the `prop` stays the fallback). A wreck stands on the ground where the unit died, also on a hill. The same checks as for the site model.

The packer checks the colours, the shapes (every size positive; a capsule taller than its two caps), `offset` (finite, at most 32) and `secs`. The version
table names `visual.work_prop`, `visual.site`, `visual.wreck`, `visual.site.model` and `visual.wreck.model` (API 0.2.32).

The owner of a model with `team_material` can change (a unit that the `convert` weapon takes over): the client builds the model again with the new colour (API 0.2.32).

## Ground layers and decoration (API 0.2.34)

A flat map or a map with a terrain can have a ground that is not one texture. A map can paint up to four layers over the base ground, and it can scatter models over the ground.
Both are client presentation only: the simulation never reads them, nothing is on the wire, and no rule changes. Both need `engine_api: "^0.2.34"`. A package that writes
`ground.layers` or `ground.decoration` for `^0.2.33` is refused with `engine_api: \`ground.layers\` needs engine api 0.2.34`. How shipped RTS games do this: the ground is
a splat map of 4 or more layers with a macro colour change over the map, plus worn tracks, aprons under the bases and scattered detail objects. The package `mods/hvm` (map `front`) is the example.

**Layers (`ground.layers`).** Layer 0 is the base ground (`ground.base_colour`). Layers 1 to 4 are `layers: [...]`. Each layer is an image of `assets.images`, a `tile_size` in metres, an
optional `tint` (`#RRGGBB`, multiplies the image) and a list of `shapes` that say where the layer shows. Layer `n` paints over layer `n - 1`.

```ron
ground: Some((base_colour: "hvm:ground_wasteland", normal: None, tile_size: 16.0,
    layers: Some((
        base_tint: "#ffffff",
        variation: (macro_strength: 0.24, macro_scale: 44.0, break_tiling: false),
        layers: [
            (base_colour: "hvm:ground_cracked", tile_size: 14.0, tint: "#ffffff", shapes: [
                (shape: Circle(centre: (x: 150.0, y: 40.0), radius: 22.0), feather: 9.0, wobble: 4.5, opacity: 0.9),
            ]),
            (base_colour: "hvm:ground_road", tile_size: 12.0, shapes: [
                (shape: Path(points: [(x: 51.0, y: 96.0), (x: 80.0, y: 92.0), (x: 108.0, y: 96.0)], width: 3.5), feather: 1.4, wobble: 0.9),
            ]),
        ],
    )),
)),
```

- *Shapes, not a mask image.* A shape is one of `Circle(centre, radius)`, `Rect(centre, size, rotation_deg)`, `Path(points, width)` (a line with round ends: a track) and `Polygon(points)`. A modder
  can write them by hand or a script can write them, the map file stays small, and the same shape type also gives the area of a decoration. The client paints the shapes into one RGBA mask
  when the match starts (a texel is 0.5 m; a ground larger than 1024 m has larger texels, so the mask never has more than 2048 texels on a side). A package does not need to ship a mask picture.
- *Soft edge.* The coverage is 0 at the edge, grows over `feather` metres inside the edge, and stays at `opacity` (default 1). `feather` is at least 0.00001 and at most half the width of the shape.
  `wobble` (metres, default 0) moves the edge with smooth noise, over `wobble_scale` metres (default 8), so that a patch does not look drawn with a compass. Where shapes of one layer overlap, the strongest counts.
- *No repeat shows.* `variation` has two tools. The first is always on: `macro_strength` (0 to 1, default 0.22) and `macro_scale` (metres, default 40) change the brightness slowly over the ground, in two
  scales of noise, so that no two tiles look the same. It costs a little arithmetic and no texture read. The second is `break_tiling` (default false): it blends each image with a second copy at another scale and angle.
  It costs one more texture read and one noise for each layer on each pixel. In the browser test of `docs/measurements/ground-layers.md` it doubled the frame time of the `hvm` ground, so turn it on only for a layer
  whose repeat you can see (a structured image such as cracked earth, in a large patch). `base_tint` multiplies the base ground.
- *Images.* The layer images and the base image are resampled to one square size: the largest of the images, at most 512 on Low, 1024 on Medium and 4096 on High. Use square images of one size. The layers have no normal map in this edition; the base `normal` still works.
- *Checks.* The packer refuses 0 or more than 4 layers, more than 512 shapes in a list, a path or a polygon with too few points (1 for a path, 3 for a polygon) or more than 512, a colour that is not `#RRGGBB`,
  a `tile_size` that is not finite and positive, a `feather` out of range, an unknown image, and a number that is not finite (every coordinate is within 10000 world units). The old `ground.overlay` still works and paints over the layers.
- *The minimap* does not show the layers in this edition (NOT DONE: the minimap is a widget of the interface file with its own background colour).

**Decoration (`ground.decoration`).** A list of entries. Each entry scatters models over the map from a `seed`. The client computes the places, so all clients show the same objects.

```ron
decoration: [
    (id: "rocks_small", models: [(asset: "hvm:decor_rock_small_glb")], count: 1100, seed: 11, scale_range: (0.7, 1.5), min_spacing: 1.3,
     area: [(shape: Rect(centre: (x: 128.0, y: 96.0), size: (x: 316.0, y: 252.0)), feather: 14.0)],
     exclude: [(shape: Path(points: [(x: 51.0, y: 96.0), (x: 108.0, y: 96.0)], width: 5.5), feather: 1.0)],
     keep_out: (start_places: 25.0, nodes: 7.0, placements: 4.0)),
],
```

- `models`: one to eight choices. Each has an `asset` of `assets.models`, a `weight` (default 1), a `scale` (default 1) and a `yaw_deg` (default 0). The file must be a static model (no clips). The client puts the
  lowest point of the scaled model on the ground, less `sink` (metres, default 0). Use models that are 1.0 in scale and sized in metres, or set `scale`.
- `count` (1 to 5000; 8000 in all entries of a map) is the number of objects to place. The client can place fewer: a try that falls outside `area`, inside `exclude`, near a `keep_out` place or too near to another
  object of the entry (`min_spacing`, metres) is dropped, and it stops after 40 tries for each object. `scale_range` is the smallest and the largest random factor (default (0.8, 1.25)). Each object also turns by a random angle.
- `area` and `exclude` are lists of shapes (the same shapes as the layers). The coverage of a shape is the chance to place an object (or to refuse it), so a soft edge thins the objects out. An empty `area` is the whole map.
  Use a big `Rect` in `area` and a smaller `Rect` in `exclude` to get a ring around the edge of the map (the landmarks of `mods/hvm`).
- `keep_out` (metres, default 0): the distance to the start places (`visibility.start_locations`; a map with no `visibility` has none), to the resource nodes and to the placed units of the map. A unit or a building that a player makes later is not known at the start,
  so a decoration object can stand under it: keep the objects small or away from the play area.
- `shadow` (default false): the objects cast a shadow. An object with no shadow costs less. Known limit: the shadow pass does not read the fog of war, so a shadow can show an object on ground that nobody has explored
  (the object itself is not drawn there). `mods/hvm` sets no shadow for this reason.
- *What a decoration object is not:* it is not simulated, is not on the wire, blocks nothing (no collision, no placement rule, no line of sight), cannot be selected or clicked, and has no unit id. Under the fog of war it darkens as the ground does, and it is not
  drawn at all on ground that nobody has explored. The painted layers also fade to the base ground there, so that tracks and patches do not show where the map leads through the fog.
  The objects use the ground material, so one model draws in one batch. On Low the client draws every second object. API 0.2.37: a map with a terrain (`terrain`) can have decoration too (see "Ground on a map with relief" below); before 0.2.37 the packer refused it.
- The packer refuses an unknown model asset, a model with clips, `count` out of range, a `weight` or a `scale` that is not positive, `scale_range` that is not ordered, a negative distance, and an id that is empty or used twice.

The version table names `ground.layers` and `ground.decoration` (API 0.2.34), and `ground.cliff`, `ground.ramps` and `ground.decoration.terrain` (API 0.2.37). Tools: `scripts/hvm/make_ground_textures.py` (two seamless textures), `scripts/hvm/make_decor_models.py` (the models)
and `scripts/hvm/make_ground_map.py` (the block of shapes of the map `front`) show how a package makes its ground data with a script.

## orders/

What it is for: what the player can tell a unit to do. `rules.ron` says what a right-click means.

Fields of an order: `id`, `name`, `behaviour` (`Move`, `Stop`, `Hold`, `Attack`, `Gather`, `Produce`, `CancelProduction`,
`Construct`, `SetRally`, `Repair`, and more), `target` (`None`, `Point`, `Unit`, `PointOrUnit`, `Node`, `Job`, `Content`, `ContentAtPoint`),
`icon` (an image id from `assets.ron`), `hotkey` (an action name from `bindings.ron`), `units` (who gets the order), `description`.
Write `fire: None, engage: None, cursor: None, card: None` when unused.
Fields of `rules.ron`: `queue_depth` and `smart`: rows of `(target, needs, order)`. A row says: a right-click on `target`
gives `order` to a selected unit that has the capability `needs`. The `target` of a row is `Ground`, `OwnUnit`, `ForeignUnit`,
`ForeignUnitWeaponTarget`, `Node`, `ResourceNodeAccepted`, `Content` or `OwnDamaged`. For each selected unit the first row that matches is used.
A unit with no row for the target gets no order, and the player gets the notice `reasons["no_applicable_order"]` (or `reasons["not_applicable"]`).
A right-click on an own unit or an own building matches only a row with `target: OwnUnit` (or `OwnDamaged`). Write
`(target: OwnUnit, needs: Movement, order: "<package>:order_move")` for a `Move` order whose `target` is `PointOrUnit`: the unit then goes
to the building and stops at its side, as in the shipped RTS games. Without this row the right-click on an own building gives only the notice.

```ron
(id: "order_attack", name: "Attack", behaviour: Attack, target: Unit, fire: None, engage: None, icon: "icon_order_move", hotkey: "key_attack", cursor: None, card: None, units: ["template:fighter"], description: "Attack.")
```

```ron
(queue_depth: 16, smart: [
    (target: Ground, needs: Movement, order: "template:order_move"),
    (target: ForeignUnitWeaponTarget, needs: Weapon, order: "template:order_attack"),
    (target: ResourceNodeAccepted, needs: Gatherer, order: "template:order_gather"),
    (target: Node, needs: Movement, order: "template:order_move"),
    (target: Content, needs: Producer, order: "template:order_produce"),
])
```

**What the command card shows (HUD4, no new field).** The `CommandCard` list shows an order for the selected own units that its `units` list names.
The engine then reads the state of each unit that it can see (a site is public) and puts the order in one of three states:

- Hidden: the order can never apply to any of those units in its present state. A `CancelConstruction` order is hidden for a finished building
  and shown for a site. A site takes no other order but `SetRally` and its own `CancelConstruction` (the server refuses the rest), so every other order is hidden for a site.
  A selection of a site and a finished building shows the orders that one of them can take.
- Dim: the unit type can do the order, and there is nothing to do now. A `CancelProduction` order of a producer or a research station with an empty
  queue is dim. A unit type that lacks the capability is dim too (the rule before HUD4). The reason is the item field `Reason`:
  `reasons["unknown_job"]` for an empty queue (default `There is nothing queued to cancel.`), else `reasons["not_applicable"]`.
  A dim button takes no click. Show `Item(Reason)` in the tooltip of the card to tell the player why.
- Shown and on: at least one selected unit can take the order now.

The server stays the authority and still refuses an order that the card hid, with a reason for each unit (D65): a hotkey of a hidden order sends it.
Shipped RTS games do the same (StarCraft II and Age of Empires II show no cancel-construction button on a finished building, and a grey cancel button for an empty queue).

A rally point. A `SetRally` order sets where the units of a producer go. With `target: Point` the rally is a point on
the ground, and a new unit walks there. With `target: Node` the rally is a resource node. A new unit that leaves the
producer then gets the order that a right-click on that node gives it: the engine reads the `smart` rows of the package
of the producer, in order, and takes the first row with `target: ResourceNodeAccepted` (or `Node`) whose `needs`
capability the new unit has and whose order the unit accepts. So a producer of gatherers sends each new gatherer to work at
the node by itself. A unit that cannot use the order (a soldier from a Barracks) walks to the node and stops, as for a
ground rally. A new rally replaces the old one, and a ground rally clears a node rally. The engine names no resource and no
order: the rows are your data. To let the player set a node rally with a right-click, write one `SetRally` order with
`target: Node` and one smart row `(target: Node, needs: Producer, order: "<package>:<that order>")`:

```ron
(id: "order_rally_node", name: "Rally on a stand", behaviour: SetRally, target: Node, fire: None, engage: None, icon: "icon_order_move", hotkey: "key_rally_node", cursor: None, card: None, units: ["holdfast:base"], description: "New Villagers gather at this stand.")
```

```ron
 (target: Node, needs: Producer, order: "holdfast:order_rally_node"),
```

Put that row before the rows `ResourceNodeAccepted` and `Node` with `needs: Movement`; a producer has no `Gatherer` and no `Movement`, so
those rows do not apply to it. Package `holdfast` is the example. The `rally` list of `rules.ron` and `ground_rally: ApplyFirst`
are not built yet: the packer refuses them.

*A rally on a site (release 1, API 0.2.33, no new field).* A building site takes a `SetRally` order, and no other order. The player places a
Barracks, selects the site and right-clicks the ground: the site keeps the rally, it stays on the same unit when the building completes, and the
first unit that the building trains walks to it. A site that is cancelled or destroyed drops the rally with the unit. Nothing to write: a
`SetRally` order whose `units` list names the producer already serves its site (the site has the content id of the building). The line to the rally point shows
for a selected site as it does for a finished producer. StarCraft II, Age of Empires II and Command & Conquer let the player set the rally of a
building that is not finished.

**Units that start with an order (`start_order`, `spawn_order`).** Some games start their workers idle (Age of Empires 2); some start them
already at work (StarCraft 2). The engine has no default: your package chooses with data. A unit with no start order gets none.

- `start_order` on a map placement: that unit begins the match with the order, on the first tick, before any player command.
  `maps/field.ron`: `(unit: "holdfast:worker", owner_slot: 0, pos: (x: 23.0, y: 44.0), contents: [], start_order: Some((order: "holdfast:order_gather", target: NearestNode)))`.
  `target` is `Node(i)` (the place `i` in the `nodes` list of the map), `Point((x: 1.0, y: 2.0))`, or `NearestNode`: the nearest node that has
  something left, that the unit can gather, and that its slot can see. A tie goes to the lower node number; the unit number decides nothing.
- `spawn_order` on a unit type (`units/worker.ron`): `spawn_order: Some((order: "holdfast:order_gather", target: NearestNode))`. A unit type is not
  bound to a map, so only `NearestNode` is allowed. Every placed unit of the type that has no `start_order` of its own gets it on the first tick,
  and every unit of the type that a producer trains gets it when it appears. A ground rally of the producer does not apply to such a unit. A rally on
  a resource node (above) applies in place of the spawn order: the unit gathers from the node of the rally.
- The order must exist, must list the unit type in `units`, and must take the kind of target (a `Gather` order takes `Node`). If the engine
  cannot give the order (no node left, or none in sight), the unit stays idle; nothing else happens.

Messages:

    holdfast/units/worker.ron: spawn_order.target: a unit type takes `NearestNode` only, found `Node(3)`
    holdfast/units/worker.ron: spawn_order.order: `holdfast:order_gather` does not list `holdfast:soldier`
    holdfast/maps/field.ron: placements[1].start_order.target: node index 40 is outside the 13 map nodes
    holdfast/maps/field.ron: placements[1].start_order.ground_rally: a map unit has no rally, found `ApplyFirst`

**Surrender (API 0.2.4).** An order with `behaviour: Surrender` lets the player give up the match. Write `target: None` and `units: []`
(a unit list is an error). The server then marks the slot of the player Defeated with the reason `Surrendered`, and the victory rule
of `match.ron` decides the match as it does for any defeat: in a match of two, the other player wins at once. The engine does not
destroy any unit: the units stay, and the player can no longer give orders. A package with no `victory` rule has no result, so the
order is refused there. The order needs a `hotkey` that names a declared action; write that action with `default: []` so that no
key gives up the match by chance. The player starts it with the engine action `leave_match` (see "interface/"), which asks
"Surrender? Yes / No" first. `mods/holdfast/orders/surrender.ron` is the example:

```ron
(id: "order_surrender", name: "Surrender", behaviour: Surrender, target: None, fire: None, engage: None, icon: "icon_order_stop", hotkey: "key_surrender", cursor: None, card: None, units: [], description: "Give up the match. The enemy wins.")
```

Likely mistakes and the real messages:

    template/orders/attack.ron: units: unknown unit `template:fighters`
    template/orders/attack.ron: hotkey: unknown input action `key_attack`
    template/orders/move.ron: icon: unknown image asset `icon_order_mvoe`
    skirmish/orders/rules.ron: smart[0].order: unknown order `skirmish:order_rallyy`

## resources/

What it is for: the kinds of money and items. `Balance` is money in the slot account (credits). `Item` is a thing that a unit
carries (ore). `Supply` counts units that exist (for example a unit cap; see the `provides` and `consumes` fields of a unit).
A drop-off building converts an Item to a Balance (`drop_off` rule `Convert` in `units/hq.ron`).

Fields: `id`, `name`, `unit_name`, `kind`.

```ron
(id: "ore", name: "Ore", unit_name: "ore", kind: Item)
```

The likely mistake and the real message:

    template/resources/ore.ron: unknown variant `Itm` at line 1 column 50 (allowed: Balance, Item, Supply)

## nodes/

What it is for: a deposit that workers mine. The map places it (`nodes` in the map, with `remaining`).

Fields: `id`, `name`, `item` (must be an `Item` resource), `radius`.

```ron
(id: "ore_patch", name: "Ore patch", item: "template:ore", radius: 1.5)
```

Likely mistakes and the real messages:

    template/nodes/ore_patch.ron: item: unknown reference `template:orr` (allowed: template:credits, template:ore)
    template/nodes/ore_patch.ron: item: reference must name a Item resource

## combat.ron

What it is for: the damage table. Read [Damage and armour](damage.md) for the full rules.

Fields: `damage_types`, `armour_classes`, `minimum`, `cells` (each: `damage`, `armour`, `ratio`), and optional `tags` and `curve`.
A unit weapon names a `damage_type`. A unit `armour` names a `class`. A missing cell counts as 1/1.
`mods/outpost/combat.ron` is a damage-type triangle.

```ron
(
    damage_types: ["bullet"],
    armour_classes: ["body", "structure"],
    minimum: 1,
    cells: [
        (damage: "template:bullet", armour: "template:body", ratio: (numerator: 1, denominator: 1)),
        (damage: "template:bullet", armour: "template:structure", ratio: (numerator: 1, denominator: 2)),
    ],
)
```

Likely mistakes and the real messages:

    template/units/fighter.ron: weapon.damage_type: unknown damage type `template:bulet`; did you mean `template:bullet`? (allowed: template:bullet)
    template/units/fighter.ron: armour.class: unknown armour class `template:bodyy`; did you mean `template:body`? (allowed: template:body, template:structure)
    template/combat.ron: cells[1].armour: unknown armour class `template:structur`; did you mean `template:structure`? (allowed: template:body, template:structure)
    skirmish/combat.ron: curve.k: must be a positive ratio with a denominator above 0; use curve: Ratio(k: (numerator: 50, denominator: 3))

## Damage in one tick

All damage of one tick lands at the same time. StarCraft and StarCraft II do the same: two units can kill each other at the same moment.
A fixed order of units, by map side or by unit id, would let one side win every mirrored fight. The server works in two parts, and the result
does not depend on the order of the units:

1. Every weapon that is ready fires against the state at the **start** of the tick. A unit that dies in this tick still fires in it. A weapon picks its target from the
   health of the start. A shot spends its ammo and starts its cooldown. It never changes health.
2. Then the engine adds the damage of all shots for each target, takes it from the health once, and removes the units that have no health left. After that come the
   status effects of the hits and the conversions.

What a modder must know:

- **Mutual kills.** Two units that can each kill the other in one shot both die in the same tick.
- **Overkill.** When several shots hit a target that one shot kills, every shot is spent (ammo and cooldown), as in StarCraft. No shot moves to
  another target in that tick. The event `Fired` of each shot has `applied` against the health of the start, so the sum of `applied` can be above the health.
- **Heal and damage.** A heal (a `field` with `repair`, or a repairer) runs before the shots and never goes over the largest health. The damage of the tick
  is then taken from the healed health. A unit that the damage kills after the heal still dies.
- **Stun, slow and disable.** The effects of a hit start after the shots of the tick. A stunned target still fires the shot that it
  had ready in the tick of the hit. A target that dies in the tick takes no effect.
- **Take control and death.** A conversion that ends in the tick lands only when the target and the converter are both alive after the damage.
- **Two conversions of one unit in one tick.** If two slots finish a conversion of one unit in the same tick, the channel that **started first** wins:
  the player who started first does not lose to a later start. Only an exact tie (the same start tick) fails, and then both channels start again from 0.
  A channel that is restarted (a new target, a stun or a disabled weapon, or damage with `break_on_damage`) counts as a new start.
  Several converters of one slot convert the target one time.
- **A converter that is converted.** A unit that finishes a conversion in a tick in which it is converted itself converts only when its own channel started strictly earlier than
  the channel that converts it. Two units that convert each other follow the same rule: the earlier start converts, and an exact tie gives neither. The rule does not
  depend on the side or on the unit id.
- **Two converters with equal channels.** Two converters that convert each other with exactly equal channels (the same start tick and the same `channel_ms`) never resolve.
  Both channels start again in the same tick, so the tie comes back at each end of the channel. It ends only when one of the two channels starts again at another tick
  (a new target, a stun or a disabled weapon, or damage with `break_on_damage`) or when one of the two units dies.
- **A new unit.** A unit that is spawned in a tick cannot be hit in that tick. No weapon picks it as a target in that tick, and a weapon with `convert` does not pick it either.
  It can be hit from the next tick.
- **Targets at the same distance.** When a weapon chooses its target and two targets are at exactly the same distance (centre to centre), it picks the target with the
  smaller x, then the smaller y. The rule does not use the unit id.
- **Kill credit.** The slot that dealt most damage to the dead unit in that tick gets the kill (a tie: the lower slot), and inside the slot the unit with
  the largest hit (a tie: the lower unit id). Only the kill record (`killer_unit`, `killer_slot`, the statistics) depends on this.
- The order of the records inside one tick is by unit id. It changes no result.

The audit checks this rule: no shot changes health, no shot comes after the damage landed, and the health after the damage is the health of the start
less the sum of the hits. For conversions it checks that a unit is converted once in a tick, that a converter converts before it is converted, and that it converts only
with a channel that started strictly earlier. It cannot see a conversion that the engine dropped.

## Combat mechanisms of API 0.2.26

Four engine mechanisms for combat. Each one is data: any package can write it, and no package has a private shortcut. The server decides
every result. A match with the same seed gives the same result two times. All four need `engine_api: "^0.2.26"`.
`mods/showcase_combat` is the smallest match that shows them all (its `README.md` says what to look at). The new fields are
optional: a package that does not write them keeps its old rules.

### Flight: `movement.layer` and `weapon.targets.layers`

Shipped RTS games (StarCraft, Command & Conquer, Age of Empires) fly an air unit on a straight course, give it no collision with
the ground, and let only some weapons hit it. The engine does the same.

```ron
movement: Some((speed: 6.0, layer: Air(height: 5.0))),     // a unit that flies
weapon: Some((range: 12.0, cooldown_ms: 400, damage: 12, ammo: None,
    targets: (slots: Enemy, layers: Air))),                 // a weapon that hits air units only
```

- `layer` is `Ground` (the default, the rule before 0.2.26) or `Air(height: H)`. `H` is above 0 and at most 50 world units.
- An air unit ignores ground obstacles, terrain steps, buildings and ground units. A ground unit does not see an air unit as a body:
  a Drone over a wall does not block a Tank, and a Tank does not block a Drone. An air unit cannot have a `terrain_class`.
- Air units keep their own spacing: two air units never stay on top of each other (they push each other apart; a unit that meets
  another head on passes on its right). The push never makes a unit move faster than its `speed`.
- A group order that has only air units forms its slots with no regard for ground bodies. A group that has air and ground units forms its
  slots as a ground group; the ground units keep every rule of the flock (the movement tests of the engine run on it).
- A map placement checks overlap against units of the same layer only: a Drone can start over a building.
- `layers` is `Ground` (default), `Air` or `Both`. A weapon never fires at a target in a layer that it does not list, and a unit with
  `acquire` never picks such a target. A ground weapon cannot hit a Drone: only an `Air` or `Both` weapon can. The cursor of the client
  uses the same rule.
- An air unit sees and is seen by the normal rules (fog of war): its `vision` and the vision of the others work as for any unit.
- The client draws an air unit `height` above the ground, with its health bar and its name; the selection ring stays on the ground. The server
  has no height: it never changes a result.
- Not covered: an air unit that hovers over a construction site still blocks it (the placement rule checks every body).

Likely mistakes and the real messages:

    showcase_combat/units/drone.ron: movement.layer.Air.height: must be finite, > 0 and <= 50
    showcase_combat/units/flak.ron: unknown variant `Sky` at line 6 column 98 (allowed: Ground, Air, Both)
    showcase_combat/manifest.ron: engine_api: `movement.layer` needs engine api 0.2.26; `^0.2.24` admits 0.2.25 (written in units/drone.ron: movement.layer)

### Status effects: `weapon.on_hit`

```ron
weapon: Some((range: 6.0, cooldown_ms: 1500, damage: 1, ammo: None, targets: (slots: Enemy),
    on_hit: [
        (effect: Stun, duration_ms: 3000, against: ["showcase_combat:machine"]),   // machines only
        (effect: Slow(percent: 50), duration_ms: 5000),                           // every target
    ]))
```

The list of effects is closed:

| Effect | What the target cannot do |
| --- | --- |
| `Stun` | Fire its weapon and move. Its orders stay; it carries on when the stun ends. |
| `Slow(percent: P)` | It moves at `P` percent of its speed (`P` from 1 to 99). |
| `DisableWeapon` | Fire its weapon. It moves as before. |

Rules:

- `against` lists armour classes or armour tags (the same names as `weapon.bonus`). Empty: every target takes the effect. A person who is not in the list
  (a Rifleman) is not stunned by the EMP of the example, and is slowed.
- The effect starts after the hit and lasts `duration_ms` from the tick of the hit. All hits of one tick apply at the end of the combat phase, so
  the order of the shots in a tick changes nothing.
- A unit has one effect of each kind. A new hit of a kind that is active **refreshes** it: the end is the later of the old end and the new end. The
  durations do not add up. `Slow` keeps the lower percent while both are active. Different kinds are active together. A `Stun` includes a
  `DisableWeapon`.
- A hit that kills its target applies nothing. A target that dies takes its effects with it.
- The server sends the effects to every player who may see the unit (protocol 15). The client draws a marker above the unit (cyan for
  `Stun`, grey for `DisableWeapon`, orange for `Slow`) and the Activity line of the selection panel says "Stunned 3 s" (`SelectionPrimary(Activity)`).
- The audit log has the event `StatusApplied` for each effect that a hit starts or changes.

Likely mistakes and the real messages:

    showcase_combat/units/sapper.ron: weapon.on_hit[1].effect.Slow.percent: must be between 1 and 99, found 0. 0 would be a stun: write Stun
    showcase_combat/units/sapper.ron: weapon.on_hit[0].duration_ms: must be between 1 and 600000, found 0
    showcase_combat/units/sapper.ron: weapon.on_hit[0].against[0]: unknown armour class or tag `showcase_combat:machin`; did you mean `showcase_combat:machine`? (allowed: ...)

### Take control: `weapon.convert`

Mind Control (StarCraft), Yuri (Red Alert 2) and the capture of Generals give the controller a time in range. The engine uses the channel of Generals
and the lasting result of StarCraft.

```ron
weapon: Some((range: 7.0, cooldown_ms: 1000, damage: 1, ammo: None, targets: (slots: Enemy),
    convert: Some((channel_ms: 4000, break_on_damage: true, against: ["showcase_combat:machine"]))))
```

- The weapon does not shoot (its `damage` is ignored and may be 0). It picks a target as any weapon does: `targets`, `layers`, range, fog of war,
  and an Attack order on a unit.
- While the same target stays legal and in range, the channel runs. After `channel_ms` the target **changes its owner** to the owner of the weapon, for good. A
  package that wants the control to end writes a script (the operation `change_owner`).
- The channel starts again from 0 when the target leaves range, dies or stops being legal, when the weapon is stunned or disabled, and (only when
  `break_on_damage` is true) when the converter loses health. `against` limits the targets by armour class or tag. A converter has no `ammo` and no `on_hit`.
- The change of owner is the same engine function as the script operation `change_owner`: supply and income rows follow the new owner; the unit stops and
  forgets its orders; an order of the old owner that is still waiting for it is dropped; a site or a producer with queued work cannot be taken (its payments belong to the old
  owner). Attack orders of the new owner's units against it end with the reason `TargetInvalid`.
- Statistics: a conversion is not a loss and not a training. A converted unit that is later killed counts for its new owner.
- The client gets the new owner in the delta (protocol 15), also for `change_owner` of a script.
- The audit log has the event `UnitConverted`.

Likely mistakes and the real messages:

    showcase_combat/units/hacker.ron: weapon.convert: a converter does not hit: remove `on_hit`
    showcase_combat/units/hacker.ron: weapon.convert.channel_ms: must be between 1 and 600000, found 0

### Fields: `field`

StarCraft (Pylon power, Medic), Age of Empires II (Monastery) and Command & Conquer (Gap Generator) give a bonus to the units near a building or a hero. One
unit type can declare one field.

```ron
field: Some((
    radius: 9.0,                                   // the centre distance, in world units (at most 100)
    slots: Same,                                   // optional: Same (default), Ally, Enemy, Other, Any
    affects: ["showcase_combat:machine"],          // optional: armour classes or tags; empty means every unit
    weapon_damage: 6,                              // added to each hit of the units inside
    armour: [(stat: Flat, add: 3)],                // Flat, Points or FlatByType("type"), as ArmourModifier
    repair: Some((amount: 5, period_ms: 1000)),    // health back, at the ticks that are a multiple of the period
)),
```

- The modifiers use the rules of research (`WeaponModifier`, `ArmourModifier`: [Damage and armour](damage.md)): the weapon bonus is step 1 of the damage rule and it adds
  to the upgrades of the owner; the armour rows apply after the upgrades.
- A unit takes the effect of one source of each source TYPE: two Pylons of the same type do not stack, a Pylon and a Beacon do.
- The cost is one spatial query for each source in each tick, not one for each pair of units, so a match with 1,000 units stays cheap.
  The unit id decides nothing: sources are compared by type.
- The repair never goes over the largest health and never runs for a unit that is dead.
- The selection panel shows the bonus: `SelectionPrimary(WeaponDetails)` says "Damage: 31 shell (field +6)" and `SelectionPrimary(Armour)` shows the armour
  with the field rows. The client works this out from the units that it may see, with the same rule as the server (`turts_mod_api::field::reaches`).
- The audit log has the event `FieldRepaired`.

Likely mistakes and the real messages:

    showcase_combat/units/pylon.ron: field: does nothing: give it weapon_damage, armour or repair
    showcase_combat/units/pylon.ron: field.radius: must be above 0 and at most 100, found 900.0

## Research effects (API 0.2.31)

A technology can change a stat of a unit type for the slot that researched it. This is one engine mechanism for every package: the effect
is data in `technologies/*.ron`, the server decides the result, and a match with the same seed gives the same match two times. The
engine API must be `^0.2.31`. The effects `ArmourModifier` and `WeaponModifier` still work as before.
`mods/showcase_research` has one technology for each stat (its `README.md` says what to look at). Industry practice: Age of Empires 2
(the Blacksmith and the University) and StarCraft 2 (upgrades) change the stats of all units of a type, also the ones that exist, and the
effects add up in a fixed way. Warcraft 3 does the same for its upgrades.

    effects: [
        StatModifier(stat: MoveSpeed, unit: "mygame:rifle", op: Percent(25)),
        StatModifier(stat: ProductionTime, unit: "mygame:hq", recipe: Some("mygame:train_worker"), op: Percent(-20)),
        StatModifier(stat: SupplyProvided, unit: "mygame:pylon", resource: Some("mygame:food"), op: Add(2)),
    ]

- `stat`: one of the 12 stats below. `unit`: the unit type. The packer refuses a unit type that does not have the capability of the stat.
- `op`: `Add(n)` adds a signed whole number, in the unit of the stat. `Percent(p)` changes the value by a signed whole percent (-100 to 1000).
- `recipe` (only `ProductionTime` and `RecipeCost`): one recipe of the producer or of the constructor. Absent: every recipe of it.
- `resource` (only `SupplyProvided` and `RecipeCost`): one resource. Absent: every resource.

| Stat | What changes | `Add` counts | Units that exist when the technology completes |
| --- | --- | --- | --- |
| `MoveSpeed` | `movement.speed` | thousandths of a world unit each second | Read in each tick: all units of the type, at once |
| `SightRadius` | `vision.radius` | thousandths of a world unit | Read in each tick: the fog uses the new radius in the next tick |
| `MaxHealth` | `health.max` | health points | The current health moves by the same amount, never above the new maximum. A smaller maximum cuts the current health to it, and never below 1 |
| `WeaponRange` | `weapon.range` (the mode `Centre`, `Surface` or `TargetSurface` keeps its meaning) | thousandths of a world unit | Read in each tick |
| `WeaponCooldown` | `weapon.cooldown_ms` | milliseconds | The cooldown that runs now ends as it was; the next shot uses the new value |
| `ProductionTime` | the duration of the recipes of a producer or constructor | milliseconds | A job takes its time when it is queued (a site, when it is placed). A job that is already queued keeps its time, as it keeps its cost |
| `SupplyProvided` | the `provides` rows of the unit type | supply points | Each finished unit of the type provides the new amount; a unit built later provides it too. A removed unit takes back what it gave |
| `BuildRadius` | `build_area` | thousandths of a world unit | Read at each placement (server, computer player and placement ghost) |
| `RecipeCost` | the cost lines of the recipes of a producer or constructor | resource points | A job pays the cost at the time it is queued; the cancel gives back what it paid. A line that falls to 0 is dropped. The packer refuses a recipe that pays over time (its cost is read in each tick of the job) |
| `GatherRate` | `gatherer.gather_per_second` or `gather_per_second_milli` | thousandths of an item each second | Read in each tick. The fraction that is not paid yet is kept |
| `CarryAmount` | `inventory.capacity` | items | The capacity of each inventory of the type moves, never below what it holds |
| `RepairRate` | `repairer.rate_per_second` | thousandths of a health point each second | Read in each tick |

**The result.** All effects of the technologies that a slot finished on one stat of one unit type combine in this fixed order: (1) the base value and
all `Add` numbers are summed; (2) all `Percent` numbers are summed; (3) the sum of step 1 is multiplied by 100 plus the sum of step 2 (never below 0), divided by
100, and rounded once, half up. The order of the research never changes the result. Example: base 100, `Add(20)` and `Percent(10)` give (100 + 20) x 110 / 100 = 132 in
either order. A speed, a range, a cooldown, a time, a rate, a capacity or a maximum health never falls below 1 (thousandths or milliseconds for the
first ones); a sight radius, a supply, a build radius and a cost can fall to 0. The arithmetic is exact (whole numbers, `i128`). A length is
counted in thousandths of a world unit: it is converted once from the schema value and once back, and a unit type that has no row keeps its authored
value bit for bit, so a package that does not use the effect plays as before. The speed of a unit never goes above 100 (the bound of the registry).

**A unit that changes its owner takes the stats of its new owner.** A conversion (`weapon.convert`) and the script operation `change_owner` are one engine function. The stats follow the owner, as in the
Age of Empires 2 and StarCraft 2 upgrades of a player: the values that are read in each tick (speed, sight, range, cooldown, repair rate, gather rate, the cost and the time of a job) are those of the new owner
from the next tick, and the two values that the engine keeps for each unit move from the table of the old owner to the table of the new owner with the rule of a change of table: the current health moves
by the change of the maximum (never above the new maximum, never below 1), and the carry capacity becomes the new value, never below what the inventory holds. A unit that was at full health with
`thick_hide` (maximum 120) and is taken by a slot with no technology has 100 health. The supply that the unit provides moves to the new owner with the new amount. Before this rule the converted unit kept the
health and the capacity of the old owner while every other value followed the new one.

**The table is built once.** The engine builds one stat table for each slot when a technology completes (`turts_sim::economy::stats`), not for
each unit in each tick. The client builds the same table from the finished technologies that the server sends to the own slot
(`turts_mod_api::stats::StatTable`), so a player sees the value that the simulation uses.

**Radius values that exist.** `build_area` is the radius that a unit type gives to the sites of its owner (a site centre must be within `footprint.radius + build_area`
of the centre of an own finished unit with `build_area`: `crates/turts_rules/src/placement.rs`, `in_build_area`). It is the one that `BuildRadius` changes.
These radius values are not modifiable in API 0.2.31: `powered_by.range` (a rule of the unit that needs a source, not of the source), `field.radius`,
`acquire.range` and `leash`, `vision.survey.radius`, `gatherer.interaction_range` and `placement.node_clearance`.

**Movement and the flock.** The flock reads the speed of each unit in each tick (`crates/turts_sim/src/movement/ecs.rs`); no speed is stored in the group state, so
a change applies to a group that is on its way. A slow (status effect) is a percent of the effective speed. `crates/turts_pack/tests/research_effects.rs`
moves a group of 200 units with and without `swift_boots`: the step of each unit stays within the speed (0.20 and 0.25 for each tick), the group arrives and no
bodies overlap at rest.

**What the player sees.** `PrimaryField::Speed`, `Sight` and `BuildRadius` (new) and `MaxHealth`, `Range` (changed) give the effective value for an own unit.
The predicate `PrimaryUpgraded(field)` holds when the value is not the base value: show a marker beside it. The build menu rows give the cost and the time that the
server will use, and `ItemField::Upgraded` is the word `Upgraded` on a row that research changed (empty otherwise). The client cannot see the research of another slot: a
foreign unit shows the base values, with one exception. The health bar of every unit that the client sees is health / the maximum health that the server sends
with the health of the unit (wire protocol 16, `HealthRecord.max`; research of the owner included). So the bar of an enemy unit with a `MaxHealth` technology is
right, and the client learns the maximum only of a unit that it sees (a unit in the fog has no health record). `PrimaryField::MaxHealth` of a foreign unit shows the same sent maximum.

**The computer player** needs no change: it sees the fog that the new radius gives, and it checks a placement with the build radius that the server uses. A
technology is a recipe of the kind `Research` as before.

Likely mistakes and the real messages:

    showcase_research/technologies/swift_boots.ron: effects[0].unit: the stat MoveSpeed needs a unit type with `movement`
    showcase_research/technologies/thick_hide.ron: effects[0].recipe: only ProductionTime and RecipeCost take a recipe
    showcase_research/technologies/bulk_buying.ron: effects[0].recipe: the recipe is not a recipe of this producer or constructor
    showcase_research/technologies/thick_hide.ron: effects[0].op: an operation of 0 changes nothing

**A guide page for each lobby choice (API 0.2.31).** A page of `guide` in the interface file can have `visible: [Predicate, ...]`. The page (its title, its body and its widgets) shows only
while every predicate holds. With `SlotOption(option: "style", is: "army")` each lobby choice gets its own first steps. An empty list (the default) shows the page always. See
`mods/showcase_research/interface/hud.ron` and the option `style` in its `match.ron`.

**A guide panel that starts closed (API 0.2.33).** The engine opens the guide panel once, at the first join. A package can start with it closed: write
`guide_open_at_start: Some(false),` in the interface file (next to `guide`). The player opens the panel with the key of the action `toggle_guide` (F1 in the default map), and a
later join (a reconnect) never opens it. Absent, or `Some(true)`: the guide opens at the first join, as before. The field needs `engine_api: "^0.2.33"`; the packer refuses an older
requirement with `engine_api: \`guide_open_at_start\` needs engine api 0.2.33`. The package `mods/showcase_factions` sets it.

## interface/

What it is for: the screen. One file with the widget list `root` and the settings around it.

Fields: `id`, `root` (widgets), `tooltip_style`, `cursors`, `camera`, `light`, `slot_colours`, `world`, `alerts`, `reasons`, `units`,
`selection_priority`, `guide`, `guide_open_at_start` (API 0.2.33), `hints` and `hint_fallback` (see "Hints" below). The fields of sound and music (`music`, `ui_sounds`, `effects_voices`, `audible_range`,
`alert_sound_gap_secs`, and the `responses` of a unit) are in the section "Sound and music" below. A widget has `id`, `at` (anchor and offset), `size`, `visible` (conditions such as `PrimaryOwned`,
`PrimaryHas(Weapon)`, `SelectionSingle`, `MatchOver`), and `widget`: `Box`, `Image`, `Text`, `Bar`, `Button`, `List`, `Grid`, `Tooltip`, `Cursor`, or `MinimapView`.

**Which widgets take the mouse.** A widget takes the mouse from the world (the left click, the right-click order, the wheel and the
placement ghost) only where it shows something: a `Button`, an `Image`, a `Text` that has text, a widget with a fill or a border
that is not clear, and the `MinimapView`. A `Box` with no fill and no border takes nothing. A `List` or a `Grid` takes the mouse in its
whole rectangle only while its rows are longer than the list: the wheel then moves the rows. An empty list, and the empty part of a list
that cannot scroll, let each mouse input go to the world, so the player can select and give orders through that part of the screen.

The template HUD has three parts that the game needs for play. The packer warns about the first two (see below). It does not check the third:

- A `Button` with `action: Order("pkg:order_x")` for each order that the player starts with a button.
- A `List(source: BuildMenu, ...)` with `action: Item(Action)`. This is how the player trains a unit.
- A box with `visible: [MatchOver]` and `Text(text: Bind(Outcome), ...)`. This shows Victory or Defeat.

**The result table and the match statistics** (`Value::MatchStats` API 0.2.4; the rest API 0.2.24; `mods/holdfast` and `mods/outpost` have a table).
Every strategy game shows, for each player at the end, units trained, units lost, units killed, buildings built and lost, and the resources
gathered and spent. The server counts them exactly (production completed, a unit destroyed with its killer, construction completed, a delivery
credited, a cost paid) and sends the numbers of ALL slots once, after the end tick, with the result. During the match a client gets no number
of any slot: the values below read `null` and the list has no rows until the match is over.

- `List(source: MatchSlots, ...)` (API 0.2.24) has one row for each slot that has a result, in slot order. A row has the label of the slot
  in `Name` ("Player 1"; a slot that a bot plays reads "Computer"; when the match has lobby options, the choices of the slot follow in brackets, for example
  "Computer (Machines)" or "Player 1 (Humans)"; the client shows its own slot as "You (Humans)"), the outcome (`Victory`, `Defeat`, `Draw`) in `State`, the reason in `Body`, and the slot number from 1 in `Count`.
- `MatchStats(field)` is a number. Outside a list row it is the statistic of your own slot. Inside a row of `MatchSlots` it is the statistic
  of the slot of that row, so one row layout shows every player. The fields are `UnitsTrained` (a production job that finished with a
  unit that moves; the units of the map do not count), `UnitsLost` and `StructuresLost` (destroyed by damage; a removal by a script or a
  cancelled site is not a loss), `UnitsDestroyed` and `StructuresDestroyed` (API 0.2.24: destroyed enemy units and structures; friendly fire
  counts for no one), `StructuresCompleted` (a finished site, or a production job that finished with a unit that does not move),
  `Gathered("pkg:credits")` (what the deliveries of gatherers credited to this `Balance` resource; free income, refunds and the credits
  of a script do not count) and `Spent("pkg:credits")` (API 0.2.24: what training, construction and research took from the balance; a refund does
  not reduce it). The resource must be a `Balance` of the package.
- `MatchClock` is the match time in seconds.

```ron
(id: "stat_table", at: Some((anchor: TopLeft, offset: (0.0, 170.0), pivot: None)), size: (w: Px(640.0), h: Px(56.0)),
    widget: List(source: MatchSlots, direction: Vertical, gap: 4, max_items: 2, item: (id: "stat_row", size: (w: Fill, h: Px(24.0)),
        widget: Box(fill: None, border: None, children: [
            (id: "stat_name", at: Some((anchor: TopLeft, offset: (16.0, 2.0), pivot: None)), size: (w: Px(96.0), h: Px(20.0)), widget: Text(text: Item(Name), font: None, size: 15, colour: "#ffffff", align: Left, wrap: false)),
            (id: "stat_trained", at: Some((anchor: TopLeft, offset: (116.0, 2.0), pivot: None)), size: (w: Px(60.0), h: Px(20.0)), widget: Text(text: Format("{0}", [MatchStats(UnitsTrained)]), font: None, size: 15, colour: "#ffffff", align: Centre, wrap: false)),
        ])))),
```

**Text alignment.** A `Text` with `align: Centre` or `align: Right` is aligned inside its box also with `wrap: false` (HUD4; before, a text with
`wrap: false` sat at the left edge of its box whatever `align` said, because Bevy gives a text that does not wrap no width to align in). The engine gives the text the free
room of its box as a left padding, one frame after the text changes. A text that is wider than its box starts at the left edge and runs past the right edge.
Two widgets that overlap hide each other by their `layer` (the higher layer is on top): keep the notice line and the alert list apart, or a long notice loses its first letters.

**An opponent who is away** (API 0.2.4 `Connection`; `Predicate::SlotAway` API 0.2.24). In a match of two or more humans the server tells each client when another
human lost the connection and when the host will defeat that slot. `SlotAway` is true while a human is away and the host has not yet defeated the slot
(always false in a match against the computer). `Bind(Connection)` is the whole seconds that are left, `null` when nobody is away. `mods/holdfast` shows
`Text(text: Format("Your opponent is away. The match ends in {0} s if they do not come back.", [Connection]), ...)` in a box with `visible: [SlotAway, Not(MatchOver)]`.

**What the player is or has** (API 0.2.27). Two predicates let one interface file show a different face to each side:

- `SlotOption(option: "faction", is: "machines")` is true when the own slot picked that choice of a lobby option of `match.ron` (see "Lobby options and
  start sets" in "match.ron"). Put the Human bar in widgets with `visible: [SlotOption(option: "faction", is: "humans")]` and the Machine bar in widgets with
  `is: "machines"`. This hides a button, a hint or a guide page of the other side: the build menu is the `BuildMenu` list of the selected unit, so give each side its
  own units, and show an extra button for one side only with the same predicate. No second package is needed.
- `OwnHas("pkg:barracks")` is true when the own slot has at least one finished unit of the type (a building site does not count). Use it to show a
  button, a text or a bar only to a player who owns the building: `visible: [OwnHas("pkg:reactor")]`, or `Not(OwnHas(...))` for a "build one" line. The client checks the
  list of the units that it knows: in a map with fog it sees only what the slot sees, and a slot always sees its own units.
- The hint condition `SlotOption(option: "faction", is: "machines")` starts or ends a hint for one side only. The packer refuses an option or a choice that
  `match.ron` does not declare (`unknown option \`side\`; did you mean \`faction\`?`).

**Give up, and the result texts** (API 0.2.4; `mods/holdfast` has both):

- A button to give up. A `Button(..., action: Input("leave_match"), ...)` asks the player "Surrender? Yes / No". A "Yes" sends the
  `Surrender` order of the package (see "orders/"); a "No" changes nothing. The question shows only while the match runs and only
  when the package has a `Surrender` order; after the result the action does nothing. The engine also adds a "Surrender..." row to the
  F10 menu of such a package, so a package that places no button still has the way out. Hide your own button with
  `visible: [Not(MatchOver)]`. `mods/holdfast/interface/hud.ron` has one (`surrender_button`).
- Result texts that say why the player lost. `OutcomeReasonIs(Surrendered)` and `OutcomeReasonIs(Disconnected)` read the reason of the
  own slot; `Bind(OutcomeReason)` shows it. The winner's own reason is `OpponentsDefeated` in every case, so write the text of a
  victory so that it is true for a surrender and for a player who did not come back.

One button from `mods/template/interface/hud.ron`:

```ron
        (id: "hud_order_gather_button", at: Some((anchor: TopLeft, offset: (16.0, 118.0), pivot: None)), size: (w: Px(128.0), h: Px(28.0)), visible: [PrimaryOwned, PrimaryHas(Gatherer)],
            widget: Button(icon: None, label: Some(Literal("Gather")), action: Order("template:order_gather"), hotkey_label: true)),
```

A `Button` label has the size 14 and the font of `tooltip_style`. API 0.2.4 adds two optional fields at the end of the `Button(...)`:
`font: Some("my_font")` (an id of `assets.fonts`) and `size: Some(16)` (pixels). `mods/holdfast` writes `font: None, size: Some(15)` on the order buttons. The packer
refuses a `font` that is not an asset (the message starts with `unknown font asset`).

Likely mistakes and the real messages:

    template/interface/hud.ron: root[5].widget.action: unknown order `template:order_gathr`
    skirmish/interface/hud.ron: unknown variant `MinimapViw` at line 4 column 255 (allowed: Box, Image, Text, Bar, Button, List, Grid, Tooltip, Cursor, MinimapView)
    template/interface/hud.ron: cannot parse: this value does not have the expected shape at line 6 column 89
    template/interface/hud.ron: root[0].widget.colour: `#10251` is not a colour; write # and 6 hex digits (#RRGGBB), or 8 with alpha (#RRGGBBAA)
    template/interface/hud.ron: root[1].widget.text: placeholder {1} has no value: the Format has 1 value, {0} (numbers start at 0)

The third-last message is a wrong number of brackets. It names the line and the column and nothing else.
The packer refuses (exit 2) a colour that the client cannot read. The client reads `#RGB`, `#RGBA`, `#RRGGBB` and `#RRGGBBAA`;
write `#RRGGBB`, or `#RRGGBBAA` for a see-through colour. It also refuses a `Format` text with a placeholder that has no value, and a
value that no placeholder shows. Values count from 0: `Format("Credits: {0}", [Balance(...)])`.

**The packer warns (exit 0) about these two HUD gaps.** Each warning names the interface file and one unit:

    template/interface/hud.ron: root: unit `template:hq` has production recipes, but no HUD widget can show them (no List or Grid with the BuildMenu source)
    template/interface/hud.ron: root: unit `template:fighter` can receive order `template:order_stop`, but no HUD widget can show it (no Button with Order("template:order_stop") and no List or Grid with the CommandCard source)

The order warning has these limits, so that it never warns by mistake: it checks the first interface file of a game with no
dependencies; a placed widget counts as shown, even when its `visible` list never holds; it gives no warning for an order that a
smart or rally rule in `orders/rules.ron` names (a mouse click gives it), for an order that a `CommandCard`, `TerrainTools` or
`UtilityRoutes` list shows, or for the `Produce`, `Construct`, `CancelProduction`, `CancelConstruction`, `UtilityRoute` and `Surrender` orders.
An order with a hotkey but no button still gets the warning: the player has no sign of the key.

### Hints

A hint is a short line of help that shows on a condition and goes away when the player did the thing. `interface/hud.ron` has a list
`hints`; each has `id`, `kind`, `text`, `starts` and `done`. Show the line with a widget that has `visible: [HintShown]` and
`Text(text: Bind(Hint), ...)`. Tutorial games (StarCraft II, Age of Empires II) show one line at a time, in order, and the line leaves
when the player does the step. The rule is the same:

- `kind: Step` is one step of the first match. The engine shows the first step that is not done and whose `starts` holds. A step is
  done in the first update in which its `done` holds, and it stays done. A step that is done at the start never shows.
- `kind: Situation` shows when its `starts` holds and its `done` does not hold. A situation shows before a step. It is not kept:
  when the state comes back, the line comes back.
- `hint_fallback: Some("text")` shows when a step is not done and no hint starts. With no `hint_fallback` there is no line.

The conditions (`HintCondition`): `MatchStarted`; `OwnUnits(units: [..], state: Pending | Site | Complete | Any, at_least: n)` (a
`Pending` unit is a building that the castle holds or has accepted and that has no site yet); `OwnJob(production: "pkg:recipe")`
(a unit in a queue, a held order or a site of this recipe); `OwnRally(unit: "pkg:castle")`; `OrderAccepted(order: "pkg:order",
target: Point | Unit | Any)`; `SupplyShort("pkg:power")`; `JobOnHold(secs: 10.0)`; `HintDone("id")`; `HintShownFor(id: "id", secs: 5.0)`;
`Selected(units: [..])`; `StepCurrent("id")`; `SlotOption(option: "key", is: "choice")` (API 0.2.27); and `All([..])`, `Any([..])`, `Not(..)`.

```ron
hints: [
    (id: "gather", kind: Step, text: "Drag a box around your villagers, then right-click a tree stand.",
        starts: MatchStarted, done: OrderAccepted(order: "holdfast:order_gather", target: Any)),
    (id: "train", kind: Step, text: "Select the castle and press V to train a villager.",
        starts: HintDone("gather"), done: OwnJob(production: "holdfast:train_worker")),
],
```

### The placement ghost

When the player starts a building (a button or the `hotkey` of the recipe), a ghost follows the pointer. The `world` block sets how it looks:

- `placement: Some((valid: "#4fd36b", invalid: "#ff5a3c", stripes: true))`: the colour of the ghost ring on a spot that the server accepts, the colour on a spot
  that it refuses, and diagonal stripes in the ring of a refused spot (they help a player who cannot tell the two colours apart). With
  no `placement`, the ghost is a green or a red ring.
  The ghost also shows the model of the building, translucent, in the same green or red, when the output unit of the recipe has a
  `model` in its visual (the model of a `ModelDef`; the ring stays). A building with no model shows the ring alone. The model is only a
  preview: the server decides if the spot is legal. The text of a refusal (`reasons["site_near_building"]`) stays on the screen.
- `build_area_ring: Some((colour: "#f2d27a", width: 2.0))`: the ring of the build area of each own unit that has `build_area`, drawn while the recipe
  needs one (`placement.in_build_area`). The radius is the footprint of the unit plus `build_area`, as the server checks it.
- `gap_ring: Some((colour: "#ff9f40", width: 1.0))`: the ghost footprint grown by the `placement.gap` of the recipe.
- `width` is in pixels, about: a line wider than 1 is drawn as up to four rings.

While the player places a building the engine also paints the ground (release 1, API 0.2.33; no field to write; API 0.2.37: it also works on a map with a terrain heightfield):
the ground where the centre of the building cannot stand is darkened by the cause that the placement rule gives, and the legal ground stays clear.
Dark and hatched: the player does not see well enough (`placement_unknown`). Dark blue: outside the build area (`site_out_of_area`). Red: under a building (`site_blocked`).
Orange: in the `placement.gap` of a building (`site_near_building`, the margin round a building). Yellow: by a resource field (`site_near_resource`). The picture runs the same rule as the
ghost for the centre of each cell (one metre), so it cannot disagree with the colour of the ghost or with the server. A mobile unit is not painted: it moves away.
It is one quad and one texture, written again at most four times a second and only when the buildings, the build areas, the fields or the observed cells change.
On a map with a terrain heightfield (API 0.2.37) there is no quad: the ground shader paints the same texture over the cell tops, so the colours follow the surface (never on a wall). The ground that the footprint of the building
cannot use because it lies over a height step is a seventh class, grey-violet: the cause `placement_nonflat`. The cause of the terrain comes before the other causes, as it does for the ghost, and the picture
calls the same function as the ghost (`terrain::foundation`, which is `flat_foundation` of the rules crate).
While the ghost is refused, a line of text by the pointer gives the cause: `reasons["site_near_building"]` and the other keys of the refusal. Write `{name}` in such a text and the engine puts the name of the
building that is in the way there ("Too close to the {name}." becomes "Too close to the Barracks."). A text of `site_blocked` or `site_near_building` with no `{name}`
gets the name at its end ("Too close to another building. (Barracks)"). `{name}` is the only placeholder of a `reasons` text, and only
`site_blocked` and `site_near_building` can have it: the packer refuses each other `{...}` in a `reasons` text (``reasons.queue_full: unknown placeholder `{name}` ``),
because the game cannot fill it. A click on a refused spot gives the same text as a notice, in the form "<unit>: <order> - <reason>"
("Field headquarters: Build - Too close to the Barracks."). With no text in `reasons`, the engine words are used
("Too close to the Barracks", "The Pylon is in the way", "Too far from your base"). The text hangs left of the pointer in the right part of the window. A held order of the own slot counts as a building for the check.
StarCraft II and Age of Empires II paint the ground that refuses a building while the player places it.

A `visible: [Placing]` widget shows only while the ghost follows the pointer (use it for a one-line help). A click on a refused spot shows the
notice of the cause: `reasons["site_blocked"]` and the other `site_*` keys. The key `placement_unknown` is for a spot whose area the player
has not seen yet (fog of war): the client cannot check it, so it refuses the click and shows `reasons["placement_unknown"]`. The key `placement_nonflat` (API 0.2.37) is for a spot on a map with a terrain heightfield
where the footprint of the building lies over a height step; with no text in `reasons` the pointer says "The ground is not flat here." With no text
in `reasons`, the engine words are used ("Something is in the way", "You cannot see that spot well enough to build there"). `reasons` may write `placement_nonflat` and `placement_terrain_refused` (the footprint leaves the grid) for `engine_api` `^0.2.37`; the version table has a row for each (`reasons.placement_nonflat needs engine api 0.2.37`).
The keys that the ghost can give are `Reason::ALL` of the rules crate and `turts_interaction::placement::GHOST_KEYS`; a client test checks each against the list of the allowed keys (`turts_mod_api::keys::REASON_KEYS`) and against the engine words.
The checks use the rules of the server, never the mesh that the player sees.

### Cursors

`cursors: {"attack": "cursor_attack", ...}` in `interface/hud.ron` maps a context to a cursor of `assets/assets.ron` (`cursors: [(id: "cursor_attack", image: "cursor_attack", hotspot: (16, 16))]`; the image is a PNG of `images`). The pointer changes with the context:

| Context | The pointer shows it when |
| --- | --- |
| `default` | nothing else holds; it is also the fallback for a context with no cursor |
| `select` | the pointer is over an own unit and no own unit is selected |
| `move`, `attack`, `gather`, `repair`, `rally` | an own unit is selected and the smart rule of `orders/rules.ron` for this target gives a `Move`, `Attack`, `Gather`, `Repair` or `SetRally` order |
| `place` | the placement ghost follows the pointer and the spot is accepted by the client's checks |
| `forbidden` | no order fits the target, or the ghost is on a spot that the client refuses (only when the package writes a `place` cursor) |

A package that writes no `place` cursor keeps the cursor it had before while it places a building. `mods/holdfast` has seven cursors (the files are in `assets/cursors/`).
Age of Empires II, Warcraft III and StarCraft II also change the pointer for each of these contexts.

### Lines and bars in the world

The `world` block of `interface/hud.ron` also styles what the engine draws on the map. Every field is optional; with none, the engine style stays.

- `rally: Some((colour: "#7fe0ff", width: 2.0))` (API 0.2.4): the line from a selected producer to its rally point, with a flag on the point.
  The line shows only for an own producer that is selected and has a rally point (right-click the ground with the producer selected). `width` is in pixels, about:
  a line wider than 1 is drawn as up to four lines side by side. With no `rally`, the line is amber and one pixel wide.
  StarCraft II, Age of Empires II and Warcraft III also show the rally line of the selected producer only.
- `health_bar: (width: 40, height: 5, background: "#000000", health: "#00ff00", scale_to_footprint: true)` (API 0.2.4, `scale_to_footprint` is new): the health bar is as wide
  as the footprint of the unit (twice the `radius`) instead of `width` pixels, so a castle has a wide bar and a villager a short one. `false` (the default) keeps `width`.
- `progress_bar: Some((width: 44, height: 6, background: "#000000", fill: "#4fd3ff"))` (API 0.2.4): a bar over a building that is under construction
  (each own site, always) and over a selected own producer while a job runs (the first running job of its queue). The bar is full when the work is done.
  `width` and `height` are in pixels. The bar stands one step above the health bar. With no `progress_bar`, no bar shows. A site of another slot
  never shows a bar: the server sends the progress of the own slot only.
- `cargo_bar: Some((width: 30, height: 4, background: "#000000", fill: "#f2d27a"))` (API 0.2.4): a bar over each own unit that has a `gatherer`
  and an `inventory`, while it carries something. Full is `inventory.capacity`. The bar stands one step above the health bar. With no `cargo_bar`,
  no bar shows.

### Unit name labels

`unit_labels: Some((show: Always, own_only: false, colour: "#ffffff", font: None, size: 11))` in the `world` block (API 0.2.4) writes the `name` of a unit over it.
`show` is `Always` or `Selected` (only the selected units); `own_only: true` leaves out the units of other slots (the default is `false`); `font` is an id of
`assets.fonts` (`None`: the engine font, which has the characters U+0020 to U+007E only: write the names of the units in plain ASCII, or ship a font);
`size` is in pixels. With no `unit_labels`, no label shows. At most 80 labels show at one time, the ones nearest to the centre of the screen, so
a large army never fills the screen with text. A label stands under the widgets of your HUD: a panel hides the label of a unit that stands behind it.
A label never lies on another label. With `Selected` a group of selected units shows one label (the first unit of the selection, the one of the
unit card), and one selected unit shows its own. With `Always` a label that a nearer one would cover is left out.
`mods/holdfast` shows the name of every unit, so a player can tell a Warrior from a Swordsman at a distance.

### The owner marker

`owner_marker: Some((shape: Ring, size: 1.15, opacity: 0.85, thickness: 0.14))` in the `world` block (API 0.2.30) draws a ring or a disc on the ground under every
unit that has a model, in the colour of its slot (`slot_colours`). The radius is the larger half side of the scaled model, times `size`. `shape` is `Ring` or `Disc`;
`opacity` is 0 to 1 (default 0.6); `thickness` is the width of a ring as a fraction of the radius (default 0.18). Use it when the models have no part that takes the
colour of the owner (`team_material`): a player tells the sides apart at a glance, for units and for buildings. Warcraft III and Command and Conquer mark the ground
under a unit in the same way; StarCraft II and Age of Empires IV tint a mask in the model. With no `owner_marker`, nothing is drawn. The marker shows only the units
that the client shows (a unit in the fog has none), and a shape-only unit has none.

### Alerts and notices

A notice about a refused order names the unit and the order: `Gun turret: Cancel building site - That unit cannot do this.` With many units of one type
it reads `Gun turret (x2): ...`. A unit type with no name (an empty `name`) gives the line with no name and no colon: `Cancel building site - That unit cannot do this.`
A notice never starts with `: `.

An alert is a line in the `List(source: Alerts, ...)` of your HUD. A click on it moves the camera to the place of the event.
Each alert rule has a `trigger`, a `text`, a `sound` (or `None`), a `cooldown`, a `priority` and a `minimap_ping`. The triggers that
read the state of your slot are:

- `GathererIdle(seconds)`: an own unit with the `gatherer` capability that has no order for longer than `seconds`. A gatherer that
  waits for a reason ("the stand is empty") is the case of `GathererWaiting`, not of this trigger. With `select_on_click: true`,
  a click on the line also selects the unit: this is the idle-worker button of Age of Empires II and StarCraft II.
- `ConstructionComplete`: a building of your slot that was a site and is now finished. The place is the building.
- `InsufficientFunds("pkg:credits")`: the server refused an order of your unit because the slot could not pay, and the slot holds
  less than one recipe of that unit costs in this resource; or the player pressed the key or clicked the button of a recipe that is dim
  for lack of resources, and the recipe costs more of this resource than the slot holds (a recipe that is dim for another cause, for
  example a missing building, does not count); or a job or a site waits for this resource (`ChargeOverTime`).
  The line shows the text of the rule. The notice line also shows `reasons["insufficient_balance"]`.
- `ProductionComplete` with `sound_when: QueueEmpty`: the line shows for each unit; the sound plays only when the producer has no
  job left. The default is `sound_when: Always`.
- `SlotDisconnected` and `SlotReconnected`: another human player of the match lost the connection, or came back. The server tells
  the clients about a lost connection only in a match of two or more humans, so a match against the computer raises neither. The event is for
  the whole slot (no unit, `{unit}` is empty). Write `SlotDisconnected` with `kind: State` and `clear_after: Some(2.0)` to keep the line
  on the list for as long as the opponent is away; with `kind: Event` it comes once. `mods/holdfast/interface/hud.ron` has both rules
  (`opponent_away`, `opponent_back`).

**Text and kind of an alert (API 0.2.4).**

- `{unit}` in `text` is the `name` of the unit of the event, for example `text: "{unit} is idle."` shows `Villager is idle.` An event of the whole slot (a short supply) has
  no unit, and `{unit}` is empty there. (`{slot}` is not built.)
- `kind: Event` (the default) is one line each time the trigger fires, with the `cooldown`. `kind: State` is for a trigger that holds for a time
  (`SupplyShort`, `InsufficientFunds`, `GathererWaiting`, `GathererIdle`, `SlotDisconnected`, `InserterWaiting`, `OutOfAmmo`, `OutputBlocked`, `ExtractorFull`; the packer refuses `State` for another trigger):
  the line and its sound come once, when the trigger starts for a unit; the line stays while the trigger holds for that unit and does not repeat; the line leaves
  `clear_after` seconds after the trigger ended (`clear_after: Some(3.0)`; it needs `kind: State`; with none, the line leaves with the end of the trigger).
  A state that already holds in the first replica of a player (a reload) is a start.
- `focus: Some(["pkg:castle", "pkg:worker"])` sends the camera of a click on the line to an own, finished unit of the first listed type that the slot has
  (the unit nearest to the place of the event). With no unit of any listed type, the camera goes to the place of the event, as with no `focus`.
  Every event of the rule then has the place of that unit, so the units of one rule collapse to one line. Each name must be a unit of the package.

A rule makes one line for each event unit, unless the units are closer than `coalesce_radius`: write a large radius (for example 400.0) when one line for all units is enough. A line leaves the alert list after 20 seconds.
The list shows the newest line first (the order of the chat and event lists of StarCraft II and Age of Empires II), and only `max_items` of them
(the engine keeps the 5 newest), so a new alert is never hidden by an old one. A notice (the red line for an order that a unit cannot do) leaves the screen
after 6 seconds, in `Bind(LastNotice)` and in the list `List(source: Notices, ...)`. The list shows the notices that are on the
screen, the newest first. Each row has `Item(Name)`, `Item(Title)` and `Item(Body)`; all three hold the text.
A notice is never cut: in a row of the `Notices` list the engine wraps each `Text` to its width, also when the text has `wrap: false`,
and the text grows to hold its lines. When the row is the `Text` itself (the usual form), the rows below move down. The list does not
grow: give it the height of `max_items` rows of two lines, or the list cuts the last row.

**The lifetimes (API 0.2.21).** Two optional fields of `interface/hud.ron` change the two times above. Both are numbers of seconds above 0.

```ron
notice_secs: Some(4.0),       // seconds that a notice line stays. Default 6.
alert_row_secs: Some(30.0),   // seconds that a row stays in the alert list. Default 20.
```

A package that writes one of them needs `engine_api: "^0.2.21"`. Messages:

    zeta/interface/hud.ron: notice_secs: must be finite and above 0, found 0.0
    zeta/manifest.ron: engine_api: `notice_secs` needs engine api 0.2.21; `^0.2.20` admits 0.2.20 (written in interface/hud.ron: notice_secs)

```ron
(id: "idle_villager", trigger: GathererIdle(8.0), select_on_click: true, sound: Some("voice_villager_select"),
    text: "A villager is idle. Click to select it.", minimap_ping: true, cooldown: 30.0, priority: 6, coalesce_radius: 400.0),
(id: "no_credits", trigger: InsufficientFunds("holdfast:credits"), sound: Some("voice_error"), text: "Not enough credits.",
    minimap_ping: false, cooldown: 4.0, priority: 8, coalesce_radius: 0.0),
```

A `Format` text keeps its words as you write them, with one rule for an empty value at an edge. When the first or the last value of
the list is empty, the engine takes away the spaces and the separator characters (`: ; , - – — · | /` and a new line) that stand next to it at
the end of the text. `Format("{0}: {1}", [Item(Name), Item(Reason)])` shows `Crossbowman`, not `Crossbowman:`, when the reason is
empty, and `Crossbowman: Not enough credits` when it is not. A value in the middle of the text is never removed, so
`Format("{0} [{1}] {2}", ...)` with an empty `{1}` still shows `[]`: put a value that can be empty at the start or at the end.

**The packer does not check these. It exits with 0:** a missing result box, the colours of `slot_colours`, `light` and `world`,
and a widget that is hidden for ever. Open the game and look.

## input/

What it is for: the keys. Each order `hotkey` names an action here.

Fields: `actions` (each: `name`, `default`: a list of `Key(code, mods)`, `Pointer(button, mods)`, or `Wheel(Up|Down)`)
and `engine_overrides`. An action can have an empty `default`. Default keys must be unique. `F10` is reserved for the settings menu.
Key codes are physical codes such as `KeyM`.

The engine action `cancel` (default key `Escape`) first cancels the armed order, the placement, the terrain tool or the route that is open.
When nothing is open, a key that is bound to `cancel` opens the settings menu only when the same key is also bound to the action `menu`
(the engine binds `menu` to `F10` and to `Escape`; write `engine_overrides: [(name: "menu", bindings: [Key(code: "F10", mods: [])])]`
to leave `Escape` with `cancel` alone). An armed order that needs a unit (`target: Unit`, such as the attack order of `mods/hvm`) stays
armed when the player clicks the ground or the minimap where no unit stands, and the notice `reasons["target_invalid"]` shows. A click on the
minimap with an armed order gives the order at that map point; with no armed order it moves the camera.
The settings menu names a key with the `name` of its order, or for the key of a recipe (`hotkey` of a production file) with the `name` of the
recipe: `key_build_assembler` of the recipe "Assembler" reads "Build Assembler". Another action reads as its id with no `key_`, with spaces.

```ron
(actions: [
    (name: "key_move", default: [Key(code: "KeyM", mods: [])]),
    (name: "key_stop", default: [Key(code: "KeyS", mods: [])]),
    (name: "key_attack", default: [Key(code: "KeyA", mods: [])]),
    (name: "key_gather", default: [Key(code: "KeyG", mods: [])]),
    (name: "key_produce", default: []),
], engine_overrides: [])
```

Likely mistakes and the real messages:

    template/input/bindings.ron: actions[0].default[0].code: unknown physical key code `KeyMM`
    template/input/bindings.ron: actions[1].default[0]: `KeyM` is also the default key of `key_move`; each default key must be unique
    template/orders/attack.ron: hotkey: unknown input action `key_attack`

## maps/

What it is for: the one map of the game: size, the units that each slot starts with, the deposits, and the start money.

Fields: `id`, `size`, `placements` (each: `unit`, `owner_slot` (0 or 1, or 255 for a neutral unit, API 0.2.27), `pos`, `contents`), `nodes` (each: `node`, `pos`, `remaining`),
`slot_economy` (each: `slot`, `balances`). Optional: `environment`, `ground` (see [Map environment](../mod-api/environment.md)), `visibility` (fog of war: `cell_size`,
`sharing`, and `start_locations`; see "The computer on a map with fog of war" in section 6), and `start_order` in a placement (see "orders/").

```ron
(
    id: "duel",
    size: (x: 48.0, y: 32.0),
    placements: [
        (unit: "template:hq", owner_slot: 0, pos: (x: 8.0, y: 16.0), contents: []),
        (unit: "template:barracks", owner_slot: 0, pos: (x: 13.0, y: 9.0), contents: []),
        (unit: "template:worker", owner_slot: 0, pos: (x: 12.0, y: 20.0), contents: []),
        (unit: "template:hq", owner_slot: 1, pos: (x: 40.0, y: 16.0), contents: []),
        (unit: "template:barracks", owner_slot: 1, pos: (x: 35.0, y: 23.0), contents: []),
        (unit: "template:worker", owner_slot: 1, pos: (x: 36.0, y: 12.0), contents: []),
    ],
    nodes: [
        (node: "template:ore_patch", pos: (x: 14.0, y: 24.0), remaining: 1500),
        (node: "template:ore_patch", pos: (x: 34.0, y: 8.0), remaining: 1500),
        (node: "template:ore_patch", pos: (x: 24.0, y: 16.0), remaining: 1500),
    ],
    slot_economy: [
        (slot: 0, balances: [(balance: "template:credits", amount: 150)]),
        (slot: 1, balances: [(balance: "template:credits", amount: 150)]),
    ],
)
```

Likely mistakes and the real messages:

    template/maps/duel.ron: placements[3].pos: circle of radius 2 must fit inside the map
    template/maps/duel.ron: placements[5].owner_slot: owner slot must be below 2, got 7
    template/maps/duel.ron: nodes[0].node: unknown node `template:ore_pach`
    skirmish/maps/field.ron: nodes[0].pos: placement circle overlaps `skirmish:base`
    template/maps/duel.ron: slot_economy[0].balances[0].balance: `template:ore` is not a balance resource

### A game map with relief (a heightfield)

A map can have a `terrain` (a heightfield) with plateaus, ramps, ridges and a river bed. Units walk on it by the flock (see "units/", `terrain_class`). These facts come
from the packer and the engine code. The last row of the table is a measurement, not a promise.

| What | Rule | Where it is checked |
| --- | --- | --- |
| Cells and heights | `terrain` has `length_scale`, `cell_width`, `elevation_step`, `columns`, `rows`, `chunk_width`, `initial_elevation`, `initial_heights` (each: `cells: (min, max)` and `elevation`), `floor`, `ceiling` and `generation`. One surface for each cell. | `turts_mod_runtime/src/terrain.rs` |
| A moving unit | It needs `terrain_class: Some("pack:class")`. A unit with no class has `max_step` 0: it cannot cross any height step. | `turts_sim/src/terrain/navigation/geometry.rs` (`profile`) |
| A movement class | One file in `terrain_movement_classes`: `id`, `name`, `max_step` (steps that a unit climbs between two cells) and `max_grade` (rise over run, as a ratio). On cells of 2 m with a step of 1 m, `max_grade: (numerator: 1, denominator: 2)` lets a unit climb one step; two steps are a cliff. | `turts_mod_runtime/src/terrain.rs` |
| A static unit (no `movement`) | It needs `terrain_foundation: Some(ForbidEdit)`. The packer refuses it with `static terrain placement requires explicit ForbidEdit foundation`. | `turts_mod_runtime/src/terrain.rs:828` |
| A building on two heights | Not legal. The footprint circle must lie on cells of one height (`flat_foundation`, `max_step` 0). The server refuses the order with `site_blocked` (engine words: "Something is in the way"). The match audit (`turts_server --audit`) checks this rule on its own with the same `flat_foundation` function, before the map edge and before every other cause (`turts_audit/src/terrain.rs`, `foundation_refused`). The ghost shows the key `placement_nonflat` (API 0.2.37: the pointer says "The ground is not flat here."; a text in `reasons` of `interface/hud.ron` replaces it, see "The placement ghost"; the build overlay paints these cells). | `turts_sim/src/economy/construction.rs:125`, `turts_client/src/core_adapter.rs:361` |
| The last band | The bands of `generation` must cover `floor` up to the highest initial surface, with no gap. | `turts_mod_runtime/src/terrain.rs:569` |
| Decoration | API 0.2.37: a map with a `terrain` can have `ground.decoration` (the objects stand on the surface and keep off the steps and the ramps). Before 0.2.37 the packer refused it. Ground layers (`ground.layers`) are allowed. | `turts_client/src/decor.rs` (`terrain_place`), `turts_mod_runtime/src/models.rs` |
| The look | The client draws each cell as a flat top at its height, and a vertical wall wherever the next cell is lower. API 0.2.37: the walls are a separate mesh with their own material (`ground.cliff`, or the engine rock when the map has ground layers), a rectangle named in `ground.ramps` is drawn as a slope, and the painted layers and the macro variation work on the cell tops. See "Ground on a map with relief". | `turts_client/src/terrain/mesh.rs`, `turts_client/src/terrain/ramp.rs`, `turts_client/src/terrain/cliff.rs` |
| The cost | The navigation of a unit group is a field of four nodes for each cell. Use the fewest cells that the design needs: a field of a map with 128 x 96 cells has 49,601 nodes, and a field of 64 x 48 cells has a quarter of that. On 128 x 96 cells (2 m) with about 40 to 60 units, computer against computer, the tick p99 was 2.0 to 3.1 ms (12.7 to 16.9 ms before the repair of lane terrain 2). A group that goes to one point needs one field; a goal that walks (a chase) keeps its field for one terrain cell. | `docs/measurements/terrain-cost.md` |

### Ground on a map with relief (API 0.2.37)

Four things for a map with a `terrain`. All four are client presentation only: the simulation never reads them, nothing is on the wire, and no rule changes. A package that writes
`ground.cliff`, `ground.ramps` or `ground.decoration[].terrain` for `^0.2.36` is refused (`engine_api: \`ground.cliff\` needs engine api 0.2.37`). A package with no new field draws as before. How shipped RTS games do this:
StarCraft II and Age of Empires II draw a cliff with its own rock texture, a ramp is a smooth slope over steps of the path grid, and a doodad never stands on a cliff edge or on a ramp.

**The cliff walls (`ground.cliff`).** The wall is the vertical face between a cell and a lower neighbour. It has its own mesh and its own material. The image maps by the distance along the wall and by the height (in metres, over
`tile_size`), so it never smears like the ground layers would. The wall is darker at its foot, so that the height reads from the camera.
API 0.2.38: the wall is written as three bands, from the foot to the top. The foot band is dark and fades to clear over `foot_height` metres (before 0.2.38 the shade
ran over the whole wall, so a wall of 3 m looked a little dark everywhere). The middle band is clear. The rim band is 30 percent darker at the top edge and fades out over 0.4 m below it, so the eye finds the edge of the plateau and the wall is
no longer a plain box. The rim has no field: every wall with its own material has it. A wall of the old look (no `cliff` and no ground layers) keeps one quad and the colour of the cell.
API 0.2.38 also makes the height read from the game camera on every side of a plateau, with these looks (no field: every map with a `terrain` and a wall with its own material gets them; shipped RTS games use the same means):
- *A leaning face.* The wall is not vertical. Its foot leans out over the lower cells by 0.55 m for each metre of height (about 61 degrees from the level), at most 1.6 m. The cell edges of the simulation do not change, so the skirt lies on the lower cell: a building or a
  unit can stand in the strip that the skirt covers. Decoration keeps off the skirt by itself (the client adds its reach to the keep-out). The server's rule for a building is unchanged (the footprint circle must lie on cells of one height), so a building can still stand with its edge at the foot of a wall: its ghost and the build overlay then lie partly under the skirt. This is a known limit; keep start places 2 m off the foot of a wall. Two walls that meet at a convex corner are closed by a triangle.
- *A rough top edge.* The top edge of the wall is lifted by up to 0.12 m, by a hash of the place, in columns of 0.5 m. It is no ruler line.
- *A lip.* The cell top is darker (half, a little rough) within 1.2 m of every height edge, also on the side and the back of a plateau where the camera sees no wall.
- *A shade at the foot.* The lower ground is darker along the foot of a wall: 60 percent at the foot, over 1.2 to 3.5 m by the height of the wall.
- *A tint by height.* Higher ground is a little lighter and warmer, low ground (a river bed) darker and colder (plus or minus 26 percent over 6 m).
- *Unexplored ground.* A wall in ground that nobody has explored is drawn in a dark tone (the same fog, with its own floor of 0.34 of its colour, so a face that points away from the sun is not black), never as a black box. The relief layout is visible from the start.
- *Test hook.* `?terrain_look_off=skirt,jitter,lip,foot,tint` at the end of the web address (or the environment variable `TURTS_TERRAIN_LOOK_OFF` for a native client) switches the looks off, to compare pictures from one camera.
- *Bigger strata.* `ground.cliff.tile_size` is the size of the rock image on the wall in metres: a larger value gives larger strata (`mods/hvm` uses 10).

```ron
ground: Some((base_colour: "hvm:ground_wasteland", normal: None, tile_size: 16.0,
    cliff: Some((base_colour: "hvm:cliff_rock", tile_size: 6.0, tint: "#ffffff", foot_shade: 0.5, foot_height: 1.6)),
    ...
)),
```

- `base_colour`: an image of `assets.images`. It must tile in both directions. `tile_size` (metres, 0.1 to 1000, default 4), `tint` (`#RRGGBB`, default white),
  `foot_shade` (0 to 1, default 0.45: how dark the foot of the wall is) and `foot_height` (metres, default 1.2: the height over which the shade fades out).
- *The default.* A map with a `terrain` and ground layers but no `cliff` gets the engine rock: a small grey-brown image with faint strata and long vertical cracks (a wall is vertical, so the cracks run down it), made by the client. With no `cliff` and no ground layers the walls keep the ground texture (the old look).
- *The minimap on a map with relief.* A map with a `terrain` that has at least two heights gets a height shade on its minimap with no package field: the ground level (the height that most cells have) keeps its look, higher ground is lighter, lower ground is darker, and the lower cell at the foot of a step is a dark line and the higher cell at the top of it is a light rim, so a plateau edge shows on any ground colour (a ramp has neither). The client makes it once for a map (again only when the terrain changes), under the fog and the markers. A flat map has none. The fog image and this image now fill the whole minimap (the old mode kept the aspect ratio of the image and left a strip at the sides of a minimap of another shape). The ground layers are still not on the minimap.
- The packer refuses a `cliff` on a map with no `terrain`, an unknown image, a bad tint and a value out of range. `mods/hvm` makes its image with `scripts/hvm/make_cliff_texture.py` (procedural, seamless).

**Ramps (`ground.ramps`).** The engine draws a stair of steps as a stair. A map can mark rectangles of cells as ramps, and the client then draws each as a slope.

```ron
ramps: [(cells: (min: (x: 31, y: 44), max: (x: 34, y: 52)))],
```

- The slope runs between the cells just outside the rectangle, on the two sides that differ in elevation (the longer difference counts; the X axis on a tie). The surface is level at the two ends, so no wall stands at the ends,
  and a wall at the side of the ramp follows the slope. The packer refuses a rectangle with no two such sides (a ramp at the edge of the grid, or on level ground), an empty rectangle, a rectangle outside the grid, two ramps that overlap, more than 256 ramps, and a ramp on a map with no `terrain`.
- *The simulation does not change.* The cells keep their elevation, and the movement class (`max_step`, `max_grade`) decides what climbs the ramp. A ramp rectangle that you want a vehicle to climb needs steps of one `max_step`
  between the cells, as before.
- *A ramp that reads (art, no engine field).* A player must see at a glance where a unit can go up. The ground layers (`ground.layers`, at most four) painted over the ramp rectangles do it: the slope is a worn track (a `Rect` shape in the layer of the tracks) and the two
  long sides have a light kerb line (a `Path` shape of 0.6 m in the concrete layer). The side walls of the ramp end in the slope, with the lip, the rim and the foot shade of the cliff walls. `scripts/hvm/make_ground_map.py` writes both for every ramp of a map with `terrain`.
- *Units tilt, rings lie on the slope (API 0.2.38).* The client turns the model of a unit to the plane of the ramp under it (pitch and roll; the yaw stays the facing). The tilt is the mean over the footprint of the unit, so it grows over the width of the unit as it comes onto
  the ramp, and it settles in about 0.15 s (95 percent), so a step at the edge of a ramp does not snap. `slope_tilt` in the `model` of the visual chooses: with no word a vehicle (a model with no `animations`) tilts and a figure that walks on legs stays upright, as in
  shipped RTS games (a tank pitches on a ramp, an infantry unit does not). The selection ring and the hover ring lie in the plane of the slope. The health bar and the labels follow the height of the surface.
- *Units, markers and decoration follow the slope.* The client already puts a unit on the surface by the record of contact that the server gives (the elevation of its cell). On a ramp it uses that record to know that the unit touches the ground, and
  then puts the unit on the slope at the plan position of the unit (`terrain::render::live_height_at`), so a vehicle does not jump one step. If the record does not match the elevation that the client knows for that cell (an edit that the client has not seen), the unit
  stays on the step. API 0.2.38: the cursor ray and the pick of a unit read the slope that is drawn, not the flat cell: a click on a unit on a ramp finds the unit, and a click on the ramp puts the order at the point of the slope under the cursor.
  (The server never reads the ramps: the point goes to it as a plan position, as before.)
- *An edit.* A row of the ramp whose cells are no longer between the two outer elevations, or no longer climb, is drawn as steps again.

**Decoration on a terrain (`ground.decoration`).** The same entries as before. The client places each object at the surface height of its place (and at the slope height on a ramp), with the same seed, so all clients agree. An object is dropped when
a cell of another elevation lies inside its clearance circle: it never stands on a step and never stands in a wall. The clearance is the larger of `step_clearance` and the scaled half-size of the model. API 0.2.38: on the lower side of a wall the object also keeps off the leaning foot of the wall (the skirt): the clearance is then the radius of the object plus the reach of the skirt (0.55 m for each metre of rise, at most 1.6 m). An object that is not small never stands on a ramp
cell, and never within its clearance of one. Each entry can write the rule:

```ron
(id: "boulders", models: [...], count: 34, seed: 13, ..., terrain: (step_clearance: 2.5, ramp_max_radius: 0.4)),
```

- `step_clearance` (metres, 0 to 50, default 1) and `ramp_max_radius` (metres, 0 to 50, default 0.4: the largest footprint radius of an object that may stand on a ramp; only the smallest rocks pass it). The footprint radius is half of the larger horizontal side of the scaled model.
- The objects are hidden under the fog as before. A terrain edit (an excavation or a fill) that changes a chunk puts the objects within 60 m of the chunk through the rule again: an object that now stands on a step goes, and an object that has ground again returns. The plan itself does not change.
- A map with no `terrain` ignores the field. `scripts/hvm/make_ground_map.py --map FILE` writes the layers, the decoration with the keep-outs of the height rectangles, the ramps and the cliff block for a map with a terrain, and `scripts/hvm/add_relief_ground.sh DIR` does all the steps for a copy of `mods/hvm`.

## match.ron

What it is for: how the match ends. See also [Lobby start policies](../mod-api/lobby.md).

Fields: `start` (default `Immediate`), `victory`, `open_sites_per_slot`, (API 0.2.27) `options`, `start_sets` and `neutral`, and (API 0.2.36) `stalemate_draw` (see below). Without `victory` the engine never ends the match.
`victory: Some(LastTeamStanding(defeat: [...]))` takes the clause `KeyUnitsLost(units: [...])` and the clause `DisconnectedFor(secs: N)`
(see below). Each `KeyUnitsLost` clause is one group of units. A team is defeated when any group has no living unit.
A player who surrenders (see "orders/"), or who is away from a match of two humans for longer than the grace time,
is Defeated for the reason `Surrendered` or `Disconnected`; the units of that slot no longer keep the team alive. The last team standing wins.
The grace time is the `secs` of the clause `DisconnectedFor(secs: N)` (API 0.2.4; N above 0; at most one clause) when the host's `server.ron` does not write
`disconnect_grace_secs`. The host operator wins: when `server.ron` writes `disconnect_grace_secs`, that value is used and the clause is ignored. When neither is
written, the time is 45 seconds. A reload inside the time takes the slot back.
The slot stays with its player (the result is Defeat, the slot is not given away). A match with one human and bots never forfeits a human
for being away. Age of Empires II and StarCraft II also let the rules of the match, and not the engine, decide when a player who left is lost.
`mods/holdfast/match.ron` has `DisconnectedFor(secs: 60)`.
`victory: Some(Scripted(defeat: [...]))` (API 0.2.19) takes the same clauses and needs `exports.scripts`: a script
decides the outcomes (see "scripts/", "How a script ends the match"). An empty list has no built-in defeat and no built-in end.
`mods/outpost/match.ron` has two groups: lose your Headquarters or your Signal beacon and you lose.
A unit that is still a building site does not count. A unit in a group needs `health`.

```ron
(
    victory: Some(LastTeamStanding(defeat: [KeyUnitsLost(units: ["template:hq"])])),
)
```

The likely mistake and the real message:

    template/match.ron: victory.defeat[0].units[0]: unknown unit `template:hqq`; did you mean `template:hq`? (allowed: template:barracks, template:fighter, template:hq, template:worker)

### A draw when nobody fights (API 0.2.36)

Two players with no ore and no army cannot win. A match like that never ends. A package can ask the engine to end it as a draw
when no unit and no building of a slot has taken damage for a time. The field `stalemate_draw` is in `match.ron`, next to
`victory`. Without it nothing changes: the engine does not know the rule, and a match has no state for it.

```ron
(
    victory: Some(LastTeamStanding(defeat: [KeyUnitsLost(units: ["pack:hq"])])),
    stalemate_draw: Some((no_damage_secs: 600, reason: "no_fight_for_10_minutes",
        warn_secs: 60, warning: Some("No shot for 9 minutes. The match is a draw in {secs} seconds."))),
)
```

- `no_damage_secs` (1 to 86,400): the seconds with no damage that end the match. The engine counts ticks (`no_damage_secs` times the tick
  rate), so the same package, seed and orders give the same end tick. The count starts at the start of the match, and starts again in each
  tick in which a unit or a building of a slot takes damage, from any source: a weapon, or the `damage` operation of a script. Damage on a
  neutral unit does not count (a fight with a creature is not a fight between the sides). Damage on a unit of a slot counts, whoever gives
  it. A repair, a heal and a field repair do not start the count again.
- `reason`: the reason key of the Draw (1 to 24 characters of `a-z`, `0-9` and `_`; `draw` and `end_match` are the keys of the script
  operations and are refused). Each slot that has no result gets `Draw` with the reason `Scripted(reason)`. The result screen shows it with
  `Bind(OutcomeReason)`, with a capital and spaces: `no_fight_for_10_minutes` reads "No fight for 10 minutes". A HUD can also test it with
  `OutcomeScriptKeyIs("no_fight_for_10_minutes")`. A script gets the event `OutcomeChanged` for each slot, as for any result.
- A result of the `victory` rule in the same tick wins over the draw (a team that lost its last key unit in the tick of the limit loses). A match
  that is over does not fire again.
- `warn_secs` (default 60; 0: no warning; below `no_damage_secs`) and `warning` (a text, 1 to 200 characters; `{secs}` stands for
  the seconds that are left): when `warn_secs` seconds are left, the engine puts the text as a message on the notices of each slot of the match.
  The engine writes the message again each second with the new number (60, 59, and so on to 1; then the match is a draw), and each slot has one such message. The HUD
  shows it with the list `List(source: Messages, ...)` (see "scripts/", "Messages and objectives on the screen"). The message goes away at the
  next damage, and when the match ends. Without `warning` there is no message. A package that has no such list shows no warning.
- The packer refuses a rule with no `victory` rule, a `no_damage_secs` of 0 or above 86,400, a reason that is not a reason key, a warning time
  that is not below the limit, and a `warning` with `warn_secs: 0`. The field needs `engine_api: "^0.2.36"`.
- The audit (`--audit`) checks the rule at the end of each tick against the events of the tick: a draw before its time, a draw that does not
  come, a clock that does not start again after damage, a clock that moves with no damage, and a warning that is on or off at the wrong tick are
  each a violation. A match with the rule records and replays like any other (`--record`, `--replay`).
- Not built: an alert trigger or a HUD predicate for the warning. The client would need the tick of the draw, and that is one more field of
  `MatchState` on the wire (at least 1 byte in each snapshot and each delta that carries the match state, and a new protocol version). The
  message list is the way today.

Industry: I found no shipped RTS with a timer for a quiet match (NOT TRACED: no search of sources was made); players end such a match by
leaving, and the board games end it by a count of moves with no capture. The rule here is a choice of the game design session (2026-11-30). A
person who builds for the whole time and does not fight gets a draw too.

Proof on the server path (`crates/turts_server/tests/stalemate_draw.rs`, release build): two idle sides on a copy of `mods/skirmish` with
`no_damage_secs: 60` ended at tick 1,200 (60 seconds at 20 ticks each second) with `Draw` for both slots, `--audit` and `--record` then
`--replay` accepted the match; three engine faults (a draw one tick early, one tick late, a clock that ignores damage) each stop the audit.

### Lobby options and start sets (API 0.2.27)

Many strategy games let each player pick a side before the match: the race in StarCraft and Warcraft 3, the civilisation in
Age of Empires 2. The engine gives the capability. The package decides what each side means. A package declares **lobby options**
in `match.ron`. Each player picks one choice of each option, for the own slot, before the match starts.

```ron
(
    victory: Some(LastTeamStanding(defeat: [KeyUnitsLost(units: ["pack:hq"])])),
    options: [
        (key: "faction", label: "Faction", default: "humans", distinct: false, choices: [
            (key: "humans", label: "Humans"),
            (key: "machines", label: "Machines"),
        ]),
    ],
    start_sets: [
        (slot: 0, when: (option: "faction", is: "humans"), placements: [
            (unit: "pack:field_hq", owner_slot: 0, pos: (x: 16.0, y: 48.0), contents: []),
        ], balances: [(balance: "pack:metals", amount: 200)]),
        (slot: 0, when: (option: "faction", is: "machines"), placements: [
            (unit: "pack:compute_core", owner_slot: 0, pos: (x: 16.0, y: 48.0), contents: []),
        ], balances: [(balance: "pack:metals", amount: 200)]),
        // the same two sets for slot 1, with its own start place
    ],
)
```

- `options`: at most 4 options. Each has a `key`, a `label` (the text of the lobby), 1 to 8 `choices` (each with a `key` and a `label`),
  and a `default` (the key of a choice). The choices of all options make at most 8 combinations for one slot (for example 2 options of 2
  choices and 2 of 1 choice). A key and a label have 1 to 40 characters. `distinct: true` forbids a mirror: two slots cannot hold the same
  choice of that option. A seat that joins gets the lowest choice that no other seat holds. The default of `distinct` is `false`: a mirror
  match (both players pick the same side) is legal.
- `start_sets`: what a slot gets for a choice. A set has the `slot`, a `when` test (`option` and `is`, both keys), and any of `placements` (the
  same rows as `placements` of the map), `balances` (the same rows as `slot_economy` of the map) and `belts` (the same rows as `belts` of the
  map). Every placement of a set must have `owner_slot` equal to the `slot` of the set: a choice of one player never changes the units of the other
  player. The engine adds the sets of the chosen options to the map before it checks and loads the map, so every map rule applies to them (the
  circle must fit in the map, it must not overlap another unit or a deposit). A map and a start set can both give units to a slot: put the part that
  does not depend on the choice in the map, and the rest in the sets. The sets are added in the order of the file, never in the order of unit
  identifiers.
- The packer loads the package once for each legal combination of the choices of the two slots and names the combination in an error:
  `... overlaps \`pack:hq\` (for the choices slot 0: faction=machines; slot 1: faction=humans)`.
- A package that writes no `options` and no `start_sets` loads exactly as before.

**Where the choice is made.** A person in a lobby (`start: AllSeated` or `AllSeatedReady`) picks in the lobby screen before Ready (each change clears
Ready, as a colour change does). In a match against the computer, the host picks (`Immediate` start):

- `turts_server server.ron --computer-slot 1 --slot-option 0,faction,machines --slot-option 1,faction,humans` (slot, option key, choice key; a slot
  or an option that you do not name keeps its default; with a `distinct` option the second slot takes the other choice).
- `turts_client --solo pack.tar --slot-option 0,faction,machines`, and the menu of the client (it shows "You" and "Computer" buttons for each option).
  The menu and the landing page of the match host start the computer on the other choice when an option has exactly two choices, and the computer follows the choice of the
  player until a person sets the choice of the computer. With more than two choices both start on the default.
- The match host (`scripts/host`): `POST /api/match` takes `"options": {"you": {"faction": "machines"}, "computer": {"faction": "humans"}}`. The
  landing page shows the choices for a match against the computer. A match with a friend has no options in the call: each friend picks in the lobby.

After the start nobody can change a choice, and the claimed slot keeps its choice for the whole match (a slot is never reassigned). The choices are public:
`Welcome` tells every client the choice of every slot, as a lobby of StarCraft shows the race of the other player. Every client that has the package
sees the same labels.

**What can read a choice.**

- The map loader: `start_sets` (above).
- The computer: a bot profile can write `for_option: Some((option: "faction", is: "machines"))`. `--computer-slot N` then takes the one profile whose
  `for_option` fits the choice of slot N (a profile with no `for_option` fits every choice). With two profiles that fit, or none, the server stops and
  says so: use `--bot SLOT,PROFILE,SEED`.
- A script: `game.slots()` gives each slot an `options` object, the key of each option to the key of the choice: `slot.options.faction`. It is ready in
  `init`.
- The HUD: the predicate `SlotOption(option: "faction", is: "machines")` and the hint condition `SlotOption(option: ..., is: ...)` (see "interface/").

Likely mistakes and the real messages (`mods/showcase_factions` with one edit):

    showcase_factions/match.ron: start_sets[1].when.is: unknown choice `rusher`; did you mean `rushers`? (allowed: builders, rushers)
    showcase_factions/match.ron: options[0].default: unknown choice `builder`; did you mean `builders`? (allowed: builders, rushers)
    showcase_factions/match.ron: start_sets[0].placements[0].owner_slot: a start set of slot 0 places only units of that slot, got 1
    showcase_factions/maps/duel.ron: placements[9].pos: placement circle overlaps `showcase_factions:barracks` (for the choices slot 0: faction=builders; slot 1: faction=rushers)
    showcase_factions/interface/hud.ron: root[faction_builders].visible.option: unknown option `side` (allowed: faction)
    showcase_factions/bots/opponent_rushers.ron: for_option.is: unknown choice `raiders` (allowed: builders, rushers)
    showcase_factions/match.ron: --slot-option: no option `faction` with the choice `pirates` (allowed: builders, rushers)

The match record (`--record`) keeps the choices, so `--replay` loads the same start. The state hash of a match with the same choices and the same seed is the same.
Packages with options need `engine_api` `^0.2.27`.

### Neutral units (API 0.2.27)

Strategy games have units that no player owns: the creeps of Warcraft 3, the critters and neutral camps of StarCraft 2, the wild animals of Age of
Empires 2. The engine gives the capability: the **neutral owner**. A package lists its neutral unit types in `match.ron`, and the map places them with
`owner_slot: 255`:

```ron
// match.ron
neutral: (units: [
    (unit: "pack:wolf", stance: Hostile),
    (unit: "pack:deer", stance: Passive),
]),
// maps/field.ron, in placements
(unit: "pack:wolf", owner_slot: 255, pos: (x: 24.0, y: 21.0), contents: []),
```

- `stance: Hostile`: the unit picks its targets with the `acquire` of its unit type, as the unit of a slot does: it attacks the units of every slot that come within
  `acquire.range` of its place, chases them at most `acquire.leash` from the place, and walks back. A hostile unit needs `weapon` and `acquire`. It needs no sight of its
  target: the neutral owner has no fog. The weapon `targets` rule is the normal one (`Enemy` hits the units of every slot).
- `stance: Passive`: the unit never starts a fight. No unit of a slot picks it by itself (the units would walk into every herd). A player can still attack it with an order.
- A neutral unit is attackable, and it has `health`. It is an enemy of every slot and of no other neutral unit: two neutral units never fight each other.
- A neutral unit is never a team, never counts for the victory rule (the key units are the units of the slots), and has no economy: the packer refuses `producer`, `gatherer`,
  `drop_off`, `inventory`, `provides`, `consumes`, `constructor`, `income`, `spawn_order` and the other work capabilities on a neutral unit type. Only a unit type listed in `neutral`
  can have `owner_slot: 255`, and a listed unit type must have it: a slot cannot own a creature.
- Fog is the normal rule: a slot sees a neutral unit only when its own sight covers it. The client draws a neutral unit grey (the model, the ring and the dot on the minimap) and its tooltip says "Neutral".
- Scripts see the owner 255 in the events (`unit_spawned`, `unit_destroyed` with `owner: 255`) and can query `game.units(#{ owner: 255 })`. `game.slots()` lists only the slots.
- The computer treats a hostile neutral unit as an enemy of low priority: a squad attacks a neutral unit only when it stands inside the `defend_radius` of the anchor (a camp at the base), always
  after the units of a slot, and an army never marches to the last place of a neutral unit. The computer has no stance data yet: it can also attack a passive neutral unit inside that radius.
- With the other mechanisms (merged in release v1): a hostile neutral unit takes a status effect of a weapon `on_hit` (API 0.2.26) as any unit does: a stunned neutral unit does not fire.
  A converter (`convert`) can take a neutral unit: it becomes a normal unit of the converter's slot, with the upkeep and supply rows of the new owner. A `field` of a slot never reaches a neutral
  unit, whatever its `slots` relation (`Enemy`, `Other` and `Any` hold for owner 255, so the engine says it in one place); the `field` of a neutral unit follows its own `slots`. A neutral unit never
  surveys (`vision.survey`): the engine keeps no survey view for owner 255. Ranges of `powered_by` and `field` use the ground position: the height of an air unit (API 0.2.26) does not count.
- The statistics count the kills of neutral units apart: `StatField::NeutralDestroyed` (`Value::MatchStats(NeutralDestroyed)`). They are not in `UnitsDestroyed`.
- The engine has two player slots; the neutral owner is not a slot. `mods/showcase_factions` has a wolf and a deer.

## bots/

What it is for: the computer opponent. The package exports a profile. The host runs it for a slot that you choose
(`--computer-slot 1`, or `--bot 1,mygame:opponent,42`).

Fields: `id`, `name`, `decision_ms`, `start_when` (`HumanPresent` or `MatchRunning`), `controllers`, `knowledge`, and
the optional `variation` (API 0.2.23: `start_delay_ms`, `squad_size_percent`, `choose_ties`; see section 6, "A computer that plays a little
differently each match") and the optional `for_option` (API 0.2.27: the profile plays a slot that holds one lobby choice; see "Lobby options and start sets" in "match.ron").
`knowledge` has `roles` (a name for a set of units, with optional `requires` capabilities), `orders`, `recipes`, `opening`,
`recovery`, `production`, `squads`. A squad rule has `key`, `role`, `min_units`, `anchor_role`, `attack_order`, `move_order`,
`defend_radius`, `assemble_radius`, `priority`, optional `target_roles` and optional `search_starts` (see section 6, "The computer
on a map with fog of war"). Copy the four `controllers` rows from the template.
Lines from `mods/template/bots/opponent.ron`:

```ron
        recipes: [
            (key: "worker", recipe: "template:train_worker", actor_role: "worker_trainers", order: "produce_workers", kind: Produce),
            (key: "fighter", recipe: "template:train_fighter", actor_role: "trainers", order: "produce_army", kind: Produce),
        ],
        ...
        production: [
            (key: "fighter_target", role: "army", count: 8, recipe: "fighter", priority: 30),
        ],
```

Likely mistakes and the real messages:

    template/bots/opponent.ron: knowledge.orders[1].actor_role: unknown role `trainer`; declare it in knowledge.roles (allowed: army, home, trainers, worker_trainers, workers)
    template/bots/opponent.ron: knowledge.roles[3].units[0]: unknown unit
    template/bots/opponent.ron: unknown variant `Always` at line 2 column 79 (allowed: MatchRunning, HumanPresent)

**The packer checks the controller names.** With `engine:squad` (no final s) it exits with 2 and lists the names that the host has:

    template/bots/opponent.ron: controllers[3].factory: unknown controller factory `engine:squad`; did you mean `engine:squads`? (allowed: engine:economy, engine:opening, engine:production, engine:squads)

The packer knows only the stock factories of the engine host. It refuses the name of a factory that only another host has.

## visuals/

What it is for: how a unit or a node looks. Each unit has exactly one visual file.

Fields: `target` (`Unit("pkg:id")` or `Node("pkg:id")`; API 0.2.39 adds `Resource("pkg:id")`, see "The look of an item"), `shape` (`Capsule(radius, height)` or `Cuboid(x, y, z)`),
and optional `model`, `effects` and, for a belt unit, `belt` (API 0.2.40, see "The look of a belt piece"). A shape alone is a complete visual: the game draws the solid shape in the team colour.
No art file is needed. `mods/skirmish/visuals/soldier.ron` shows a model with animations.

```ron
(target: Unit("template:fighter"), shape: Capsule(radius: 0.4, height: 1.8))
```

### The model of a unit

A visual can carry a 3D model (`model: Some((...))`, a binary glTF file of `assets/models` named in `assets.models`). The fields:

| Field | Meaning |
| --- | --- |
| `asset` | The id of the model asset, `"pkg:id"`. |
| `scale` | A number that multiplies the file. Default 1. |
| `yaw_deg` | (API 0.2.30) Turn the model about the vertical axis, in degrees, before the facing of the unit. Default 0. |
| `lift` | (API 0.2.30) Move the model up, in metres, after the scale. Default 0. |
| `animations` | The clips for `idle`, `move`, `attack`, `death`, `work` and `hit`. |
| `attachments` | (API 0.2.30) Models fixed to bones of this model. |
| `turret_node`, `muzzle_node` | (the turret turn and `muzzle_node`: API 0.2.32) Names of nodes of the file: the part that turns toward the target, and the place where the shot starts. |
| `turret_rate_deg`, `turret_return_secs` | (API 0.2.32) How fast the turret turns, in degrees a second (default 120), and how long it waits without a target before it turns back to the front (default 1.5). |
| `spin` | (API 0.2.32) Nodes that spin about their own up axis while the unit lives. |
| `slope_tilt` | (API 0.2.38) `Some(true)` or `Some(false)`: whether the model tilts (pitch and roll) to the slope of a ramp under it. With no word, a rigid model (no `animations`: a tank, a truck) tilts and a model with `animations` (a figure on legs) stays upright. A unit that flies never tilts. Presentation only. See "Ramps". |
| `team_material`, `lods` | A material that takes the colour of the owner, and lower levels of detail. |

The engine looks along +Z: a unit that walks to larger y turns its +Z side to that direction. Many tools write a model with its front along +X.
Look at the model from above and from the side, find the axis of its front, and write `yaw_deg`: front along +X needs -90, along -X needs 90,
along +Z needs 0, along -Z needs 180. The same turn puts a static building with its front toward the camera of a camera with `yaw: 0.0`.

A model that is centred on its origin has half of its height below the ground. The pack check wants the lowest point of the scaled model,
plus `lift`, within 0.05 m of the ground (`model.pivot`). For a centred model write `lift` as half of the scaled height. A rigged figure
that stands on its feet needs only the small lift that the check asks for.

The pack check also wants the model to fit the footprint of the unit: the radius of the scaled model in the horizontal plane (half of the larger
side in x, and half in z, as the hypotenuse) must be 0.5 to 1.5 times the footprint radius (`model.bounds`). A rigged figure is fitted with the first frame of its
idle clip, not with the pose of the file.

A clip entry is a name, or `(clip: "walk", stride: Some(2.4), fire_at: Some(0.3), hold: Some("idle"), yaw_offset_deg: 0.0, range: Some((3.5, 6.75)))`.
`stride` is the distance, in metres of ground, that the unit covers in one cycle of the clip: the engine plays the clip by the distance that the
unit moved, so the feet do not slide. This holds at every speed (a `MoveSpeed` technology, a crowd that slows a unit) and also while a unit walks to its target. Measure it from the file: the speed of a foot during its contact with the ground, in model units per second, times
the length of the clip, times `scale`. `range` (API 0.2.30) plays only the part of the clip from the first second to the second, and loops inside it;
`fire_at` is then a fraction of the part, and a `hold` clip with the same name as the attack clip uses the same part. Use it for a clip that is
longer than the action needs (a 9 second shoot clip). `mods/hvm` has the numbers for the six walking figures (rifle infantry, MASER trooper, EMP sapper, surveyor, humanoid robot, robot dog) and for the hacker and the wild boar.

`attachments` (API 0.2.30) fixes a static model to a bone of an animated model, for example a weapon in a hand:

```ron
attachments: [(asset: "hvm:weapon_rifle_glb", bone: "R_Hand", offset: (0.0, 0.05, 0.0), rotation_deg: (0.0, 90.0, 0.0), scale: 0.4)]
```

The offset, the rotation (degrees, applied as X, Y, Z) and the scale are in the space of the bone, in model units (a figure file is 1.0 tall, so
0.1 is a tenth of the height). The attached model has no clips. The unit shows only when the attached models are loaded. At most 8 attachments.
The packer refuses a bone that the model does not have and lists the bones.

**A node for each action (API 0.2.32).** `bone` can name any node of the model: a bone, or a socket (an empty node that the artist put in the hand).
Four more optional fields, `idle`, `move`, `attack` and `death`, name another node for that action; an action with no field uses `bone`. A soldier holds
its rifle at the hip while it walks and at the shoulder while it shoots: the file has `socket_R_carry` and `socket_R`, and

```ron
attachments: [(asset: "hvm:weapon_rifle_glb", bone: "socket_R", idle: Some("socket_R_carry"), move: Some("socket_R_carry"), offset: (0.02, 0.0, -0.04), scale: 0.5)]
```

puts the rifle in the carry socket while the unit idles or moves, and in `socket_R` while it shoots or dies. The offset, the rotation and the scale of the attachment are
the same for every node, so artists should make the sockets with one rule: the barrel along +X. When the axes of two sockets are not the same (a carry socket and an aim socket
are made at two poses of the clip), give a node its own offset and rotation: `idle: Some((node: "socket_R_carry", offset: (0.01, 0.04, 0.0), rotation_deg: (0.0, 0.0, 10.0)))`. A node of the attached model with the name `muzzle` is the place where the shot
starts (the shot effect, the flash and the sound of the fire effect of this unit start there).

**A turret that turns (API 0.2.32).** A model that has `turret_node: Some("turret")` keeps its node tree. The node `turret` (and every node under it: the barrel,
the node `muzzle`) turns about its own up axis (glTF +Y) toward the target of the unit, at `turret_rate_deg` degrees a second, and turns back to the front of the unit
when the unit has had no target for `turret_return_secs`. The front of the unit is the rest position of the node. The origin of the node must be on the axis of the
turret ring. The hull of such a unit keeps the way that it moves: a tank drives forward and shoots to its side. The server does not know the facing of a turret, so the
client reads what it already has: the attack order of an own unit, the last target of its weapon, and the shot events (also of enemy units). It works for a vehicle and
for a building. It works on a static model only; the packer refuses `turret_node` or `spin` on a model with `animations`. `muzzle_node: Some("muzzle")` names the node
where the shot starts; when it is under the turret it turns with it.

```ron
model: Some((asset: "hvm:battle_tank_glb", scale: 4.48, yaw_deg: -90.0, lift: 1.33, turret_node: Some("turret"), muzzle_node: Some("muzzle"), turret_rate_deg: Some(90.0)))
```

**Nodes that spin (API 0.2.32).** `spin: [(node: "rotor_1", deg_per_sec: 1200.0), (node: "rotor_2", deg_per_sec: -1200.0, only_moving: true)]` turns each named node about its
own up axis while the unit is shown (a negative rate turns the other way; `only_moving` spins it only while the unit moves). At most 16 nodes. The origin of the node is
on the axis. It is presentation only: it does not make the unit fly. A flying unit has `movement.layer: Air(height: H)` (section "Combat mechanisms of API 0.2.26"); a model
cannot hover by itself, because the pack check wants its lowest point on the ground.

Likely mistakes and the real messages:

    hvm/visuals/battle_tank.ron: model.turret_rate_deg: turret_rate_deg must be finite, above 0 and at most 3600 degrees a second
    hvm/visuals/attack_drone.ron: model.spin.node: unknown name `rotor_9`; did you mean `rotor_1`?; names: body, rotor_1, rotor_2, rotor_3, rotor_4
    hvm/visuals/battle_tank.ron: model.turret_node: turret_node and spin work on a static model: a model with `animations` is refused
    hvm/visuals/rifle_infantry.ron: model.attachments.idle: unknown name `socket_R_carri`; did you mean `socket_R_carry`?; names: ...
    hvm/visuals/battle_tank.ron: model.pivot: LOD 0 lowest scaled point must be within 0.05 of ground; `lift` moves the model up (it is 0)
    hvm/visuals/battle_tank.ron: model.attachments.bone: unknown name `R_Hnad`; did you mean `R_Hand`?; names: ...
    hvm/visuals/rifle_infantry.ron: model.animations.attack.range: range must be two finite seconds, the first at least 0 and below the second

Likely mistakes and the real messages:

    template/manifest.ron: exports.visuals: unit `template:fighter` has no visual; add a file under visuals/ for it and list the file in exports.visuals
    template/visuals/fighter.ron: target: visual target `template:fighterr` is not defined as a unit by the archives (allowed: template:barracks, template:fighter, template:hq, template:worker)
    skirmish/visuals/soldier.ron: model.asset: unknown model asset `skirmish:soldier_gl`
    skirmish/visuals/soldier.ron: model.animations.idle.clip: unknown name `Idl`; did you mean `Idle`?; names: 1H_Melee_Attack_Chop, 2H_Ranged_Aiming, 2H_Ranged_Reload, 2H_Ranged_Shoot, Death_A, Hit_A, Idle, Interact, PickUp, Running_A, Walking_A

### The look of an item (API 0.2.39)

The game draws each item on a belt as its own object. A visual with the target `Resource("pkg:id")` gives the look of
one item of that resource. The resource must have `kind: Item`. The visual is optional: an item with no visual is a small
box (0.18 by 0.18 by 0.12) in a colour that the game makes from the id of the resource. A resource has at most one visual.

```ron
(target: Resource("template:ore"), shape: Cuboid(x: 0.3, y: 0.3, z: 0.2), model: Some((asset: "template:ore_glb", scale: 0.4)))
```

The model must be an asset of the package. Add it to the `models` list of `assets/assets.ron`, for example
`(id: "ore_glb", path: "assets/models/ore.glb")` (see "assets/"). The template has no model, so the packer refuses the
line above with ``model.asset: unknown model asset `template:ore_glb` `` until you add one.

The packer fits the model to the `shape`, because an item has no footprint. The radius of the scaled model on the ground
plane must be 0.5 to 1.5 times the radius of the shape. The radius of a `Capsule` is its `radius`. The radius of a
`Cuboid` is half of its diagonal x by y: 0.212 for x 0.3 and y 0.3. Choose `scale` so that the model fits. The error
names `model.bounds` and says "times the footprint radius"; for an item, read that as the radius of the shape:

    template/visuals/ore_item.ron: model.bounds: LOD 0 scaled XZ radius is 13.444 times the footprint radius; expected 0.5 to 1.5

Only these fields apply to an item: `shape`, and `model` with `asset`, `scale`, `yaw_deg` and `lift`. The packer
refuses each other field (`effects`, `work_prop`, `site`, `wreck`, and the other fields of `model`), and it refuses
the target in a package whose `engine_api` admits an API older than 0.2.39. The game draws the `shape` until the model
is loaded. An item has no owner colour: a `shape` gets the colour of the id, and a model keeps its own materials.

The item stands on the top of the `shape` of the belt unit under it (for `Cuboid` the `z`, for `Capsule` the `height`), so
give the belt unit a `shape` as high as the surface of its model, or give its visual a `belt.carry_height` (API 0.2.40). A belt piece has `slots_per_piece` places in one row
along its facing. An item moves between two places at the speed `slots_per_second`, and it goes round a corner where
the next piece has another facing. A player sees the items on each belt piece that the player sees, also on a piece of
another player.

### The look of a belt piece (API 0.2.40)

The visual of a unit with `conveyor` can have the optional block `belt`. The block has two optional fields.

```ron
(target: Unit("template:belt"), shape: Cuboid(x: 1.0, y: 1.0, z: 0.3),
    belt: Some((carry_height: Some(0.3), surface: Some((width: 0.7, colour: Some("#2a2d33"), mark: Some("#7b838f"))))))
```

- `carry_height`: the height above the ground where the items ride, a number from 0 to 50. With no value the items ride
  on the top of the `shape`, as before API 0.2.40. Use it when the surface of your model is not at the top of the shape.
- `surface`: the game draws a moving surface on the piece, at the carrying height. `width` is its width across the
  direction of travel: above 0 and at most the pitch of the belt (two times the footprint radius). `colour` is the colour
  of the surface and `mark` is the colour of its cross bars, each as `#RRGGBB`. The defaults are `#2a2d33` and `#7b838f`.

The surface has one cross bar for each place of the piece (`slots_per_piece`). The bars move at `slots_per_second` along
the facing of the piece, also while the items wait. Pieces that follow each other show one belt with no break. Where
the line turns, the surface of the piece is a quarter circle from the side of the piece before it to its own front, and
the items follow that curve. You do not choose a corner: the game finds it from the pieces that a player builds.

With a `surface` and no `model`, the game draws a belt bed in the place of the `shape`: a body as high as the carrying
height and two side rails in the colour of the owner. On a piece that turns, the bed is a curve. With a `model`, the
game draws the model as it is and puts the surface over it, so choose `carry_height` and `width` to fit the model. A
model has no corner form in this API: a model piece that turns keeps its straight model.

The packer refuses `belt` on the visual of a unit with no `conveyor`, of a node and of an item, each number out of its
range, a colour that is not `#RRGGBB`, an unknown field of the block, and the block in a package whose `engine_api`
admits an API older than 0.2.40:

    template/visuals/fighter.ron: belt: `belt` applies only to the visual of a unit with `conveyor`; `template:fighter` is not such a unit

A package `forge` with a belt unit of footprint radius 0.5 and `width: 1.5` gets:

    forge/visuals/belt.ron: belt.surface.width: must be above 0 and at most 1 (the pitch of the belt: two times the footprint radius), got 1.5

**The arm.** A unit with `inserter` turns with its hand. The hand is behind the arm when it takes an item, and it goes
over the left side of the arm to the front, in the time `swing_ms`. It goes back the same way in `return_ms`. The game
turns the model of the arm with the hand, so make a model that looks along its facing with the hand in front. An arm
with no model keeps its `shape` in place and gets a thin boom that turns, from the top of the `shape` to the hand.
The game draws the item in the hand during the swing. A player sees the swing of the arms of that player only; an
arm of another player stays still.

## assets/

What it is for: the ids of your image, font, sound, cursor, and model files.

Fields: `images` (each: `id`, `path`, `nine_slice`), `fonts` and `sounds` (each: `id`, `path`), `cursors` (each: `id`, `image`, `hotspot`),
`models` (each: `id`, `path`), and `music` (each: `id`, `path`; optional, API 0.2.19). Write an empty list for a kind that you do not use. The paths are relative to the package folder.
The four icons of the template are 1 by 1 pixel placeholder images (the same bytes as `mods/base/assets`).

```ron
(images: [
    (id: "icon_order_move", path: "assets/icon_order_move.png", nine_slice: None),
    (id: "icon_order_stop", path: "assets/icon_order_stop.png", nine_slice: None),
    (id: "icon_order_gather", path: "assets/icon_order_gather.png", nine_slice: None),
    (id: "icon_order_produce", path: "assets/icon_order_produce.png", nine_slice: None),
], fonts: [], sounds: [], cursors: [], models: [])
```

A PNG must have 8 bits for each channel. The browser cannot show a 16 bit PNG (the client would stop), so the packer refuses it with the field and the fix: save the file with 8 bits.
The same holds for a PNG texture inside a model. Textures cost memory: a 2048 by 2048 texture is 16 MB decoded, and the client keeps every model of the package, so a package of 40 models needs
about 0.7 GB for the pixels. Use 1024 by 1024 textures when you can.

Likely mistakes and the real messages:

    template/assets/assets.ron: images[0].path: PNG has 16 bits for each channel; save it with 8 bits (the browser cannot show a 16 bit image)
    template/orders/move.ron: icon: unknown image asset `icon_order_mvoe`
    template/assets/assets.ron: images[1].path: asset file `assets/icon_order_stop.png` is missing
    skirmish/assets/assets.ron: models.path: missing model `assets/models/soldier_anim.glb`

## Sound and music

What it is for: the sound of the game. All sound is Ogg Vorbis. **The game is silent until the player turns the sound on**
(the "Sound" switch on the play screen, or in the F10 menu). In a browser the first click or key press also has to come first.
A sound that the game asks for while the sound is off is dropped, not kept. The F10 menu has one volume slider for each of:
Master, Voice, Alerts, Effects and Music. The player's choice stays in the browser (or in the settings file of the desktop client).

**Sound assets.** List each file in `assets/assets.ron`. A short sound goes in `sounds`; the packer limits it to 30 seconds and 32 MiB
a file, and to 300 seconds in all. Music goes in `music` (API 0.2.19). A `music` file has longer limits, because it is a track and
not an effect: 600 seconds (ten minutes) and 12 MiB for each file, and 1800 seconds (30 minutes) and 40 MiB in all. A sound id and a
music id come from one name space: use each id one time. At 128 kbit/s one minute of Vorbis is about 1 MB, so ten minutes fit in 12 MiB.
Every player downloads the whole package before the match, so keep the total small.

```ron
sounds: [(id: "ui_click", path: "assets/sounds/ui_click.ogg")],
music: [(id: "theme_a", path: "assets/music/theme_a.ogg"), (id: "victory", path: "assets/music/victory.ogg")],
```

**Voice lines.** A unit lists its lines in `interface/hud.ron`, in `units`, as `responses`. The keys are `select`, `order` and `error`.
Each key takes a list. With two or more lines the client picks one at random each time, and never the line that this list gave
the time before. With one line it plays that line. The pick is for the ears only: it does not change the match.

```ron
"pkg:soldier": (icon: None, portrait: None, responses: {"select": ["soldier_select_a", "soldier_select_b"], "error": ["voice_error"]}),
```

**Music** (API 0.2.19). In `interface/hud.ron`:

```ron
music: Some((
    playlist: ["theme_a", "theme_b"],   // ids of `music` assets, at most 64
    order: Shuffle,                     // InOrder (default) or Shuffle
    fade_secs: 3.0,                     // 0 to 10; default 2
    victory: Some("victory"),           // plays when the player wins (optional)
    defeat: Some("defeat"),             // plays when the player loses (optional)
)),
```

The client plays the playlist while the player is in a match and the sound is on. The next track starts `fade_secs` before the end of the
track that plays, and the two overlap in a fade. At the end of the list it starts again; in `Shuffle` each round has a new order, and a round
never starts with the track that ended the round before. When the match ends, the playlist fades out and the stinger of the result plays
(none for a draw). The music then stays off until the next match. When the player turns the sound off, the music stops; with the sound on
again the same track starts from its start. The player sets the music volume in the F10 menu (the first value is half). The stingers
are `music` assets too. A list with no tracks and one stinger is allowed. A track shorter than twice `fade_secs` uses half its own length.
When a track ends long before its length (a file that does not decode, an audio device that takes the sound at once), the next track waits
2, 4, 8, 16, 32 and then 60 seconds, by the clock of the client; a track that plays to its end starts the count again. The list has no
peace or battle theme: the order of the list is the only rule.

**Sound of the interface** (API 0.2.19):

```ron
ui_sounds: Some((button_click: Some("ui_click"))),   // an id of `sounds`
```

The click plays when the player activates a button that your `root` widgets place. The menus of the engine have no click sound.
The sound of a match result is the stinger of `music` (above): there is no other result sound.

**The sounds of effects** (`sound` of a visual effect, in `effects/`) have two limits, both in `interface/hud.ron`:

```ron
effects_voices: Some(16),     // 1 to 64: most effect sounds at one time. Default 24.
audible_range: Some(50.0),    // map units from the centre of the view at which an effect sound is silent. Default: no limit.
```

An effect sound is full at the centre of the view and falls with the distance: the gain is `(1 - distance / audible_range)` squared, and 0 at the
range. When all `effects_voices` are in use, a new sound replaces the quietest one if it is louder, and is dropped if it is not. A sound
of a button click or of a voice line does not count.

**Alert sounds.** One more field of `interface/hud.ron`:

```ron
alert_sound_gap_secs: Some(3.0),   // least seconds between two alert sounds. Default: none.
```

`alert_sound_gap_secs` holds back an alert sound that comes less than that time after the one before, unless it has a higher `priority`.
The text of the alert and the minimap ping are not held back.

Likely mistakes and the real messages (from `turts-pack`):

    zeta/interface/main.ron: music.playlist[1]: unknown music asset `nope`
    zeta/assets/main.ron: music[0].path: music track is 601 seconds; maximum is 600 seconds
    zeta/assets/main.ron: music: total duration 1801 seconds exceeds the 1800 second package limit
    zeta/assets/main.ron: music[0].id: duplicate sound id `alert`
    zeta/interface/main.ron: music.fade_secs: must be finite and between 0 and 10, found 11
    zeta/interface/main.ron: ui_sounds.button_click: unknown sound asset `theme`

## effects/

What it is for: spark, smoke, and flash layers for hits, deaths, and shots. Optional. The template has none.

To add one: write the file, list it in `exports.visual_effects`, and name the effect in a visual's `effects`
(keys such as `hit`, `fire`, `projectile`, `death`, `hit_reduced`, `site`, `damaged`; see `mods/skirmish/visuals/soldier.ron`).
The hit tint of a unit (the `hit` of a unit that takes damage) is a short warm tint of about 0.1 s, at most twice a second for one unit; it
never fills a model with white, so a unit under fire stays readable. The player can turn it off in the F10 menu ("Damage flashes").
Fields of an effect: `id`, `layers`, `cost` (`Small`, `Medium`, `Large`), `sound`. Fields of a layer: `kind` (`Flash`, `Sparks`,
`Burst`, `Smoke`, `Fire`, `Debris`, `Tracer`, `Projectile`, ...), `colour`, `size`, `ms`.
This example was packed with the template (the author added it in a scratch copy and the packer exited with 0):

```ron
(effects: [
    (id: "hit", layers: [(kind: Sparks(count: 8, speed: 3.0, spread_deg: 150.0, gravity: 9.0), colour: "#ffd27a", size: 0.24, ms: 250)], cost: Small),
])
```

and, in `visuals/fighter.ron`: `effects: Some((hit: Some("template:hit")))`.

Likely mistakes and the real messages (the first one is from the template; the others are from `mods/skirmish`):

    template/visuals/fighter.ron: effects.hit: unknown effect `template:hit`; effects come from the files listed in exports.visual_effects
    skirmish/visuals/soldier.ron: effects.projectile: unknown effect `skirmish:bolt2`; effects come from the files listed in exports.visual_effects; did you mean `skirmish:bolt`? (allowed: ...)
    skirmish/effects/combat.ron: unknown field `layerz` at line 5 column 16; did you mean `layers`? (allowed: id, kind, colour, size, ms, layers, cost, sound)
    skirmish/effects/combat.ron: effects.release.layers[0]: colours must use #RRGGBB or #RRGGBBAA

The first two messages say that the effect must be in a file that `exports.visual_effects` lists.

## scripts/

What it is for: rules that data cannot say: a timer, a bounty, a wave of units, a score that wins the match, a text that
changes. A script is the last resort. Use the data files first (section 5.1 of the specification: definitions, then composition,
then scripts).

**The server runs the scripts of the Game package during the match** (API 0.2.19). The browser does not run them. A player sees what a
script does through the game: units, balances, message lines, objective lines and the result.

Files: `exports.scripts` lists files that end with `.rn`. A package has at most 16 script files and 256 KiB of script
source. Only a Game package has scripts. The manifest needs the capability `"scripts.server"` when it lists scripts, and lists scripts when it
asks for the capability. The browser downloads the files (they are in the archive hash) and does not run them.
The scripts are public. Do not put a secret in one. A compile error in a script stops the server before the match starts:
`turts_server` prints the file and the line, and exits with 1.

The language is Rune. All files of a package share one namespace: a `pub fn` of one file is a function of the others. Write two entry points:

    pub fn init(game)                       // runs once, in the first tick of the match. It returns the state.
    pub fn on_events(state, game, events)   // runs in each tick that has events. It returns the state.

The state is plain data: integers, floats, bools, strings, lists and objects (`#{ wave: 0 }`). It is at most 64 levels deep, 100,000 nodes, and
1 MiB. A value of another kind (the `game` value, `Some(1)`, a tuple, a character) in the state is an error. The engine keeps the state
between calls. Do not rely on the order of the keys of an object. Keep a count in a list or in a named field.

**When a call runs.** The match runs in ticks (20 in each second at the default rate). Tick 1 is the first tick.

1. `init(game)` runs in tick 1, before anything else of that tick. Its queries see the start of the match.
2. A tick ends, and the engine collects its events. In the next tick `on_events` gets them (the events of tick 4 reach the script in tick 5).
   The script does not run in a tick that has no event.
3. The operations of a call are applied in the same tick, before the orders of the players and of the computer. A refusal comes back as the
   event `operation_refused` in the next batch.
4. Queries read the state at the end of the tick before. A unit that a call spawns is not in the answer of a query of the same call.

When the match is over, the script does not run again.

```rune
pub fn init(game) {
    game.set_timer("wave", 20 * 60, true);
    #{ wave: 0 }
}

pub fn on_events(state, game, events) {
    for e in events {
        match e.kind {
            "timer" if e.id == "wave" => {
                state.wave += 1;
                game.spawn_unit("template:fighter", 1, [34.0, 16.0]);
                game.message([0, 1], `Wave ${state.wave} is coming`, 5);
            }
            "unit_destroyed" if e.killer_slot >= 0 && e.killer_slot != e.owner => {
                game.add_balance(e.killer_slot, "template:credits", 5);
            }
            _ => {}
        }
    }
    state
}
```

This is the core of `mods/template/scripts/main.rn`. `mods/outpost/scripts/main.rn` is a longer one: a hill to hold, an objective line,
a wave message and a bounty. The language has `let`, `if`, `match`, `for`, `while`, `loop`, functions, closures, template strings, `Option` (`Some`,
`None`), `Result` (`Ok`, `Err`), lists, objects, tuples, characters and iterators. `+=` and `-=` work on a field (`state.wave += 1`) but not on a list item: write `state.inside[i] = state.inside[i] + 1`. Write a macro with its full path: `std::panic!("text")`,
`std::fmt::format!("{}", x)`, `std::test::assert!(x)`. The language has no `HashMap` or `HashSet` (their order changes between runs), and no file,
clock, network, environment, process or print function. The packer refuses a script that names one of them.

**Events.** `events` is a list of objects. Each has `kind` and these fields. A missing id or slot is `-1` (for example `killer_slot` when no unit
killed the unit). The events of one tick happen at the same time: their order has no game meaning. Do not give a prize for "the first event in the list".
Ids of units, slots and nodes are integers. Content ids are texts (`"outpost:lancer"`).

| `kind` | Fields | When |
| --- | --- | --- |
| `match_started` | `tick` | Tick 1 (it reaches the script in tick 2). |
| `unit_spawned` | `unit`, `type`, `owner` | A unit appears: a map unit, a produced unit, a building site, `spawn_unit`. |
| `unit_destroyed` | `unit`, `type`, `owner`, `cause`, `killer_unit`, `killer_slot` | `cause` is `"killed"`, `"removed"` or `"cancelled_construction"`. `killer_slot` is the owner of the unit that killed it. |
| `production_completed` | `producer`, `recipe`, `output_unit`, `owner` | A produced unit is out. |
| `construction_completed` | `unit`, `type`, `owner` | A building site is finished. |
| `research_completed` | `research`, `owner` | A technology is finished. |
| `node_depleted` | `node`, `type` | A resource node has nothing left. |
| `outcome_changed` | `slot`, `outcome`, `reason` | `outcome` is `"victory"`, `"defeat"` or `"draw"`. `reason` is `"key_units_lost"`, `"opponents_defeated"`, `"surrendered"`, `"disconnected"`, `"script_fault"`, or the reason key that a script gave. |
| `timer` | `id` | A timer is due. |
| `area_entered`, `area_left` | `area`, `unit`, `type`, `owner` | A unit comes into an area, or leaves it (also when it dies). |
| `operation_refused` | `index`, `tick`, `reason` | An operation of an earlier call was refused. `index` counts the operations of that call from 0. |

One call gets at most 1,024 events. Events above that wait for the next tick, in order. Events are never dropped, except in one case: when more than
65,536 events wait, the call is a fault (see "Limits") and the waiting events are dropped.

**Queries** read the whole match (no fog). `over_budget` is one reason of an `Err`; the others name what was not found.
`tick`, `seconds` and `random` return a plain value. Every other query returns `Ok(value)` or `Err("reason")`. An `Err` is not an error of the script: handle it (`match`, `unwrap_or`, `unwrap` when you know that the answer exists). A call can make 64 queries, look at 4,096 units and get 1,024 rows.

| Query | Answer |
| --- | --- |
| `game.tick()`, `game.seconds()` | The tick and the time in seconds. A script can count ticks with a timer instead. |
| `game.random(n)` | A whole number from `0` to `n - 1`. It comes from the seed of the match. Use no other source. |
| `game.slots()` | A list with `#{ slot, team, outcome, controller, options }` for each slot. `outcome` is `"undecided"`, `"victory"`, `"defeat"` or `"draw"`. `controller` is `"human"`, `"computer"` or `"empty"`. `options` (API 0.2.27) is an object with the choice of each lobby option: `slot.options.faction` is `"machines"`. It is `#{}` when the package has no option. |
| `game.balance(slot, resource)` | What the slot can spend: the amount on hand minus the amount that waiting work holds. Errors: `unknown_slot`, `unknown_resource`. |
| `game.count_units(owner, type, area)` | A count. `-1`, `""` and `""` mean any. An area is a registered id or a shape (`#{ circle: [x, y, r] }`). |
| `game.units(filter, page)` | One page of at most 64 rows `#{ id, type, owner, position: [x, y], health }`, in order of unit id. A filter is `#{ owner: 1, type: "pack:unit", area: "hill" }`; each key is optional. `page` counts from 0. |
| `game.unit(id)` | One row, or `Err("unknown_unit")`. `health` is `-1` for a unit with no health. |
| `game.node(id)` | `#{ id, type, position, remaining }`, or `Err("unknown_node")`. |

A count or a page that looks at more units than the budget allows gives `Err("over_budget")`. A filter with an owner or a type looks only at
the units of that owner or type. An area id that no call registered gives `Err("unknown_area")`. A filter with an unknown key stops the call with an error.
Units include a building that is still a site.

**Operations** change the game. The script gets no answer: the engine checks each operation, applies it or refuses it, and a refusal comes back as the event
`operation_refused` in the next batch. A call can make 256 operations; the next ones are refused with the reason `over_cap`.

| Call | Meaning | Reasons of a refusal |
| --- | --- | --- |
| `spawn_unit(type, owner, [x, y])` | A unit appears at the point, or at the nearest free place within 8 m. It costs nothing. The engine accepts at most 16 spawns in one tick and at most 600 living units that the script spawned (see "Limits of a script over time"). | `unknown_type`, `bad_slot`, `bad_position`, `no_free_place`, `too_many_spawns_this_tick`, `too_many_script_units` |
| `remove_unit(unit)` | The unit leaves the match (`cause` `"removed"`). | `unknown_unit`, `spawned_this_tick` |
| `damage(unit, amount)`, `heal(unit, amount)` | Change health. Damage can destroy (`cause` `"killed"`, `killer_slot` `-1`). Heal stops at the maximum. | `unknown_unit`, `no_health`, `amount_out_of_range` |
| `add_balance(slot, resource, amount)` | Add to a balance. A negative amount takes away, never below 0 and never from what waiting work holds. | `unknown_resource`, `bad_slot`, `overflow` |
| `set_outcome(slot, "victory" or "defeat", key)` | Decide one slot. `key` is 1 to 24 characters of `a-z`, `0-9` and `_`. The result screen shows it. The match ends when every slot that is played has an outcome. | `not_scripted`, `outcome_final`, `match_over`, `not_participant`, `bad_reason_key` |
| `end_match(team)`, `end_match_reason(team, key)`, `end_match_draw()` | Victory for each slot of the team, Defeat for each other slot that is not decided. `end_match` gives the key `end_match`; `end_match_draw` gives a Draw with the key `draw`. When every slot of the team has an outcome already (for example the host forfeited its last slot in this tick), `end_match` changes nothing and is refused. | the same, `unknown_team`, and `outcome_final` when every slot of the team is decided |
| `order(units, order, target)` | The units get the order as if their owner sent it: the same checks, and the fog of the owner. A target is `-1` (none), a unit id, or `[x, y]`. An order that needs another kind of target (a building site, a node) is not possible from a script. A list of units of two owners makes one command for each owner. | `unknown_unit`, `unknown_order`, `target_invalid`, `not_owner`, and the other reasons of an order (the refusal comes back only when every unit was refused) |
| `message(slots, text, seconds)` | A line on the screen of those slots for that time (1 to 3600 seconds). `text` has 1 to 200 characters. A slot keeps its newest 8 messages. | `text_too_long`, `empty_text`, `amount_out_of_range`, `bad_slot` |
| `set_objective(slots, id, text, state)` | An objective line. `state` is `"active"`, `"done"` or `"failed"`. The same `id` replaces the line. A slot has at most 8 objectives. | `too_many_objectives`, `text_too_long`, `empty_text`, `bad_id` |
| `set_timer(id, ticks, repeat)`, `cancel_timer(id)` | A timer gives the event `timer` after `ticks` ticks (1 or more), once or every `ticks` ticks. The same `id` replaces the timer. At most 256 timers. | `too_many_timers`, `unknown_timer`, `amount_out_of_range`, `bad_id` |
| `register_area(id, #{ circle: [x, y, radius] })`, `register_area(id, #{ rect: [min_x, min_y, max_x, max_y] })`, `remove_area(id)` | The engine tests the areas in each tick and gives `area_entered` and `area_left`. Do not test each unit in the script. At most 64 areas. A new area with an old id starts with no unit inside. | `too_many_areas`, `unknown_area`, `bad_shape`, `bad_id` |
| `change_owner(units, slot)`, `damage_area(area, amount)`, `remove_units(filter)`, `order_units(filter, order, target)` | The same for the units of a list, an area or a filter. A form that matches more than 1,024 units changes nothing. | `too_many_units`, `unknown_area`, `unknown_type` |

A wrong argument (a number where the call needs text, an unknown key in a filter, a text longer than 1,024 bytes) stops the call with an error that names the call and the line.
The names of an order, a unit and a resource are content ids with the package name (`"template:order_move"`).

**How a script ends the match.** The match ends by its own rule, or by a script. In `match.ron`, `victory: Some(Scripted(defeat: [...]))` gives the script the power
to decide: with another rule, `set_outcome` and the end calls are refused with `not_scripted`. A `Scripted` rule with a list of
`KeyUnitsLost` groups also keeps the built-in defeat of `LastTeamStanding`: a team that loses a whole group is defeated, and the match ends when one team is left.
Use the list for rules such as "lose your Headquarters and you lose". With an empty list (`Scripted(defeat: [])`) only the script ends the match: write the end
calls, or the match runs for ever (a fault also ends it, see below). One exception holds under every victory rule: a forfeit. When a player surrenders, or the host
forfeits a player who did not come back, and only one team has slots that are not Defeated, each undecided slot of that team gets Victory with the reason
`OpponentsDefeated` and the match ends. A match with one team is not ended by this rule. The script still gets the event `outcome_changed` for each slot. A
script that sets a Defeat itself keeps the decision: the rule runs only after a Surrender or a Disconnected forfeit. A forfeit of the host comes first in a tick: before the script
runs and before its operations. The script gets the event `outcome_changed` for it in the next tick.

**Limits of one call.** A call has 4,000 instructions and 40 more for each event in the batch (44,960 for 1,024 events), 16 MiB of memory growth, 256
operations, and the query limits above. The template script used 19 instructions for each event in the measured batch (1,024 events, half of them kills). A text is at most 1,024 bytes.

**Limits of a script over time.** The limits of one call do not stop a script that makes the same operations in every tick. The engine
counts these limits in the simulation, and a refusal comes back as the event `operation_refused`: at most 16 accepted `spawn_unit` operations in one tick
(`too_many_spawns_this_tick`), and at most 600 living units that the script spawned in the match (`too_many_script_units`; a unit that dies or is removed
makes room). The host can lower both with `script_spawns_per_tick` and `script_units_max` in `server.ron`; a package cannot raise them. Plan for it: spawn a
wave in a few ticks, not in one tick. Each unit costs time in every tick after it appears, so a script that keeps 600 units alive on a small map makes the
ticks long (measured: p99 22 ms at 600 living script units on a 54 by 34 field, about 75 ms at 1,000; the tick budget is 50 ms); the limit is a ceiling, not a target. The check of the state (64 levels, 100,000 nodes, 1 MiB) counts the bytes of the keys too, and its time is in
proportion to the nodes and the bytes: a state that holds one list many times counts each time. A stop of the budget in a function that has no line of its own
(an empty `loop { }`, an endless recursion) names the file, the function and the line of its `fn`.

**Faults.** A call that passes a limit, stops with an error (a wrong type, an `unwrap` of an `Err`, a wrong argument), or returns a state that is not plain data is
a fault. The operations of the call are dropped and the state stays as it was before the call. The server writes the fault to its log and to the `--stats` file
(`script.errors`: the tick, the kind, the file, the line and the text). The text is cut to 2 KiB, and a path in a state error to 1 KiB: the start and the end stay, and
a marker says how many bytes went. The third fault switches the script off for the match: each slot gets the message
"The game rules stopped: script error". When the rule is `Scripted` with no built-in defeat, the match ends as a Draw for each slot that is not decided (reason `ScriptFault`);
with another rule the match goes on by that rule. A match never runs with no way to end. A script that faults at the start of a call of `init` is called again in the next tick; three faults of `init` also switch it off.

**The seed.** `game.random` takes its numbers from the seed of the match (a package with terrain also takes its private terrain seed from it, unless `terrain_seed_file` is written). `server.ron` can set `match_seed: Some(42)`; without it the server draws a seed and writes it to
the `--stats` file as `match_seed`. The same package, the same seed and the same orders give the same match, paced or with `--max-speed`. The script has no other source of change: no clock, no file, no order of keys.
`--script-log PATH` writes one line for each call of the script with the identity `Script` and the operations of the call, so that a test can replay a scripted match.

**Messages and objectives on the screen.** The engine shows no text from a script by itself. Put two list widgets in the HUD (`interface/hud.ron`): `List(source: Messages, ...)`
shows the message lines of the own slot, the newest first, and `List(source: Objectives, ...)` shows the objective lines, in the order of their first `set_objective`. Each row has
`Item(Name)`, `Item(Title)` and `Item(Body)` (all three hold the text) and, for an objective, `Item(State)` (`Active`, `Done` or `Failed`). A slot sees only its own lines.
A line is shown as text and nothing else.

```ron
(id: "script_messages", at: Some((anchor: TopRight, offset: (-16.0, 46.0), pivot: None)), size: (w: Px(420.0), h: Px(66.0)),
    widget: List(source: Messages, direction: Vertical, gap: 2, max_items: 3, item: (id: "script_message_line", size: (w: Fill, h: Px(20.0)),
        widget: Text(text: Item(Body), font: None, size: 14, colour: "#ffffff", align: Right, wrap: false)))),
```

The result screen shows the reason of a script result: `Bind(OutcomeReason)` reads the key with a capital and spaces (`hill_held` reads `Hill held`), and `ScriptFault`
reads `Script error`. `Predicate OutcomeScriptKeyIs("hill_held")` is true for the own slot when a script ended the match with that key, and `OutcomeReasonIs(ScriptFault)` after three faults. Use them
to write a text for each way to win. Place your widgets where they do not cover the ground that a player clicks: the top edge is a good place.

**Packer errors.** `turts-pack` compiles the files and runs nothing. It exits with 2 and writes no archive.

    template/scripts/main.rn: exports.scripts: syntax error: Expected expression but got `;` at line 13
    template/scripts/main.rn: exports.scripts: syntax error: Missing item wave_timer_helper at line 13
    template/manifest.ron: exports.scripts: the script has no `pub fn init(game)`
    template/manifest.ron: exports.scripts: script files need the capability `scripts.server`; add it to `capabilities`
    template/manifest.ron: capabilities: capability `scripts.server` is requested but `exports.scripts` lists no file
    template/manifest.ron: exports.scripts: script path `scripts/main.txt` must be relative, stay inside the archive, and end with .rn
    template/manifest.ron: engine_api: `exports.scripts` needs engine api 0.2.19; `^0.2.18` admits 0.2.18
    template/manifest.ron: engine_api: `title` needs engine api 0.2.22; `^0.2.21` admits 0.2.21
    template/manifest.ron: title: must have some text, at most 60 characters and no control character, found 3 characters

The packer cannot find a misspelled method of `game` (`game.spwan_unit`): that call fails when the script runs, with the list of the methods. The server tells you the same
error (file, line, tick) in its log and in the stats file, and counts it as a fault.

---

# Troubleshooting

## Common mistakes

Each message is the real output of `turts-pack` on the template with one change. Exit code 2 for each message, except the rows
that say Exit 0. A warning does not stop the pack and the archive is written, so read the lines on stderr.

| Mistake | What the packer prints |
| --- | --- |
| A wrong id in a reference | `` template/units/hq.ron: producer.recipes[0]: unknown reference `template:train_wrker` (allowed: template:train_fighter, template:train_worker) `` |
| A file that is listed but missing | `` template/manifest.ron: exports.units: exported file `units/hqq.ron` is not in the archive `` |
| An export key that is missing | `` manifest.ron: missing field `nodes` at line 20 column 5 `` |
| A resource file that you wrote but did not list in `exports.resources` | `` outpost/units/hq.ron: drop_off.rules[1].item: unknown reference `outpost:crystal` (allowed: outpost:credits, outpost:ore) `` |
| An unknown field | `` template/units/fighter.ron: unknown field `helth` at line 5 column 5; did you mean `health`? (allowed: ...) `` |
| An `engine_api` range that is too old | `` template/manifest.ron: engine_api: `exports.scripts` needs engine api 0.2.19; `^0.2.3` admits 0.2.18 `` |
| A script with a syntax error | `` template/scripts/main.rn: exports.scripts: syntax error: Expected expression but got `;` at line 13 `` |
| A script without `pub fn init(game)` | `` template/manifest.ron: exports.scripts: the script has no `pub fn init(game)` `` |
| An `engine_api` range that does not accept this engine | `` template/manifest.ron: engine_api: engine api `^0.9.0` does not accept engine `0.2.20` `` |
| A unit file that you wrote but did not list in `exports.units` | Exit 0 and a warning: `` template: units/spare.ron is not listed in exports and is not part of the game ``. The unit is not in the game. |
| A missing HUD button for an order, or a missing `BuildMenu` list | Exit 0 and a warning: `` template/interface/hud.ron: root: unit `template:hq` has production recipes, but no HUD widget can show them (no List or Grid with the BuildMenu source) `` |
| A bad HUD colour | `` template/interface/hud.ron: root[0].widget.colour: `#10251` is not a colour; write # and 6 hex digits (#RRGGBB), or 8 with alpha (#RRGGBBAA) `` |
| A `Format` text with a wrong placeholder number | `` template/interface/hud.ron: root[1].widget.text: placeholder {1} has no value: the Format has 1 value, {0} (numbers start at 0) `` |
| A wrong controller name in a bot | `` template/bots/opponent.ron: controllers[3].factory: unknown controller factory `engine:squad`; did you mean `engine:squads`? (allowed: engine:economy, engine:opening, engine:production, engine:squads) `` |

The `engine_api` message names the first API that has the feature you wrote. Use `"^0.2.15"` or later for a package with a bot, `"^0.2.19"` or later for a package with a script, and `"^0.2.20"` for `gather_per_second_milli` or a unit with a producer and a weapon.
Use `"^0.2.26"` for flight (`movement.layer`, `weapon.targets.layers`), status effects (`weapon.on_hit`), take control (`weapon.convert`) and fields (`field`).
The newest API is `ENGINE_API_VERSION`.

## Checks the packer does not make

Run the game after each change that touches this list.

- A file in the package folder that is not a `.ron` file and that nothing uses (an image that no asset names). Only a `.ron` file that `manifest.ron` does not list gets a warning.
- A HUD with no result box, a widget that is hidden for ever (`visible` never holds), a colour in `slot_colours`, `light` or `world` that the client cannot read, and a second interface file (the client reads only the first one).
- The HUD warnings are off for a library, for a game with dependencies, and for an order that a smart or rally rule serves, an order that a `CommandCard`, `TerrainTools` or `UtilityRoutes` list shows, or an order of the kinds `Produce`, `Construct`, `CancelProduction`, `CancelConstruction`, `UtilityRoute`, `Surrender`.
- `List(max_items: 0 ...)`, and a `BuildMenu` list that is shorter than the number of recipes of a producer.
- The `config` of a bot controller. The host checks it when it starts (the packer checks only the factory name).
- The balance of the game: cost, speed, damage. Run a bot-against-bot match (section 9, "Run many matches fast") and read the stats file or the tick log.
