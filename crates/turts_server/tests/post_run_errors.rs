//! The checks after `App::run` in `main.rs` (the match record, the bot host) read the errors that a system
//! of the last frame kept. Before, they read a world that `App::run` had emptied, so they never fired and a
//! match with a failed record ended with exit code 0. Each test names the defect that makes it red.

mod support;

use std::net::SocketAddr;
use std::process::{Command, Stdio};

/// `--record /dev/full`: every write of the record fails ("No space left on device"). The host must say so
/// and exit with a code that is not 0. Red when the post-run check reads an empty world (the exit code is 0,
/// and no line `match record failed` is on stderr after the run).
#[test]
fn a_failed_match_record_gives_a_non_zero_exit() {
    if !std::path::Path::new("/dev/full").exists() {
        return;
    }
    let dir = support::test_dir("post_run_record");
    let package = support::pack("acme", &dir);
    let http = SocketAddr::from(([127, 0, 0, 1], support::free_port()));
    let ws = SocketAddr::from(([127, 0, 0, 1], support::free_port()));
    let config = dir.join("server.ron");
    std::fs::write(
        &config,
        format!(
            "(\n    game_package: {:?},\n    http_listen: \"{http}\",\n    ws_listen: \"{ws}\",\n    public_url: \"http://{http}\",\n    tick_hz: 20,\n)\n",
            package.display().to_string()
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_turts_server"))
        .arg(&config)
        .args(["--record", "/dev/full", "--run-ticks", "30"])
        .stdout(Stdio::null())
        .output()
        .expect("the server runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("match record failed"), "{stderr}");
}
