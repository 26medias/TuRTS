//! The stalemate draw (API 0.2.36, `stalemate_draw` in `match.ron`) on the server path: the real server
//! binary with two bots, `--audit`, `--record` and `--replay`. The audit rule is in
//! `turts_audit/src/outcome.rs`; a rule test breaks the ENGINE with `TURTS_ENGINE_FAULT` (the feature
//! `test-probes`, on in the test build only), never a hand-edited log. Each test names the defect that
//! makes it red. The sim rules (the limit tick, the reset by damage, the warning on and off) are tested in
//! `turts_sim/src/gameops/tests.rs`.

mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use turts_mod_runtime::pack::pack_files;

struct Run {
    code: Option<i32>,
    stderr: String,
    stats: serde_json::Value,
}

impl Run {
    fn ok(&self) -> bool {
        self.code == Some(0) && self.stderr.contains("turts_server: AUDIT OK:")
    }

    fn failed_with(&self, fragment: &str) -> bool {
        self.code == Some(1)
            && self.stderr.contains("AUDIT FAILED")
            && self.stderr.contains(fragment)
    }
}

fn collect(root: &Path, here: &Path, output: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(here).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(root, &path, output);
        } else {
            output.insert(
                path.strip_prefix(root).unwrap().to_str().unwrap().into(),
                std::fs::read(path).unwrap(),
            );
        }
    }
}

const IDLE_BOT: &str = r#"(id: "opponent", name: "Idle side", decision_ms: 1000, start_when: MatchRunning,
 controllers: [(key: "squads", factory: "engine:squads", config: Null,
                quota: (queries: 1, candidates: 8, rows: 8, proposals: 1))],
 knowledge: ())"#;

/// `mods/<name>` in a scratch folder: `engine_api` raised to 0.2.36, the `stalemate_draw` field written
/// into the match file (`None`: the package as it is), every bot profile started with the match, and
/// `idle` replaces the profile `bots/opponent.ron` with a side that does nothing.
fn package(name: &str, draw: Option<&str>, idle: bool, dir: &Path) -> PathBuf {
    let root = support::mods_dir().join(name);
    let mut files = BTreeMap::new();
    collect(&root, &root, &mut files);
    let edit =
        |files: &mut BTreeMap<String, Vec<u8>>, file: &str, change: &dyn Fn(String) -> String| {
            let text = String::from_utf8(files[file].clone()).unwrap();
            files.insert(file.into(), change(text).into_bytes());
        };
    if let Some(draw) = draw {
        edit(&mut files, "manifest.ron", &|text| {
            let start = text.find("engine_api: \"^").expect("an engine_api");
            let end = start + text[start..].find(',').unwrap();
            format!("{}engine_api: \"^0.2.36\"{}", &text[..start], &text[end..])
        });
        edit(&mut files, "match.ron", &|text| {
            text.replacen('(', &format!("(stalemate_draw: {draw}, "), 1)
        });
    }
    for (file, bytes) in files.iter_mut() {
        if file.starts_with("bots/") {
            *bytes = String::from_utf8(bytes.clone())
                .unwrap()
                .replace("start_when: HumanPresent", "start_when: MatchRunning")
                .into_bytes();
        }
    }
    if idle {
        files.insert("bots/opponent.ron".into(), IDLE_BOT.as_bytes().to_vec());
    }
    std::fs::create_dir_all(dir).unwrap();
    let tar = dir.join(format!("{name}.tar"));
    std::fs::write(&tar, pack_files(&files).expect("the package packs")).unwrap();
    tar
}

/// One server run with two bots of `<name>:opponent` and `--max-speed --exit-at-match-end`, and the extra
/// arguments. `fault` is a value of `TURTS_ENGINE_FAULT`.
fn run(dir_name: &str, tar: &Path, name: &str, extra: &[&str], fault: Option<&str>) -> Run {
    let dir = support::test_dir(dir_name);
    let (http, ws) = (support::free_port(), support::free_port());
    let config = dir.join("server.ron");
    std::fs::write(
        &config,
        format!(
            "(game_package: {:?}, http_listen: \"127.0.0.1:{http}\", ws_listen: \"127.0.0.1:{ws}\", \
             public_url: \"http://127.0.0.1:{http}\", tick_hz: 20)\n",
            tar.display().to_string()
        ),
    )
    .unwrap();
    let stats_path = dir.join("stats.json");
    let bot0 = format!("0,{name}:opponent,1");
    let bot1 = format!("1,{name}:opponent,2");
    let mut command = Command::new(env!("CARGO_BIN_EXE_turts_server"));
    command
        .arg(&config)
        .args([
            "--bot",
            &bot0,
            "--bot",
            &bot1,
            "--max-speed",
            "--exit-at-match-end",
        ])
        .arg("--stats")
        .arg(&stats_path)
        .args(extra)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(fault) = fault {
        command.env("TURTS_ENGINE_FAULT", fault);
    }
    let mut child = command.spawn().expect("the server starts");
    let mut stderr_pipe = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut stderr_pipe, &mut text).unwrap();
        text
    });
    let started = Instant::now();
    let code = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code();
        }
        if started.elapsed() > Duration::from_secs(250) {
            let _ = child.kill();
            panic!("the match did not end in 250 seconds");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stats = std::fs::read_to_string(&stats_path)
        .ok()
        .map(|text| serde_json::from_str(&text).unwrap())
        .unwrap_or(serde_json::Value::Null);
    Run {
        code,
        stderr: reader.join().unwrap(),
        stats,
    }
}

