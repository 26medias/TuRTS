//! The streaming audit (`turts_server --audit`) on a package with terrain. A terrain log shares the columns of
//! the map between states (`turts_audit::TerrainElider`): the first record holds them, a later record holds
//! the columns that a step changed. The terrain rules (`turts_audit/src/terrain.rs`) run record by record, in
//! the same code for the stream and for the file. Each test runs the real server binary; the rule tests break
//! the ENGINE (the feature `test-probes` of `turts_sim`, the variable `TURTS_ENGINE_FAULT`), never a log
//! that was edited by hand. Each test names the defect that makes it red.

mod support;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

struct Run {
    code: Option<i32>,
    stderr: String,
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

/// One server run with `--audit`, the command script and the terrain seed of the test. `bots` gives each
/// slot an idle computer and runs at full speed (`mods/showcase_industry`); without it the match is paced
/// (`mods/quarry` has no computer profile): 20 ticks each second.
fn run_audited(
    dir_name: &str,
    tar: &Path,
    script: &[Value],
    ticks: u32,
    bots: Option<&str>,
    extra: &[&str],
    fault: Option<&str>,
) -> Run {
    let dir = support::test_dir(dir_name);
    let http = SocketAddr::from(([127, 0, 0, 1], support::free_port()));
    let ws = SocketAddr::from(([127, 0, 0, 1], support::free_port()));
    let seed = dir.join("seed.txt");
    std::fs::write(&seed, "12345\n").unwrap();
    let config = dir.join("server.ron");
    std::fs::write(
        &config,
        format!(
            "(\n    game_package: {:?},\n    http_listen: \"{http}\",\n    ws_listen: \"{ws}\",\n    public_url: \"http://{http}\",\n    tick_hz: 20,\n    terrain_seed_file: Some({:?}),\n    terrain_provenance: Some({:?}),\n)\n",
            tar.display().to_string(),
            seed.display().to_string(),
            dir.join("provenance.json").display().to_string(),
        ),
    )
    .unwrap();
    let commands = dir.join("commands.json");
    std::fs::write(&commands, serde_json::to_vec(script).unwrap()).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_turts_server"));
    command
        .arg(&config)
        .args(["--audit", "--run-ticks", &ticks.to_string()])
        .args(["--command-script", commands.to_str().unwrap()])
        .args(extra)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(package) = bots {
        command
            .args(["--bot", &format!("0,{package}:idle,1")])
            .args(["--bot", &format!("1,{package}:idle,2")])
            .args(["--max-speed", "--exit-at-match-end"]);
    }
    if let Some(fault) = fault {
        command.env("TURTS_ENGINE_FAULT", fault);
    }
    let mut child = command.spawn().expect("the server starts");
    let stderr = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut { stderr }, &mut text).unwrap();
        text
    });
    let started = Instant::now();
    let code = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code();
        }
        if started.elapsed() > Duration::from_secs(280) {
            let _ = child.kill();
            panic!("the match did not end in 280 seconds");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Run {
        code,
        stderr: reader.join().unwrap(),
    }
}

fn order(tick: u32, slot: u8, order: &str, unit: u32, target: Value, queue: &str) -> Value {
    json!({"tick": tick, "slot": slot, "envelope": {
        "order": order, "units": [unit], "target": target, "queue": queue, "group": 0}})
}

fn dig(x: u32, y: u32, elevation: i32, tool: &str) -> Value {
    json!({"TerrainWork": {"tool": tool,
        "cells": {"min": {"x": x, "y": y}, "max": {"x": x + 1, "y": y + 1}},
        "target_elevation": elevation}})
}

// ---- mods/quarry: a walker digs soil, fills, and unloads at a depot --------------------------------

const WORK: &str = "quarry:order_work";
const SPADE: &str = "quarry:spade";

