# Mod script runtime: design

Date: 2026-11-29. Status: draft for gate 1. Track: Foundation (mod API contract, server authority).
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

One call for each tick that has events: `on_events(state, events)`. Events are plain records.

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

At most 4,096 events go to one call. More events wait for the next tick, in order. Events are never dropped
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
| Rune instructions | 50,000 | `server.ron` cap; a package can ask for less |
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
            "unit_destroyed" if e.killer_slot != () => game.add_balance(e.killer_slot, "outpost:credits", 5),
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
| A11 | Cost: `on_events` at 1,000 units with 16 events and with 4,096 events, p99 recorded in `docs/measurements/` | the number is missing |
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
