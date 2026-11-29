//! Task 8a-1: client options from the command line and from the browser query.

use std::path::PathBuf;

use turts_client::options::{
    ClientOptions, options_from_query, parse_cli, parse_session_player_id, random_player_id,
};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| arg.to_string()).collect()
}

#[test]
fn solo_options_parse_with_defaults_and_exclude_the_server_options() {
    use turts_client::options::{SoloOptions, menu_options};
    let solo = parse_cli(&args(&["--solo", "games/holdfast.tar", "--headless"])).unwrap();
    assert_eq!(
        solo.solo,
        Some(SoloOptions {
            package: PathBuf::from("games/holdfast.tar"),
            computer_slot: 1,
            slot_options: Vec::new()
        })
    );
    assert!(solo.server_url.is_empty() && solo.ws_url.is_empty() && !solo.menu);
    let solo = parse_cli(&args(&[
        "--solo",
        "p",
        "--computer-slot",
        "0",
        "--server-bin",
        "/x/turts_server",
    ]))
    .unwrap();
    assert_eq!(solo.solo.as_ref().unwrap().computer_slot, 0);
    assert_eq!(solo.server_bin, Some(PathBuf::from("/x/turts_server")));
    for bad in [
        &["--solo", "p", "--server", "http://h:1"][..],
        &["--solo", "p", "--ws", "ws://h:1"][..],
        &[
            "--computer-slot",
            "1",
            "--server",
            "http://h:1",
            "--ws",
            "ws://h:2",
        ][..],
        &[
            "--server-bin",
            "x",
            "--server",
            "http://h:1",
            "--ws",
            "ws://h:2",
        ][..],
        &["--solo", "p", "--computer-slot", "256"][..],
        &["--solo"][..],
    ] {
        assert!(parse_cli(&args(bad)).is_err(), "{bad:?}");
    }
    // The menu is not a command line: no arguments at all is handled by main.
    assert!(parse_cli(&args(&[])).is_err());
    let menu = menu_options();
    assert!(menu.menu && menu.solo.is_none() && !menu.headless);
}

#[test]
fn options_from_query_reads_server_and_ws() {
    let options = options_from_query("?server=http://h:7000&ws=ws://h:7001").unwrap();
    assert_eq!(options.server_url, "http://h:7000");
    assert_eq!(options.ws_url, "ws://h:7001");
    assert!(!options.headless);

    // The same values, percent encoded, with an unrelated key and no leading `?`.
    let options =
        options_from_query("x=1&server=http%3A%2F%2Fh%3A7000&ws=ws%3A%2F%2Fh%3A7001").unwrap();
    assert_eq!(options.server_url, "http://h:7000");
    assert_eq!(options.ws_url, "ws://h:7001");

    let error = options_from_query("").unwrap_err();
    assert!(error.contains("server"), "{error}");
    let error = options_from_query("?server=http://h:7000").unwrap_err();
    assert!(error.contains("ws"), "{error}");
    let error = options_from_query("?server=&ws=ws://h:7001").unwrap_err();
    assert!(error.contains("server"), "{error}");
}

#[test]
fn resync_buffer_bound_is_shared_by_native_and_browser_options() {
    let native = parse_cli(&args(&[
        "--server",
        "http://h:7000",
        "--ws",
        "ws://h:7001",
        "--resync-buffer-batches",
        "17",
    ]))
    .unwrap();
    assert_eq!(native.resync_buffer_batches, 17);

    let browser =
        options_from_query("?server=http://h:7000&ws=ws://h:7001&resync_buffer_batches=17")
            .unwrap();
    assert_eq!(browser.resync_buffer_batches, 17);

    let default = ClientOptions::default();
    assert_eq!(default.resync_buffer_batches, 256);
    assert_eq!(
        options_from_query("?server=http://h:7000&ws=ws://h:7001")
            .unwrap()
            .resync_buffer_batches,
        256
    );
    let error = parse_cli(&args(&[
        "--server",
        "http://h:7000",
        "--ws",
        "ws://h:7001",
        "--resync-buffer-batches",
        "0",
    ]))
    .unwrap_err();
    assert!(error.contains("positive"), "{error}");
    let error = options_from_query("?server=http://h:7000&ws=ws://h:7001&resync_buffer_batches=0")
        .unwrap_err();
    assert!(error.contains("positive"), "{error}");
}