/// The walker of slot 0 (unit 1, at 13, 8) digs two prisms of soil at cell (14, 8), fills one back and
/// unloads at the depot (unit 3). Terrain steps, work credits, payments and a cargo transfer all happen.
fn quarry_digging() -> Vec<Value> {
    vec![
        order(5, 0, WORK, 1, dig(14, 8, -2, SPADE), "Replace"),
        order(5, 1, WORK, 4, dig(19, 7, -1, SPADE), "Replace"),
        order(120, 0, WORK, 1, dig(14, 8, -1, "quarry:backfill"), "Append"),
        order(
            121,
            0,
            "quarry:order_unload",
            1,
            json!({"Unit": 3}),
            "Append",
        ),
    ]
}

/// A cell nine units from the walker: the step must wait for the walk into reach.
fn quarry_far() -> Vec<Value> {
    vec![order(5, 0, WORK, 1, dig(22, 12, -1, SPADE), "Replace")]
}

/// The crawler (unit 2) stands on cell (11, 10): the step must wait until the body is gone.
fn quarry_under_body() -> Vec<Value> {
    vec![order(5, 0, WORK, 1, dig(11, 10, -1, SPADE), "Replace")]
}

/// Three prisms down: the third is iron, which the spade (soil only, hardness 1) cannot work.
fn quarry_hard() -> Vec<Value> {
    vec![order(5, 0, WORK, 1, dig(14, 8, -3, SPADE), "Replace")]
}

/// One prism down: an engine that takes the target one prism lower goes below it.
fn quarry_one_prism() -> Vec<Value> {
    vec![order(5, 0, WORK, 1, dig(14, 8, -1, SPADE), "Replace")]
}

fn quarry_tar(dir: &Path) -> PathBuf {
    support::pack("quarry", dir)
}

/// The engine as it ships: the walker digs, fills and unloads under `--audit`, and the log that the same
/// run writes (`--economy-log`) is small, says so in its content, and gives the verdict of the file audit.
/// Red when `--audit` refuses terrain (the base of 6b96b82d: "the streaming audit does not support a
/// terrain log"), when the match is idle (the log has no step, no cargo transfer), when the columns are
/// written in each state (the file would be 190 MB), or when the file audit disagrees with the stream.
#[test]
fn a_package_with_terrain_validates_under_the_audit_and_its_log_is_small() {
    let dir = support::test_dir("audit_terrain_ok");
    let tar = quarry_tar(&dir);
    let log = dir.join("economy.jsonl");
    let run = run_audited(
        "audit_terrain_ok_run",
        &tar,
        &quarry_digging(),
        300,
        None,
        &["--economy-log", log.to_str().unwrap()],
        None,
    );
    assert!(run.ok(), "{:?}: {}", run.code, run.stderr);
    let text = std::fs::read_to_string(&log).unwrap();
    let count = |needle: &str| text.matches(needle).count();
    assert!(
        count("TerrainStepCommitted") >= 4,
        "an idle match: no terrain step"
    );
    assert!(count("Stored") >= 1, "no cargo transfer");
    assert_eq!(
        count("\"columns_state\""),
        1,
        "the columns are written once"
    );
    assert!(
        count("\"column_changes\"") >= 4,
        "a step lists its changed column"
    );
    assert!(
        text.len() < 12_000_000,
        "the log of 300 ticks is {} bytes: the terrain is written in each state",
        text.len()
    );
    // The file audit reads the same bytes and says the same.
    let records = turts_audit::read_jsonl_file(&log).expect("the file audit accepts the log");
    // A log in the old form (the whole columns in each state) is the same match: write the first 90 ticks
    // of it that way and read it again.
    let mut old = String::new();
    let mut ticks = 0;
    for record in &records {
        old.push_str(&serde_json::to_string(record).unwrap());
        old.push('\n');
        if matches!(record, turts_audit::EconomyLogRecord::Tick { .. }) {
            ticks += 1;
            if ticks == 90 {
                break;
            }
        }
    }
    let old_path = dir.join("economy-old-form.jsonl");
    std::fs::write(&old_path, &old).unwrap();
    assert!(
        old.matches("\"columns_state\"").count() > 100,
        "not the old form"
    );
    turts_audit::read_jsonl_file(&old_path)
        .expect("a log with the columns in each state validates");
}

