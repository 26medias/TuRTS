//! Server configuration (server.ron) and the command line.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// The last line of every command line error.
const USAGE: &str = "usage: turts_server <server.ron> [options]. Run `turts_server --help` for \
                     the options.";

/// The text of `turts_server --help`. A test reads this file and checks that every option and
/// every `HostConfig` field appears here.
pub const HELP: &str = "\
usage: turts_server <server.ron> [options]
       turts_server --help

Run the headless authoritative server. It loads the game package that server.ron names,
serves the package to clients over HTTP, and runs the match over WebSocket.

server.ron is one RON record. The listener, package, URL and tick fields are required:
  game_package  Path of the package archive that turts-pack wrote.
  http_listen   Address of the HTTP listener, for example \"127.0.0.1:7000\". Port 0 takes a free
                port; the line `LISTENING http=... ws=...` on stdout names the ports that were bound.
  ws_listen     Address of the WebSocket listener, for example \"127.0.0.1:7001\". Port 0 takes a
                free port, named in the same line.
  public_url    The HTTP address that clients use, for example \"http://127.0.0.1:7000\".
                The lockfile and the advertisement build their URLs from it. When http_listen has
                port 0, write port 0 here too: the server puts the real port in its place.
  tick_hz       Simulation ticks per second. It must be above 0.
  static_dir    A folder that the HTTP listener also serves, for the browser page.
  bots          Optional list of (slot, profile, seed) public bot selections.
  bot_limits    Optional decision limits and projection_rows host ceiling; engine defaults apply.
  start_policy  Optional override: Immediate, AllSeated, or AllSeatedReady with countdown_secs.
  disconnect_grace_secs
                Optional. In a match of two or more human players, a human who has no
                connection for longer than this many seconds is Defeated with the reason
                \"Disconnected\", and the victory rule decides the match. A page reload inside the
                time takes the slot back. A match with one human and bots has no such rule.
                It must be above 0. The host operator wins: when this field is written, its value
                is used and the DisconnectedFor clause of the package is ignored. When it is not
                written, the clause of the package is used. When neither is written, the time is
                45 seconds.
  match_seed    Optional unsigned 64-bit seed of the match. The \"random\" function of a package
                script uses it. A bot slot of --computer-slot uses it. A package with terrain
                takes its private terrain seed from it, unless terrain_seed_file is written.
                So the same match_seed, the same package and the same bots give a match that
                repeats. Absent: a random seed from the operating system. The \"match_seed\" field
                of the --stats file holds the seed of the run. A host that writes it makes the
                private terrain repeatable: keep the file private.
  script_spawns_per_tick
                Optional. The most spawn_unit operations of the package script that the match
                accepts in one tick. Default and maximum 16. A lower value lowers the limit; a
                package cannot raise it. The next operations are refused with
                \"too_many_spawns_this_tick\".
  script_units_max
                Optional. The most living units that the package script spawned in the match.
                Default and maximum 600. A lower value lowers the limit; a package cannot raise
                it. A spawn over the limit is refused with \"too_many_script_units\".
  terrain_seed_file Optional private file with one unsigned decimal 64-bit terrain seed.
                Absent: a seed that follows from match_seed when it is written, else a private
                seed from operating-system entropy.
  terrain_provenance Optional new private provenance file. Default: .turts-private/terrain-*.json.
                Both paths must stay outside static_dir. Files are never overwritten.

HTTP endpoints (GET):
  /advertisement.json            The package name and version, the engine and protocol
                                 versions, and the URL and hash of the lockfile.
  /lockfile.json                 The packages that the match uses, with their hashes and URLs.
  /packages/<id>-<version>.tar   The package archive. The hash in the lockfile is its hash.
  Any other path comes from static_dir, when it is set.

