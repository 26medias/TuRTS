---
type: decision
date: 2026-11-29
tags: [turts, release-1, orchestrator, script-runtime, bots, host]
---

# Orchestrator decisions during the night (2026-11-28 to 2026-11-29)

Status for each item below: **orchestrator decision, CEO may reverse.** The CEO was asleep. The orchestrator made these
choices alone, inside the finish line of [[Decisions/2026-11-28 Finish line - one browser game, moddable, Steam later]].
Each item has one line of why and the place in the code or the design. The places were checked on the branch
`release/v1` plus the docs lane (2026-11-29).

## 1. A script order obeys the fog of its owner

- Why: a script order means "as if the owner sent it", so one rule holds for every order. A script that sees the whole match
  does not give sight to a player. A later version can add an explicit "ignore fog" flag.
- Where: design `docs/superpowers/specs/2026-11-29-script-runtime-design.md` section 14.5 ("Fog decision (orchestrator)").
  Code: `GameOp::Order` runs the normal order path (`crates/turts_sim/src/gameops/apply.rs:529`, `run_order`). The test
  `a18_a_script_order_on_a_target_hidden_from_the_owner_is_refused_with_the_fog_reason`
  (`crates/turts_sim/src/gameops/tests.rs:1117`) is red when a script order ignores the fog.
- Reverse by: a flag on the `order` operation that skips the fog check (design change, API bump).

## 2. The scripted victory rule is `Scripted(defeat: [...])`

- Why: the script decides who wins. The optional list keeps the built-in defeat ("lose a key unit") so that a package does not
  rewrite it in script. An empty list means that only the script (or a fault) ends the match. `LastTeamStanding` does not change.
- Where: design 14.5 and 14.11. Code: `VictoryRule::Scripted` in `crates/turts_mod_api/src/schema.rs:1198`; the loader in
  `crates/turts_pack/src/lib.rs:84` to `116` (`install_scripted_rule`). Example: `mods/outpost/match.ron`.
- Reverse by: a separate script-only rule in `match.ron` (schema change).

## 3. The `reveal` operation is cut from script version 1

- Why: no engine function exists to give sight for a time, and the sight audit recomputes visibility (design 14.5). The other
  operations are enough for the proof game.
- Where: design 14.5 ("Cut from version 1"). Code: `crates/turts_script/src` has no `reveal`; the guide lists the operations of
  version 1.
- Reverse by: build a sight source with an expiry in `turts_sim` first, then add the operation.

## 4. Bots learn the start locations from the map, not from full sight

- Why: the standard computer players of StarCraft and Age of Empires 2 do it: the map lists the start locations, a fact that
  every person also knows, and the computer walks to them. This replaced a workaround in Holdfast: the computer had its own castle type
  (`holdfast:keep`, sight 100).
- Where: commit `e3728f06`. Schema: `VisibilityDef.start_locations` (`crates/turts_mod_api/src/visibility.rs:37`) and
  `BotSquadRule.search_starts` (`crates/turts_mod_api/src/bots.rs:178`, default off). Controller:
  `crates/turts_bot/src/controllers/squads.rs:93`. Data: `mods/holdfast/maps/field.ron` and `bots/opponent.ron`. API 0.2.18.
- Reverse by: remove `search_starts` from the profile; a computer on a map with fog then does not find a player who sits still.

## 5. The disconnect grace is 45 seconds

- Why: a page reload takes about 2.5 seconds (`docs/reports/2026-11-14-fast-rejoin.md`), and a short loss of the network needs
  more. After the grace time, a human in a match of two or more humans is Defeated with the reason `Disconnected`.
- Where: `crates/turts_server/src/config.rs:162` (`DEFAULT_DISCONNECT_GRACE_SECS`); commit `c21ee6b9`; the field
  `disconnect_grace_secs` of `server.ron`; the host option `--disconnect-grace-secs`.
- Reverse by: change the default, or set the field in `server.ron`. No code change is needed to try another value.

## 6. The armed-producer rule: a unit can have a producer and a weapon

- Why: the rule "at most one work capability" was a prototype bound of the M3 test matrix, not a limit of the mechanism. The
  weapon and the producer keep separate state. A castle that shoots and trains is a normal RTS building.
- Where: commit `4b05be70` (API 0.2.20). Code: `crates/turts_mod_runtime/src/content_m3_validation.rs:414`; version row
  `weapon beside producer` (`crates/turts_mod_runtime/src/version_table.rs:261`). Guide: "A building that shoots and trains".
  A weapon beside any other work capability is still refused. Holdfast does not use it yet (`mods/holdfast/units/base.ron`
  has no weapon).
- Reverse by: restore the refusal. A package that already uses the pair would then fail to load.

## 7. Start orders are not used in Holdfast

- Why (as the orchestrator gave it): a symmetric bot match then has no result. Holdfast keeps its villagers idle at the start.
- Where: the feature is built and left to every mod (`start_order` on a placement, `spawn_order` on a unit type; commit
  `44a31366`; `crates/turts_sim/src/orders/start.rs`; guide "Units that start with an order"). `mods/holdfast` writes neither field.
- **Not reproduced in the docs lane:** in a scratch copy of Holdfast with `spawn_order: NearestNode` on the villager, a
  Holdfast-bot-against-Holdfast-bot match with `--max-speed` still ended with a result (tick 25,277, slot 1 won). The same match
  with no start order ended at tick 16,096 (slot 1 won). The reason in this item is therefore not shown for `spawn_order`; a
  `start_order` on map placements was not tried. The orchestrator should confirm or correct the reason.
- Reverse by: add `spawn_order` or `start_order` to the Holdfast data and run the bot-against-bot probe.
