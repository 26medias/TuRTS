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

Limits (open): the audit does not accept a player `Repair` order (`validate_order_policy`) nor the walk of an automatic repair (the scenario puts the medic next to its target); a construction that was held for lack of
room and is placed later (phase `Construction`) is checked for its accounting only, so its time and cost after research are not compared; `MoveSpeed` and `WeaponRange` are upper bounds; a gatherer whose rate
changes for the first time loses less than one item of carried fraction (the carry counts in items for an authored whole rate and in thousandths for a changed rate; the engine does not convert it, and the audit does the same);
the streaming audit still refuses terrain (the terrain pass reads the whole log: not small).