Options:
  --tick-log PATH
                  Write one line for each unit and tick to PATH: tick,wall_ns,unit_id,x,y.
                  This option is a test hook. It is off when --synthetic-units is above 0.
  --stats PATH    Rewrite PATH with one line of JSON statistics every second and at exit.
                  The match result is in the fields match_state (\"running\" or \"over\"),
                  match_end_tick (a tick number, or null while the match runs) and
                  match_outcomes (one record for each slot: slot, outcome, reason, tick; the
                  outcome is null until the slot is decided).
                  `unit_types` (API 0.2.36 build): one row for each owner that has an entity, with the
                  count of each unit type id that is alive (`alive`) and of each building that is
                  still a construction site (`under_construction`); the neutral owner is slot 255.
                  Also enable private session observations in the sibling PATH.sessions.jsonl (mode 0600).
                  This option is a local test hook; the file is not served over HTTP.
  --send-trace PATH
                  Write one CSV line for each session and state pump to PATH (mode 0600): the
                  frames sent, the frames not acknowledged, the backlog in ticks, the loss
                  declarations and the restarts. The first line names the fields.
                  This option is a local test hook; the file is not served over HTTP.
  --bot SLOT,PROFILE,SEED
                  Select a public bot profile, for example 1,skirmish:opponent,42.
                  Repeat this option for different bot slots.
  --computer-slot SLOT
                  Select the sole exported public bot profile. Ambiguous profiles are refused.
  --slot-option SLOT,OPTION,CHOICE
                  Pick a lobby choice for a slot, for example 1,faction,machines (API 0.2.27).
                  The package declares the options in match.ron. Repeat for more choices. A slot
                  or an option that the command line does not name keeps the default choice.
                  A person in a lobby (AllSeated, AllSeatedReady) picks their own choice there;
                  with the Immediate policy this option is the only way to pick. With
                  --computer-slot, the profile of the computer fits the choice of its slot.
  --script-log PATH
                  Write one JSON line for each call of the package script (init or on_events):
                  identity \"Script\", tick, call, events and the operations that the call
                  queued. A test hook for the replay of a scripted match.
  --economy-log PATH
                  Write trusted economy audit JSONL to PATH. The file contains private data
                  for all players and is intended only for local test evidence. The file is
                  large: about 1 GB for 86 seconds of a bot-against-bot match (0.85 MB for
                  each tick of a Holdfast match). Do not use it for many matches. The audit
                  accepts the orders that the engine gives (start orders, spawn orders, the
                  order of a rally on a resource node), a surrender, a forfeit of the host and
                  the end of the match (an operation of the phase Outcome).
  --audit         Check the economy audit while the match runs, in this process (no log file, so no
                  multi-gigabyte file for a long match). A second thread reads each record that the
                  sink makes and runs the validator of turts_audit on it (`StreamValidator`, the
                  same rules as the file audit). At the first record that breaks a rule the host
                  prints the reason on stderr and exits with code 1. At the end of the match it
                  prints one line `turts_server: AUDIT OK: N records, T ticks, K technologies, C conversions` on
                  stderr and exits
                  with its normal code. It can be used with --economy-log: the file then holds
                  the records that the thread checked. A package with terrain is checked too (the
                  columns of the terrain are in the first record and in a later record only when
                  they change). Not supported: a lobby match whose sight inputs are not final at
                  the first record.
  --record PATH   Write the match record: a JSON line for the header, for each tick that had
                  an input (slot claims, forfeits, script operations, the commands of players
                  and bots) and for a check every second, at the end of the match and at the
                  tick of --run-ticks. A check holds the SHA-256 of the full audited state
                  and of the match statistics, the end tick and the outcome of each slot. The file is small: a check is 150
                  bytes (one for each second) and a tick with commands is 1 to 2 KB (277 KB for
                  a Holdfast match of 13 minutes). The record holds the commands of all players:
                  it is private test evidence, as the economy log.
  --replay PATH   Do not serve a match. Boot the package of server.ron, check that it is the
                  package of the record at PATH (hash) and run the match again from the
                  recorded inputs, with no client, no bot and no script. Compare the state hash,
                  the end tick and the outcome of each slot with each check of the record. Print
                  one line and exit with 0 when all are equal. At the first difference, print
                  it on stderr and exit with 1. Use the same build and the same server.ron
                  that made the record. A package with terrain needs the same terrain_seed_file.
  --command-script PATH
                  Apply fixed-tick JSON order envelopes without a network client.
  --order-log PATH
                  Write deterministic order state changes: tick,unit_id,state,reason.
  --synthetic-units N
                  Add N units of the first unit type of the package. A system gives each
                  one a new move target every 40 ticks. Use it for load runs.
  --run-ticks N   Exit with code 0 after N simulation ticks. The server may run a few ticks
                  past N. The tick counter stops when the match is over: with N above the end
                  tick of the match, the server does not exit (use --exit-at-match-end).
  --exit-at-match-end
                  Exit with code 0 after the match is over. The server first writes the final
                  --stats file. It waits 2 seconds before it exits, so that the connected
                  clients receive the final snapshot with the result. With --max-speed no client
                  can be connected, and it does not wait. Refused when the package has no victory
                  rule. Off by default.
  --max-speed     Test hook. Run the ticks with no wall-clock pacing: one tick for each loop,
                  as fast as the machine can go. The tick logic does not change. Allowed only
                  when a bot plays every slot (--bot SLOT,PROFILE,SEED for each slot), so that
                  no player can join; otherwise the server refuses to start. Use it with
                  --exit-at-match-end to run many matches fast. Off by default.
  --exit-when-stdin-closes
                  Exit with code 0 when standard input reaches its end (the pipe has no writer
                  left). A program that starts this server as a child process (the solo play of
                  turts_client --solo) keeps the write end of a pipe open. When that program
                  dies, for any reason, the operating system closes the pipe and the server
                  stops by itself, so no server stays behind. Do not use it with a terminal
                  or with a standard input that is already closed. Off by default.
  --help, -h      Print this text and exit with 0.

Exit codes:
  0  The server ended well (--run-ticks reached, or the match is over with
     --exit-at-match-end).
  1  The server could not start, or it stopped on an error. The reason is on stderr. An
     error in the package names the package, the file, and the field.";

/// Whether the command line asks for the help text.
pub fn wants_help(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--help" || arg == "-h")
}

/// The fields of `server.ron` (design 4.4). `static_dir` is the plan's optional extra: the
/// folder that the HTTP server serves for the browser page.
#[derive(Debug, Clone, Deserialize)]
pub struct HostConfig {
    /// Path of the game package archive.
    pub game_package: String,
    pub http_listen: String,
    pub ws_listen: String,
    pub public_url: String,
    pub tick_hz: u16,
    #[serde(default)]
    pub static_dir: Option<String>,
    #[serde(default)]
    pub start_policy: Option<turts_mod_api::StartPolicy>,
    /// Explicit public profiles. Loading a package does not activate its profiles.
    #[serde(default)]
    pub bots: Vec<BotConfig>,
    #[serde(default)]
    pub bot_limits: BotLimitsConfig,
    #[serde(default)]
    pub terrain_seed_file: Option<String>,
    #[serde(default)]
    pub terrain_provenance: Option<String>,
    /// How long a human may stay disconnected in a match of two or more humans before the slot is
    /// Defeated with the reason Disconnected (seconds). `None` when `server.ron` does not write the
    /// field: then the `DisconnectedFor(secs: N)` clause of the package decides, and without it
    /// `DEFAULT_DISCONNECT_GRACE_SECS`. A written value always wins (the host operator decides,
    /// `disconnect::effective_grace_secs`).
    #[serde(default)]
    pub disconnect_grace_secs: Option<u32>,
    /// The seed of the match. The script's `random`, the seed of a `--computer-slot` bot and the private
    /// terrain seed (when no `terrain_seed_file` is written) take their numbers from it (design 6,
    /// S6; the terrain seed: spec 6.2, invariant 15). Absent: the server draws a seed from the
    /// operating system, and writes it to the `--stats` file as `match_seed`, so a run can be repeated.
    #[serde(default)]
    pub match_seed: Option<u64>,
    /// The most accepted `spawn_unit` operations in one tick. It can only lower the engine
    /// limit (`turts_sim::gameops::MAX_SPAWNS_PER_TICK`).
    #[serde(default)]
    pub script_spawns_per_tick: Option<u32>,
    /// The most living units that the script spawned. It can only lower the engine limit
    /// (`turts_sim::gameops::MAX_SCRIPT_UNITS`).
    #[serde(default)]
    pub script_units_max: Option<u32>,
}

/// The grace time when neither `server.ron` nor the package names one, in seconds. A page reload takes about
/// 2.5 seconds (docs/reports/2026-11-14-fast-rejoin.md); a brief loss of the network needs more.
pub const DEFAULT_DISCONNECT_GRACE_SECS: u32 = 45;

/// One explicitly selected bot actor. The seed does not use connection or wall time.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotConfig {
    pub slot: u8,
    pub profile: String,
    pub seed: u64,
}

