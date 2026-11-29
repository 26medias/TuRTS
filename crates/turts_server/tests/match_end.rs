//! Process tests for `--max-speed` and `--exit-at-match-end`: a bot-against-bot match that ends
//! the process, and the statistics file that holds the result.
//!
//! The package is `mods/template` with the bot start rule `MatchRunning`, so two bots play with no
//! player. The tests read no fixed end tick: the match is the template's own.

mod support;

use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

struct Run {
    code: Option<i32>,
    stderr: String,
    wall: Duration,
    stats: Option<serde_json::Value>,
}

/// The template package, packed with bots that start with the match.
fn bot_match_package(dir: &Path) -> std::path::PathBuf {
    let profile = std::fs::read_to_string(support::mods_dir().join("template/bots/opponent.ron"))
        .expect("the template bot profile is read");
    assert!(profile.contains("start_when: HumanPresent"), "{profile}");
    let text = profile.replace("start_when: HumanPresent", "start_when: MatchRunning");
    support::pack_with("template", "bots/opponent.ron", &text, dir)
}

/// Run the server with `args` until it exits. A server that is still up after `limit` is killed
/// and the run has no exit code.
fn run_server(name: &str, package: &Path, args: &[&str], limit: Duration) -> Run {
    let dir = support::test_dir(name);
    let (http, mut ws) = (support::free_port(), support::free_port());
    while ws == http {
        ws = support::free_port();
    }
    let config = dir.join("server.ron");
    std::fs::write(
        &config,
        format!(
            "(game_package: {:?}, http_listen: \"127.0.0.1:{http}\", ws_listen: \"127.0.0.1:{ws}\", \
             public_url: \"http://127.0.0.1:{http}\", tick_hz: 20)\n",
            package.display().to_string()
        ),
    )
    .unwrap();
    let stats_path = dir.join("stats.json");
    let started = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_turts_server"))
        .arg(&config)
        .arg("--stats")
        .arg(&stats_path)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("turts_server starts");
    let code = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code();
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(10));
    };
    let wall = started.elapsed();
    let mut stderr = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut stderr).unwrap();
    let stats = std::fs::read_to_string(&stats_path)
        .ok()
        .map(|text| serde_json::from_str(&text).expect("the stats file is one JSON object"));
    Run {
        code,
        stderr,
        wall,
        stats,
    }
}

const BOTS: [&str; 4] = [
    "--bot",
    "0,template:opponent,1",
    "--bot",
    "1,template:opponent,2",
];

fn bot_match_args<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = BOTS.to_vec();
    args.extend_from_slice(extra);
    args
}

