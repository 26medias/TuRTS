//! Solo play (`--solo`): the client starts the headless server as a child process, joins it, and
//! no server stays behind. Linux only: the checks read `/proc`.
//!
//! The tests start the real `turts_client` and `turts_server` binaries. The server must be in the
//! folder of the client binary, so they carry `#[ignore]`:
//! `cargo build --release -p turts_server` then
//! `cargo test --release -p turts_client --test solo_process -- --ignored --test-threads=1`.
//! `scripts/acceptance.sh` runs them. A test may name the example packages.

#![cfg(target_os = "linux")]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const CLIENT: &str = env!("CARGO_BIN_EXE_turts_client");

/// The solo client: its stderr lines come through a channel.
struct SoloClient {
    child: Child,
    lines: Receiver<String>,
    server_pid: Option<u32>,
}

impl SoloClient {
    fn start(dir: &Path, run_secs: u32) -> Self {
        assert!(
            Path::new(CLIENT).with_file_name("turts_server").exists(),
            "build the server first (cargo build --release -p turts_server)"
        );
        let package = dir.join("holdfast.tar");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
        fs::write(
            &package,
            turts_mod_runtime::pack::pack_dir(&root).expect("holdfast packs"),
        )
        .unwrap();
        let tmp = dir.join("tmp");
        fs::create_dir_all(&tmp).unwrap();
        let mut child = Command::new(CLIENT)
            .args(["--solo"])
            .arg(&package)
            .args(["--headless", "--run-secs", &run_secs.to_string(), "--out"])
            .arg(dir.join("report.json"))
            // The private folder of the server goes here, so the test can look at it.
            .env("TMPDIR", &tmp)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("turts_client starts");
        let (sender, lines) = channel();
        let stderr = child.stderr.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            lines,
            server_pid: None,
        }
    }

    /// Wait for the line that names the server process, and return its pid.
    fn wait_for_server_pid(&mut self) -> u32 {
        let end = Instant::now() + Duration::from_secs(60);
        while Instant::now() < end {
            if let Ok(line) = self.lines.recv_timeout(Duration::from_millis(200))
                && let Some(rest) = line.strip_prefix("turts_client: solo server pid ")
            {
                let pid: u32 = rest.split_whitespace().next().unwrap().parse().unwrap();
                self.server_pid = Some(pid);
                return pid;
            }
        }
        panic!("the client printed no solo server pid in 60 s");
    }
}

impl Drop for SoloClient {
    fn drop(&mut self) {
        // A failed test must not leave a process behind: stop only the two that this test started.
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(pid) = self.server_pid {
            let _ = Command::new("kill")
                .arg(pid.to_string())
                .stderr(Stdio::null())
                .status();
        }
    }
}

/// A process that exists and is not a zombie (a zombie has ended; its parent has not read it).
fn alive(pid: u32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            let state = stat
                .rsplit(") ")
                .next()
                .and_then(|rest| rest.chars().next());
            state != Some('Z') && state != Some('X')
        }
        Err(_) => false,
    }
}

fn wait_until_gone(pid: u32, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if !alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    !alive(pid)
}

fn test_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn report(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(dir.join("report.json")).expect("the report exists")).unwrap()
}

/// Red when the join does not work (no welcome, no units), when the client leaves its server
/// running at a normal exit, or when it leaves its folder behind.
#[test]
#[ignore]
fn solo_headless_joins_plays_and_leaves_no_server_and_no_folder() {
    let dir = test_dir("solo_normal_exit");
    let mut client = SoloClient::start(&dir, 8);
    let server = client.wait_for_server_pid();
    assert!(
        alive(server),
        "the server is not running right after the start line"
    );
    let status = client.child.wait().expect("the client ends");
    assert_eq!(status.code(), Some(0), "{status:?}");
    let report = report(&dir);
    assert_eq!(report["welcomed"], true, "{report}");
    assert_eq!(report["slot"], 0, "{report}");
    assert_eq!(
        report["rejected_reason"],
        serde_json::Value::Null,
        "{report}"
    );
    let units = report["final_positions"]
        .as_object()
        .expect("final_positions")
        .len();
    assert!(units > 0, "no unit replicated: {report}");
    assert!(
        wait_until_gone(server, Duration::from_secs(5)),
        "server {server} is still alive after the client exit"
    );
    let left: Vec<_> = fs::read_dir(dir.join("tmp")).unwrap().collect();
    assert!(left.is_empty(), "the private folder stays: {left:?}");
}

/// Red when the server does not watch its parent: a client that dies with SIGKILL cannot stop it.
#[test]
#[ignore]
fn solo_server_stops_by_itself_when_the_client_is_killed() {
    let dir = test_dir("solo_sigkill");
    let mut client = SoloClient::start(&dir, 120);
    let server = client.wait_for_server_pid();
    // The server really runs and the client really joined it (a vacuous "gone" is not enough).
    std::thread::sleep(Duration::from_secs(3));
    assert!(alive(server), "the server is not running before the kill");
    client.child.kill().expect("SIGKILL to the client"); // Child::kill is SIGKILL on Unix
    client.child.wait().unwrap();
    assert!(
        wait_until_gone(server, Duration::from_secs(5)),
        "server {server} is still alive 5 s after its client was killed"
    );
}

#[test]
#[ignore]
fn solo_refuses_a_missing_package_with_exit_1_and_no_server() {
    let dir = test_dir("solo_bad_package");
    let output = Command::new(CLIENT)
        .args([
            "--solo",
            "/nonexistent/game.tar",
            "--headless",
            "--run-secs",
            "5",
        ])
        .env("TMPDIR", &dir)
        .output()
        .expect("turts_client starts");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("not a file or a directory"), "{stderr}");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "a folder stays");
}

#[test]
#[ignore]
fn solo_with_a_package_that_has_no_computer_profile_fails_with_the_server_reason() {
    let dir = test_dir("solo_no_bot");
    let package = dir.join("base.tar");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/base");
    fs::write(&package, turts_mod_runtime::pack::pack_dir(&root).unwrap()).unwrap();
    let output = Command::new(CLIENT)
        .args(["--solo"])
        .arg(&package)
        .args(["--headless", "--run-secs", "5"])
        .env("TMPDIR", &dir)
        .output()
        .expect("turts_client starts");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("solo server stopped while it started"),
        "{stderr}"
    );
    assert!(!dir.join("tmp").exists());
    let left: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, ["base.tar"], "the private folder stays: {left:?}");
}