/// One `--slot-option SLOT,OPTION,CHOICE` request. The names are checked against `match.ron` at boot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotOptionRequest {
    pub slot: u8,
    pub option: String,
    pub choice: String,
}

fn parse_slot_option(value: &str) -> Result<SlotOptionRequest, String> {
    let fields = value.split(',').collect::<Vec<_>>();
    if fields.len() != 3 || fields.iter().any(|field| field.trim().is_empty()) {
        return Err("--slot-option needs SLOT,OPTION,CHOICE".into());
    }
    let slot = fields[0]
        .parse::<u8>()
        .map_err(|_| "--slot-option slot must fit in a slot number")?;
    Ok(SlotOptionRequest {
        slot,
        option: fields[1].into(),
        choice: fields[2].into(),
    })
}

/// Operator limits. Controller quotas must fit the selected decision limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BotLimitsConfig {
    pub queries: u32,
    pub candidates: u32,
    pub rows: u32,
    pub proposals: u32,
    pub commands: u32,
    pub affected_units: u32,
    pub pending_requests: u32,
    pub pending_accounts: u32,
    pub projection_rows: usize,
}
impl Default for BotLimitsConfig {
    fn default() -> Self {
        Self {
            queries: 32,
            candidates: 4096,
            rows: 1024,
            proposals: 32,
            commands: 8,
            affected_units: 256,
            pending_requests: 64,
            pending_accounts: 512,
            projection_rows: 65536,
        }
    }
}