#[test]
fn parse_cli_reads_hooks() {
    let options = parse_cli(&args(&[
        "--server",
        "http://h:7000",
        "--ws",
        "ws://h:7001",
        "--headless",
        "--player-id",
        "42",
        "--frame-log",
        "frames.jsonl",
        "--out",
        "out.json",
        "--actions",
        "actions.json",
        "--raw-world-log",
        "wire.jsonl",
        "--move",
        "20.5,30",
        "--move-after-ticks",
        "9",
        "--move-unit",
        "1",
        "--hello-hash",
        "x",
        "--run-secs",
        "2.5",
        "--drop-delta-ticks",
        "10,90",
        "--drop-arrival-delta",
        "--hold-resync-snapshots",
        "3",
        "--hold-resync-snapshot-count",
        "1",
        "--command-trace",
        "trace.json",
        "--drop-world-changes",
        "extraction,refund",
    ]))
    .unwrap();
    assert_eq!(options.server_url, "http://h:7000");
    assert_eq!(options.ws_url, "ws://h:7001");
    assert!(options.headless);
    assert_eq!(options.player_id, Some(42));
    assert_eq!(options.frame_log, Some(PathBuf::from("frames.jsonl")));
    assert_eq!(options.out, Some(PathBuf::from("out.json")));
    assert_eq!(options.actions, Some(PathBuf::from("actions.json")));
    assert_eq!(options.raw_world_log, Some(PathBuf::from("wire.jsonl")));
    assert_eq!(options.auto_move, Some((20.5, 30.0)));
    assert_eq!(options.auto_move_after_ticks, 9);
    assert_eq!(options.move_unit, Some(1));
    assert_eq!(options.hello_hash, Some("x".to_string()));
    assert_eq!(options.run_secs, Some(2.5));
    assert_eq!(options.drop_delta_offsets, vec![10, 90]);
    assert!(options.drop_arrival_delta);
    assert_eq!(options.hold_resync_snapshots, 3);
    assert_eq!(options.hold_resync_snapshot_count, Some(1));
}

#[test]
fn options_parse_new_hooks() {
    let options = parse_cli(&args(&[
        "--server",
        "http://h:7000",
        "--ws",
        "ws://h:7001",
        "--produce",
        "17,forge:hardened_shells",
        "--produce-when-inventory",
        "17,forge:shell,10",
        "--live-report",
        "owner-report.json",
        "--move",
        "24,14",
        "--move-unit",
        "11",
        "--move-release-file",
        "release.flag",
    ]))
    .unwrap();
    assert_eq!(options.produce, Some((17, "forge:hardened_shells".into())));
    assert_eq!(
        options.produce_when_inventory,
        Some((17, "forge:shell".into(), 10))
    );
    assert_eq!(
        options.live_report,
        Some(PathBuf::from("owner-report.json"))
    );
    assert_eq!(
        options.move_release_file,
        Some(PathBuf::from("release.flag"))
    );
}

