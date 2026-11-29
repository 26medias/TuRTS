//! Process test for the match statistics and the connection state (lane stats; design 6.7.8 and
//! 6.7.9, rows RES1 and MAT1 (f)). A real `turts_server` and two real headless `turts_client`
//! processes play a friend match of `mods/holdfast` (two humans, start when both are seated). One
//! client is killed. The other client's report must show:
//!
//! 1. the away state first (`match.connection_log`: the other human is away, with the seconds that
//!    are left, at most the grace time of 5 seconds that the package clause gives);
//! 2. then Victory (`OpponentsDefeated`), the outcome of the host forfeit;
//! 3. `MatchResult` exactly once, with the outcome and the statistics of both slots, first seen
//!    at the end tick, and equal to the `match_statistics` object of the server `--stats` file.
//!
//! The grace time comes from the package (`DisconnectedFor(secs: 5)`): `server.ron` writes none,
//! so the package value is used (the host operator wins only when it writes a value).
//!
//! The test carries `#[ignore]` and runs through `scripts/acceptance.sh` in release; it needs the
//! client binary (`cargo build -p turts_client` first).

mod support;

use std::time::{Duration, Instant};

use support::{pack_with, run_client, spawn_server, test_dir, wait_json};

const GRACE_SECS: u64 = 5;

fn holdfast_friend_match(dir: &std::path::Path) -> std::path::PathBuf {
    let original = std::fs::read_to_string(support::mods_dir().join("holdfast/match.ron"))
        .expect("the holdfast match file is read");
    assert!(original.contains("DisconnectedFor(secs: 60)"), "{original}");
    let text = original
        .replace("DisconnectedFor(secs: 60)", "DisconnectedFor(secs: 5)")
        .replacen(
            "(open_sites_per_slot",
            "(start: AllSeated(countdown_secs: 0), open_sites_per_slot",
            1,
        );
    assert!(text.contains("AllSeated"), "{text}");
    pack_with("holdfast", "match.ron", &text, dir)
}

fn sessions_added(sessions: &std::path::Path) -> usize {
    std::fs::read_to_string(sessions)
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains("\"event\":\"session_added\""))
        .count()
}

#[test]
#[ignore = "process test: a real server and two real clients; run with scripts/acceptance.sh"]
fn the_other_human_sees_the_away_state_then_victory_with_the_statistics() {
    let dir = test_dir("match_stats_process");
    let server = spawn_server(&holdfast_friend_match(&dir), &[]);
    let sessions = std::path::PathBuf::from(format!("{}.sessions.jsonl", server.stats.display()));
    let ws = format!("ws://{}", server.ws_addr);
    let out_a = dir.join("a.json");
    let out_b = dir.join("b.json");
    let client = |player: &str, out: &std::path::Path, secs: &str| {
        run_client(&[
            "--headless",
            "--server",
            &server.http_url,
            "--ws",
            &ws,
            "--player-id",
            player,
            "--run-secs",
            secs,
            "--out",
            out.to_str().unwrap(),
        ])
    };
    let a = client("11", &out_a, "48");
    let mut b = client("12", &out_b, "90");
    let started = Instant::now();
    while sessions_added(&sessions) < 2 {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "both clients join:\n{}",
            server.log()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // Both play for a while (the villagers gather from the first tick), then B is killed.
    std::thread::sleep(Duration::from_secs(30));
    b.kill().expect("client B is killed");
    let _ = b.wait();
    let report = wait_json(a, &out_a, Duration::from_secs(80));
    let m = &report["match"];
    // The slot of A is whichever the server gave it; B had the other one.
    let mine = report["slot"].as_u64().expect("a slot") as usize;
    let theirs = 1 - mine;
    // 1. The away state came first, with a time left of at most the grace time.
    let log = m["connection_log"].as_array().expect("a connection log");
    assert!(
        !log.is_empty() && log[0]["away"] == true,
        "client A saw no away state: {m}"
    );
    let left = log[0]["seconds_left"].as_u64().expect("seconds left");
    assert!(
        (1..=GRACE_SECS).contains(&left),
        "the time left is within the grace time of {GRACE_SECS} s: {left}"
    );
    // 2. Then the outcome of the forfeit.
    assert_eq!(m["own_outcome"]["outcome"], "Victory", "{m}");
    assert_eq!(m["own_outcome"]["reason"], "OpponentsDefeated", "{m}");
    let outcomes = m["outcomes"].as_array().unwrap();
    assert_eq!(outcomes[theirs]["reason"], "Disconnected", "{m}");
    assert_eq!(outcomes[theirs]["outcome"], "Defeat", "{m}");
    // The row of the forfeited slot keeps no countdown.
    let rows = m["connections"].as_array().unwrap();
    let away = rows
        .iter()
        .find(|row| row["slot"].as_u64() == Some(theirs as u64))
        .expect("a row for the other slot");
    assert_eq!(away["connected"], false);
    assert!(away["forfeit_tick"].is_null(), "{away}");
    // 3. One MatchResult, first seen at the end tick, with both slots.
    assert_eq!(m["match_results_received"], 1, "{m}");
    let result = &m["match_result"];
    let end_tick = result["end_tick"].as_u64().expect("an end tick");
    // The message follows the final snapshot, so the replica is at the end tick, or one tick behind
    // when the snapshot frame is still in the client queue. Never earlier: the server sends it after
    // the end tick only.
    let seen = m["match_result_first_seen_tick"]
        .as_u64()
        .expect("a first seen tick");
    assert!(
        (end_tick - 2..=end_tick).contains(&seen),
        "the statistics were first seen at tick {seen}, the match ended at {end_tick}"
    );
    assert_eq!(result["slots"].as_array().unwrap().len(), 2);
    let stats = result["stats"].as_array().unwrap();
    assert_eq!(stats.len(), 2);
    for row in stats {
        let gathered = row["gathered"].as_array().unwrap();
        assert_eq!(
            gathered.len(),
            1,
            "one entry for each Balance resource: {row}"
        );
        assert_eq!(gathered[0]["resource"], "holdfast:credits");
        // Nobody gave an order, so every count is 0: the numbers that the wire carries are read in the
        // test of the sim (hand count) and in `outbound::tests` (the values 7 and 9 arrive).
        assert_eq!(row["units_trained"], 0, "{row}");
    }
    // The statistics of the OTHER slot are on the wire too: the numbers are public at the end.
    let other = stats
        .iter()
        .find(|row| row["slot"].as_u64() == Some(theirs as u64));
    assert!(
        other.is_some(),
        "the result holds the statistics of the other slot: {stats:?}"
    );
    // The statistics file of the server holds the same record at the end.
    let server_stats: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&server.stats).expect("the stats file exists"),
    )
    .expect("the stats file is JSON");
    assert_eq!(server_stats["match_statistics"], *result, "{server_stats}");
}
