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
- **Checked again (lane-game, 2026-11-29, engine API 0.2.23): both earlier reports are true, each for its own field.** With
  `start_order` on the ten villager placements and the old profile (no variation, 16 units to attack), a bot against bot match
  had no result in 60,000 ticks (seeds 1 and 2). With `spawn_order` on the villager unit type, the same match ended at tick 25,277
  (slot 1 won). **Item 8 below tried `start_order` in Holdfast and then withdrew it (probe red). Holdfast keeps idle start villagers, so this item stands.**
- Reverse by: add `spawn_order` or `start_order` to the Holdfast data and run the bot-against-bot probe.


## Game calls of the release packages (2026-11-29, lane-game)

Status of every item in this section: **orchestrator decision, CEO may reverse.** The Game Director was not available. Each call
uses the common answer of shipped games. Package data only: no crate code changed. Two test files changed because their expected
text came from the shipped package (named in each item).

### 8. Holdfast: the computer plays a little differently each match (the start-order call was made, measured, and WITHDRAWN)

**Reversal (orchestrator decision, 2026-11-29, CEO may reverse).** The call "villagers start at work" (`start_order`) was built and measured. It was withdrawn
because the cold-play first-click probe went red (see "Open problem" below) and that probe is a gate the CEO kept; it is not changed while the CEO is away.
Holdfast keeps IDLE start villagers (Age of Empires 2 practice), with the hint line and the idle-villager alert. The ten `start_order` fields are removed from `mods/holdfast/maps/field.ron`.
The hints are: "Drag a box around your villagers, then right-click a tree stand.", then "Select the castle, then right-click a tree stand: new villagers go there.", then "With the castle selected, press V to train a villager."
The F1 guide text is the old text. The bot `variation`, 7 villagers, `min_units: 24` and the army targets 14, 9 and 8 stay. The F1 panel height 416 stays.
**Proposal for the CEO (option a), not built:** change the probe so that it re-reads the unit place just before the click and accepts the unit under the pointer. Then start orders can come back.
New numbers with idle start villagers (merged with `release/v1`, API 0.2.24; same method as below; no profile change was needed):
- Seeds 1 to 16, bot against an idle side: first attack at tick 6660 to 8949 (5.6 to 7.5 minutes); the idle side loses at tick 8007 to 10332 (6.7 to 8.6 minutes); all 16 are inside the limits (5 to 8 and 6 to 11 minutes).
  Per seed (first attack/end): 1: 8713/10127, 2: 6660/8158, 3: 7831/9335, 4: 7803/9002, 5: 6731/8052, 6: 8949/10332, 7: 7040/8277, 8: 6668/8007, 9: 7382/8692, 10: 7461/8753, 11: 7944/9244, 12: 7429/8810, 13: 6668/8063, 14: 7793/9063, 15: 7984/9430, 16: 8080/9562.
- Bot against bot, seeds (s, s+100), s = 1 to 32, stop at 60,000 ticks: 27 of 32 ended (no result: seeds 1, 4, 12, 15, 27); 28 different end ticks (the 5 no-result matches count as one value); ended matches last 10,941 to 46,863 ticks.
  Seeds 1 to 8 with (s, s+8): 6 of 8 ended (no result: seeds 1 and 4). The cause of the no-result matches is the one named below (the bot economy sees only near stands).

The text below is the record of the withdrawn start-order measurement (start orders on). Its numbers do not describe the shipped package.

### 8a. The withdrawn start-order measurement

- Industry practice: shipped computer players vary the start of a build step, the size of the first attack, and the choice
  among equal targets (StarCraft, Age of Empires 2, Warcraft 3). StarCraft 2 workers start mining (2015 and later); Age of Empires 2
  starts them idle. The call: StarCraft 2. A new player sees the economy work in the first second. The hint line then teaches the next step.
- What changed (`mods/holdfast`) in the withdrawn state: `start_order` (gather, `NearestNode`) on the ten villager placements, equal for both slots; manifest
  `engine_api` `^0.2.23`; `bots/opponent.ron` has `variation: (start_delay_ms: 30000, squad_size_percent: 18, choose_ties: true)`,
  seven villagers (was five), `min_units: 24` (was 16) and army targets 14, 9 and 8 for the last three rows (was 10, 7, 6). The slot data stay equal.
  The first hint is now "Your villagers cut timber. Select the castle and press V to train more." The second hint teaches the stand rally.
  Test changed (kept): `crates/turts_pack/tests/producer_weapon.rs` (expected `engine_api` text, now `^0.2.24` after the merge). `start_orders.rs` is back to the `release/v1` file.