#[test]
fn parse_cli_defaults_and_errors() {
    let options = parse_cli(&args(&["--server", "http://h:7000", "--ws", "ws://h:7001"])).unwrap();
    let default = ClientOptions::default();
    assert_eq!(default.auto_move_after_ticks, 5);
    assert_eq!(options.auto_move_after_ticks, 5);
    assert!(!options.headless);
    assert_eq!(options.player_id, None);
    assert_eq!(options.auto_move, None);
    assert!(options.drop_delta_offsets.is_empty());
    assert!(!options.drop_arrival_delta);
    assert_eq!(options.hold_resync_snapshots, 0);

    let error = parse_cli(&args(&["--ws", "ws://h:7001"])).unwrap_err();
    assert!(error.contains("--server"), "{error}");
    let error = parse_cli(&args(&["--server", "http://h:7000"])).unwrap_err();
    assert!(error.contains("--ws"), "{error}");

    let base = ["--server", "http://h:7000", "--ws", "ws://h:7001"];
    let with = |extra: &[&str]| args(&[&base[..], extra].concat());
    let error = parse_cli(&with(&["--bogus"])).unwrap_err();
    assert!(error.contains("--bogus"), "{error}");
    let error = parse_cli(&with(&["--player-id"])).unwrap_err();
    assert!(error.contains("--player-id"), "{error}");
    let error = parse_cli(&with(&["--player-id", "abc"])).unwrap_err();
    assert!(error.contains("--player-id"), "{error}");
    let error = parse_cli(&with(&["--move", "1"])).unwrap_err();
    assert!(error.contains("--move"), "{error}");
    let error = parse_cli(&with(&["--drop-delta-ticks", "1,x"])).unwrap_err();
    assert!(error.contains("--drop-delta-ticks"), "{error}");
    let error = parse_cli(&with(&["--drop-world-changes", "extraction,unknown"])).unwrap_err();
    assert!(error.contains("--drop-world-changes"), "{error}");
    let error = parse_cli(&with(&["--drop-world-changes", "charge,charge"])).unwrap_err();
    assert!(error.contains("duplicate"), "{error}");
    let error = parse_cli(&with(&["--hold-resync-snapshot-count", "1"])).unwrap_err();
    assert!(
        error.contains("requires --hold-resync-snapshots"),
        "{error}"
    );
    let error = parse_cli(&with(&[
        "--hold-resync-snapshots",
        "4",
        "--hold-resync-snapshot-count",
        "0",
    ]))
    .unwrap_err();
    assert!(error.contains("positive"), "{error}");
}

#[test]
fn random_player_ids_differ() {
    assert_ne!(random_player_id(), random_player_id());
}

#[test]
fn session_player_id_keeps_full_u64_decimal_precision_and_rejects_corrupt_values() {
    assert_eq!(
        parse_session_player_id("18446744073709551615"),
        Some(u64::MAX)
    );
    assert_eq!(parse_session_player_id("42"), Some(42));
    for corrupt in ["", "-1", "+1", " 42", "42 ", "1.0", "18446744073709551616"] {
        assert_eq!(
            parse_session_player_id(corrupt),
            None,
            "invalid session id {corrupt:?} is rejected"
        );
    }
}

/// B5, the other direction: every flag that the usage text lists is a flag that `parse_cli`
/// knows. A switch parses on its own; an option with a value asks for the value.
#[test]
fn every_flag_in_the_usage_is_known_to_parse_cli() {
    let flags: Vec<&str> = turts_client::options::USAGE
        .lines()
        .filter(|line| line.starts_with("  --"))
        .flat_map(|line| line.split_whitespace().take(1))
        .map(|flag| flag.trim_end_matches(','))
        .filter(|flag| *flag != "--help")
        .collect();
    assert!(flags.len() >= 15, "the scan found too few flags: {flags:?}");
    for flag in flags {
        let list = args(&["--server", "http://h:7000", "--ws", "ws://h:7001", flag]);
        let Err(error) = parse_cli(&list) else {
            continue;
        };
        assert!(!error.contains("unknown argument"), "{flag}: {error}");
        assert!(error.contains(flag), "{flag}: {error}");
    }
}

#[test]
fn wants_help_finds_both_spellings() {
    use turts_client::options::wants_help;
    assert!(wants_help(&args(&["--help"])));
    assert!(wants_help(&args(&["--server", "x", "-h"])));
    assert!(!wants_help(&args(&["--server", "x"])));
}

#[test]
fn reorder_grace_hook_is_read_from_the_command_line_and_defaults_to_none() {
    let base = ["--server", "http://h:7000", "--ws", "ws://h:7001"];
    assert_eq!(parse_cli(&args(&base)).unwrap().reorder_grace_ticks, None);
    let mut with = base.to_vec();
    with.extend(["--reorder-grace-ticks", "0"]);
    assert_eq!(
        parse_cli(&args(&with)).unwrap().reorder_grace_ticks,
        Some(0)
    );
    let mut bad = base.to_vec();
    bad.extend(["--reorder-grace-ticks", "x"]);
    assert!(parse_cli(&args(&bad)).is_err());
}
