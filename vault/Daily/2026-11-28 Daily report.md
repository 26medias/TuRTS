---
type: daily
date: 2026-11-28
tags: [turts, release-1, ceo-report]
---

# Daily report, 2026-11-28

## CEO decision

Finish line for release 1: one browser game at a public URL, moddable by data packages, and compatible with a
later Steam release. The specs and plans do not bind the build.
Record: [[Decisions/2026-11-28 Finish line - one browser game, moddable, Steam later]].

## Result (branch `release/v1`, from main 7f18c456; not pushed, not merged)

- **Public match host** (`scripts/host/`): a landing page with one card for each game, "Play against the
  computer" and "Play with a friend", one `turts_server` process for each match, a secret token in each match
  address, a Caddy file and a systemd unit. 43 tests; browser joins through the proxy on this computer.
- **Modder path**: `docs/modding/guide.md`, `mods/template`, and the proof game `mods/outpost` made from the guide.
- **Packer**: warnings for unlisted files and HUD gaps; refusals for bad colours, bad Format texts and unknown bot
  factories. All 17 packages pack.
- **Server**: the match result in `--stats`, `--exit-at-match-end`, `--max-speed` (an Outpost bot match in 0.77 s,
  same end tick as in real time).
- **Release game** `mods/holdfast`: standard RTS screen layout, closer camera, 128 x 96 map, fog of war, a damage
  triangle, a computer that attacks in waves. One scripted win (8:50) and one loss by doing nothing (7:50).
- **Steam later**: the native client joined a Skirmish match and an Outpost match through the match host.

## Not done

- A real domain with TLS (needs a domain name and the CEO's approval for one VM).
- The readiness probes (`docs/qa/cold-play.md`) on Holdfast; no play request to the CEO before they pass.
- Sound files, surrender, shared rematch; Holdfast gives slot 0 more start resources than slot 1 (unfair for two people).
- The full gate set and the acceptance run on `release/v1`.

## In work at the end of the session

Rally on a resource makes new villagers gather; the missing glyph in unit labels.

## Lessons

- `main` had more than the milestone list showed (lobby, tunnel hosting, fog, bots). The gap was product, not engine.
- Two agents killed processes of other agents with a name-pattern `pkill`. Every brief now forbids it.