- Why the old profile had no result (traced in a variant match, tick log): both armies leave at the same time, meet in the middle and kill each other; the next waves repeat
  it until the near tree stands are empty (about 27 to 29 minutes) and both sides have fewer units than they need to attack. The villagers of the bot
  do not see the middle stands, so they cannot go on. A larger variation breaks the symmetry. This is a property of the bot profile, not of the engine.
- Numbers (release build, `--max-speed`, scratch copy with `start_when: MatchRunning` and an idle profile for the other slot; the first attack is the first
  tick when an army unit is within 8 map units of a unit of the idle side, from `--tick-log`). Seeds 1 to 8, the bot is slot 0:
  | Seed | First attack (tick) | Idle side loses (tick) | Bot against bot, seeds (s, s+100) | Bot against bot, seeds (s, s+8) |
  | --- | --- | --- | --- | --- |
  | 1 | 8145 | 9339 | 27056 | 17121 |
  | 2 | 6396 | 7681 | 11786 | 11535 |
  | 3 | 7399 | 8718 | 20113 | 34347 |
  | 4 | 7041 | 8289 | 17723 | 17269 |
  | 5 | 6457 | 7847 | no result in 60,000 | 12119 |
  | 6 | 8395 | 9771 | 51546 | 20740 |
  | 7 | 6958 | 8124 | 49738 | 15768 |
  | 8 | 6418 | 7811 | 11698 | 13118 |
  The first attack is at 5.3 to 7.0 minutes (the limit was 5 to 8); the idle side loses at 6.4 to 8.1 minutes (the limit was 6 to 11); 8 different end
  ticks in each column. Over seeds 1 to 32 (pairs s, s+100) 30 matches ended (no result: seeds 5 and 20); over seeds 33 to 64, 25 of 32. Over 64 idle runs
  (seeds 1 to 64), 2 first attacks came a little before the 5 minute limit (tick 5771 and 5921, seeds 50 and 49, which is 4.8 and 4.9 minutes); the other 62 are inside 5 to 8 minutes. **Not solved:** about one match in seven
  of bot against bot (9 of 64) still has no result in 60,000 ticks (50 minutes). The cause is the economy of the bot: the node list that a bot gets holds only the stands that its slot sees now (`crates/turts_server/src/bots/projection.rs:214` to `216`, `node_visible`), and no unit of the bot looks at the middle stands, so its villagers stand idle when the near stands are empty. A human can always end such a match.
  I found no profile value that removes it and keeps the first attack after 5 minutes: the two goals pull the army size in opposite directions. The engine capability that would
  fix it is a bot economy that sends villagers to a stand it remembers; that needs a decision (not made here).
- **Problem, decided: option (b) (see the reversal at the top of this item). The cold-play first-click probe is RED with start orders.** On the committed tree the probe
  `first-click` fails at 1280x720 (3 of 7 clicks) and at 1024x768 (4 of 7); the probe `buttons` passes. Control: the same probe on the
  parent commit (villagers idle, `32ab729f`) passes 7 of 7 at 1280x720. Cause: the probe reads the centre of a unit, takes a
  screenshot, then clicks (`tests/browser/cold-probe.js:336` to `340`). A working villager walks to the castle and back, and three
  villagers stand on one stand and overlap on the screen, so the click hits empty ground or the neighbour (selection `[]` or `[4]`).
  A spread of the start orders over the two near stands (3 and 2 villagers) did not fix it (2 of 7 failed), so it was not kept.
  Options: (a) keep the start orders and change the probe (read the unit again just before the click, retry once); this touches a QA instrument
  that the CEO kept (pixels-only driver rule), so it needs the CEO; (b) remove the ten `start_order` fields (the probe passes again; the hint line
  and guide text then need the old wording and the bot numbers above need a new measurement); (c) start only some villagers at work. I did not choose: the call in this
  item is the CEO's own (item 2 of the task), the gate is the standing rule.
- Also: the F1 guide panel was 440 pixels high and covered the end of the hint line at 1280x720; it is now 416. The hint and the guide text were
  checked in screenshots at 1280x720 and 1024x768 (the hint is inside its box, the guide text ends above its Close button).
- Audit gap (not blocking the game; the test now builds a copy of the map with one start-order villager): the economy audit refuses a host forfeit while villagers work (`crates/turts_audit/src/replay.rs:9326`);
  the test `a_disconnect_forfeit_with_working_villagers_validates` in `crates/turts_server/tests/engine_audit.rs` is `#[ignore]` and shows it.
