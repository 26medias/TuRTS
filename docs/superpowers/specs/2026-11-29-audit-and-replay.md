# Audit gaps, the match record and the replay, the bot seed

Date: 2026-11-29. Track: Foundation (audit, replay, determinism). Status: built on branch `lane/audit`; the
CEO has not seen it. Spec invariant 15: "a replay of a command log reproduces the match on the same build".

## 1. What logs exist and what each one holds (traced, not assumed)

| Log | Option | Holds | Cannot replay because |
| --- | --- | --- | --- |
| Economy log | `--economy-log` | Full audited state before and after each command, operation and tick; the admissions of players and bots (`Actor` records, only when a bot host is installed); slot claims. About 0.85 MB for each tick of a Holdfast match. | Huge. A match of two humans has no `Actor` records, so it holds no human command with its tick in a form that the replay can use. The test replay (`bots/replay.rs`, `cfg(test)`) needs it. |
| Script log | `--script-log` | The operations that each script call queued, by tick. | Only the script. |
| Tick log | `--tick-log` | Position of each unit at each tick. | An output, not an input. |
| Order log | `--order-log` | State changes of unit orders. | An output. |

No log holds, for every kind of match, all the inputs of the match in a small file. That is the gap of item 3.

## 2. Industry practice (one line each)

- StarCraft 2, Age of Empires 2, Warcraft 3: a replay file is the command stream with its ticks plus the match setup; the game runs
  again and reads the commands. A check sum of the state finds a desynchronisation. We do the same: the engine runs again from the commands.
- Factorio and Quake keep a demo or a replay of the inputs; the state is derived. Same method.

## 3. The match record (`--record`) and the replay (`--replay`)

Choice: one small JSON-lines file written at the one place where every input of the simulation arrives, and a replay that puts the same
inputs in the same places of the tick. Not chosen: reuse of the economy log (too large; needs a bot host); a log of wire envelopes
(the replay would need the server catalog and the admission rules; the sim input is already the converted command).

The inputs of the simulation, found in the code:

| Input | Where it enters | Recorded as |
| --- | --- | --- |
| Commands of players, bots, `--command-script` | `CommandQueue`, drained by `drain_commands` (`SimSet::Commands`) | `inputs.commands`, read before `drain_commands` |
| Operations of the script | `GameOpQueue`, applied by `run_game_ops` (`SimSet::GameOps`) | `inputs.game_ops`, read after `ScriptStep` and before `GameOps` |
| Slot claims (Hello, lobby, bots at install) | `Slots` | `header.owners` for tick 1, then `inputs.claims` from the change of the owner table |
| Forfeit of the host (`disconnect.rs`) | `outcome::forfeit` | `inputs.forfeits`, noted by `matchrecord::note_forfeit` |
| Orders of the engine (start, spawn, rally) | inside the sim | not recorded: derived from package and state |
| Match id, teams, work receipts of the bot host | resources at boot | `header` |

`check` lines hold the SHA-256 of the JSON of `turts_sim::audit_state`, the end tick and the outcome of each slot. A check is written
every 20 ticks, at the end tick, and at the tick of `--run-ticks`. The replay compares each one and stops at the first difference.
The state hash is the same across two processes (proof: the record and the replay are two processes).

Limits (open):

- A package with terrain needs the same `terrain_seed_file` for the record and for the replay.
- A watched command (the bots watch theirs) keeps `watched` in the record because the origin of a construction site is in the state.
- A claim that the host made in the middle of a tick (not between two ticks) would replay one stage later. The check finds it (exit 1).
- The forfeit of the host and an operation of the script now have one order inside a tick: the forfeit comes first (`watch_connections` is before
  `ScriptStep`, `GameOps` and the replay `prepare`; script-runtime design 14.6). The replay puts the forfeit first too.
- The replay compares the state, so it finds a nondeterministic engine as well: it is the test of invariant 15 on one build.

## 4. Engine orders in the audit

The follow order of a rally on a resource node, the spawn order and the start order are orders that the engine gives. They now take the path
of a player command (`orders::start::engine_order`, which calls `apply_command` with the audit origin `CommandOrigin::Engine`, slot of the owner,
sequence 0). `CommandAudit::origin` is the one mechanism that the script work added (`Player`, `Script`); `Engine` is the third value. The audit
skips the actor witness of a non-player command (replay.rs, the witness index), so a command of the engine never takes the place of a player
command with the same slot and sequence. The follow orders of a unit that leaves its producer wait until the end of the production step
(`PendingFollows`, `run_pending_follows`) because the audit checks a command in the state between two operations, not inside the operation that
made the unit. The walk to a ground rally point is unchanged (a movement transition that the audit already allows).

The audit rules that these orders needed: a `SetRally` order with a node target (policy and operation rules), and `order_policy_audit` (one
function, in `turts_sim`, for the catalog definition that each order command carries; the server and the engine both call it).

## 5. Surrender and forfeit in the audit

- Surrender: a command with no unit and no target. Rules in `turts_audit/src/outcome.rs`: the result has no unit result; an accepted surrender needs
  no unit, a running match and a slot with no result, and changes only that slot (Defeat, `Surrendered`, this tick); a refused surrender changes nothing.
  The command-level refusals `MatchOver` and `SlotDefeated` are checked against the state before.
- Forfeit of the host and the victory rule: one operation of the new phase `AuditPhase::Outcome` (`capture_outcome_operation`). Rule: only the outcome
  table changes, a result is never changed or removed, a new result and the end tick carry the tick of the operation, a finished match does not change.
  Before this change the end of every match failed the audit with "movement transition changed nonmovement state: end_tick, slots/N" (run, 2026-11-29).
  The audit does not recompute the victory predicate. The replay of the match does (hash).

