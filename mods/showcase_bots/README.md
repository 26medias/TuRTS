# Bot showcase

A test package with plain shapes and no art. It shows what a package can ask of the stock computer controllers
(`engine:opening`, `engine:economy`, `engine:production`, `engine:squads`). Copy `bots/opponent.ron` as a start.
See "The computer opponent" in `docs/modding/guide.md`.

The map `arena` is 96 by 64 with fog of war. Slot 0 is a person (or an idle side); slot 1 is the computer (`bots/opponent.ron`).
`bots/idle.ron` is a side that does nothing (`--bot 0,showcase_bots:idle,1`).

## Research (API 0.2.29)

Look at: `bots/opponent.ron`, recipe `sharper` (`kind: Research`) and the opening goal `upgrade`
(`Research(recipe: "sharper")`). The computer builds a Laboratory, then researches `technologies/sharper.ron` when it
can pay. It asks once: when the slot has the technology the goal stays quiet.

## Where the computer builds (API 0.2.29)

Look at: `bots/opponent.ron`, the `placement` of the recipes `pylon`, `barracks`, `tower` and `outpost`, and the `when` of the goals `towers` and `expand`.
- The Barracks stands inside the reach of a Pylon (`around: Role(role: "pylons", reach: 8.0)`) and away from ore (`avoid_nodes`).
- The Towers stand on the side of the enemy start (`toward: Enemy`) and at least 5 units apart (`keep_apart`).
- The Outpost (a second base) stands at the crystal field that no base covers (`around: Field(...)`). The goal waits until the
  computer has 6 workers and 100 metal (`when: [RoleAtLeast(...), StockAtLeast(...)]`).
The Command post has `concurrent_sites: 4`, as many as `open_sites_per_slot` in `match.ron`. Run `cargo test -p turts_server the_computer_builds_where`.

## Workers between resources and supply (API 0.2.29)

Look at: the goals `harvest_crystal` (`workers: Some(3)`, `when` an outpost stands), `harvest_ore` (no target) and `food`
(`EnsureSupply` with `include_pending: true`) in `bots/opponent.ron`.
- Once the Outpost stands the computer keeps three workers on crystal and the rest on ore. Run `cargo test -p turts_server the_computer_splits`.
- Each Rifleman uses 2 food. The goal `food` orders a Pylon before the units in production use up the headroom
  (`cargo test -p turts_server the_computer_builds_supply` compares it with the same profile with `include_pending: false`).

## Counters (API 0.2.29)

Six Riders of slot 0 stand in the sight of the computer from the first tick. Look at: the `counters` list and the production target `lancers`
in `bots/opponent.ron`. The computer raises the Lancer target by one for each Rider that it sees (5 at the most). Lance damage is 3 times
against the `mounted` armour class (`combat.ron`). `cargo test -p turts_server the_computer_trains_the_counter` compares it with a
profile without the rule.

## Retreat and patience (API 0.2.29)

`bots/cautious.ron` is the same computer with `min_units: 6`, `patience_secs: 150` and a `retreat` rule. It attacks with 6 units, meets the 6 Riders
(it needs 150 percent of their health), turns back to its anchor, waits 20 seconds, and attacks again when it is stronger.
`cargo test -p turts_server a_squad_that_is_too_weak` shows it. `cargo test -p turts_server a_squad_that_waits` shows the stall breaker: a
rule that wants 60 units never attacks; the same rule with `patience_secs: 60` does.
Start it with `--bot 0,showcase_bots:idle,1 --bot 1,showcase_bots:cautious,2`.

## Not done (engine gap, with the reason)

The computer does not dig, level, or lay belts (terrain work and logistics). The host already carries `BotTarget::TerrainWork` through the verifier,
but no stock controller proposes it, and "dig a passage when the path to the enemy start is blocked" needs a fact that a bot cannot read: a
reachability query (is B reachable from A for a movement class, over the terrain that the slot knows). Only the engine may answer that, because pathfinding and
movement classes are engine rules; a library that computed it from elevations would copy engine rules. See "Terrain work and logistics" in `docs/modding/guide.md`.
