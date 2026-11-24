---
name: m6-utilities-review
description: M6 underground utilities review (branch codex/m6-underground-utilities, fc16df8e..9bfd9e6e) - verified defects, test gaps, build traps
metadata:
  type: project
---

Verified 2026-11-16 in /home/julien/Projects/TuRTS-m6-utilities.

- Duplicate pair hole: route `Split{S, p}` + an endpoint of S (Port or Node) is accepted and charged;
  the split half and the new segment join the same two ends (route.rs step 4 checks only
  Existing+Existing, before materialize). Probe output: pairs [Node2-Port2, Node1-Node2, Node2-Port2].
- Production commands run in `drain_commands` (FixedPreUpdate Commands, after advance_tick), so
  `owner_view_changed_tick == batch.tick` holds for live routes. Tests apply commands between
  ticks with `apply_command`, so their changed tick is one less than the next batch tick.
- Server utility wire tests cover only `PermittedBaseline::patch`; `export_utilities::delta`
  (AllVisible / `export_observation::delta` path) has no test.
- Removing the Network skip in `Contribution::of` fails boot loudly (IntegrityViolation), so a
  Network leak into slot supply cannot pass silently.
- tests/browser/utilities.js has role `instrument`, not `driver`; it reads turts_scene/turts_ui.

**Why:** a later M6 repair check needs these anchors.
**How to apply:** for a scratch copy build outside git, use plain cargo with CARGO_TARGET_DIR in
the scratchpad plus the PKG_CONFIG_PATH/PKG_CONFIG_SYSROOT_DIR from ~/.codex/bin/turts-cargo
(else alsa-sys fails). Do not mutate the shared tree: other sessions run workspace tests there.
