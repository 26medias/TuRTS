//! Solo play: the client starts the headless server as a child process and joins it.
//!
//! How shipped games do it: Factorio, Minecraft and most RTS games that have dedicated-server
//! code start a local server (in process or as a child process) for single-player and connect to
//! it over the loopback interface, so single-player and multiplayer run the same code. This client
//! uses a child process because `turts_client` must not depend on `turts_sim` or `turts_server`
//! (`scripts/boundary.sh`), and a workspace build must not unify the client features into the
//! server.
//!
//! What this module does:
//! 1. It makes a private temporary folder (mode 0700 on Unix) and writes `server.ron` there. The
//!    server listens on 127.0.0.1 only, on two free ports, with the Immediate start policy and the
//!    computer in one slot.
//! 2. It starts `turts_server` with the standard input as a pipe (`--exit-when-stdin-closes`).
//! 3. It waits until `/advertisement.json` answers. The client then joins by its normal path.
//! 4. It stops the server on drop. If the client dies without a drop (SIGKILL, a crash), the
//!    operating system closes the pipe, the server reads the end of its standard input, and it
//!    exits by itself (`turts_server/src/parent_watch.rs`). A Windows parent that dies closes its
//!    handles in the same way, so the same pipe works there (NOT RUN: no Windows computer here).

use std::fs;
use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::options::SoloOptions;

/// The simulation tick rate of a solo match (the same default as the match host).
const TICK_HZ: u16 = 20;
/// How long the server may need to boot and start to answer.
const START_LIMIT: Duration = Duration::from_secs(60);
/// How long a server may take to exit after its standard input closed, before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(3);
/// Tries with other ports when a port was taken between the check and the server bind.
const PORT_TRIES: usize = 3;

/// A running solo server. Dropping it stops the process and deletes its folder.
pub struct SoloServer {
    child: Child,
    /// The private folder. `None` while the server starts: the caller of `start_in` owns it then.
    dir: Option<PathBuf>,
    pub http_url: String,
    pub ws_url: String,
}

impl SoloServer {
    /// Start the server for `options` and wait until it answers. `server_bin` is the `--server-bin`
    /// value; without it the server is `turts_server` next to this executable.
    pub fn start(options: &SoloOptions, server_bin: Option<&Path>) -> Result<Self, String> {
        let server_bin = server_executable(server_bin)?;
        let dir = private_dir()?;
        match start_in(&dir, options, &server_bin) {
            Ok(server) => Ok(server),
            Err(error) => {
                let _ = fs::remove_dir_all(&dir);
                Err(error)
            }
        }
    }

    /// A stand-in for a running server: the given process, with no folder (tests of the menu).
    #[cfg(test)]
    pub(crate) fn from_child(child: Child) -> Self {
        Self {
            child,
            dir: None,
            http_url: "http://127.0.0.1:1".into(),
            ws_url: "ws://127.0.0.1:2".into(),
        }
    }

