#!/usr/bin/env bash
# Build both public binaries, verify the Task 15 process-test selector, then run
# process acceptance serially in release mode. T5 is checked from that run,
# with an exact-test fallback when a selector excludes it.
set -Eeuo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${ROOT}/target/mc-t10}"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"

log_dir="${M3_ACCEPTANCE_LOG_DIR:-${ROOT}/target/m3-evidence/t16-builder/acceptance/$(date -u +%Y%m%dT%H%M%SZ)}"
mkdir -p "$log_dir"
# A failed command must never leave the CI log empty. The ERR trap names the line, the status and
# the command. `run_logged` prints the tail of the log of a step whose output goes to a file.
trap 'printf "acceptance.sh: line %s: exit %s: %s\n" "$LINENO" "$?" "$BASH_COMMAND" >&2' ERR
run_logged() {
  local log="$1"
  shift
  local status=0
  "$@" >"$log" 2>&1 || status=$?
  if [[ "$status" != 0 ]]; then
    printf 'step failed with exit %s: %s\n--- tail of %s ---\n' "$status" "$*" "$log" >&2
    tail -n 60 "$log" >&2
    printf -- '--- end of %s ---\n' "$log" >&2
    return "$status"
  fi
}
retain_f11_artifacts() {
  local source="$CARGO_TARGET_DIR/tmp/f11-m3-private-research"
  local destination="$log_dir/f11-evidence"
  if [[ ! -d "$source" ]]; then
    printf 'F11 artifact directory missing: %s\n' "$source" >&2
    return 1
  fi
  mkdir -p "$destination"
  cp -a "$source/." "$destination/"
  local server_evidence="$destination/server-process"
  local server_dir_file="$server_evidence/server-source-directory.txt"
  if [[ ! -f "$server_dir_file" ]]; then
    printf 'F11 spawned server directory marker missing: %s\n' "$server_dir_file" >&2
    return 1
  fi
  local server_dir
  server_dir="$(cat "$server_dir_file")"
  case "$server_dir" in
    "$CARGO_TARGET_DIR"/tmp/server_*) ;;
    *) printf 'F11 server directory is outside the private target tmp root: %s\n' "$server_dir" >&2; return 1 ;;
  esac
  if [[ ! -f "$server_dir/server.log" ]]; then
    printf 'F11 server log missing in identified server directory: %s\n' "$server_dir" >&2
    return 1
  fi
  cp -a "$server_dir/." "$server_evidence/"
  printf 'server_source_directory=%s\nretained_server_log=server-process/server.log\n' "$server_dir" > "$destination/server-directory-provenance.txt"
  git -C "$ROOT" diff --binary HEAD > "$destination/source.diff"
  {
    printf 'source_head=%s\n' "$(git -C "$ROOT" rev-parse HEAD)"
    printf 'source_branch=%s\n' "$(git -C "$ROOT" branch --show-current)"
    printf 'source_status_begin\n'
    git -C "$ROOT" status --porcelain=v1
    printf 'source_status_end\n'
    printf 'source_diff_sha256='
    sha256sum "$destination/source.diff" | cut -d ' ' -f 1
    printf 'command=cargo test --release -p turts_server --test m3_process -- --ignored --test-threads=1 --exact f11_private_research_coordinator_releases_ordered_opponent_move_and_health_trace\n'
    printf 'binary_hashes_begin\n'
    for binary in "$CARGO_TARGET_DIR/release/turts_server" "$CARGO_TARGET_DIR/release/turts_client"; do
      if [[ -f "$binary" ]]; then sha256sum "$binary"; fi
    done
    find "$CARGO_TARGET_DIR/release/deps" -maxdepth 1 -type f -name 'm3_process-*' -perm /111 -print0 | sort -z | xargs -0 -r sha256sum
    printf 'binary_hashes_end\n'
  } > "$destination/provenance.txt"
  find "$destination" -type f ! -name artifact-sha256.txt -print0 | sort -z | xargs -0 -r sha256sum > "$destination/artifact-sha256.txt"
  printf 'F11 artifacts retained at %s\n' "$destination"
}

run_cargo_test() {
  local label="$1"
  local expected="$2"
  shift 2
  local log="$log_dir/$label.log"
  if ! cargo test --release "$@" 2>&1 | tee "$log"; then
    printf 'cargo test failed: %s (log: %s)\n' "$label" "$log" >&2
    return 1
  fi
  if [[ "$expected" == exact ]]; then
    if ! grep -Eq '^test result: ok\. 1 passed; 0 failed; 0 ignored;' "$log"; then
      printf 'expected exactly one passing test and no failures: %s (log: %s)\n' "$label" "$log" >&2
      return 1
    fi
  else
    if ! grep -Eq '^test result: ok\. [1-9][0-9]* passed; 0 failed;' "$log"; then
      printf 'expected at least one passing test and no failures: %s (log: %s)\n' "$label" "$log" >&2
      return 1
    fi
  fi
}