const DRAW: &str = r#"Some((no_damage_secs: 60, reason: "no_fight_for_a_minute", warn_secs: 10, warning: Some("No shot. A draw in {secs} seconds.")))"#;

/// Two idle sides end as a Draw at the limit tick (60 s at 20 Hz = tick 1,200), each slot with the
/// reason that the package set, and the audit accepts the whole match. The record of the match replays to
/// the same state hashes. Red when the rule is not applied (the match never ends: the run is killed), when
/// the draw is not at tick 1,200, when the reason is another, when the audit refuses the draw, or when the
/// replay differs.
#[test]
fn two_idle_sides_end_as_a_draw_at_the_limit_and_the_audit_and_the_replay_accept_it() {
    let dir = support::test_dir("stalemate_idle");
    let tar = package("skirmish", Some(DRAW), true, &dir);
    let record = dir.join("match.record");
    let result = run(
        "stalemate_idle_run",
        &tar,
        "skirmish",
        &["--audit", "--record", record.to_str().unwrap()],
        None,
    );
    assert!(result.ok(), "{:?}: {}", result.code, result.stderr);
    let stats = &result.stats;
    assert_eq!(stats["match_state"], "over", "{stats}");
    assert_eq!(stats["match_end_tick"], 1200, "{stats}");
    for slot in stats["match_outcomes"].as_array().unwrap() {
        assert_eq!(slot["outcome"], "Draw", "{stats}");
        assert_eq!(
            slot["reason"],
            serde_json::json!({"Scripted": "no_fight_for_a_minute"}),
            "{stats}"
        );
        assert_eq!(slot["tick"], 1200, "{stats}");
    }
    // The result record that the clients get carries the same draw (the statistics of the stats file).
    assert_eq!(stats["match_statistics"]["end_tick"], 1200, "{stats}");
    // The replay of the record, with no bot: the same hashes, the same end.
    let config = Path::new(env!("CARGO_TARGET_TMPDIR")).join("stalemate_idle_run/server.ron");
    let replay = Command::new(env!("CARGO_BIN_EXE_turts_server"))
        .arg(&config)
        .args(["--replay", record.to_str().unwrap()])
        .output()
        .expect("the replay runs");
    assert!(
        replay.status.success(),
        "{}",
        String::from_utf8_lossy(&replay.stderr)
    );
}

/// The audit breaks on each fault of the engine: a draw one tick early, a draw one tick late (so the
/// draw is missing at the limit), and a clock that ignores damage (two bots that fight: the first hit
/// must start the count again). Each row also runs with no fault and must pass. Red when the audit rule is
/// missing, or when it accepts the broken engine.
#[test]
fn the_audit_finds_each_broken_stalemate_rule() {
    let dir = support::test_dir("stalemate_faults");
    let idle = package("skirmish", Some(DRAW), true, &dir.join("idle"));
    let fight = package(
        "showcase_combat",
        Some(r#"Some((no_damage_secs: 3600, reason: "no_fight", warn_secs: 0))"#),
        false,
        &dir.join("fight"),
    );
    let rows = [
        (
            "skirmish",
            &idle,
            "stalemate_early_draw",
            "before the limit",
        ),
        (
            "skirmish",
            &idle,
            "stalemate_late_draw",
            "the stalemate draw is missing",
        ),
        (
            "showcase_combat",
            &fight,
            "stalemate_ignores_damage",
            "the last damage tick is",
        ),
    ];
    let mut failures = Vec::new();
    for (name, tar, fault, fragment) in rows {
        let clean = run(
            &format!("stalemate_clean_{fault}"),
            tar,
            name,
            &["--audit"],
            None,
        );
        if !clean.ok() {
            failures.push(format!(
                "{fault}: the run with no fault does not pass: {:?}: {}",
                clean.code, clean.stderr
            ));
            continue;
        }
        let broken = run(
            &format!("stalemate_fault_{fault}"),
            tar,
            name,
            &["--audit"],
            Some(fault),
        );
        if !broken.failed_with(fragment) {
            failures.push(format!(
                "{fault}: not found: {:?}: {}",
                broken.code, broken.stderr
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A package with no `stalemate_draw` has no stalemate state: the stats file of a match carries the same
/// result as before, and the idle sides never draw (the run is stopped at 3,000 ticks). Red when the rule
/// is on with no field in the match file.
#[test]
fn a_package_without_the_field_never_draws() {
    let dir = support::test_dir("stalemate_absent");
    let tar = package("skirmish", None, true, &dir);
    let result = run(
        "stalemate_absent_run",
        &tar,
        "skirmish",
        &["--run-ticks", "3000"],
        None,
    );
    assert_eq!(result.code, Some(0), "{}", result.stderr);
    assert_eq!(result.stats["match_state"], "running", "{}", result.stats);
    assert_eq!(result.stats["match_end_tick"], serde_json::Value::Null);
}