impl HostConfig {
    /// Read the text of a `server.ron` and check it. `tick_hz` is above 0, and both listen
    /// addresses are socket addresses.
    pub fn from_ron(text: &str) -> Result<Self, String> {
        // `implicit_some` lets a file write `static_dir: "dir"` without `Some(..)`.
        let config: Self = ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(text)
            .map_err(|error| format!("server.ron: {error}"))?;
        if config
            .start_policy
            .as_ref()
            .is_some_and(|policy| match policy {
                turts_mod_api::StartPolicy::Immediate => false,
                turts_mod_api::StartPolicy::AllSeated { countdown_secs }
                | turts_mod_api::StartPolicy::AllSeatedReady { countdown_secs } => {
                    *countdown_secs > 30
                }
            })
        {
            return Err("server.ron: start_policy countdown_secs must be 0 to 30".into());
        }
        if config.tick_hz == 0 {
            return Err("server.ron: tick_hz must be above 0".to_string());
        }
        if config.disconnect_grace_secs == Some(0) {
            return Err("server.ron: disconnect_grace_secs must be above 0".to_string());
        }
        for (field, value) in [
            ("http_listen", &config.http_listen),
            ("ws_listen", &config.ws_listen),
        ] {
            value.parse::<SocketAddr>().map_err(|error| {
                format!("server.ron: {field} `{value}` is not a socket address: {error}")
            })?;
        }
        Ok(config)
    }

    /// The HTTP listen address. `from_ron` checked that it parses.
    pub fn http_addr(&self) -> SocketAddr {
        self.http_listen
            .parse()
            .expect("from_ron checked http_listen")
    }

    /// Port 0 in `http_listen` asks for a free port (a test or a script that must not guess one). Call this
    /// with the address that the bound HTTP socket really has: `http_listen` takes it, and a `public_url`
    /// whose port is 0 takes the real port too, so the lockfile and the advertisement name a port that works.
    /// A `http_listen` with a port above 0 is not changed.
    pub fn resolve_http_port(&mut self, bound: SocketAddr) {
        if self.http_addr().port() == 0 {
            self.http_listen = bound.to_string();
            self.public_url = replace_port_zero(&self.public_url, bound.port());
        }
    }
}

/// The URL with the port 0 of its host part replaced by `port`. A URL with another port, or with no
/// port, is returned as it is.
pub fn replace_port_zero(url: &str, port: u16) -> String {
    let (scheme, rest) = url.split_once("://").map_or(("", url), |(s, r)| (s, r));
    let split = rest.find('/').unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(split);
    let Some(host) = authority.strip_suffix(":0") else {
        return url.to_string();
    };
    let prefix = if scheme.is_empty() {
        String::new()
    } else {
        format!("{scheme}://")
    };
    format!("{prefix}{host}:{port}{tail}")
}

/// Read and check the `server.ron` at `path`.
pub fn read_config(path: &Path) -> Result<HostConfig, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read `{}`: {error}", path.display()))?;
    HostConfig::from_ron(&text)
}

