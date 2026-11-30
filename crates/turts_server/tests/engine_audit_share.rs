//! The audit builds a state of the world only when the world was written, and the log writes a state once
//! (`turts_sim::economy::world_mark`, `turts_audit::LogElider`). Each test runs the real server binary and names the
//! defect that makes it red.

mod support;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use turts_mod_runtime::pack::pack_files;

struct Run {
    code: Option<i32>,
    stderr: String,
}

fn files(root: &Path, here: &Path, output: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(here).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(root, &path, output);
        } else {
            output.insert(
                path.strip_prefix(root).unwrap().to_str().unwrap().into(),
                std::fs::read(path).unwrap(),
            );
        }
    }
}

/// `mods/<name>` packed with every computer profile set to start with the match.
fn pack_running(name: &str, dir: &Path) -> PathBuf {
    let root = support::mods_dir().join(name);
    let mut source = BTreeMap::new();
    files(&root, &root, &mut source);
    for (file, bytes) in source.iter_mut() {
        if file.starts_with("bots/") {
            *bytes = String::from_utf8(bytes.clone())
                .unwrap()
                .replace("start_when: HumanPresent", "start_when: MatchRunning")
                .into_bytes();
        }
    }
    let tar = dir.join(format!("{name}.tar"));
    std::fs::write(&tar, pack_files(&source).unwrap()).unwrap();
    tar
}

fn run_audited(dir_name: &str, tar: &Path, args: &[&str], verify: bool) -> Run {
    run_audited_with(dir_name, tar, args, verify, None)
}

/// `fault`: a value of `TURTS_ENGINE_FAULT` (the feature `test-probes` of `turts_sim`, on in the test build).
fn run_audited_with(
    dir_name: &str,
    tar: &Path,
    args: &[&str],
    verify: bool,
    fault: Option<&str>,
) -> Run {
    let dir = support::test_dir(dir_name);
    let http = SocketAddr::from(([127, 0, 0, 1], support::free_port()));
    let ws = SocketAddr::from(([127, 0, 0, 1], support::free_port()));
    let config = dir.join("server.ron");
    std::fs::write(
        &config,
        format!(
            "(\n    game_package: {:?},\n    http_listen: \"{http}\",\n    ws_listen: \"{ws}\",\n    public_url: \"http://{http}\",\n    tick_hz: 20,\n)\n",
            tar.display().to_string()
        ),
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_turts_server"));
    command
        .arg(&config)
        .args(["--max-speed", "--exit-at-match-end", "--audit"])
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if verify {
        command.env("TURTS_AUDIT_VERIFY_REUSE", "1");
    }
    if let Some(fault) = fault {
        command.env("TURTS_ENGINE_FAULT", fault);
    }
    let output = command.spawn().unwrap().wait_with_output().unwrap();
    Run {
        code: output.status.code(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

const ECONOMY: [&str; 6] = [
    "--bot",
    "0,showcase_economy:opponent,1",
    "--bot",
    "1,showcase_economy:opponent,2",
    "--run-ticks",
    "1500",
];
const COMBAT: [&str; 4] = [
    "--bot",
    "0,showcase_combat:opponent,1",
    "--bot",
    "1,showcase_combat:opponent,2",
];

/// The reuse changes no state: with `TURTS_AUDIT_VERIFY_REUSE` the host builds a new state at each reuse and stops
/// the process when the two differ. A match of the economy showcase (production, gathering, upkeep, power) and
/// the combat showcase (weapons, stun, conversion, a field) play through with the mode on. Red when a write
/// of the engine does not move a change tick (the reused state is then stale: the process stops with
/// "the reused audit state differs from a new one") or when the question of the world misses a kind of write.
#[test]
fn the_reused_states_equal_new_states_in_the_economy_and_combat_showcases() {
    let dir = support::test_dir("audit_share_verify");
    for (name, args) in [
        ("showcase_economy", ECONOMY.to_vec()),
        ("showcase_combat", COMBAT.to_vec()),
    ] {
        let tar = pack_running(name, &dir);
        let run = run_audited(&format!("audit_share_verify_{name}"), &tar, &args, true);
        assert!(
            run.code == Some(0) && run.stderr.contains("turts_server: AUDIT OK:"),
            "{name}: {:?}: {}",
            run.code,
            run.stderr
        );
    }
}

/// The log of a match writes a state once: most `before` states are the `after` of the operation before, and a
/// command and its operation hold the same two states. The file that the sink writes is short, says so in its
/// content (`same_as_state`), and the file audit (`read_jsonl_file`) reads it back to whole records equal to the
/// records that the rows of the text give. Red when the sink writes the rows of a state twice, or when the reader
/// does not put a state back (the file audit then fails or reads empty states).
#[test]
fn the_log_of_a_match_writes_each_state_once_and_the_file_audit_reads_it() {
    let dir = support::test_dir("audit_share_log");
    let tar = pack_running("showcase_economy", &dir);
    let log = dir.join("economy.jsonl");
    let mut args = ECONOMY.to_vec();
    args.extend(["--economy-log", log.to_str().unwrap()]);
    let run = run_audited("audit_share_log_run", &tar, &args, false);
    assert!(
        run.code == Some(0) && run.stderr.contains("turts_server: AUDIT OK:"),
        "{:?}: {}",
        run.code,
        run.stderr
    );
    let text = std::fs::read_to_string(&log).unwrap();
    let records = turts_audit::read_jsonl_file(&log).expect("the file audit accepts the log");
    let shared = text.matches("same_as_state").count();
    // Each record of a command, an operation or a tick holds two states; with the reuse, the log of this match
    // names more than half of them by their place.
    let states: usize = records
        .iter()
        .map(|record| match record {
            turts_audit::EconomyLogRecord::CommandBoundary(_)
            | turts_audit::EconomyLogRecord::Operation(_)
            | turts_audit::EconomyLogRecord::Tick { .. }
            | turts_audit::EconomyLogRecord::Admission { .. } => 2,
            _ => 0,
        })
        .sum();
    assert!(
        shared * 2 > states,
        "{shared} of {states} states are written as a place"
    );
    // The whole log (every state with its rows) is much longer than the file.
    let whole: usize = records
        .iter()
        .map(|record| serde_json::to_string(record).unwrap().len() + 1)
        .sum();
    assert!(
        text.len() * 2 < whole,
        "the file is {} bytes; the whole log would be {whole}",
        text.len()
    );
}

/// The permanent red proof of the verify mode. The engine fault `unstamped_write` adds one to a balance through
/// `bypass_change_detection` in tick 30: a write with no change tick, which the audit does not see (it reuses the state
/// from before the write). With `TURTS_AUDIT_VERIFY_REUSE` the host builds a new state at the reuse, finds the
/// difference and stops. Red when the verify mode does not compare, or when the fault does not write (the clean twin
/// of the test above passes in both cases, so a red run here is the fault).
/// The limit, as a fact: WITHOUT the verify mode the same match is not stopped by the reuse (the spec section 12.2).
#[test]
fn a_write_behind_the_change_detection_stops_the_verify_mode() {
    let dir = support::test_dir("audit_share_stray");
    let tar = pack_running("showcase_economy", &dir);
    let run = run_audited_with(
        "audit_share_stray_run",
        &tar,
        &ECONOMY,
        true,
        Some("unstamped_write"),
    );
    assert!(
        run.code != Some(0)
            && run
                .stderr
                .contains("the reused audit state differs from a new one in tick 30")
            && run.stderr.contains("/economy/"),
        "{:?}: {}",
        run.code,
        run.stderr
    );
}