    /// The process id of the server (the proof reads it from the client log).
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Stop the server: close its standard input, give it a short time to exit, then kill it.
    /// It is safe to call this more than once.
    pub fn stop(&mut self) {
        self.stop_process();
        if let Some(dir) = self.dir.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    fn stop_process(&mut self) {
        drop(self.child.stdin.take());
        let end = Instant::now() + STOP_GRACE;
        while Instant::now() < end {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Drop for SoloServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The server executable: the given path, or `turts_server` next to this executable.
pub fn server_executable(given: Option<&Path>) -> Result<PathBuf, String> {
    let path = match given {
        Some(path) => path.to_path_buf(),
        None => std::env::current_exe()
            .map_err(|error| format!("cannot find this executable: {error}"))?
            .with_file_name(format!("turts_server{}", std::env::consts::EXE_SUFFIX)),
    };
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!(
            "the server executable `{}` does not exist; put turts_server next to turts_client or give --server-bin",
            path.display()
        ))
    }
}

/// Delete the private folders that clients left behind when they died with no clean exit (SIGKILL,
/// SIGTERM, a crash). The folder name holds the pid of its client. The server of such a client has
/// already stopped by itself (`--exit-when-stdin-closes`). Only Linux can tell that a pid is gone
/// (`/proc`); on other systems this removes nothing. A folder of another user is mode 0700 and stays.
pub fn remove_stale_folders(base: &Path) {
    let Ok(entries) = fs::read_dir(base) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(pid) = name
            .strip_prefix("turts-solo-")
            .and_then(|rest| rest.split('-').next())
            .and_then(|pid| pid.parse::<u32>().ok())
        else {
            continue;
        };
        let gone = cfg!(target_os = "linux")
            && pid != std::process::id()
            && !Path::new(&format!("/proc/{pid}")).exists();
        if gone {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// A new private folder under the temporary folder of the user.
fn private_dir() -> Result<PathBuf, String> {
    remove_stale_folders(&std::env::temp_dir());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let dir = std::env::temp_dir().join(format!("turts-solo-{}-{nanos}", std::process::id()));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(&dir)
        .map_err(|error| format!("cannot make the folder `{}`: {error}", dir.display()))?;
    Ok(dir)
}

/// Two free ports on 127.0.0.1. Another program can take one before the server binds it: the
/// caller tries again when the server stops early.
fn free_ports() -> Result<(u16, u16), String> {
    let bind = || {
        TcpListener::bind("127.0.0.1:0")
            .map_err(|error| format!("no free port on 127.0.0.1: {error}"))
    };
    let (first, second) = (bind()?, bind()?);
    let port = |listener: &TcpListener| {
        listener
            .local_addr()
            .map(|address| address.port())
            .map_err(|error| format!("cannot read a port: {error}"))
    };
    Ok((port(&first)?, port(&second)?))
}

/// The package archive for the server: a `.tar` as it is, a directory packed into `dir`.
fn package_archive(package: &Path, dir: &Path) -> Result<PathBuf, String> {
    if package.is_dir() {
        let bytes = turts_mod_runtime::pack::pack_dir(package)
            .map_err(|error| format!("package `{}`: {error}", package.display()))?;
        let archive = dir.join("game.tar");
        fs::write(&archive, bytes)
            .map_err(|error| format!("cannot write `{}`: {error}", archive.display()))?;
        Ok(archive)
    } else if package.is_file() {
        fs::canonicalize(package)
            .map_err(|error| format!("package `{}`: {error}", package.display()))
    } else {
        Err(format!(
            "package `{}` is not a file or a directory",
            package.display()
        ))
    }
}

/// The text of `server.ron` for one solo match. The package path is written as a RON string.
pub fn server_ron(archive: &Path, http_port: u16, ws_port: u16) -> String {
    format!(
        "(\n    game_package: {:?},\n    http_listen: \"127.0.0.1:{http_port}\",\n    \
         ws_listen: \"127.0.0.1:{ws_port}\",\n    public_url: \"http://127.0.0.1:{http_port}\",\n    \
         tick_hz: {TICK_HZ},\n    start_policy: Immediate,\n)\n",
        archive.display().to_string()
    )
}

fn start_in(dir: &Path, options: &SoloOptions, server_bin: &Path) -> Result<SoloServer, String> {
    let archive = package_archive(&options.package, dir)?;
    let mut last_error = String::new();
    for _ in 0..PORT_TRIES {
        let (http_port, ws_port) = free_ports()?;
        fs::write(
            dir.join("server.ron"),
            server_ron(&archive, http_port, ws_port),
        )
        .map_err(|error| format!("cannot write server.ron: {error}"))?;
        let log = fs::File::create(dir.join("server.log"))
            .map_err(|error| format!("cannot write server.log: {error}"))?;
        let child = Command::new(server_bin)
            .arg(dir.join("server.ron"))
            .arg("--computer-slot")
            .arg(options.computer_slot.to_string())
            .args(
                options
                    .slot_options
                    .iter()
                    .flat_map(|(slot, option, choice)| {
                        [
                            "--slot-option".to_string(),
                            format!("{slot},{option},{choice}"),
                        ]
                    }),
            )
            .arg("--exit-when-stdin-closes")
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::from(
                log.try_clone().map_err(|error| error.to_string())?,
            ))
            .stderr(Stdio::from(log))
            .spawn()
            .map_err(|error| format!("cannot start `{}`: {error}", server_bin.display()))?;
        let mut server = SoloServer {
            child,
            dir: None,
            http_url: format!("http://127.0.0.1:{http_port}"),
            ws_url: format!("ws://127.0.0.1:{ws_port}"),
        };
        match wait_until_ready(&mut server, dir) {
            Ok(()) => {
                server.dir = Some(dir.to_path_buf());
                return Ok(server);
            }
            Err(error) => {
                last_error = error;
                server.stop_process();
                // Only a taken port is worth another try: a bad package fails again.
                if !last_error.contains("in use") {
                    break;
                }
            }
        }
    }
    Err(last_error)
}

/// Wait until the HTTP listener of the server answers, the server stops, or the limit passes.
fn wait_until_ready(server: &mut SoloServer, dir: &Path) -> Result<(), String> {
    let url = format!("{}/advertisement.json", server.http_url);
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(2)))
        .build()
        .new_agent();
    let end = Instant::now() + START_LIMIT;
    loop {
        if let Ok(Some(status)) = server.child.try_wait() {
            return Err(format!(
                "the solo server stopped while it started ({status}): {}",
                log_tail(dir)
            ));
        }
        if agent.get(&url).call().is_ok() {
            return Ok(());
        }
        if Instant::now() >= end {
            return Err(format!(
                "the solo server did not answer in {} seconds: {}",
                START_LIMIT.as_secs(),
                log_tail(dir)
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The last lines of `server.log`, for an error message.
fn log_tail(dir: &Path) -> String {
    let mut text = String::new();
    if let Ok(mut file) = fs::File::open(dir.join("server.log")) {
        let _ = file.read_to_string(&mut text);
    }
    let lines: Vec<&str> = text.lines().rev().take(6).collect();
    lines.into_iter().rev().collect::<Vec<_>>().join(" | ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_ron_binds_the_loopback_interface_only_and_starts_at_once() {
        let text = server_ron(Path::new("/tmp/a b/game.tar"), 41000, 41001);
        assert!(text.contains("http_listen: \"127.0.0.1:41000\""), "{text}");
        assert!(text.contains("ws_listen: \"127.0.0.1:41001\""), "{text}");
        assert!(
            text.contains("public_url: \"http://127.0.0.1:41000\""),
            "{text}"
        );
        assert!(text.contains("start_policy: Immediate"), "{text}");
        assert!(!text.contains("0.0.0.0"), "{text}");
        assert!(
            text.contains("game_package: \"/tmp/a b/game.tar\""),
            "{text}"
        );
    }

    #[test]
    fn two_free_ports_differ() {
        let (first, second) = free_ports().unwrap();
        assert_ne!(first, second);
    }

    #[test]
    fn a_missing_server_executable_names_the_path_and_the_option() {
        let error = server_executable(Some(Path::new("/nonexistent/turts_server"))).unwrap_err();
        assert!(error.contains("/nonexistent/turts_server"), "{error}");
        assert!(error.contains("--server-bin"), "{error}");
    }

    #[test]
    fn a_missing_package_is_refused_before_a_process_starts() {
        let dir = private_dir().unwrap();
        let error = package_archive(Path::new("/nonexistent/game.tar"), &dir).unwrap_err();
        assert!(error.contains("not a file or a directory"), "{error}");
        fs::remove_dir_all(dir).unwrap();
    }

    /// Red when a folder of a dead client stays, or when a folder of a live client goes.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_sweep_removes_the_folder_of_a_dead_client_and_keeps_a_live_one() {
        let base = std::env::temp_dir().join(format!("turts_sweep_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        // 4294967294 is above the largest pid of Linux: no such process.
        let dead = base.join("turts-solo-4294967294-1");
        let mine = base.join(format!("turts-solo-{}-1", std::process::id()));
        let parent = base.join(format!(
            "turts-solo-{}-1",
            std::os::unix::process::parent_id()
        ));
        let other = base.join("something-else");
        for dir in [&dead, &mine, &parent, &other] {
            fs::create_dir_all(dir).unwrap();
        }
        remove_stale_folders(&base);
        let exists = |dir: &Path| dir.exists();
        let state = (
            exists(&dead),
            exists(&mine),
            exists(&parent),
            exists(&other),
        );
        fs::remove_dir_all(&base).unwrap();
        assert_eq!(state, (false, true, true, true));
    }

    #[cfg(unix)]
    #[test]
    fn the_private_folder_is_closed_to_other_users() {
        use std::os::unix::fs::PermissionsExt;
        let dir = private_dir().unwrap();
        let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(mode, 0o700);
    }
}
