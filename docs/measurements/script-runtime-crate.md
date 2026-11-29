# Script runtime: cost of `on_events` on the crate alone (A11, crate part)

Recorded, not judged. Design: `docs/superpowers/specs/2026-11-29-script-runtime-design.md`, A11 and 14.1.
The server step measures the same call with the real world later.

## What was run

    CARGO_TARGET_DIR=<own target> cargo test --release -p turts_script --test measure -- --nocapture

The test is `crates/turts_script/tests/measure.rs`. The host is a mock with 1,000 units
(`tests/common/mod.rs`). The script (`BUSY` in the test) reads each `unit_destroyed` event, pays a bounty with
`game.add_balance` and asks `game.count_units` for every 20th kill. Events are Rune objects built for each call
(the time includes building them, converting the state both ways, and the state check). A batch is half kills,
a quarter `unit_spawned`, a quarter `production_completed`. 256 operations are kept; the rest are refused with `over_cap`.

## Numbers

Machine: this computer (Linux 7.0, release build, one thread). Not a benchmark machine; the GCP figure is not recorded here.

| Events in the call | Runs | p50 | p99 | max |
| --- | --- | --- | --- | --- |
| 16 | 2,000 | 16 us | 31 to 34 us | 59 to 103 us |
| 1,024 | 300 | 759 to 832 us | 1,029 to 1,226 us | 1,120 to 1,272 us |

The limit of the design (p99 of 1,024 events under 10 ms): met by a factor of 8 on this machine. The test asserts it in a release build.

Instructions: the template script (`mods/template/scripts/main.rn`) used 19,465 instructions for the 1,024-event batch (19.0 for each event),
under the 44,960 of the budget (4,000 plus 40 for each event). Found by binary search on the budget (`instructions_for` in the test).