## 5a. The match statistics are hashed state

The server counts the match statistics in the sim (`turts_sim::MatchStatistics`: units trained, lost and destroyed, structures completed, lost and destroyed,
gathered and spent for each Balance resource). They are not part of `audit_state` (no audit rule reads them, and the audit compares `audit_state` between
operations). Decision (lane stats, 2026-11-29): `matchrecord::check_at` hashes the JSON of the counters after the JSON of the audited state, so a replay that
reproduces the hash reproduces every counter. Run on this build: a Holdfast bot match (16096 ticks) and an Outpost bot match (4664 ticks) record and replay with
exit 0, and the `--stats` file of the record holds the same numbers that the replay reproduced. A record from an older build does not replay (the hash differs).

## 6. Bot seed

Before: `ControllerInit::seed` was derived for each controller and never read (`turts_bot/src/registry.rs`). After: `BotDef::variation` (optional, default none,
not serialised when default, so the profile hash and every recorded match stay equal) with `start_delay_ms`, `squad_size_percent`, `choose_ties`. The draw is
`derive_seed(controller seed, profile, slot, instance key, purpose)` modulo a bound: a pure function, no random state, no global source. A seed gives one match.
API 0.2.21 (new field). `--computer-slot` takes the seed from `match_seed` or the operating system (it was 0).
The shipped `mods/holdfast` does not declare a `variation` yet. Declaring it needs `engine_api: "^0.2.21"` in its manifest, and two tests of other
lanes use the manifest text of holdfast as the thing to replace (`turts_pack/tests/producer_weapon.rs`: `engine_api: "^0.2.19"`). It is a game call (the Game Director):
the computer of the player then differs in each match.

## 7. Version rows

`visibility.start_locations` and `knowledge.squads.search_starts` (commit e3728f06, 2026-11-29 01:08) were added after the release of 0.2.18 (2026-11-16) and before the
bump to 0.2.19 (ebf2188f, 02:07). Their first API is 0.2.19. The two rows say 0.2.19 now. The row `variation` says 0.2.21.

## 8. Lane E economy rules (API 0.2.25)

Each new economy mechanism has an independent audit rule (the audit does not call the simulation helpers). Each rule has a red run (the engine rule
switched off, the audit fails) and a green run (a match of `mods/showcase_economy`, `AUDIT OK`).

| Mechanism | Audit rule | Where |
| --- | --- | --- |
| G3 `BlockStart` | A `ProductionStarted` event is refused when the output would put the slot over the supply, counting the running jobs of the other producers of the slot. | `paid.rs` `validate_start_allowed` |
| G11 `requires` | A `Produce` or `Construct` command that the engine refused with `prerequisites_missing` must lack a required unit (finished, alive, own) or technology in the audited state; a command that the engine accepted must have all of them. | `replay.rs` `requirement_missing` |
| G13 upkeep | The groups are derived from the units and the catalog and must equal the engine groups (`validate_operating_state`). Each `UpkeepPaid` event must name a due group, the whole group (`units x amount`), a balance that can pay, and change only the event, the balance and the clock (`validate_upkeep_operation`). A payment or a clock step runs before the movement, like the income. | `replay.rs` |
| G15 `powered_by` | Derived state only (the unpowered set is rebuilt each tick from the positions). Since section 9: the weapon and the production hold are checked (the set is derived again from the state at the start of the tick). | `combat_rules.rs` |
| G8 `auto_join` and the networks | The effective utility rows of each tick are derived again from the units, the conducting segments and the join radius, and must equal the engine rows (`networks`, `unit_short`, `changed`). The audit catalog now holds the utility types. A port unit cannot move (the packer refuses a port type with `movement`), so the position of the last audited state is the position of the pass (section 9, gap 6). Before this section no match with a port unit could be audited (the rows changed with no operation). | `turts_audit/src/utilities.rs` |

The operating audit now skips a Network supply resource in the slot totals (it never enters them).

## 9. Audit gaps closed on 2026-11-29 (lane audit3), the streaming audit and the combat rules

Track: Foundation (audit). Each gap was reproduced red on `release/v1` (9d286390) first, with the run that showed it; the fix has a server-path test.

| Gap | Cause (traced) | Fix | Test (file `crates/turts_server/tests/`) |
| --- | --- | --- | --- |
| 1. `showcase_factions`: "automatic Orders operation 2348 ... Attack Unit transition" (tick 178) | Under fog an Attack or Move order on a unit that the slot does not see in the Start basis ends with no failure (`run_orders`, `visibility::validate_target`). The audit had only the TargetGone branch. | `sight::target_hidden_at_start` and a branch in `validate_automatic_order_operation` (phase Orders) | `engine_audit_stream.rs` `the_factions_showcase_with_fog_validates_to_its_end` |
| 2. `showcase_bots`: operation 39665 (tick 1961), and the default profile at 62185 | The first branch is the Attack Unit branch. A pool dispatch of a deferred Replace (the retreat Move) replaces the current order whatever it is. The default profile failed on gap 1. | `pool_dispatch` guard before the Attack branches | `the_bot_showcase_retreat_and_attack_validate` |
| 3. held construction in a tick of movement (tick 401 or 681) | `construction::run_construction` places a held request in an `Other` operation before the movement. The audit read an `Other` operation with a change as the movement of the tick. | `AuditPhase::Construction` (new value of the log format) | `a_held_construction_that_is_placed_in_a_tick_of_movement_validates` |
| 4. host forfeit while villagers work | The same, for `outcome::forfeit` (an `Outcome` operation). The match does not end at once, so the movement still runs. | `AuditPhase::Forfeit` | `engine_audit.rs` `a_disconnect_forfeit_with_working_villagers_validates` (the ignore is removed) |
| 5. combat not modelled | see below | `combat_rules.rs`, `hashed_extras` | `engine_audit_stream.rs` |
| 6. mobile port unit | cannot exist: `turts_mod_runtime/src/utilities.rs:220` refuses it, and the movement bound of a unit type with no speed is zero | two tests keep both facts | `engine_audit.rs` `a_port_unit_type_that_can_move_is_refused_by_the_packer`, `a_port_unit_that_moves_in_the_log_is_refused` |

