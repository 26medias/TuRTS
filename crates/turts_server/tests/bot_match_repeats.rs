//! A computer-against-computer match of a package with terrain repeats (spec 6.2, invariant 15).
//!
//! The private terrain seed came from the operating system even when `server.ron` wrote a
//! `match_seed`. The flock takes the coin of a tie (a standing body dead ahead) from that seed, so
//! two runs of one bot match played two different games from tick 5040 on. With the seed from the
//! match seed the records of the runs are equal.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use support::{mods_dir, test_dir, write_server_config};
use turts_mod_runtime::pack::pack_files;

/// The first tick at which the unrepaired host played two different games, for the seeds below
/// (humans in slot 0, machines in slot 1: 1117 and 5117): 5040. The run goes past it.
const RUN_TICKS: u32 = 5200;
/// Runs of the same match at the same time. Eight runs of the unrepaired host gave eight state
/// hashes at tick 5200, so three runs that are all equal by chance are very unlikely.
const RUNS: usize = 3;

fn collect(root: &Path, dir: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(dir).expect("the package directory is read") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            collect(root, &path, files);
        } else {
            let relative = path.strip_prefix(root).expect("under the root");
            let key = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            files.insert(key, fs::read(&path).expect("a package file is read"));
        }
    }
}

/// `mods/hvm` with the bots started at once (a bot of the package waits for a person otherwise).
fn hvm_with_bots_that_start_at_once(into: &Path) -> PathBuf {
    let root = mods_dir().join("hvm");
    let mut files = BTreeMap::new();
    collect(&root, &root, &mut files);
    let mut changed = 0;
    for (name, bytes) in files.iter_mut() {
        if name.starts_with("bots/") {
            let text = String::from_utf8(bytes.clone()).expect("a bot file is text");
            if text.contains("start_when: HumanPresent") {
                *bytes = text
                    .replace("start_when: HumanPresent", "start_when: MatchRunning")
                    .into_bytes();
                changed += 1;
            }
        }
    }
    assert_eq!(changed, 2, "both bot files of mods/hvm wait for a person");
    let tar = into.join("hvm.tar");
    fs::write(&tar, pack_files(&files).expect("the package packs"))
        .expect("the archive is written");
    tar
}

/// The record without its header: the header holds the random `match_id` of the process.
fn record_without_header(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path).expect("the match record exists");
    let mut lines = text.lines();
    let header = lines.next().expect("the record has a header");
    assert!(header.contains("\"line\":\"header\""), "{header}");
    lines.map(str::to_string).collect()
}

#[test]
fn two_runs_of_one_bot_match_write_equal_records() {
    let dir = test_dir("bot-match-repeats");
    let tar = hvm_with_bots_that_start_at_once(&dir);
    let mut children = Vec::new();
    for run in 0..RUNS {
        let run_dir = dir.join(format!("run{run}"));
        fs::create_dir_all(&run_dir).unwrap();
        // No `terrain_seed_file`: the private terrain seed must follow from `match_seed`.
        let config = write_server_config(&run_dir, &tar, "match_seed: Some(1),");
        let child = Command::new(env!("CARGO_BIN_EXE_turts_server"))
            .current_dir(&run_dir)
            .arg(&config)
            .args(["--bot", "0,hvm:humans,1117", "--bot", "1,hvm:machines,5117"])
            .args(["--slot-option", "0,faction,humans"])
            .args(["--slot-option", "1,faction,machines"])
            .args(["--max-speed", "--record", "record.jsonl"])
            .args(["--run-ticks", &RUN_TICKS.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("turts_server starts");
        children.push((run_dir, child));
    }
    let mut records = Vec::new();
    for (run_dir, mut child) in children {
        let status = child.wait().expect("turts_server ends");
        assert!(
            status.success(),
            "{} ended with {status}",
            run_dir.display()
        );
        records.push(record_without_header(&run_dir.join("record.jsonl")));
    }
    // The test can fail: the match must have run to the end tick, with bot commands in it.
    let first = &records[0];
    assert!(
        first
            .last()
            .is_some_and(|line| line.contains(&format!("\"tick\":{RUN_TICKS},"))),
        "the record ends at tick {RUN_TICKS}: {:?}",
        first.last()
    );
    assert!(
        first
            .iter()
            .filter(|line| line.contains("\"commands\""))
            .count()
            > 50,
        "the bots played: too few lines with commands"
    );
    for (run, record) in records.iter().enumerate().skip(1) {
        let at = first.iter().zip(record).position(|(a, b)| a != b);
        assert!(
            at.is_none() && first.len() == record.len(),
            "run {run} differs from run 0 at record line {at:?} ({:?} against {:?})",
            at.map(|index| first[index].chars().take(60).collect::<String>()),
            at.map(|index| record[index].chars().take(60).collect::<String>()),
        );
    }
}