/// Each row is one rule of the terrain audit that the engine drops (`turts_sim::economy::faults`). The server
/// runs the scenario with the fault and `--audit`: the stream must stop at the first record that breaks the
/// rule and name it. The same scenario with no fault must pass (so a red row is the fault, not the match).
/// Red when a rule is missing, or when the stream does not run it.
#[test]
fn each_dropped_terrain_rule_stops_the_stream() {
    let dir = support::test_dir("audit_terrain_faults");
    let tar = quarry_tar(&dir);
    type Row = (&'static str, fn() -> Vec<Value>, &'static str);
    let rows: [Row; 11] = [
        (
            "terrain_over_credit",
            quarry_digging,
            "terrain passive work differs from exact one-tick integer accrual",
        ),
        (
            "terrain_missed_credit",
            quarry_digging,
            "ready terrain work omitted its exact tick credit",
        ),
        (
            "terrain_step_undercharged",
            quarry_digging,
            "differs from exact independent transition",
        ),
        (
            "terrain_yield_extra",
            quarry_digging,
            "terrain step resource payload differs from independent per-prism law",
        ),
        (
            "terrain_fill_free",
            quarry_digging,
            "terrain step resource payload differs from independent per-prism law",
        ),
        (
            "terrain_passes_target",
            quarry_one_prism,
            "excavation passes its requested target",
        ),
        (
            "terrain_ignores_reach",
            quarry_far,
            "terrain step is outside authored tool reach",
        ),
        (
            "terrain_edits_under_body",
            quarry_under_body,
            "terrain step edits an occupied body/foundation footprint",
        ),
        (
            "terrain_ignores_hardness",
            quarry_hard,
            "terrain tool cannot work exposed material",
        ),
        (
            "terrain_edit_outside_step",
            quarry_digging,
            "terrain column/depletion/revision changed without a committed step",
        ),
        (
            "cargo_over_unload",
            quarry_digging,
            "cargo store/carry differs from exact authored timed transfer",
        ),
    ];
    type Scenario = (&'static str, fn() -> Vec<Value>);
    let scenarios: [Scenario; 5] = [
        ("digging", quarry_digging),
        ("far", quarry_far),
        ("body", quarry_under_body),
        ("hard", quarry_hard),
        ("one_prism", quarry_one_prism),
    ];
    // The clean runs and the fault runs are independent processes: run them together.
    let clean: Vec<_> = std::thread::scope(|scope| {
        let workers: Vec<_> = scenarios
            .iter()
            .map(|(name, script)| {
                let tar = &tar;
                scope.spawn(move || {
                    let run = run_audited(
                        &format!("audit_terrain_clean_{name}"),
                        tar,
                        &script(),
                        300,
                        None,
                        &[],
                        None,
                    );
                    (*name, run)
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    });
    let mut failures = Vec::new();
    for (name, run) in &clean {
        if !run.ok() {
            failures.push(format!(
                "{name}: the match with no fault does not pass: {:?}: {}",
                run.code, run.stderr
            ));
        }
    }
    let faulty: Vec<_> = std::thread::scope(|scope| {
        let workers: Vec<_> = rows
            .iter()
            .map(|(fault, script, fragment)| {
                let tar = &tar;
                scope.spawn(move || {
                    let run = run_audited(
                        &format!("audit_terrain_fault_{fault}"),
                        tar,
                        &script(),
                        300,
                        None,
                        &[],
                        Some(fault),
                    );
                    (*fault, *fragment, run)
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    });
    for (fault, fragment, run) in &faulty {
        eprintln!(
            "{fault}: code {:?}: {}",
            run.code,
            run.stderr
                .lines()
                .find(|line| line.contains("AUDIT"))
                .unwrap_or("")
        );
        if !run.failed_with(fragment) {
            failures.push(format!(
                "the fault {fault} was not found: {:?}: {}",
                run.code, run.stderr
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The stream and the file give one verdict on one match with terrain and a planted engine fault. Red when
/// the stream and the file read the terrain with two different rule sets.
#[test]
fn the_stream_and_the_file_give_the_same_verdict_with_terrain() {
    let dir = support::test_dir("audit_terrain_parity");
    let tar = quarry_tar(&dir);
    let log = dir.join("economy.jsonl");
    let run = run_audited(
        "audit_terrain_parity_run",
        &tar,
        &quarry_digging(),
        300,
        None,
        &["--economy-log", log.to_str().unwrap()],
        Some("terrain_yield_extra"),
    );
    let fragment = "terrain step resource payload differs from independent per-prism law";
    assert!(run.failed_with(fragment), "{:?}: {}", run.code, run.stderr);
    let error =
        turts_audit::read_jsonl_file(&log).expect_err("the file audit accepted the planted fault");
    assert!(error.contains(fragment), "{error}");
}

// ---- mods/showcase_industry: a drill, belts, arms, a press and a turret ----------------------------

const BUILD: &str = "showcase_industry:order_construct";

fn place(local: &str, x: f32, y: f32, facing: Option<&str>, queue: &str) -> Value {
    order(
        5,
        0,
        BUILD,
        1,
        json!({"ContentAtPoint": {"content": format!("showcase_industry:build_{local}"),
            "point": {"x": x, "y": y}, "facing": facing}}),
        queue,
    )
}

/// The builder lays the loop of the README: a drill beside the ore vein, an arm, a belt with a corner, an
/// arm, a press, an arm and a turret. The turret kills the drone and the match ends (tick 300).
fn industry_loop() -> Vec<Value> {
    let mut script = vec![place("drill", 13.0, 16.0, None, "Replace")];
    script.push(place("arm", 15.0, 16.0, Some("PosX"), "Append"));
    for x in 16..=20 {
        script.push(place("belt", x as f32, 16.0, Some("PosX"), "Append"));
    }
    for y in 16..=19 {
        script.push(place("belt", 21.0, y as f32, Some("PosY"), "Append"));
    }
    script.push(place("arm", 21.0, 20.0, Some("PosY"), "Append"));
    script.push(place("press", 21.0, 22.0, None, "Append"));
    script.push(place("arm", 23.0, 22.0, Some("PosX"), "Append"));
    script.push(place("turret", 25.0, 22.0, None, "Append"));
    script
}

/// `mods/showcase_industry` (a map of 2,048 columns, 695 KB of columns in each state before this change)
/// plays its whole scripted match under `--audit`: a drill takes ore, belts and arms carry it, a press makes
/// shells, the turret fires and kills the drone. Red when `--audit` refuses the package, or when the match is
/// idle (the log would have no `Extracted`, `ItemsProduced` and `Fired` event).
#[test]
fn the_industry_showcase_validates_to_its_end_with_a_drill_a_belt_and_a_press() {
    let dir = support::test_dir("audit_terrain_industry");
    let mut files = std::collections::BTreeMap::new();
    let root = support::mods_dir().join("showcase_industry");
    collect(&root, &root, &mut files);
    for (name, bytes) in files.iter_mut() {
        if name.starts_with("bots/") {
            *bytes = String::from_utf8(bytes.clone())
                .unwrap()
                .replace("start_when: HumanPresent", "start_when: MatchRunning")
                .into_bytes();
        }
    }
    let tar = dir.join("showcase_industry.tar");
    std::fs::write(&tar, turts_mod_runtime::pack::pack_files(&files).unwrap()).unwrap();
    let log = dir.join("economy.jsonl");
    let run = run_audited(
        "audit_terrain_industry_run",
        &tar,
        &industry_loop(),
        6000,
        Some("showcase_industry"),
        &["--economy-log", log.to_str().unwrap()],
        None,
    );
    assert!(run.ok(), "{:?}: {}", run.code, run.stderr);
    let text = std::fs::read_to_string(&log).unwrap();
    for event in ["Extracted", "ItemsProduced", "Fired", "Destroyed"] {
        assert!(
            text.contains(&format!("\"{event}\"")),
            "no {event} event: an idle match"
        );
    }
    assert_eq!(text.matches("\"columns_state\"").count(), 1);
    turts_audit::read_jsonl_file(&log).expect("the file audit accepts the log");
}

fn collect(root: &Path, here: &Path, output: &mut std::collections::BTreeMap<String, Vec<u8>>) {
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