cargo build --release -p turts_server
cargo build --release -p turts_client
run_cargo_test unit_boot aggregate -p turts_server --test unit_boot -- --ignored --test-threads=1
run_cargo_test hello aggregate -p turts_server --test hello -- --ignored --test-threads=1
run_cargo_test connection_end aggregate -p turts_server --test connection_end -- --ignored --test-threads=1
run_cargo_test acceptance aggregate -p turts_server --test acceptance -- --ignored --test-threads=1 "$@"
t5_passes=$(grep -Ec '^test t5_convergence \.\.\. ok$' "$log_dir/acceptance.log" || true)
if [[ "$t5_passes" == 1 ]]; then
  {
    printf 'source_log=acceptance.log\n'
    grep -E '^test t5_convergence \.\.\. ok$|^test result:' "$log_dir/acceptance.log"
    printf 'named_test_pass_count=1\n'
  } > "$log_dir/t5_convergence.log"
elif [[ "$t5_passes" == 0 ]]; then
  run_cargo_test t5_convergence exact -p turts_server --test acceptance -- --ignored --test-threads=1 --exact t5_convergence
else
  printf 'expected exactly one passing t5_convergence in acceptance.log, found %s\n' "$t5_passes" >&2
  exit 1
fi
listing=$(cargo test --release -p turts_server --test economy -- --list)
required=(
  e8_commands_are_authoritative_and_acked
  e9_two_owners_late_join_and_output_lifecycle
  e9_loss_and_small_buffer_converge
  e10_cedar_uses_public_pack_and_boot
)
for name in "${required[@]}"; do
  if ! grep -Eq "^${name}: test$" <<<"$listing"; then
    printf 'missing Task 15 process acceptance test: %s\n' "$name" >&2
    exit 1
  fi
done
selected=$(grep -Ec '^(e8_commands_are_authoritative_and_acked|e9_two_owners_late_join_and_output_lifecycle|e9_loss_and_small_buffer_converge|e10_cedar_uses_public_pack_and_boot): test$' <<<"$listing")
if [[ "$selected" != 4 ]]; then
  printf 'expected exactly four Task 15 process acceptance tests, found %s\n' "$selected" >&2
  exit 1
fi
for name in "${required[@]}"; do
  run_cargo_test "$name" exact -p turts_server --test economy -- --ignored --test-threads=1 --exact "$name"
done
listing_m3=$(cargo test --release -p turts_server --test m3_process -- --list)
if ! grep -Eq '^f11_private_research_coordinator_releases_ordered_opponent_move_and_health_trace: test$' <<<"$listing_m3"; then
  echo "missing Task 16 F11 process acceptance test" >&2
  exit 1
fi
selected_m3=$(grep -Ec '^f11_private_research_coordinator_releases_ordered_opponent_move_and_health_trace: test$' <<<"$listing_m3")
if [[ "$selected_m3" != 1 ]]; then
  printf 'expected exactly one F11 process test, found %s\n' "$selected_m3" >&2
  exit 1
fi
f11_status=0
TURTS_SERVER_EVIDENCE_DIR="$log_dir/f11-evidence/server-process" run_cargo_test f11_private_research exact -p turts_server --test m3_process -- --ignored --test-threads=1 --exact f11_private_research_coordinator_releases_ordered_opponent_move_and_health_trace || f11_status=$?
retain_f11_artifacts || f11_status=1
if [[ "$f11_status" != 0 ]]; then exit "$f11_status"; fi
run_cargo_test command_script exact -p turts_server --test command_script -- --ignored --test-threads=1 --exact command_script_moves_acme_unit_at_fixed_tick_without_a_client
run_cargo_test mc_group aggregate -p turts_server --test mc_group -- --ignored --test-threads=1
run_cargo_test solo_process aggregate -p turts_client --test solo_process -- --ignored --test-threads=1
run_cargo_test background_pace exact -p turts_client --test background_pace -- --ignored --test-threads=1 --exact a_client_updated_each_100_ms_keeps_pace_with_the_server
run_cargo_test det1 exact -p turts_server --test det1 -- --ignored --test-threads=1 --exact det1_fixed_tick_muster_script_is_equal_through_tick_400_and_has_neighbour_work
run_cargo_test el1 exact -p turts_server --test el1 -- --ignored --test-threads=1 --exact el1_muster_movement_and_queued_gather_validate_every_captured_tick
run_cargo_test mc_kill_replica exact -p turts_server --test mc_kill_replica -- --ignored --test-threads=1 --exact ordered_attack_kill_reaches_the_owner_replica_without_a_resync
run_cargo_test mc_reorder_stall exact -p turts_server --test mc_reorder_stall -- --ignored --test-threads=1 --exact a_server_stall_of_0_6_s_makes_no_resync
run_cargo_test p8_one_flush_order exact -p turts_net_lightyear --features spike --test spike -- --ignored --test-threads=1 --exact p8_one_flush_reorders_deltas_by_size
MC_HD1_NATIVE_REFERENCE_DIR="$log_dir/hd1-native-reference-run" run_logged "$log_dir/hd1-native-reference.log" scripts/hd1-native-reference.sh
run_cargo_test hd1_c195 exact -p turts_client --test hd1 -- --ignored --test-threads=1 --exact same_tick_double_group_recall_reprojects_the_following_world_target
