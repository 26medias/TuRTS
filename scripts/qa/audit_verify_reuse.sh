#!/usr/bin/env bash
# The audit tests of turts_server with the reuse of audit states checked (spec 2026-11-29-audit-and-replay, section 12.2).
#
# The audit builds a new state of the world only when the world was written, and it learns that from the change ticks
# of Bevy. A write with no change tick (bypass_change_detection, a sparse set, a cell) is not seen, and the audit would
# reuse a stale state. crates/turts_checks/tests/change_ticks.rs keeps such writes out of turts_sim; this run finds
# what the scan cannot see: with TURTS_AUDIT_VERIFY_REUSE=1 the host builds a new state at each reuse as well and stops
# on a difference. It is slower than the same tests without it (the figures are in the spec section 12.2).
#
# Run it from the repository root. Release only (the tests start the server binary many times).
#   bash scripts/qa/audit_verify_reuse.sh
# The environment of the build (CARGO_BUILD_JOBS, CARGO_TARGET_DIR) is yours; an extra argument goes to the test
# binaries, for example a test name.
set -euo pipefail
export TURTS_AUDIT_VERIFY_REUSE=1
exec cargo test -p turts_server --release --locked \
    --test engine_audit --test engine_audit_stream --test engine_audit_research \
    --test engine_audit_terrain --test engine_audit_share \
    -- "$@"
