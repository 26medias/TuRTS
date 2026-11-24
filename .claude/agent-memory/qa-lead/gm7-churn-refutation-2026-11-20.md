---
name: gm7-churn-refutation-2026-11-20
description: Refutation runs of the GM7 churn root-cause report at 34b4d7df (trace-server/probe2): determinism, extra base fails, lossy experiments.patch
metadata:
  type: project
---

Refutation of `target/mc-evidence/gm7-churn-fable/REPORT.md` (base `34b4d7df`), test mode, 2026-11-20.
Logs: `/tmp/claude-1000/-home-julien-Projects-TuRTS/9000c47b-d0a3-4296-b331-40777bc7a57c/scratchpad/qa/` (may be cleared).

Verified by runs:

- Deterministic: CHURN_TRACE lines of trace-server, probe2 (no switch) and the fable `logs/trace1.log` are
  byte-equal (cmp) to measured 202. RTT 50 and RTT 100 rows are byte-equal (cmp), so the RTT 100 config
  fails at the same interval.
- Base fails more than once: with churn assert off, 300 measured intervals give churn < 20 at measured
  202, 203, 276, 277 (4 fails, 47 late lines of 400). Many intervals sit at 56/65/84 hides, so margin is thin.
- `TURTS_TEST_PREDICTIVE_OFF=1`: 0 late, 0 fails in 100 warm-up + 300 measured; other assertions held.
- Tick 6054 unit 554: MODEL_END advice == BODY_BEGIN raw (backward x 62.86 to 63.63); sweep accepted 63.468.
- `experiments.patch` is an rtk compact diff (no context, test hunk truncated, no `min` mode code). It
  cannot be applied. advprop was reconstructed by hand: GM2-narrow fails (large.1.3 at tick 5042), GM2
  browser passes; base passes both (247 s).
- The trace-server panic line is visibility_benchmark.rs:1332 (base assert 1300); source differs from the patch.

**Why:** a later GM7 fix must be judged on more than interval 202, and fable experiment rows are not reproducible.
**How to apply:** require 300+ measured intervals with 0 fails and a real `rtk proxy git diff` for any experiment claim.