- Reverse by: remove the `variation` row; restore the old profile numbers (git history of `mods/holdfast`).

### 9. Outpost: a person can win by the hill

- Industry practice: king of the hill (Age of Empires 2) and capture points (Company of Heroes): the point can be contested, the time counts only
  while one side is alone on it, and the hold time is long enough that one early unit does not decide the match.
- What changed (`mods/outpost`): the hold time is 180 seconds (was 60; one `hold_seconds()` function in `scripts/main.rn`, used by every text); the key
  buildings and the barracks moved away from the hill so that a unit that stands on the hill does not shoot a key building by itself
  (slot 0 barracks (11, 9), beacon (7, 27); slot 1 barracks (45, 27), beacon (49, 9)); the bot has a `variation` (10 seconds late, 20 percent) and its first squad is
  6 units (was 4; manifest `^0.2.23`). The hill is unchanged: centre (28, 18), radius 5, 21 map units from each headquarters. The count already stopped and restarted from 0 when a unit of the other team was in the circle.
  The bot reaches the hill after 2.2 to 2.5 minutes and fights there. It cannot win by the hill in the first 3 minutes: the count needs 180 seconds alone. Tests changed: the A13 tests in
  `crates/turts_server/src/script_host_tests.rs` (60 to 180 seconds).
- Why the old rule failed: with the old beacon at (17, 22) and the old barracks at (13, 10), every unit on the hill saw an enemy key building within its
  acquire range (12 to 14) and went to kill it, so a "hill" match ended by a key building; and 60 seconds was less than the time the bot needs to arrive.
- Numbers (release build, `--max-speed`; the person is a scripted player on slot 0: a command script gives the economy orders (one worker gathers, two more villagers,
  a lancer about every 150 ticks) and a script in the scratch copy sends all lancers to the hill at the tick "go" and again every 5 seconds; the bot is slot 1; seeds 1 to 8):
  | Scripted player | Result for the eight seeds |
  | --- | --- |
  | does nothing | the bot wins by a key building at tick 9977 to 10622 (8.3 to 8.9 minutes), 8 of 8 |
  | one worker stands on the hill from tick 75 | the same as above, 9997 to 10585: one unit does not decide it, 8 of 8 |
  | builds an army, goes to the hill at tick 2400 (2 min) | wins by the hill at tick 8202 to 8662 (6.8 to 7.2 minutes), 8 of 8 |
  | same, goes at tick 3600 (3 min) | wins by the hill at 8562 to 9342 (7.1 to 7.8 minutes), 8 of 8 |
  | same, goes at tick 4800 (4 min) | wins by the hill at 8802 to 10862 (7.3 to 9.1 minutes), 8 of 8 |
  | bot against bot, seeds (s, s+100) | ends by a key building at tick 4727 to 6948 (3.9 to 5.8 minutes), 8 of 8; no match ended by the hill |
  The limits were: a person with an army wins in 5 to 12 minutes (6.8 to 9.1 minutes here); a person who does nothing loses (8.3 to 8.9 minutes); the bot does not win by the hill in the first 3 minutes (it never won by the hill).
  The scripted player is a simple proxy for a person: it does not defend or react. A real person still has to be tested.
- Reverse by: set `hold_seconds()` to 60 and restore the old positions (git history of `mods/outpost`).

## Decisions after the bot memory work (2026-11-29, orchestrator decision, CEO may reverse)

- **A harvest goes on at a stand that is out of sight.** A gather order on a stand that the slot saw before is
  accepted, and a running gather cycle is not interrupted when the stand leaves sight. The engine judges such a
  stand by the last seen amount, never by the live amount. Why: a traced stall (seed 5) showed loaded workers that
  stopped with 10 wood each when their stand left sight. Industry: Age of Empires 2 lets a player send villagers
  to explored trees in the fog. Code: `crates/turts_sim/src/visibility.rs` (`node_known`),
  `crates/turts_sim/src/economy/gather.rs`. No API version change.
- **Known limit, not repaired:** 1 of 64 computer-against-computer Holdfast matches has no result (seed 59): every
  stand that both bots know is empty, both have fewer credits than a villager costs, and one army waits for a
  size it cannot reach. A match with a person is not affected, because the computer attacks the person. Options
  for later: a squad rule that attacks after a patience time; a bot that scouts for stands; more stands in sight
  of each start.