/// The command line: `turts_server <server.ron> [--tick-log P] [--stats P]
/// [--synthetic-units N] [--run-ticks N] [--economy-log PATH] [--audit] [--command-script PATH]
/// [--order-log PATH] [--send-trace PATH] [--exit-at-match-end] [--max-speed]
/// [--exit-when-stdin-closes]`.
#[allow(dead_code)] // Tasks 7b and 7c read the options that Task 7a does not.
#[derive(Debug, Clone, PartialEq)]
pub struct Cli {
    pub computer_slot: Option<u8>,
    pub bots: Vec<BotConfig>,
    /// `--slot-option SLOT,OPTION,CHOICE` (API 0.2.27, G1), in the order of the command line.
    pub slot_options: Vec<SlotOptionRequest>,
    pub config: PathBuf,
    pub tick_log: Option<PathBuf>,
    pub stats: Option<PathBuf>,
    pub synthetic_units: u32,
    pub run_ticks: Option<u32>,
    pub economy_log: Option<PathBuf>,
    /// `--audit`: check the economy audit while the match runs (a validator thread).
    pub audit: bool,
    pub command_script: Option<PathBuf>,
    pub order_log: Option<PathBuf>,
    pub send_trace: Option<PathBuf>,
    /// `--exit-at-match-end`: exit with code 0 after the match is over.
    pub exit_at_match_end: bool,
    /// `--max-speed`: no wall-clock pacing. Allowed only when a bot plays every slot.
    pub max_speed: bool,
    /// `--exit-when-stdin-closes`: exit with code 0 when standard input ends (a parent that died).
    pub exit_when_stdin_closes: bool,
    /// `--script-log PATH`: one JSON record for each call of the script, with the identity
    /// `Script` and the operations that it queued (design 14.7).
    pub script_log: Option<PathBuf>,
    /// `--record PATH`: write the match record (the inputs of the match and a state hash for
    /// each second). `--replay PATH`: run the match of a record again and compare.
    pub record: Option<PathBuf>,
    pub replay: Option<PathBuf>,
}

/// Parse the arguments after the program name.
pub fn parse_cli(args: &[String]) -> Result<Cli, String> {
    let mut config = None;
    let mut cli = Cli {
        computer_slot: None,
        bots: Vec::new(),
        slot_options: Vec::new(),
        config: PathBuf::new(),
        tick_log: None,
        stats: None,
        synthetic_units: 0,
        run_ticks: None,
        economy_log: None,
        audit: false,
        command_script: None,
        order_log: None,
        send_trace: None,
        exit_at_match_end: false,
        max_speed: false,
        exit_when_stdin_closes: false,
        script_log: None,
        record: None,
        replay: None,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .ok_or_else(|| format!("{name} needs a value\n{USAGE}"))
        };
        match arg.as_str() {
            "--bot" => cli.bots.push(parse_bot(value(arg)?)?),
            "--slot-option" => cli.slot_options.push(parse_slot_option(value(arg)?)?),
            "--computer-slot" => {
                if cli.computer_slot.is_some() {
                    return Err("--computer-slot may appear only once".into());
                }
                cli.computer_slot = Some(
                    u8::try_from(number(arg, value(arg)?)?)
                        .map_err(|_| "--computer-slot must fit in a slot number".to_string())?,
                )
            }
            "--tick-log" => cli.tick_log = Some(PathBuf::from(value(arg)?)),
            "--stats" => cli.stats = Some(PathBuf::from(value(arg)?)),
            "--synthetic-units" => cli.synthetic_units = number(arg, value(arg)?)?,
            "--run-ticks" => cli.run_ticks = Some(number(arg, value(arg)?)?),
            "--economy-log" => cli.economy_log = Some(PathBuf::from(value(arg)?)),
            "--audit" => cli.audit = true,
            "--command-script" => cli.command_script = Some(PathBuf::from(value(arg)?)),
            "--order-log" => cli.order_log = Some(PathBuf::from(value(arg)?)),
            "--send-trace" => cli.send_trace = Some(PathBuf::from(value(arg)?)),
            "--exit-at-match-end" => cli.exit_at_match_end = true,
            "--max-speed" => cli.max_speed = true,
            "--exit-when-stdin-closes" => cli.exit_when_stdin_closes = true,
            "--script-log" => cli.script_log = Some(PathBuf::from(value(arg)?)),
            "--record" => cli.record = Some(PathBuf::from(value(arg)?)),
            "--replay" => cli.replay = Some(PathBuf::from(value(arg)?)),
            option if option.starts_with("--") => {
                return Err(format!("unknown option `{option}`\n{USAGE}"));
            }
            path => {
                if config.replace(PathBuf::from(path)).is_some() {
                    return Err(format!("more than one server.ron path\n{USAGE}"));
                }
            }
        }
    }
    if cli.computer_slot.is_some() && !cli.bots.is_empty() {
        return Err("--computer-slot cannot be combined with --bot".into());
    }
    cli.config = config.ok_or_else(|| format!("no server.ron path\n{USAGE}"))?;
    Ok(cli)
}