Two more gaps that the full-length matches showed (not in the list of the task):

- `showcase_economy`, tick 9236: the rate of a producer whose `when_short` names a resource that a utility carries follows the network of the unit. The audit kept the old rate when
  a unit of the network died at the end of the tick before. Fix: `unit_capability_rate` reads `unit_short` of the effective rows (a unit with no row is its own network, as in `utilities::network_short`).
- `holdfast`, tick 9063: a worker at the very edge of the gather interaction range (distance 3.35009999 for 3.35 + 1e-4) fell on the f32 rounding of the sum. The test is in f64 with a margin of 1e-3.

### The streaming audit

`turts_server --audit` (see `--help` and the guide, section 9): a thread with a `turts_audit::StreamValidator`. `validate_records` is now a loop over `StreamValidator::push` and `finish`, so the file and
the stream are one rule set. The sink writes each record as a JSON line; the thread parses the line, so the stream sees the bytes of the file. The witnesses of the actor records are kept for two ticks. The stream refuses a terrain log and a
start with non-final sight (the file audit reads ahead for those). Industry practice: a replay checker that runs next to the game (Factorio's desync check, the hash of StarCraft 2) instead of after it.
Proof: `the_stream_and_the_file_give_the_same_verdict` (a valid match and a match with a planted engine fault, with `--audit --economy-log`, then the file audit of the same bytes).

### The combat invariants

| Rule | Engine fault that makes the test red (`turts_sim::economy::faults`, feature `test-probes`, env `TURTS_ENGINE_FAULT`) |
| --- | --- |
| a weapon does not fire while stunned or disabled | `stunned_weapon_fires` |
| a stunned unit does not move; a slowed unit keeps its share | `stunned_unit_moves` |
| a weapon does not fire without a source (`powered_by`, `DisableWeapon`) | `unpowered_weapon_fires` |
| a producer does not advance without a source (`StopProduction`) | `unpowered_producer_advances` |
| the applied damage is the damage of the table (the event `Fired` carries `armour`: points and flat after research and fields) | `wrong_damage` |
| a conversion needs its channel time and the target in reach | `early_conversion` |
| a field repair does not exceed the maximum | `over_repair` |

Test: `each_dropped_combat_rule_stops_the_stream` runs each row with the fault (the audit must stop the match with the reason) and without it (the match must pass). Limits (open): the armour of a hit after research and
fields is the one input that the audit takes from the engine; the channel is a necessary condition (the target was in reach for the channel time), because the audit does not choose targets; the upkeep effects are in `replay.rs`.
The hash of the record (`matchrecord::check_at`) now includes `turts_sim::hashed_extras`: status effects, the units without a source, the conversion channels and the survey state (`a_status_effect_changes_the_hash_of_the_record`, `the_survey_state_is_in_the_hash_of_the_record`).

The problem that this section listed as not traced (`Run::new` of `engine_audit.rs` on `mods/showcase_combat` fails at tick 1) is traced in section 10, item 4.

## 10. The audit follows research, and four repairs (lane audit4, 2026-11-30)

Track: Foundation (audit). No wire change, no schema change, no API version change. Defect, reproduced on `release/v1` (07f6010d): a bot match of `mods/showcase_research` with
`--audit` stopped with "unit 41 moved 0.25000046902415873 in one tick; its limit is 0.20020100298321244". The audit read the base speed of the unit type; the slot had researched `swift_boots`.

1. **Research in the audit** (`crates/turts_audit/src/stats.rs`, the table of the rules is in the module text and in the guide). Industry practice: Age of Empires 2 and StarCraft 2 apply the upgrades of a player to the
   units that the player owns, so a checker must read the stat of the owner at that moment. The audit builds its own table of each slot from the technologies of the catalog record and from a set of finished
   technologies that it checks itself (it grows only by a `ResearchCompleted` event that the audit checked). It shares with the engine only the pure arithmetic of `StatTable` (`turts_mod_api::stats`: adds, summed
   percents, one rounding); it adds the constructor `StatTable::from_effects`, because the audit holds effects and not a catalog. The rules that read a base value now read the table of the state before the operation:
   the speed limit and the slow limit, the sight radius of the Start basis, the maximum health (repair, site, field, heal, new unit, research, change of owner), the weapon range (conversion, approach point of an
   attack, attack-move test), the supply totals, the build area, the cost and the time of a Produce or Construct (and the refusal for funds), the repair rate. New rules where no rule read the stat: the weapon range and
   the cooldown of each shot, the gather budget and carry, the capacity of each inventory, the health of a new unit. The catalog record has a new field, `weapon_cooldown_ms`, and `health_max` is present in
   every catalog that has a `StatModifier` (no other log changes, so the hash of a record of a package that does not use research is the same).
   Same-tick order (traced in `plugin.rs` and `production.rs` `run_production`): commands, income, orders, movement, gather, production (research completes first, then the producers), acquire, repair, combat. A job that a
   command queues in the tick of a completion has the old time and cost; a unit that finishes in the same production step as `thick_hide` has the new maximum. The audit follows the order of the operations, which is the order
   of the systems, because each rule reads the state before its operation. The scenario has both cases (the jobs of tick 222 and 223 for `fast_drill`).
2. **A converted unit** (decision, with the engine code). Before: `change_owner_core` changed the owner and nothing else, so the current health and the carry capacity of a converted unit stayed those of the old owner
   while the speed, the range and every other read followed the new owner. Rule now (`stats::retune_owner_change`): the stats follow the owner, and the two stored values move from the table of the old owner to the table of the new
   owner with the rule of a change of table (health moves by the change of the maximum, never above the new maximum, never below 1; the capacity becomes the new value, never below what the inventory holds). Industry
   practice: AoE2 conversion and SC2 Mind Control give the unit to the new player, whose upgrades then apply. The audit checks it for a conversion (`stats.rs`) and for `change_owner` of a script (`script.rs` for the health, `stats.rs` for the capacity); the tests `a_converted_unit_takes_the_stats_of_its_new_owner` and
   `a_script_change_of_owner_takes_the_stats_of_the_new_owner` have a green run and a red run (`convert_keeps_stats`) each.
3. **Engine faults** (`turts_sim::economy::faults`, feature `test-probes`): `wrong_<stat>` for each of the 12 stats (the table of the slot gives 25 percent too much; 25 percent too little for a time, a cooldown and a
   cost; 50 percent too little for the sight, because the audit sees an order that the engine refuses and not an order that it accepts for a unit that is hidden), `wrong_spawn_health`, `wrong_spawn_capacity`,
   `convert_keeps_stats`. Test: `crates/turts_server/tests/engine_audit_research.rs`.
4. **`Run::new` on `showcase_combat`** (open problem of section 9). Traced with logs: the server with no bot fails the same way, so the in-process boot is not the cause. Unit 7 is an air unit with a start order: the
   engine spreads a group of air units among the air bodies only (`orders::pending::air_spread_context`, API 0.2.26), and the audit spread it among the ground bodies. Repair: `replay.rs` `spread_obstacles`, one rule
   for the two places that spread (`engine_audit.rs` `the_combat_showcase_validates_in_process_as_on_the_server`). Why the two-bot match of the package did not show it: in the logs of that match the units get their targets in one
   group operation of tick 1 and not as seven start orders (NOT TRACED further).
5. **The checks after `App::run`** (`main.rs`): `App::run` empties the app, so `app.world().get_resource::<MatchRecorder>()` and `BotExecution` found nothing and a failed record or a failed bot host gave exit code 0.
   A system of `Last` (`collect_post_run_errors`) now keeps the first error of each in a handle that `main` holds. Tests: `post_run_errors.rs` (`--record /dev/full`) and a unit test in `main.rs`.

Limits (open; the first one is closed in section 11): the audit does not accept a player `Repair` order (`validate_order_policy`) nor the walk of an automatic repair (the scenario puts the medic next to its target); a construction that was held for lack of
room and is placed later (phase `Construction`) is checked for its accounting only, so its time and cost after research are not compared; `MoveSpeed` and `WeaponRange` are upper bounds; a gatherer whose rate
changes for the first time loses less than one item of carried fraction (the carry counts in items for an authored whole rate and in thousandths for a changed rate; the engine does not convert it, and the audit does the same);
the streaming audit still refuses terrain (the terrain pass reads the whole log: not small).

## 11. Speed of the streaming audit, repair orders, site health (lane audit5, 2026-11-30)

Track: Foundation (audit). No wire change, no schema change, no API version change. Numbers: `docs/measurements/audit-speed.md`.

### 11.1 Speed (item 1)

Measured on one machine (26 threads), release build, the full match of `mods/hvm` (Humans against Machines, `MatchRunning` in a scratch copy, seeds 1037 and 7053, `--max-speed --exit-at-match-end --audit`):
32,161 ticks, 979,706 records, `AUDIT OK` in both builds.

| | wall time | ticks each second | tick p50 | tick p99 |
| --- | --- | --- | --- | --- |
| before (`9b40d62c`) | 1,087 s | 29.6 | 29.7 ms | 88.4 ms |
| after | 140.7 s | 228.6 | 4.04 ms | 8.42 ms |

Factor 7.7 on the wall time of the same machine and the same match (the figure of the first report, 44 ms and 20 minutes, is the same code on a loaded machine; against that figure the factor is 10.9 on the p50).
The run of the "before" build shared the machine with compiles; the run of the "after" build did not. NOT TRACED: a "before" run on an idle machine.

The top three costs, measured with `perf` (sampling of each thread) and with timers in `audit_state`:

1. **The catalog in every state** (about 87 KB of 97 KB of each state in the log; 190 KB for each operation, 419 MB for 300 ticks). `audit_state` built the whole catalog twice for each operation, the sink wrote it,
   the thread read it and compared it with the first one. Repair: the catalog is one `Arc` (`AuditState::catalog: Option<Arc<CatalogAudit>>`), cached by the change tick of `InstalledCatalog` (`AuditTrail::cached_catalog`; `audit_state` moves the
   change tick on, so a later write has a new tick); the sink leaves it out of every record after `Initial` when it is the very `Arc` of the first record (`turts_audit::elide_catalog`); the validator puts it back
   (`StreamValidator::push_owned`, `validate_records`). A record that carries a catalog keeps it, so "operation changed the immutable catalog snapshot" still compares it with the first one (the rule is unchanged: `same_catalog`).
   A log from before this change (a catalog in every record) validates as before. Effect: 24.8 s to 10.0 s for 2,000 ticks.
2. **The memory allocator** (the glibc allocator, threads that free what another thread allocated). After the repair above the host thread was busy 100 percent, and about 40 percent of it was in `malloc` and `free`.
   With `MALLOC_ARENA_MAX=1` the same run took 2.5 times longer. Repair: jemalloc (`tikv-jemallocator` 0.5.4, already in `Cargo.lock`) is the global allocator of `turts_server` on every target but MSVC. Effect: 9.7 s to 4.1 s for 2,000 ticks.
   **Needs decision** (operator): the allocator is a property of the whole host, not of the audit. Industry practice: game servers and Rust services with several allocating threads use jemalloc or mimalloc. To undo it, remove the dependency line and the `global_allocator` in `main.rs` (the audit is then 2.4 times slower).
3. **Work on one thread** (the host thread wrote the JSON, one audit thread read it and checked it, and a rule looked up the definition of each unit with `id.to_string() == text`: a `String` for each unit, each state and each rule, 10 percent of the thread).
   Repair: the host moves the records into a queue; up to 6 coder threads write each record as a JSON line and read it back (the validator still sees what a file audit sees: the bytes of the file; with `--economy-log` the validator thread writes the same bytes in order);
   the validator thread takes them in order (`next_in_order`; a missing record is an error, "the audit coders lost a record"). `ContentText::is_text` compares an id with its text and makes no `String`.
   The same stage also frees the records, so the host does not. Also: `audit_state` made the M3 rows twice (once for the state and once inside `world_view`): one pass now; the maximum health of a unit type of a slot is worked out once for each pass (`stats::max_health_memo`).

After these, the host thread is the limit (about 80 percent of it is `audit_state`: two states for each operation, 30 operations in a tick of the late game; `world_view` is 55 percent of a state). What would give another factor (NOT built): a state that is built once for
two operations when nothing changed between them (needs a way to know it; 87 percent of the `before` states equal the `after` of the operation before), or a state that shares the parts that did not change (the catalog is the first such part; `unit_types`, `compiled_durations`
and `raw_sight` are 25 percent of what is left), or a log of the changes of each field between states.

The existing red tests of the audit stay red: `engine_audit_stream` (`each_dropped_combat_rule_stops_the_stream`, `the_stream_and_the_file_give_the_same_verdict`), `engine_audit_research` (`each_wrong_stat_stops_the_stream`, the conversion tests).

### 11.2 Site health (item 2)

The audit already derived the maximum health of a construction site from its own table (`replay.rs` Construct: `Tables::of(before)`; `paid.rs` `validate_site_health`). The first report was out of date on that point.
A real gap: the ramp of a site that is **not paid over time** (`ChargeOnQueue`, `ReserveThenCharge`) had no check at all (only a funded site is a "paid job"); the fault `site_ignores_max_health` (the engine ramps a site to the base maximum) passed the audit for such a site.
Rule now (`paid.rs` `validate_unfunded_site_health`): a step of the work of such a site moves its health by the same ramp, with the maximum of the owner at that operation. Tests (`engine_audit_research.rs`):
`a_site_ramps_up_to_the_maximum_that_a_technology_gives` (green: the technology finishes in tick 22 while a site works, and before a second site; both payments) and
`a_site_that_ignores_the_technology_stops_the_stream` (red with the fault, in the two places: the step "paid site health differs from scaled progress gain" and the placement "Construct"; both payments).

### 11.3 Repair orders and the walk of a repairer (item 3)

Module `crates/turts_audit/src/repair_rules.rs` (the table of rules is in its text). Industry practice: in the shipped RTS games a repair order sends the unit to the target and works only in reach (Age of Empires 2 villager repair, Warcraft 3 peasant repair);
the audit takes the same facts from the state of each operation, never from the engine.
- Admission: a repair order is refused (`MissingCapability`, `UnknownUnit`, `TargetGone`, `TargetInvalid`) for a unit that cannot repair, a target that is not there, not completed, outside the slot filter or the class filter, dead, or whole; else accepted and placed like terrain work (replaces, or waits in the queue).
  Under restricted sight a target that does not exist is `TargetInvalid` (the engine asks first whether the slot sees it).
- Each tick of a current repair order is one approach (exact: out of reach the unit walks to the stand-off point of the reach and the two radii; in reach it stops; a whole or ineligible target ends the order; the next queued order starts). A queued repair order starts with one approach.
- The walk of an automatic repair: the new move target is the stand-off point of an eligible target within the auto range; its end needs an automatic action.
- A new or changed repair action names an eligible target, is `Working` only in reach, counts its clock from 0.
- The heal itself (in reach, at the rate of the research table, paid as the package says) is the rule of `paid.rs` and is unchanged.
- Repair of the old code: the player hook and the audit dropped the empty row of a repairer after `order_changed`; the engine keeps it. Found by the scenario (an order that takes a medic from an automatic repair), fixed in the audit.
Faults (`faults.rs`): `repair_ignores_filter` (an order on an enemy unit is accepted), `repair_reach_doubled` (a unit out of reach starts to work), `repair_goal_offset` (the walk goes one unit beside the stand-off point).
Tests (`engine_audit_research.rs`): `a_repair_order_and_an_automatic_repair_that_walk_validate` (a walk of 5.5 units, the heal until the target is whole, the end of the order; an automatic walk; an order that takes over a walking automatic repair),
`a_repair_order_is_refused_for_an_enemy_a_whole_unit_and_a_rifle` (+ red `repair_ignores_filter`), `each_wrong_repair_walk_stops_the_stream` (three red runs).
Limits (open): which of several eligible targets an automatic repair chooses is not checked (the engine ranks them by distance and position); the sight of the slot is not read for the target of a repair order (like the other orders in `replay.rs`: a refusal for a hidden target is flagged).

### 11.4 Terrain under `--audit` (item 4): built in section 12 (lane audit6); the text below is the plan that it followed

`StreamValidator::new` refuses a log with terrain (`raw_terrain` in `Initial`). Measured on `mods/showcase_industry`: `raw_terrain` is 695 KB of the 697 KB of each state (a tick record is 1.2 MB; 36 MB for 30 ticks with idle bots), so a stream with terrain needs the terrain shared between states
before it can run at all. A streaming form needs three parts, about two days of work with tests (more than the limit of one day):
1. An incremental terrain pass (`terrain.rs` `validate_records`). It reads ahead only for `reset_spans` (the operation ids that an accepted Replace or Stop order resets); the sink writes a command boundary before its operations, so the spans can be built as the commands arrive and dropped after their last operation.
   `Credits` and the "previous" state are state of the validator (the previous state must be owned: a clone for each record, or an `Arc`).
2. `raw_terrain` as `Option<Arc<TerrainAudit>>` cached by the change tick of the terrain resource, left out of a record when it is the same `Arc` (like the catalog), and a record of the columns that changed when a work step changes it (else every step writes 695 KB twice).
3. Tests: a full match of `showcase_industry` that is green under `--audit` and gives the same verdict as the file audit; red runs by engine faults of the terrain (none exists in `faults.rs`: over-credit of a step, a wrong excavated volume). The rule `reconcile_verified` copies `raw_terrain` from the next state, so the order matters:
   the terrain check of a record must run before the generic step.

## 12. Terrain under `--audit`, shared states and speed (lane audit6, 2026-11-30)

Track: Foundation (audit). No wire change, no package schema change, no API version change. Industry practice: a replay or a demo keeps a state once and writes the later
ones as the difference (Quake 3 delta snapshots against a baseline; the keyframes of StarCraft 2 and Age of Empires 2 replays); a checker that runs next to the game
(Factorio's desync check) does not build what it can know is unchanged. The log format gets four additions, all optional fields of a state, so a log from before still validates
(proof: a log of 191.5 MB with `columns_state` in each of its 931 states, made by the binary of 6b96b82d, gives `AUDIT OK: 466 records` with the new `audit_log`).

### 12.1 Terrain (item 1 of the lane)

The three parts of 11.4:

1. **The terrain pass is a stream** (`crates/turts_audit/src/terrain.rs` `TerrainStream`, one `push` for each record). The reset spans of the orders are built as the command boundaries come (the sink writes the
   boundaries of a tick before its operations) and dropped after their last operation; the previous terrain, the credits and the columns that the full walk accepted are the state of the stream.
   `StreamValidator` runs it before the generic step of the same record (the generic step takes the terrain from the next state). The file audit (`validate_records`) is the same loop: one rule set. The refusal
   "the streaming audit does not support a terrain log" is gone. The full walk of the columns (`walk_columns`) runs again only when the table, the geometry or the catalog changed (a map of 2,048 columns
   had a walk in every state), and compares material ids with `ContentText::is_text` (no `String`).
2. **The columns are shared.** `TerrainAudit.columns_state` is `TerrainColumns`: one `Arc` for the table and one for each column (a step copies one column, not the map; `ptr_eq` finds the same table).
   `audit_state` takes the table from a cache of the trail, keyed by `TerrainState::table_revision` (the one write of a column, `apply_prevalidated`, adds one), and compares the cache with the live columns at the start and at the end of each tick
   (`terrain::columns_match`, no allocation), so a write that skipped the count shows in the records of that tick (test `the_audit_state_shares_its_columns_until_an_edit_and_the_check_of_the_tick_finds_a_stray_write`).
   The sink leaves the columns out of a state whose table is the table of the state before (`TerrainElider`) and lists the columns that differ in `column_changes` (when they are less than a fourth of the map; else it keeps all).
   The reader puts them back (`restore_terrain_state`); a change that has no place in the table leaves the state without columns, which the rules refuse.
   Size: `showcase_industry` (2,048 columns) 695 KB of each state before; its scripted match is 92.6 MB for 2,810 records now (3.9 GB if the columns were in each state). `quarry` 400 ticks: 5.6 MB now, 191.5 MB before.
3. **Tests.** Server path, `crates/turts_server/tests/engine_audit_terrain.rs`: `mods/showcase_industry` plays its scripted match (a drill takes ore, belts and arms carry it, a press makes shells, the turret fires and kills the drone, tick 300: 50 `Extracted`,
   6 `ItemsProduced`, 6 `Fired`) and `mods/quarry` digs, fills and unloads (6 `TerrainStepCommitted`, 4 `Stored`): both `AUDIT OK`, the file audit gives the same verdict, the log is small.
   `each_dropped_terrain_rule_stops_the_stream`: eleven engine faults (`faults.rs`, `test-probes`), each with its clean twin that passes:

| Fault | The engine defect | The audit stops with |
| --- | --- | --- |
| `terrain_over_credit` | a worker earns one work more than its tool gives, each tick | terrain passive work differs from exact one-tick integer accrual |
| `terrain_missed_credit` | no credit in every fifth tick | ready terrain work omitted its exact tick credit |
| `terrain_step_undercharged` | a step charges one work less | terrain step differs from exact independent transition (`/raw_terrain/work/0/done`) |
| `terrain_yield_extra` | an excavation yields one step of material more | terrain step resource payload differs from independent per-prism law |
| `terrain_fill_free` | a fill takes no input | the same |
| `terrain_passes_target` | an excavation goes one prism below its target | excavation passes its requested target |
| `terrain_ignores_reach` | a step from out of the reach of the tool | terrain step is outside authored tool reach |
| `terrain_edits_under_body` | a step under a unit body | terrain step edits an occupied body/foundation footprint |
| `terrain_ignores_hardness` | a step on iron with a spade | terrain tool cannot work exposed material |
| `terrain_edit_outside_step` | a column goes down at tick 30 with no step | terrain column/depletion/revision changed without a committed step |
| `cargo_over_unload` | an unload moves one item more than its budget | cargo store/carry differs from exact authored timed transfer |

   The other terrain rules (state rules: geometry, column identity, natural and placed runs, inventory, work, claims, pauses; passive rules: owner, banked work, waiting work, disabled work, cargo clocks; step rules: events, owner and ordinal,
   designation and claim, tool, node footprint, start and size, batch across a run, fill target, material and provenance) keep the tests of `crates/turts_audit/tests/terrain.rs` (three coherent forgeries, the credit of the work, a replaced order, a disabled order, an unload that
   keeps its clocks, a renamed balance). They run on the same code as the stream. `a_forged_log_gives_the_same_verdict_whole_and_through_the_sink` runs the three forgeries through the sink (elided columns, text, `push_owned`) and requires the
   error of `validate_records` on the whole log. **NOT RUN: a red run for each of these other rules one by one** (no engine fault drops them; the three forgeries stop the stream at the state rules and the step rule that they break).
   The red run of the pass itself: with the `Operation` branch of `TerrainStream::push` off, `each_dropped_terrain_rule_stops_the_stream` fails (the clean twins fail: "new terrain order starts with fabricated work").

### 12.2 Speed (item 2 of the lane)

Measured (6,000 ticks of the hvm match, 26 hardware threads, the machine shared with other jobs): 109.8 CPU seconds of the process and 24.8 s of wall time before; 35.0 CPU seconds and 11.8 s after (the host thread 26.0 s before, 9.3 s at the end). The full match (package `mods/hvm` at commit `8ed352bc`, the package of the first measurement: 891,434 records, 26,087 ticks) with the exclusive lock (load 16 and 15 from jobs outside the lock): 136.8 s before, 53.3 s after (2.6 times); without the lock at a load of 10: 170.9 s before, 67.3 s after. Re-measured on the tree `ba3805e8` plus this repair (package `mods/hvm` at commit `9b04198a`: **555,763 records, 15,398 ticks**, the same for the old build `6b96b82d` and the new one): exclusive lock, load 6: 78.1 s before, 33.5 s after (2.3 times); user CPU 361 s and 112 s. An idle run was NOT RUN. The host thread was 100 percent busy, 80 percent of it `audit_state`.
What was built (each step proved with the match of `mods/hvm` at commit `8ed352bc`: 6,000 ticks `AUDIT OK: 173572 records` before and after; full match 891,434 records, 26,087 ticks, as before; on the package `9b04198a` the full match is 555,763 records, 15,398 ticks, before and after):

1. **A state is a handle** (`AuditState` is an `Arc` of `AuditBody`; `Deref`, and `DerefMut` copies a shared body). A clone is a count. About 25 places in the tests of other lanes (`turts_pack/tests`, `turts_server/tests`) needed a `.clone()`, `.as_ref()` or one `&mut *state` where they moved a field out of a state or held two fields at once.
2. **The audit builds a state only when the world was written** (`economy/world_mark.rs`, `transaction::current_state`). After each build the trail keeps the state and a mark of the world: the change tick, the number of resources, the entity count of each table.
   The question "was anything written since the mark?" asks the change tick of every resource and of every column of every table (no list of what the state reads: a new component is covered; one `unsafe` read of a tick, with its safety text),
   and over-reports (a write of an equal value says written; that costs a build, never a wrong state). The trail itself and the resources of the engine and of the host (`bevy_`, `turts_server::`) are not asked about.
   **Soundness check:** `TURTS_AUDIT_VERIFY_REUSE=1` builds a new state at each reuse and stops the process on a difference with the fields. Runs: hvm 2,500 ticks, `showcase_economy` 1,500 ticks and `showcase_combat` (`engine_audit_share.rs`): no difference.
   Red: the question forced to "unchanged" stops the process in tick 1 ("the reused audit state differs from a new one in tick 1: fields [/economy/tick]").
   A first version that reused the state when no system had run since the build was wrong (a test log had a write between two operations with no system); the question of the change ticks is the repair.
3. **The log writes a state once** (`StateRing`, `LogElider`, `AuditState::wire`). The sink keeps the last 64 states, the most recent first; a state of a record that is in the ring is written as `"same_as_state": place` (a body with no rows: about 1 KB, against about 30 KB),
   and the reader keeps the same list and puts the state back. The sink says what to leave out (the marker, the catalog, the columns) in the handle (`Wire`) and changes no body, so a body that two records hold is never copied. The states that the ring lets go are freed by a coder thread.
4. **Less work in a state:** the rows of the unit orders of the world view were built and thrown away (`world_view_rows(.., false)`); the gather system copied the catalog for each gatherer and each tick (once for the tick now); a write of the ledger or of the weapons
   that changes no row no longer moves their change tick (`overlay_changes`, `ledger_changes`: the same values, fewer writes); the unit types, the compiled durations and the sight rows are built again only when their resource has a new change tick (`views::cached_rows`).
5. **The validator:** `clock_continuous` (no copy of a state when the state is the model state; the message with the diff of two JSON values was built for each probe and thrown away); the state rules (`paid::validate_state`, `validate_operating_state`) run once for a state that two operations share;
   the coders read the text as `&str` (one UTF-8 check for the line, none for each string).

Numbers and the next cost: `docs/measurements/audit-speed.md`, section "lane audit6".

**Age of the mark (repair of the review).** A mark that is more than Bevy's `MAX_CHANGE_AGE` world ticks old cannot tell a write after it from the mark (Bevy clamps both ages to one number), so `WorldMark::unchanged` says "written" for it (`mark_is_too_old`; test `a_mark_older_than_the_range_of_the_change_ticks_is_too_old`, red when the limit is off by one). A mark older than 2^32 ticks wraps and is not seen by an age check. It does not arise: the reviewer measured about 147 world ticks for each tick of the simulation, and the write of the `Tick` resource makes the next capture of each tick build a new state, so a mark lives about 150 world ticks (32 million ticks of the simulation, about 19 days at 20 ticks each second, would be needed to wrap, with no build in between). The reading of the ticks uses the safe `Table::get_changed_ticks_slice_for`; the only `unsafe` is the read of a `Tick` out of its `UnsafeCell`, with its safety text in `world_mark.rs`.

**The limit, stated plainly (repair of the review).** The reuse sees a write only when the write leaves a change tick. **Without the verify mode, a write with no change tick is not seen**: the audit reuses the state from before the write, as if the world was not written. The ways to write with no tick are `Mut::bypass_change_detection`, a component in a `SparseSet`, a `NonSend` resource, and a cell, a mutex or an atomic in a component or a resource. The reviewer's probe (one credit added through `bypass_change_detection` after an operation, hvm 1,500 ticks) gave `AUDIT OK` with the reuse and `AUDIT FAILED` (record 2167) on the build before it. Nothing in `turts_sim` writes that way today. Three guards keep it so:

1. **A scan** (`crates/turts_checks/tests/change_ticks.rs`) refuses, in the production code of `crates/turts_sim/src`, the name `SparseSet` (also in an attribute), `bypass_change_detection`, `NonSend`, `NonSendMut`, `NonSendMarker` and the non-send resource calls, and a `Cell` of std, `RefCell`, `UnsafeCell`, `OnceCell`, `OnceLock`, `Mutex`, `RwLock` or `Atomic*` in a type that derives or implements `Component` or `Resource` (also through a type of the crate that holds one). Each pattern has a fixture that must be red (`every_pattern_has_a_fixture_that_the_scan_finds`); a planted `bypass_change_detection` and a planted `Resource` with a `Mutex` in `terrain/navigation.rs` turned the scan on the tree red (run), and the tree is green. The list of exceptions (`ALLOWED`, each with its reason) has two entries: `GroundSupportCache` (a cache of the read-only phase capture: a miss is exact, no audit state reads it) and the engine fault below. A stale entry fails `each_allowed_exception_still_matches_something`. The scan reads names, not types: it does not see a write that a macro hides, an alias, or a raw pointer. The first run found one more holder of a cell that was not an exception: a field `#[cfg(test)]` of `UniformGrid` (an atomic for tests only), which the scan now leaves out as test code.
2. **The audit tests run a second time with the verify mode** (`bash scripts/qa/audit_verify_reuse.sh`, the step "Audit tests with the reuse of states checked" of the job `check` in `.github/workflows/ci.yml`): `engine_audit`, `engine_audit_stream`, `engine_audit_research`, `engine_audit_terrain` and `engine_audit_share` of `turts_server`, release, with `TURTS_AUDIT_VERIFY_REUSE=1`. It finds what the scan cannot see. Time on this machine, tests already built: 88 s without and 93 s with the verify mode (the tests are mostly paced by the clock; `engine_audit_stream` 11.6 s to 15.5 s, `engine_audit_share` 4.5 s to 5.4 s). The CI job adds about that, plus the build of the test targets that the step `Test turts_server` has built already. The command for a developer is the same script (`bash scripts/qa/audit_verify_reuse.sh`; an argument goes to the test binaries). Also: the full match of `mods/hvm` (package `9b04198a`) with the mode on: 555,763 records, 15,398 ticks, `AUDIT OK`, as without it (66 s on a machine at load 10, against 33 s).
3. **A permanent red proof of the verify mode** (`engine_audit_share.rs` `a_write_behind_the_change_detection_stops_the_verify_mode`). The engine fault `unstamped_write` (`faults.rs`, feature `test-probes`) adds one to the first balance of the ledger through `bypass_change_detection` in tick 30, after an operation. With the mode on the host stops with "the reused audit state differs from a new one in tick 30: fields [/economy/…]". The clean twin of the match passes. This is the one write of `turts_sim` that bypasses the change tick, and the scan lists it as an exception.

**The restore of a log (repair of the review).** A marker `same_as_state` now carries the tick of the state that it names (`same_as_tick`); the reader checks it against the state that it recalls, so one lost record, which puts the list of the reader out of line with the sink, is an error ("a record of the log is lost, or the list of the reader is out of line"). `restore_catalogs` returns an error for a slice that does not start with the `Initial` record and has something left out (a state by its place, the columns of the terrain, the catalog); a slice with nothing left out, and an empty one, are fine. A log that is read in batches keeps a `LogRestorer` between the batches (`a_log_read_in_two_batches_restores_like_the_whole_log`); the live reader of `turts_server/tests/economy.rs` reads the file from its first byte each time, so it restores from the `Initial` record with an empty list, as the sink did, and it passes the error on. A log with markers that have no tick (none was written outside this lane) is read without the check. Old logs validate as before.
