---
type: daily
date: 2026-11-29
tags: [turts, release-1, ceo-report]
---

# Daily report, 2026-11-29 (night session, the CEO away)

## CEO words of the day

- The Barracks buttons did not take a click at the first selection; after the repair: "It works now".
- "the 3D models, blocky fog, etc are good for dev, but that's absolutely not the asset quality we're gonna use for
  the actual game." "For the 3D assets, I'll subscribe to a 3D asset generator when we need it."
- The six placeholder voice lines: "sounds are good".
- Push of `release/v1`: yes. GCP: "Skip for now, that's the wrong gcloud account, and it's used by another agent right now."
- "I'm going to sleep so I'll be AFK, work without me". Goal set: "complete the game engine".

## Result (branch `release/v1`, pull request 5, not merged to main)

Fourteen lanes were built in separate worktrees and merged. All gates pass on 479073da: fmt, clippy, the wasm32
check, 222 test groups of the workspace, 29 of the server, the boundary check, the QA checks.

| Area | What exists now |
| --- | --- |
| Player-found defect | Root widgets of one layer stack in declaration order; lists and grids do not take the pointer |
| Bots | Start locations are public map facts; a squad searches them. No package needs a map-sight unit. Optional seeded variation |
| Scripts | Rune runtime on the server (`turts_script`), game operations and events in the simulation, the server host, messages and objectives on the wire (protocol 12), Outpost with a scripted "hold the hill" rule. Design gated with two lenses and one recheck |
| Match flow | Surrender with a question, defeat on disconnect after a grace time, the match host ends a match at the result, "Play again" |
| HUD | Idle-worker, construction-done and not-enough-funds alerts, hotkeys on train and build buttons, hints, a placement ghost with real refusal texts, notice lifetimes, a game title |
| Audio | Music playlist with its own slider, random voice lines with no repeat, voice cap, distance attenuation |
| Fog | A smooth edge and a time blend; presentation only |
| Solo play | `turts_client` with no options shows a menu and starts its own server as a child process; `scripts/package-desktop.sh`; "Back to menu" |
| Simulation | A building with a weapon and a producer; fractional gather rates with exact accounting; start orders and spawn orders |
| Audit and replay | Engine orders, surrender, forfeit and match end validate; `--record` and `--replay` (exit 0 or 1) |
| Documents | README, CLAUDE.md, the spec (0.9), the modder guide with a table of contents, the orchestrator decision record |

The engine API is 0.2.23 and the network protocol is 12.

## Probes on the merged build (b2fee185)

Holdfast and Outpost: first-click at 1280x720 and 1024x768 PASS, buttons PASS. The buttons probe first failed; the
cause was the probe (it could not see the "Surrender?" question), proven with real mouse runs, and repaired.

## Independent review (qa-lead, ran attacks): FAIL, repairs in work

- High: a script inside every budget froze a match (the state check built a path text for each node).
- High: no limit on units that a script spawns over time.
- Medium: the message serial told a slot how many private messages the other slot got; a surrender under a
  script-only victory rule left the winner with no result; scripted matches failed the audit validator.
- Low: symlinks out of the static folder; a fault counter that kept counting; two fault reports with no line; no
  request timeout in the host launcher.
- The build survived: loops, recursion, memory bombs, bad states, floods, edge values, forged commands,
  determinism (byte-equal logs over 20,002 ticks), the unsafe pointer, the host token checks.

## Orchestrator decisions made alone (the CEO may reverse each)

`vault/Decisions/2026-11-29 Orchestrator decisions during the night.md`. Added after the review: at most 16
script spawns a tick and 1,000 living script-spawned units a match; a forfeit applies "last team standing" under
every victory rule.

## Problems of the night

- The Data disk reached 100 %: seven debug target folders. I deleted finished caches (285 GB was one debug folder).
  Briefs now say release builds only and a 40 GB limit.
- Test browsers of several agents ran out of GPU memory (an LLM server holds 6.5 GB). Briefs now say one Chrome at a time.
- CI: the hosted runner got a shutdown signal in the T7 and M2 browser steps two times (infra). One real red
  test (a licence fixture that needed the network) is repaired.
- Two agents hit processes or ports of other sessions (a name-pattern kill, a fixed port). Briefs now forbid both.

## Final state of the session (95cd2268)

- All gates pass: fmt, clippy, the wasm32 check, 222 test groups of the workspace, 29 of the server, the boundary
  check, the QA checks. `scripts/acceptance.sh` passes on ef8f1895 (exit 0, 19 groups of process tests).
- The six readiness probes pass on the final build: Holdfast and Outpost, first-click at 1280x720 and 1024x768, buttons.
- The review repairs are merged. The reviewer checked them one time: PASS with findings; its three new items are
  repaired too (forfeit ordered before the script step; no lockout of the launcher; error text cut to a fixed size).
  Every script operation passes the audit. The limit of living script-spawned units is 600.
- The play folder `/home/julien/Data/work-dir/TuRTS/play-release1` is built from 95cd2268.

## Not done

- The public address (no gcloud account to use).
- Final art and sound (placeholder; the CEO supplies the 3D asset source).
- Holdfast does not use bot variation or start orders yet (game calls).
- Frame time of the smooth fog on a quiet computer.