/// `--max-speed` has no clock to keep a player in step, so it needs a match with no player: a
/// bot must hold every slot. A slot with no bot could be claimed by a client through `Hello`.
pub fn check_max_speed(bots: &[BotConfig]) -> Result<(), String> {
    let open: Vec<String> = (0..turts_mod_api::SLOT_COUNT)
        .filter(|slot| !bots.iter().any(|bot| bot.slot == *slot))
        .map(|slot| slot.to_string())
        .collect();
    if open.is_empty() {
        return Ok(());
    }
    Err(format!(
        "--max-speed needs a bot in every slot, so that no player can join. Slots without a bot: {}. \
         Add --bot SLOT,PROFILE,SEED for each slot, or remove --max-speed",
        open.join(", ")
    ))
}

fn number(name: &str, text: &str) -> Result<u32, String> {
    text.parse()
        .map_err(|_| format!("{name} needs a whole number, got `{text}`"))
}

fn parse_bot(value: &str) -> Result<BotConfig, String> {
    let fields = value.split(',').collect::<Vec<_>>();
    if fields.len() != 3 {
        return Err("--bot needs SLOT,PROFILE,SEED".into());
    }
    let slot = fields[0]
        .parse::<u8>()
        .map_err(|_| "--bot slot must fit in a slot number")?;
    turts_mod_api::ContentId::parse(fields[1]).map_err(|e| format!("--bot profile: {e}"))?;
    let seed = fields[2]
        .parse::<u64>()
        .map_err(|_| "--bot seed must be an unsigned 64-bit integer")?;
    Ok(BotConfig {
        slot,
        profile: fields[1].into(),
        seed,
    })
}

#[cfg(test)]
mod bot_tests {
    use super::*;

    fn bot(slot: u8) -> BotConfig {
        BotConfig {
            slot,
            profile: "mod:profile".into(),
            seed: 1,
        }
    }

    #[test]
    fn the_match_end_and_speed_options_parse_and_are_off_by_default() {
        let off = parse_cli(&["server.ron".to_owned()]).unwrap();
        assert!(!off.exit_at_match_end && !off.max_speed);
        let on =
            parse_cli(&["server.ron", "--max-speed", "--exit-at-match-end"].map(str::to_owned))
                .unwrap();
        assert!(on.exit_at_match_end && on.max_speed);
    }

    #[test]
    fn max_speed_needs_a_bot_in_every_slot() {
        assert!(check_max_speed(&[bot(0), bot(1)]).is_ok());
        let none = check_max_speed(&[]).unwrap_err();
        assert!(none.contains("without a bot: 0, 1"), "{none}");
        let one = check_max_speed(&[bot(1)]).unwrap_err();
        assert!(one.contains("without a bot: 0."), "{one}");
        // A bot in a slot outside the match does not fill a played slot.
        assert!(check_max_speed(&[bot(0), bot(7)]).is_err());
    }

    #[test]
    fn explicit_profiles_keep_distinct_slots_names_and_full_width_seeds() {
        let args = [
            "server.ron",
            "--bot",
            "0,moda:custom,18446744073709551615",
            "--bot",
            "1,modb:other,42",
        ]
        .map(str::to_owned);
        let cli = parse_cli(&args).unwrap();
        assert_eq!(
            cli.bots,
            vec![
                BotConfig {
                    slot: 0,
                    profile: "moda:custom".into(),
                    seed: u64::MAX
                },
                BotConfig {
                    slot: 1,
                    profile: "modb:other".into(),
                    seed: 42
                }
            ]
        );
    }
    #[test]
    fn malformed_selection_and_mixed_legacy_alias_are_refused() {
        for argument in [
            "1",
            "1,unqualified,1",
            "-1,mod:profile,1",
            "1,mod:profile,-1",
            "1,mod:profile,18446744073709551616",
        ] {
            assert!(
                parse_cli(&["server.ron".into(), "--bot".into(), argument.into()]).is_err(),
                "{argument}"
            );
        }
        assert!(
            parse_cli(
                &[
                    "server.ron",
                    "--computer-slot",
                    "1",
                    "--bot",
                    "0,mod:profile,1"
                ]
                .map(str::to_owned)
            )
            .is_err()
        );
        assert!(
            parse_cli(
                &["server.ron", "--computer-slot", "1", "--computer-slot", "0"].map(str::to_owned)
            )
            .is_err()
        );
    }
}