/// Check the result in the stats file of a match that is over. Returns the end tick and the
/// outcomes: one slot wins and the other loses, both at the end tick.
fn result_of(run: &Run) -> (u64, Vec<(String, u64)>) {
    let stats = run.stats.as_ref().expect("the final stats file exists");
    assert_eq!(stats["match_state"], "over", "{stats}");
    let end = stats["match_end_tick"].as_u64().expect("an end tick");
    let outcomes: Vec<(String, u64)> = stats["match_outcomes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|slot| {
            (
                slot["outcome"]
                    .as_str()
                    .expect("every slot is decided")
                    .to_owned(),
                slot["tick"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(outcomes.len(), 2, "{stats}");
    assert!(outcomes.iter().all(|(_, tick)| *tick == end), "{stats}");
    (end, outcomes)
}

/// `--max-speed --exit-at-match-end`: the process ends by itself with 0, far faster than the
/// match is long, and the final stats file holds the result. Red when the process never exits
/// (the option is ignored), when it is paced (the match is more than 30 s at 20 Hz), or when the
/// file has no result.
#[test]
fn a_bot_match_at_max_speed_ends_the_process_with_the_result() {
    let dir = support::test_dir("match_end_fast");
    let package = bot_match_package(&dir);
    let run = run_server(
        "match_end_fast_run",
        &package,
        &bot_match_args(&["--max-speed", "--exit-at-match-end"]),
        Duration::from_secs(30),
    );
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let (end, outcomes) = result_of(&run);
    let stats = run.stats.as_ref().unwrap();
    assert_eq!(
        stats["ticks"].as_u64().unwrap(),
        end,
        "no tick after the end: {stats}"
    );
    assert!(
        end as f64 / 20.0 > run.wall.as_secs_f64() * 2.0,
        "{end} ticks at 20 Hz must take longer than twice the {:?} that the run took",
        run.wall
    );
    let mut sorted: Vec<&str> = outcomes
        .iter()
        .map(|(outcome, _)| outcome.as_str())
        .collect();
    sorted.sort_unstable();
    assert_eq!(sorted, ["Defeat", "Victory"], "{stats}");
}

/// A server that has no `--exit-at-match-end` keeps running after the end, and its stats file
/// (written every second) says "over" with the end tick: a poller reads it. The test kills the
/// server after 15 s (3 s was too short for a slow CI runner: run 46255305367). Red when the state is not written, or when the server exits by itself.
#[test]
fn the_stats_file_of_a_running_server_says_over_after_the_end() {
    let dir = support::test_dir("match_end_poll");
    let package = bot_match_package(&dir);
    let run = run_server(
        "match_end_poll_run",
        &package,
        &bot_match_args(&["--max-speed"]),
        Duration::from_secs(15),
    );
    assert_eq!(
        run.code, None,
        "the server must keep running: {}",
        run.stderr
    );
    let (end, _) = result_of(&run);
    // The tick counter stops at the end of the match.
    assert_eq!(run.stats.unwrap()["ticks"].as_u64().unwrap(), end);
}

/// A slot with no bot could be claimed by a player: `--max-speed` is refused, and the message
/// names the slots. Red when the check is gone (the server then runs until the limit).
#[test]
fn max_speed_is_refused_when_a_slot_has_no_bot() {
    let dir = support::test_dir("match_end_refuse");
    let package = bot_match_package(&dir);
    for args in [
        vec!["--max-speed"],
        vec!["--bot", "0,template:opponent,1", "--max-speed"],
    ] {
        let run = run_server(
            "match_end_refuse_run",
            &package,
            &args,
            Duration::from_secs(10),
        );
        assert_eq!(run.code, Some(1), "{args:?}: {}", run.stderr);
        assert!(
            run.stderr.contains("--max-speed needs a bot in every slot")
                && run.stderr.contains("Slots without a bot"),
            "{args:?}: {}",
            run.stderr
        );
    }
}

/// A package with no victory rule has no match end: `--exit-at-match-end` is refused at start
/// (it would wait for ever).
#[test]
fn exit_at_match_end_is_refused_when_the_package_has_no_victory_rule() {
    let dir = support::test_dir("match_end_no_rule");
    let package = support::pack("acme", &dir);
    let run = run_server(
        "match_end_no_rule_run",
        &package,
        &["--exit-at-match-end"],
        Duration::from_secs(10),
    );
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stderr.contains("no victory rule"), "{}", run.stderr);
}

/// The paced match and the unpaced match, same bots and seeds, end on the same tick with the
/// same outcomes: `--max-speed` does not change the tick logic. The paced run takes the real
/// length of the match (about 90 s for the template at 20 Hz), so it runs with the acceptance
/// tests. Red when a decision depends on the wall clock, or when `--max-speed` changes a tick.
#[test]
#[ignore = "about 90 s: paced match; run with scripts/acceptance.sh or --ignored"]
fn paced_and_unpaced_bot_matches_end_on_the_same_tick_with_the_same_outcomes() {
    let dir = support::test_dir("match_end_same");
    let package = bot_match_package(&dir);
    let fast = run_server(
        "match_end_same_fast",
        &package,
        &bot_match_args(&["--max-speed", "--exit-at-match-end"]),
        Duration::from_secs(30),
    );
    let paced = run_server(
        "match_end_same_paced",
        &package,
        &bot_match_args(&["--exit-at-match-end"]),
        Duration::from_secs(300),
    );
    assert_eq!(fast.code, Some(0), "{}", fast.stderr);
    assert_eq!(paced.code, Some(0), "{}", paced.stderr);
    assert_eq!(result_of(&fast), result_of(&paced));
    // The paced server takes the real length of the match, and waits 2 s after the end.
    let (end, _) = result_of(&paced);
    assert!(
        paced.wall.as_secs_f64() > end as f64 / 20.0 + 2.0,
        "{:?}",
        paced.wall
    );
}
