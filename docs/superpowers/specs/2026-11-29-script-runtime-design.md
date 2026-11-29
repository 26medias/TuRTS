# Mod script runtime: design

Date: 2026-11-29. Status: revision 3, gate 1 passed with one recheck of the repairs (section 14 is binding and overrides the text above it where they differ). Track: Foundation (mod API contract, server authority).
Source of the goal: CEO, 2026-11-28 and 2026-11-29 ("a moddable play so new games can be created"; "complete the
game engine"). Spec sections: 5.1 layer 3, 5.2, 5.4, D15, D34. Language: Rune 0.14.2, selected by measurement
(`docs/reports/2026-11-16-scripting-selection.md`). Facts about the engine in this document were traced on
`release/v1` at 672d8bdd; each has a path. A line marked NOT TRACED must be traced by the builder before use.

## 1. Problem

A game package is data only. A modder cannot express a rule that needs logic: a timer, a score or a resource
threshold that wins the match, a capture area, a scripted wave of units, a bounty for a kill, an objective text
that changes (`docs/modding/guide.md` near line 731; `MatchDef` has one rule, `LastTeamStanding`,
`crates/turts_mod_api/src/schema.rs:1151-1188`). Section 5.1 names scripts as the third extension layer. It is
not built.

Industry practice: Warcraft 3 (JASS triggers), StarCraft 2 (Galaxy triggers) and Age of Empires 2 (scenario
triggers) give map makers the same model: **events** call script code, script code reads the game through
**queries**, and changes it only through a fixed set of **actions**. The engine does the heavy work. This design
is that model.

## 2. Decisions

- **S1. Scripts run on the authoritative server only.** No client compiles or runs Rune. The browser download
  does not grow (the MS budget row B4 does not apply to release 1). Solo play in a browser with no server is out
  of scope (D41 is open).
- **S2. One script instance for each match.** A Game package exports script files; the server compiles them into
  one Rune unit and keeps one `Vm` and one script state value for the match.
- **S3. Events in, operations out.** The engine calls the script with a batch of events. The script reads the
  game with bounded queries and returns a list of **game operations**. The engine validates each operation in
  Rust and applies it. A script never holds a reference to the world (5.2).
- **S4. The script is the game, not a player.** Its queries see the whole match (no fog). Its operations carry
  the identity `Script` in the audit log and the replay, not a slot.
- **S5. Bounded and fail-safe.** Each call has an instruction budget, a memory budget and an operation cap. A
  fault never stops the server and never corrupts the simulation.
- **S6. Deterministic on one build.** The same package, seed and commands give the same match (invariant 15,
  spec 14 M11 row). A script has no clock, no file, no network, and no random source but the host's.
- **S7. Scripts are public.** A script file is part of the package archive that clients download and hash
  (`crates/turts_mod_runtime/src/pack.rs:17`, `archive.rs:73`). A script must not hold a secret. This keeps one
  lockfile and one hash for a match (D35).

## 3. Package form

- `manifest.ron`: `exports.scripts: ["scripts/main.rn", ...]` and `capabilities: ["scripts.server"]`.
  The export path check accepts the suffix `.rn` for this list only (`manifest.rs:88-115` demands `.ron` today).
  `KNOWN_CAPABILITIES` gets `scripts.server` (`crates/turts_mod_api/src/lib.rs:92`). A package with scripts and
  without the capability is refused, and the reverse.
- Version table: a row `scripts` with `since_api` = the next engine API version (`version_table.rs`).
- `match.ron`: a new victory rule `Scripted` (the script decides outcomes with the operation `set_outcome`).
  It can stand alone or with `LastTeamStanding`; with both, the first rule that decides a slot wins.
- Limits: at most 16 script files and 256 KiB of script source in a package.
- The client ignores the `scripts` export. It still verifies the archive hash.

## 4. Crates and boundaries

- New crate `crates/turts_script`: Rune, `turts_mod_api`, no `bevy*`, no `turts_sim`. It owns: compile with
  diagnostics, the installed Rune modules (the MS core set, `experiments/ms-scripting/ms_core/src/cand/rune.rs:51-71`),
  the budgets, the event and operation value types as plain data, and the call wrapper. It is tested without a server.
- `turts_sim` gets the **game operation** types and their validation and application (section 7), and the new
  events (section 5). It does not know Rune. This keeps the simulation headless and script-free
  (`scripts/boundary.sh`).
- `turts_server` holds the script host: it turns `CommittedTick` into the event batch, serves queries, and
  queues operations.
- `turts-pack` (the binary, native only) compiles the scripts and reports each error as `ModError` with file and
  line. The `turts_pack` library is in the wasm32 check; Rune enters only behind `cfg(not(target_family = "wasm"))`.
- New forbidden edges in `scripts/boundary.sh`: `turts_client`, `turts_client_web`, `turts_interaction`,
  `turts_net_protocol` and `turts_sim` must not depend on `turts_script`. The wasm32 check excludes
  `turts_script`. A fixture proves the check can go red.
- License gate: `cargo tree -p turts_script` has no MPL crate (CEO, 2026-11-16: no `smartstring`).

## 5. Events (version 1)

One call for each tick that has events: `on_events(state, game, events)`. Events are plain records.

| Event | Fields | Source today |
| --- | --- | --- |
| `match_started` | tick | new (the tick after the start policy admits the match) |
| `unit_spawned` | unit, type, owner | `CommittedTick.spawned` (`turts_sim/src/events.rs:239-278`) |
| `unit_destroyed` | unit, type, owner, cause, killer_unit, killer_slot | `Destroyed{cause}`; killer_slot is new (resolved in Rust) |
| `production_completed` | producer, recipe, output_unit, owner | `Production Completed` |
| `construction_completed` | unit, type, owner | `sites_completed` |
| `research_completed` | research, owner | `ResearchCompleted` |
| `node_depleted` | node, type | new (state exists, `views_m3.rs:444`) |
| `outcome_changed` | slot, outcome, reason | `match_outcomes` |
| `timer` | id | new (section 6) |
| `area_entered`, `area_left` | area, unit, type, owner | new (section 6); the engine tests areas in Rust |
| `operation_refused` | index, tick, reason | section 7 |

The script step runs in `FixedPreUpdate` after `Construction` and before the bots (`plugin.rs:49-70`,
`bots/mod.rs:265`). It reads the committed events of the tick before. Its operations apply in the same tick, in a
new set `SimSet::GameOps` before `SimSet::Commands`. Event order inside a batch is the commit order; unit ids
never break a tie that a player can see.

At most 1,024 events go to one call. More events wait for the next tick, in order. Events are never dropped
silently: if the queue passes 65,536, the script faults (section 8).

## 6. Queries, timers and areas

Queries are host functions, answered from the tick's state with the whole-match view. They reuse the bounded,
paged projection of the bot interface with an all-visible permission basis (`crates/turts_bot/src/query.rs:113`,
`crates/turts_server/src/bots/permissions.rs:16-92`). NOT TRACED: that the projection accepts no slot; the
builder adds a game view if it does not.

Version 1: `tick()`, `seconds()`, `slots()` (slot, team, outcome, human or computer), `balance(slot, resource)`,
`count_units(owner, type)`, `units(filter, page)` (owner, type, area; at most 64 rows a page), `unit(id)`
(type, owner, position, health), `node(id)`, `random(n)`.

Each call has a query budget: 64 queries, 4,096 candidates examined, 1,024 rows (the bot defaults,
`config.rs:152`). Over the budget, the query returns an error value; it is not a fault.

- **Timers:** operations `set_timer(id, ticks, repeat)` and `cancel_timer(id)`. The engine counts ticks. At most
  256 timers.
- **Areas:** `register_area(id, shape)` (circle or rectangle). The engine tests unit positions in Rust each
  tick and sends `area_entered` and `area_left`. At most 64 areas. This is the 5.1 rule: no script call for each
  unit for each tick.
- **Random:** `random(n)` comes from a generator seeded by the match seed (a new `server.ron` value, random by
  default, written to the stats file). The simulation has no gameplay random source today
  (`turts_sim`: tests only).

## 7. Game operations (version 1)

An operation is plain data. The engine validates it against the catalog and the state, applies it or refuses it
with a reason, and writes it to the audit log with the identity `Script` (`turts_audit/src/format.rs:9` gets a
third identity).

| Operation | Effect | Refused when |
| --- | --- | --- |
| `spawn_unit(type, owner, pos)` | A unit appears as if produced, with no cost | unknown type, bad slot, no free place within 8 m |
| `remove_unit(unit)` | The unit leaves the match with cause Removed | unknown unit |
| `damage(unit, amount)`, `heal(unit, amount)` | Health changes; damage can destroy, with cause Killed and no killer | unknown unit, amount out of range |
| `add_balance(slot, resource, amount)` | The slot balance changes; never below zero | unknown resource, overflow |
| `set_outcome(slot, outcome, reason)` | The slot is Victory or Defeat with a reason key | match over, outcome already final |
| `order(units, order, target)` | The units get the order through the normal order validation, as if their owner sent it | each unit: the normal per-unit refusal reasons (D65) |
| `message(slots, text, seconds)` | A text line on the screen of those slots | text over 200 characters |
| `set_objective(slots, id, text, state)` | An objective line (active, done, failed) in the objectives list | more than 8 objectives a slot |
| `reveal(slot, area, seconds)` | The slot sees the area for that time | area off the map |
| `set_timer`, `cancel_timer`, `register_area`, `remove_area` | section 6 | over the limits |

At most 256 operations from one call. A refused operation produces the event `operation_refused` in the next
batch. An operation never bypasses a simulation invariant: the ledger, the unit registry and the outcome
resource are changed by Rust functions in `turts_sim` that keep their checks (`ledger.rs:37`,
`transaction_m3.rs:507`, `outcome.rs:97` are `pub(crate)` today and stay so; the operations call them from
inside the crate).

`message` and `set_objective` need replicated per-slot state and two HUD sources (`Messages`, `Objectives`).
This is an additive wire change with a protocol version bump (`turts_net_protocol`). Texts are data, shown as
text only, and a slot receives only its own.

## 8. Budgets and faults

| Budget (for each call) | Default | Changed by |
| --- | --- | --- |
| Rune instructions | 4,000 + 40 for each event in the batch | `server.ron` cap; a package can ask for less |
| Memory growth | 16 MiB | the same |
| Operations | 256 | fixed in version 1 |
| Queries / candidates / rows | 64 / 4,096 / 1,024 | fixed in version 1 |
| Script state size after a call | 1 MiB | fixed in version 1 |

Measured cost at 1,000 units and 16 events: 13.6 µs p99 native (MS row B1). The tick budget is 50 ms at 20 Hz.

The Rune limits are thread-local (`rune-0.14.2 runtime/budget/std.rs:3`). The script runs on the server's main
thread only, in an exclusive system; the `Vm` is a `NonSend` resource. NOT TRACED: a `NonSend` `Vm` compiled in
this server; the builder proves it first (probe P1).

A **fault** is: a compile error at boot, a budget or memory stop, a runtime error, or a state value that is not
plain data. Rule:

- At boot: the server refuses to start the match and prints the error with file and line. (`turts-pack` finds
  compile errors first.)
- In a match: the operations of the failed call are dropped. The error goes to the server log and the stats file
  with file, line and tick. After 3 faults the script is disabled for the match, every slot gets the message
  "The game rules stopped: script error", and, when the victory rule is `Scripted` alone, the match ends as a
  Draw for every undecided slot. A match never continues with no way to end.

## 9. Determinism, replay, state

- Inputs of a call: the event batch, query answers (a pure function of the committed state), and `random`.
  No other input exists. Rune map iteration order differs between native and wasm (MS report, "Not checked");
  scripts run native only (S1), so one order holds.
- The replay log records applied operations with the identity `Script`. `RecordedCommands` replays them with no
  script; `RegenerateAndCompare` runs the script again and compares (`bots/mod.rs:34`).
- Script state is one value returned by `init()` and passed to each call. It must be plain data (integers,
  floats, booleans, strings, vectors, objects). The host checks this after `init` and, in test builds, after each
  call. A save does not exist in the engine today; plain state makes one possible later.

## 10. The script, as a modder writes it

```rune
pub fn init(game) {
    game.set_timer("wave", 20 * 120, true);          // every 2 minutes
    game.register_area("hill", #{ circle: [64.0, 48.0, 6.0] });
    #{ wave: 0, hold: #{} }
}

pub fn on_events(state, game, events) {
    for e in events {
        match e.kind {
            "timer" if e.id == "wave" => {
                state.wave += 1;
                for i in 0..state.wave { game.spawn_unit("outpost:raider", 1, [120.0, 48.0]); }
                game.message([0], `Wave ${state.wave} is coming`, 5);
            }
            "unit_destroyed" if e.killer_slot >= 0 => game.add_balance(e.killer_slot, "outpost:credits", 5),
            _ => {}
        }
    }
    state
}
```

The exact Rune surface (records as objects, string kinds or an enum) is the builder's choice inside the MS core
module set; the guide documents the result with tested examples.

## 11. Acceptance (each test names the defect that makes it red)

| Id | Test | Red when |
| --- | --- | --- |
| A1 | A package with a script and the capability packs; `turts-pack` reports a syntax error with file and line | the compile check is missing or has no line |
| A2 | Boundary: client crates and `turts_sim` do not reach `turts_script`; the wasm32 check passes; the fixture is red | Rune enters a client |
| A3 | Each event of section 5 reaches a script in a server-path test, with the right fields; `killer_slot` is the owner of the weapon unit | an event is missing or carries the wrong owner |
| A4 | Each operation of section 7: one accepted case and one refused case with its reason, through the real systems | an operation skips validation or has no refusal |
| A5 | `add_balance` and `spawn_unit` keep the economy audit equal (`turts_audit`) | an operation bypasses the ledger |
| A6 | An endless loop stops inside the instruction budget; a memory bomb stops inside the memory budget; the tick time of that tick stays under 50 ms; the simulation state is the same as with no script call | a budget is not enforced |
| A7 | Three faults disable the script, send the message, and end a `Scripted` match as a Draw | a faulted match cannot end |
| A8 | The same seed gives the same end tick and outcomes two times, paced and `--max-speed`; another seed changes a script that uses `random` | a hidden input exists |
| A9 | `RegenerateAndCompare` is equal for a scripted match; a changed script makes it differ | operations are not in the log |
| A10 | A script cannot read a file, the clock, the network or the environment (probes) | the sandbox has a hole |
| A11 | Cost: `on_events` at 1,000 units with 16 events and with 1,024 events (events as objects, with queries and validation), recorded in `docs/measurements/`; p99 of the 1,024-event call under 10 ms native | the number is missing or over the limit |
| A12 | Browser: a match of a scripted package shows a script message and an objective, and ends by `set_outcome`; a person sees the result screen | the wire or HUD part is missing |
| A13 | The modder proof: `mods/outpost` gets a scripted rule (hold the hill for 60 s to win, and a wave timer) written from the guide only, by the modder seat | the guide or the API has a gap |

## 12. Build order

1. Probes: P1 (`NonSend` `Vm` in the server app), P2 (the bot projection with a game view), P3 (`.rn` exports
   through pack, lockfile and client acquire). Each probe answers a NOT TRACED line; the design is amended if one fails.
2. `turts_script` alone: compile, budgets, value conversion, sandbox probes (A1, A6 in part, A10).
3. `turts_sim`: game operations and the new events, with no script (A4, A5 by direct calls).
4. Server host: event batch, queries, timers, areas, operations, faults, replay identity (A3, A6 to A9).
5. Wire and HUD: messages and objectives (A12).
6. Guide, template script, the Outpost proof (A13), measurements (A11).

## 13. Out of scope

Client-side or UI scripts; scripts in libraries shared by several packages; a script for each unit; hot reload;
saves; solo play with no server; a debugger. Each is possible later on this base.

## 14. Gate 1 amendments (binding)

Gate 1 ran on 2026-11-29 with two lenses that ran probes: engine (`mod-runtime-engineer`) and simulation
(`simulation-core-engineer`). Both gave PASS_WITH_FINDINGS. The CEO was away; the orchestrator decided the open
questions and records them here. Probes that passed: a `NonSend` Rune `Vm` runs in an exclusive
`FixedPreUpdate` system of a Bevy 0.20 app, and the budget and the memory limit stop a runaway call (P1); Rune
behind `cfg(not(target_family = "wasm"))` keeps the wasm32 check of `turts_pack` green, and the Rune tree has
no MPL crate (P4); `.rn` files are packed and hashed (P3); an operation applied after `Construction` at tick t
is in `CommittedTick` t and reaches the script at t+1, so a script cannot feed back on itself inside a tick (Q2);
Rune object order is equal across processes (Q3).

### 14.1 Corrected facts

- The files `events.rs`, `views_m3.rs`, `ledger.rs` and `transaction_m3.rs` are under
  `crates/turts_sim/src/economy/`. The permission file is `crates/turts_server/src/permissions.rs`.
- The bot default is 32 queries (`crates/turts_server/src/config.rs:155`). The script budget of 64 queries stays,
  as its own number.
- `views_m3.rs:444` is an extractor status. Node depletion has no state flag: `node_depleted` is a new event from
  the change of `NodeView.remaining` to zero.
- The 13.6 µs figure is from a mock world with flat integer events. Measured for object events: 6 to 8 µs for 16
  events, and 2.0 ms p50, 4.0 ms p99 for 4,096 events, plus the time to build them.
- An old engine or client refuses a package with `exports.scripts` or the capability (unknown field, unknown
  capability). "The client ignores the scripts export" is true for a client of the new API version only.

### 14.2 Calls, budgets, state

- One signature: `init(game) -> state` and `on_events(state, game, events) -> state`.
- Batch cap 1,024 events. Instruction budget 4,000 + 40 for each event (44,960 at the cap). Measured costs: 12 to
  22 instructions for each event of the example.
- Operations past 256 in one call are refused with `operation_refused` (reason `over_cap`). This is not a fault.
- A missing value in an event is `-1` for ids and slots (for example `killer_slot` when no unit killed it). No
  unit value `()` crosses the boundary.
- **Fault rollback:** the host copies the state before each call. On a fault it drops the operations AND restores
  the copy.
- **State check after every call:** plain data only, depth at most 64, at most 100,000 nodes, at most 1 MiB. A
  state that fails is a fault. Measured walk cost: about 0.5 ms for 56,000 nodes.
- `rune::alloc::limit` does not count host allocations. Every host function has its own bound (page sizes, caps).

### 14.3 Events

- Events of one tick are simultaneous. The batch order is fixed and has no game meaning: by category in the
  order of the table in section 5, then by ascending unit id. A script must not give a prize for "first in the
  batch". The guide says so.
- New data that the simulation must capture before a unit is removed: type, owner, `killer_unit` and
  `killer_slot` for `unit_destroyed`; the recipe for `production_completed`; type and owner for
  `construction_completed`.

### 14.4 Queries

The bot projection is not reused: it needs a slot, hides the balances of other slots, and has no counts
(`crates/turts_server/src/bots/projection.rs:58-66, 235`). The script host gets its own **game view** that reads
the completed world directly, with its own paged queries and the budgets of section 6. New in version 1:
`count_units(owner, type, area)`. `slots()` reads human or computer from the claim state that the replay records.

### 14.5 Operations

- **Cut from version 1:** `reveal` (no function exists, and the sight audit recomputes visibility).
- **Added:** `change_owner(units, slot)`; area and filter forms `damage_area`, `remove_units(filter)`,
  `order_units(filter, order, target)`, each bounded by the query budgets; `end_match(winning_team)` and
  `end_match_draw()`. Industry: Warcraft 3, StarCraft 2 and Age of Empires 2 have these as engine actions.
- **New simulation functions to write** (none exists today), each inside a transaction with the same checks as
  the production path:
  - `spawn_unit`: places the unit at a free position near the request (the overlap check that runs at boot,
    `bootstrap.rs:445`, becomes callable), activates it (power, supply), and writes `SpawnedThisTick`.
    A spawn and a removal of the same unit in one tick is refused (`transaction_m3.rs:512-519`).
  - `damage` with no killer: `RemoveCause` gets a form with no killer unit. `heal`: a new function, capped at
    the maximum health.
  - `set_slot_outcome` in `outcome.rs`, and an end rule: the match ends when every participant slot has an
    outcome. `MatchOutcomes` exists for a `Scripted` rule too (`crates/turts_pack/src/lib.rs:95-102`).
- **Outcome rules:** `set_outcome` acts on one slot. `end_match(team)` gives Victory to each slot of the team
  and Defeat to each other undecided slot. New reasons `Scripted(key)` and `ScriptFault` in the simulation and on
  the wire (`outcome.rs:28-31`, `records.rs:251-256`).
- **`match.ron`:** the victory rule becomes `Scripted(defeat: [...])`: the script decides, and the optional
  built-in defeat list (the same conditions as `LastTeamStanding`) also applies. `LastTeamStanding` stays as it is.
  The loader no longer assumes one variant (`turts_pack/src/lib.rs:65`).
- **`order`:** the host sends one command for each owner slot, through the same resolver as a session
  (`turts_server::orders::to_sim`), with a new origin `Script` in the command so that results never merge with a
  player's (`outbound.rs:92-104` groups by slot and sequence; sequence 0 is a legal first player command). The
  audit records origin Script and the owner slot. **Fog decision (orchestrator):** a script order obeys the
  owner's fog, as a player's order does. An order on a target the owner cannot see is refused with the normal
  reason. A later version can add an explicit "ignore fog" flag.
- **Audit:** new economy event kinds `ScriptCredited`, `ScriptDebited`, `ScriptSpawned`, `ScriptRemoved`,
  `ScriptDamaged`, `ScriptHealed`, `ScriptOwnerChanged`, each with a replay rule in `turts_audit`. The
  validator gets the rule "each balance change has an event" (a probe showed that a credit with no event passes
  today).

### 14.6 Tick order

The script step is one exclusive system with a total order against: bots `drive`, `admit_player_commands`,
`command_script::apply_script`, the replay `prepare` and the forfeit of the host `disconnect::watch_connections`.
Order: `Construction`, **`watch_connections`** (the forfeit of a player who did not come back), replay `prepare`, **script
step**, **`GameOps`**, bots `drive`, `admit_player_commands`, `dispatch_staged`, `apply_script`, `Commands`.
The forfeit is first (decided 2026-11-29, after a review: it had no order against the script step, and a script `end_match(1)` in the
tick of a forfeit of slot 1 gave Defeat to both slots). The script sees the forfeit as the event `outcome_changed` in the next tick, like
every event. The test A15 builds the real systems of the gap, the forfeit included, with the ambiguity check as an error (red with 7
ambiguities when the forfeit has no edge). `end_match(team)` is refused with `outcome_final` when every slot of the team has an outcome
already, as `set_outcome` is for a decided slot.
Bots therefore see the result of script operations of the same tick. The pinned order tests are updated in the
same change (`session.rs:1995`, `plugin.rs:556`).

### 14.7 Replay

The script gets its own execution mode (`Live`, `RecordedOperations`, `RegenerateAndCompare`) and its own log
identity; it does not reuse `BotExecutionMode` (`bots/mod.rs:33-38`, `replay.rs:233-247`).

### 14.8 Wire

Messages and objectives travel as `notices: Option<SlotNotices>` in `DeltaRecords` and `SnapshotRecords`, the
same pattern as `utilities` (`records.rs:343-375`), filtered for each slot as `export_supply.rs:22-34` does.
Expiry is in ticks. The final snapshot carries the notices, because deltas stop at the end tick
(`outbound.rs:120-125`). The protocol version goes up by one; the two pinned tests change
(`tests/wire.rs:23`, `tests/protocol5.rs:20`).

### 14.9 Boundary and CI

`turts_script` goes into `RULES_FORBIDDEN` of `scripts/boundary.sh` and into the list test
(`crates/turts_checks/tests/boundary.rs:429`), with its own rules: no `bevy*`, no `turts_sim`. The CI wasm32
step and CLAUDE.md exclude it. A new fixture has a client-to-`turts_script` edge and must be red.

### 14.10 Acceptance changes

| Id | Change |
| --- | --- |
| A2 | The red proof is the new fixture with a `turts_script` edge, not the wasm32 check |
| A5 | Runs through the Script path. Red when a balance change has no event (the new validator rule) |
| A7 | Needs the end rule of 14.5; red when a faulted `Scripted` match has an undecided slot |
| A12, A13 | The oracle is named: A12 the scripted browser driver plus a person; A13 the `mod-builder` seat, from the guide only |
| A14 (new) | License: `cargo tree -p turts_script -f '{p} {l}'` has no MPL line; red with `smartstring` in the tree |
| A15 (new) | The system order of 14.6 is total; the ambiguity test is red when the script step has no order against one of the four systems |
| A16 (new) | A script order never appears in a player's `OrderResult`; red when the origin is missing |
| A17 (new) | Slot 1 receives no notice of slot 0; red when the filter is removed |
| A18 (new) | A script order on a target hidden from the owner is refused with the fog reason |
| A19 (new) | Spawn and remove of one unit in one call: the remove is refused, and the audit stays equal |
| A20 (new) | A fault restores the state: a script that adds 1 and then loops has the same state after three faults |

### 14.11 Corrections from the recheck of the repairs

The simulation reviewer checked section 14 one time (PASS_WITH_FINDINGS). These lines repair its findings.

- **14.6, wording.** Bots read the completed world of the tick before (`bots/mod.rs:462`). They do not see a
  script operation of the same tick in their observation; only the live validation of their commands sees it.
  The sentence "Bots therefore see the result" is withdrawn.
- **14.6, a missing edge.** Nothing orders `dispatch_staged` against `command_script::apply_script` today
  (`actors.rs:137-139`, `command_script.rs:50-53`). The change adds that edge explicitly: `dispatch_staged`
  before `apply_script`. Test A15 installs all of these systems in one app (the script step, `GameOps`, `drive`,
  replay `prepare`, `admit_player_commands`, `dispatch_staged`, `apply_script`); a test on a subset does not
  count.
- **Spawn model.** The model for an in-match spawn is `production::prepare_output` (`production.rs:1046-1232`),
  not the boot check `map::check_overlap` (`map.rs:190`).
- **A19** is a Rust test in `turts_sim` on the refusal at `transaction_m3.rs:512-519`. A script cannot name a
  unit that it spawned in the same call.
- **A5, scope.** The rule "each balance change has an event" applies to changes made in the `GameOps` set. Paid
  work is coalesced on purpose (`economy/events.rs:45`). The full audit suite runs when the rule is added.
- **End rule.**
  - A participant is a slot that a human or a computer claimed at the start. An empty seat needs no outcome.
  - `Scripted(defeat: [])`, with an empty list, has no built-in defeat and no built-in end: the "one team left"
    end does not run (it would end a one-team match at tick 1). Only the script, or a fault, ends that match.
  - With a non-empty list, the built-in end ("one team left") applies as for `LastTeamStanding`, and it can end
    a match that the script did not end. A script that wants to continue past it uses an empty list.
- **A8** also varies the join time of a human slot in a recorded run, because `slots()` reads the claim state.
- **`Command` origin.** `Command` has no origin field today; every constructor changes. This is expected work
  of step 3.

### 14.12 Build record of step 3 (the simulation side, no script)

Built on branch `lane/script-sim`. It holds the design amendments that the code made necessary, and
what the next steps must use.

**Amendments (the design was wrong against the code):**

- **A-1. The origin is on `CommandAudit`, not on `Command`.** Trace: `Command {` is built about 300
  times in about 70 files (tests of other lanes included). A new required field breaks each of them, and
  each lane that adds a test breaks again at the merge. The intent of 14.5 is that a script result never
  merges with a player result and that the audit names the identity. Both hold without the field:
  `GameOp::Order` and `GameOp::OrderUnits` run the command through `apply_command` (the same validation
  and the same fog as a player command) and keep the result in `GameOpResult::orders`, never in
  `CommandResults`; `CommandAudit::origin` (`Player` or `Script`, default `Player`) records the identity,
  and the actor-witness index of `turts_audit` skips a `Script` command. A defect "script command goes
  through `CommandQueue`" is red in test A16. The origin `Bot` is not needed: a bot is an actor
  identity of the host, not a sim input.
- **A-2. A result that `GameOps` writes to `CommandResults` would be lost.** `drain_commands` clears
  `CommandResults` at the start of the `Commands` set (`command.rs`, `drain_commands`), after `GameOps`.
  So the separate list is the only correct place.
- **A-3. The bound of 4,096 candidates is not enforced for the filter forms.** The filter scans the world
  in Rust; its cost is the unit count. The bound of 1,024 matching rows is enforced
  (`too_many_units`). The 4,096 bound belongs to the script queries of the host (step 4).
- **A-4. The replay `prepare` runs before the script step.** 14.6 puts `prepare` before the script step.
  `turts_server/src/script_hook.rs` defines the set `ScriptStep` between `Construction` and `GameOps`;
  `prepare` is before it; `drive`, `admit_player_commands`, `dispatch_staged` and `apply_script` are
  after `GameOps`. The edge `dispatch_staged` before `apply_script` is explicit. Test A15 (in
  `script_hook.rs`) installs all of them through their own install code.
- **A-5. `set_outcome` and the end operations are refused when the match has no `Scripted` rule**
  (`not_scripted`). A script cannot end a match whose package did not ask for it.

**What the loader must set** for `victory: Scripted(defeat: [...])` (the schema is lane `script-rt`):

```
turts_sim::outcome::install_scripted_rule(world, key_groups);   // before initialize_completed_world
```

`key_groups` has one group of content ids for each `KeyUnitsLost` clause, and is empty for an empty list.
The call inserts `MatchRules` (all slots), an empty `MatchOutcomes` and the marker `ScriptedRule`. Today
`turts_pack/src/lib.rs` still matches the one variant `LastTeamStanding` with an irrefutable pattern;
the loader step replaces it. A computer or human slot must be claimed in `Slots` (participants are the
claimed slots).

**For the host (step 4):** queue `GameOp` values in `GameOpQueue` before `SimSet::GameOps`; read
`GameOpResults` and `TickGameEvents` (one ordered batch for each tick, category order of section 5, then
ascending id) after `Collect`; call `gameops::script_fault(world)` (or queue `GameOp::ScriptFault`) at the
third fault. `CommittedTick` is unchanged. `Notices` holds the messages and objectives of each slot; the
wire is step 5. The wire maps `Scripted` and `ScriptFault` to an existing reason until 14.8 is built
(`turts_server/src/export_match.rs`).

### 14.13 Build record of steps 4 to 6 (host, wire and HUD, proof game)

Built on branch `lane/script-host`. Each line is a point where the design was wrong against the code, or silent, and the
smallest correct choice that stays inside the intent.

- **A-6. The reason key of `end_match`.** 14.5 says `end_match(team)` gives Victory and Defeat, and the proof game needs the reason key
  `hill_held` on the result screen. The simulation fixed the key `end_match`. Added: `end_match_reason(team, key)` in the
  script surface, `Operation::EndMatch { reason }` (empty = the default key) and `GameOp::EndMatch { reason: Option<String> }`
  (serde default). `end_match(team)` is unchanged.
- **A-7. The refusal events come from two places.** The simulation already builds `operation_refused` from `GameOpResults`
  (`gameops/events.rs`), with the index in the simulation batch. The host drops an operation that it cannot convert (an unknown unit
  in `order`, a bad reason key) and the runtime drops an operation past 256 (`over_cap`); so the two indexes differ. The host keeps the map
  from the simulation index to the index that the script counted (`script_host.rs: last_map`) and turns the refusals that it made
  itself into events of the next batch. Industry: StarCraft 2 and Warcraft 3 report an action by the call, not by its place in a queue.
- **A-8. The replay of a script has its own log, not a record of the economy log.** 14.7 asks for a log identity. The economy log
  (`turts_audit::EconomyLogRecord`) has strict validators for every record kind; a record of a game operation there needs a new rule in
  each of them. The script has `--script-log PATH`: one JSON record for each call, `identity: "Script"`, tick, call, event count and the
  converted `GameOp` list. `ScriptExecutionMode` is `Live`, `RecordedOperations` (no script is compiled; the recorded operations of each tick are
  queued) and `RegenerateAndCompare` (the script runs and its operations are compared; the first difference is `replay_error` in the status). The state
  of every tick is compared with the audit state of the simulation (A9). The join time of a human is an input of `slots()`: a replay must
  claim the slot at the same tick (the test does), and another join time is found by the comparison.
- **A-9. Notices in the completed world.** The wire writers read one value, the completed `WorldView`. The notices are a field of it
  (`notices: Option<Arc<Notices>>`, `serde(skip)`, outside the equality: a transport cache like `terrain`), so no audited state changes. `Notices`
  keeps `changed_at` for each slot. A snapshot holds `Some` only when the slot has a line. A delta holds the whole state of the slot, only in the
  tick in which it changed (also when the last message ran out, as an empty `Some`). A baseline diff of the visibility path sends an
  empty `Some` when the new baseline has none. The slot filter is the index of the slot (A17).
- **A-10. One API version.** The two HUD sources, the predicate and the new outcome reason belong to API 0.2.19 (the version of `scripts`): that
  version is not released as a separate step. `ReasonKey` moved to `turts_mod_api`, so the simulation and the wire share one `Copy` type. The wire reason is
  `Scripted(ReasonKey)` and `ScriptFault`, appended to the enum so that the old reasons keep their postcard index. Protocol 12.
- **A-11. The predicate for a script key is a new predicate.** `OutcomeReasonKind` is `Copy` and cannot hold a key. Added
  `Predicate::OutcomeScriptKeyIs(String)` and `OutcomeReasonKind::ScriptFault`. `Bind(OutcomeReason)` shows the key with a capital and spaces.
- **A-12. Queries.** They read the completed world of the tick before. The candidate budget counts the units that the query looks at after it
  has used the owner list or the type list (one index for each call). A query for an area id that no call registered is `unknown_area`.
  In Rune, every query except `tick`, `seconds` and `random` returns a `Result` (`slots()` too). `health` is -1 for a unit with no health. `balance` is what the slot
  can spend (on hand minus held).
- **A-13. `order` targets.** Version 1 has the targets none, a point and a unit. An order that needs a content or a node target is not possible
  from a script.
- **A-14. Seed and stats.** `server.ron` has `match_seed: Option<u64>`. The stats file has `match_seed` and a `script` object (calls, faults, disabled,
  pending events, the newest 16 errors with tick, kind, file, line and text, `replay_error`). A reader that parses JSON numbers as doubles loses the low
  digits of a seed above 2^53: read it as an integer (`jq` 1.7 keeps it; the server log line has the exact text).
- **A-15. When `init` runs and a fault of `init`.** `init` runs in tick 1 (the first script step), before any event. A fault of `init` leaves the
  runtime with no state; the host calls `init` again in the next tick, and the third fault switches the script off. A queue past 65,536 events counts as
  one fault and is cleared.
- **Language limit found by the proof game.** Rune refuses `list[i] += 1` ("Unsupported binary expression"); the guide says so.

### 14.14 Repairs after the review of the runtime (limits over time, privacy, the forfeit rule)

An independent review attacked the runtime and returned FAIL. These lines record the repairs. Industry practice: RTS engines that run scripts (Warcraft III, Age of
Empires, StarCraft II triggers) cap the number of objects and the work of a script for each frame in the engine, not in the script.

- **State check in bounded time (H1).** The walk built the full path text for every node, so a state of 66,667 shared nodes under 31 keys of 16 KiB took seconds
  (the nodes are counted once for each place that holds them). The walk now keeps no path text; a failure builds it from the steps that the walk leaves. The
  bytes of the keys are checked as they are counted. Tests: the walk of the bomb and of a state of 100,000 nodes takes less than 150 ms (2 ms measured, 770 ms
  for the old walk); a shared list of 131,071 nodes (1,048,568 bytes, under the byte limit) is stopped only by the node count.
- **Limits over time (H2).** The engine, in `gameops/apply.rs`, accepts at most `MAX_SPAWNS_PER_TICK` = 16 `spawn_unit` operations in a tick and at most
  `MAX_SCRIPT_UNITS` = 600 living units that a script spawned (it was 1,000; see the decision below). Refusals: `too_many_spawns_this_tick`, `too_many_script_units`. The checks run before the search
  for a free place. `server.ron` can lower both (`script_spawns_per_tick`, `script_units_max`); `boot` inserts `ScriptSpawnLimits` for the live match and the
  replay. The time of the spawn path: a spawn cloned the whole catalog and the node list; it borrows them now. A profile of 1,000 crowded units shows that the
  time of a tick is the flock step of the movement (about 50% of the samples), not the spawn: 4.8 ms at 250 units, 12 ms at 500, 64 ms at 1,000 (p50, a 54 by 34
  field, all units fighting). The limit of 1,000 bounded the cost but did not make it small on a small map. **Decided (orchestrator, 2026-11-29, after a measurement):** the default is
  600. At 600 living script units the p99 of a tick is 22 ms; at 1,000 it is about 75 ms, over the 50 ms budget at 20 Hz. The crowd movement step is the cost, not the
  spawn. `server.ron` can still lower the limit, and cannot raise it.
- **Privacy of the serial (M2).** One counter of message serials for each slot. A shared counter let a slot count the messages of another slot.
- **The forfeit rule (M3).** `run_outcome_check` returned at once for `Scripted(defeat: [])`, so a surrender or a Disconnected forfeit left the other slot undecided. Under
  every rule, after a forfeit, when only one team has slots that are not Defeated and the match has two teams or more, each undecided slot of that team gets
  Victory (`OpponentsDefeated`) and the match ends. The write is one audited `Outcome` operation.
- **The audit of an acquisition (M1).** The audit knew an automatic order only as an Attack point pause. A unit with an acquire capability and no order (a unit that
  a script spawned) engages an enemy in reach: an operation of the phase `PostMovementOrders` writes the acquired target, the move target and the move rows.
  `validate_acquire_transition` checks the shape of that change (nothing else changes, no event, no acquired target on a unit with an order, a target that exists).
  The choice of the enemy is left to the replay. Two later gaps of the audit were closed in the next repair (see "Audit gaps of scripted matches" below).
- **Small repairs.** The match server refuses a file whose real path is outside `static_dir` (L1). A script that is off reads no event and counts no fault (L2). A
  budget stop in a function with no place of its own names the file, the function and the line of its `fn` (L3). The public host sets a read timeout of 15 s
  and at most 64 connection threads (L4).
- **Audit gaps of scripted matches (the net).** Two gaps made the audit refuse matches that the engine can produce. (1) The engine kept the `last_failure` of an old order when an accepted
  Attack order replaced it (`orders/apply.rs`; Move, Hold, Gather and the deferred path clear it). The engine was wrong, and an Attack with `Replace` now writes
  the orders as the other behaviours do (`set_unit_orders`: the failure and the acquired target go, the rally and the repair latch stay). (2) The audit model waited for the
  movement stage in a tick where a game operation ended the match. A finished match runs no set of `FixedUpdate` (`match_running`), so nothing moves. The model was
  incomplete, and it now takes the movement as done after any operation that leaves the match finished. Test: `crates/turts_server/tests/engine_audit.rs` (G1, G2, and S1 to S6, one
  audited match for each family of script operations: spawn, remove, damage, heal, add_balance, change_owner, damage_area, remove_units, order, order_units with move, attack and
  stop, a gather order that is refused, set_outcome, end_match, message, set_objective, timers and areas; S6 is the shipped package outpost with two bots to its end, tick 4,664).
- **The size of an error text (B).** The error of the state check copied the whole path: 30 keys of 16 KiB gave an error text of 491,761 bytes, and the stats file (rewritten each
  second) was 1.48 MB. `turts_script::cut_text` keeps the start and the end of a text and puts a marker in the middle. The path of a state error is cut to 1 KiB
  (`MAX_ERROR_PATH_BYTES`, `plain.rs`). The host cuts each error that it logs and writes to the stats file: the message to 2 KiB, the file name to 256 bytes, and the first difference of
  a replay to 2 KiB (`script_host.rs`). Tests: `the_path_of_a_failure_under_long_keys_is_cut_to_one_kib` and `b_the_text_of_a_script_error_is_cut_to_a_fixed_size_...`.
