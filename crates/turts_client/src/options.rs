//! Client options: the command line (native) and the page query (browser).

use std::path::PathBuf;

use crate::scenario::DropWorldChange;

/// Solo play (`--solo`): the client starts the headless server as a child process on the loopback
/// interface and joins it. See `crate::solo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoloOptions {
    /// A package archive (`.tar` from `turts-pack`) or a package directory.
    pub package: PathBuf,
    /// The slot that the computer plays. The player takes the first free slot.
    pub computer_slot: u8,
    /// API 0.2.27 (G1): the lobby choices, as (slot, option key, choice key). A choice that the list
    /// does not name is the default of the package. The server gets them as `--slot-option`.
    pub slot_options: Vec<(u8, String, String)>,
}

/// What a client run needs and the test hooks of the native binary (plan R3).
#[derive(Clone, Debug)]
pub struct ClientOptions {
    /// Base URL of the server's HTTP endpoints.
    pub server_url: String,
    /// WebSocket address of the server.
    pub ws_url: String,
    pub headless: bool,
    /// `--solo`: start a local server for one package and join it. `server_url` and `ws_url`
    /// stay empty until the server is up.
    pub solo: Option<SoloOptions>,
    /// `--server-bin`: the server executable for solo play. Default: `turts_server` next to the
    /// client executable.
    pub server_bin: Option<PathBuf>,
    /// No options at all: the client starts in the game menu (`crate::solo_menu`).
    pub menu: bool,
    /// Maximum retained delta batches while waiting for resync.
    pub resync_buffer_batches: usize,
    /// Test hook: the reorder grace in ticks. `None` uses the catch-up limit of the server frame
    /// (`replica::max_catchup_ticks`); 0 gives the strict chain rule (the M1 rule).
    pub reorder_grace_ticks: Option<u32>,
    /// A fixed player id. `None` means a random id for the session.
    pub player_id: Option<u64>,
    /// Test hook: write one record per frame to this path.
    pub frame_log: Option<PathBuf>,
    /// Test hook: write the final report to this path.
    pub out: Option<PathBuf>,
    /// Test hook: drive the interaction core from a JSON action list.
    pub actions: Option<PathBuf>,
    /// Test-only trusted diagnostic: write the actual received Snapshot/WorldDelta DTOs to JSONL.
    /// These records contain private owner economy fields and must not be distributed.
    pub raw_world_log: Option<PathBuf>,
    /// Test hook: send a `MoveTo` to this target.
    pub auto_move: Option<(f32, f32)>,
    /// Test hook: ticks after `Welcome` before the automatic move.
    pub auto_move_after_ticks: u32,
    /// Test hook: the unit id for the automatic move.
    pub move_unit: Option<u32>,
    /// Test hook: request one technology from a producer after optional replica inventory gating.
    pub produce: Option<(u32, String)>,
    /// Test hook: require this unreserved producer inventory before the one-shot produce request.
    pub produce_when_inventory: Option<(u32, String, u64)>,
    /// Native test hook: atomically publish the current permitted client report.
    pub live_report: Option<PathBuf>,
    /// Native test hook: withhold the one-shot move until this local file exists.
    pub move_release_file: Option<PathBuf>,
    /// Test hook: send this lockfile hash in `Hello` instead of the real one.
    pub hello_hash: Option<String>,
    /// Test hook: stop after this many seconds.
    pub run_secs: Option<f32>,
    /// Test hook: ignore the `WorldDelta` at these tick offsets from the `Welcome` tick.
    pub drop_delta_offsets: Vec<u32>,
    /// Test hook: ignore the first `WorldDelta` that arrives.
    pub drop_arrival_delta: bool,
    /// Test hook: hold each `Snapshot` that answers a resync request back by this many ticks
    /// of `WorldDelta`.
    pub hold_resync_snapshots: u32,
    /// Test hook: limit how many resync responses receive the hold delay. None holds all.
    pub hold_resync_snapshot_count: Option<u32>,
    /// Test hook: send this wire protocol version in `Hello` instead of `NET_PROTOCOL_VERSION`.
    pub protocol_version: Option<u32>,
    pub(crate) command_trace: Option<PathBuf>,
    pub(crate) drop_world_changes: Vec<DropWorldChange>,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            server_url: String::new(),
            ws_url: String::new(),
            headless: false,
            solo: None,
            server_bin: None,
            menu: false,
            resync_buffer_batches: 256,
            reorder_grace_ticks: None,
            player_id: None,
            frame_log: None,
            out: None,
            actions: None,
            raw_world_log: None,
            auto_move: None,
            auto_move_after_ticks: 5,
            move_unit: None,
            produce: None,
            produce_when_inventory: None,
            live_report: None,
            move_release_file: None,
            hello_hash: None,
            run_secs: None,
            drop_delta_offsets: Vec::new(),
            drop_arrival_delta: false,
            hold_resync_snapshots: 0,
            hold_resync_snapshot_count: None,
            protocol_version: None,
            command_trace: None,
            drop_world_changes: Vec::new(),
        }
    }
}

/// The options of a client that starts with no command line at all: the game menu.
pub fn menu_options() -> ClientOptions {
    ClientOptions {
        menu: true,
        ..ClientOptions::default()
    }
}

/// The text of `turts_client --help`: every option and test hook, and the exit codes. A test
/// reads the `parse_cli` source and checks that each flag appears here.
pub const USAGE: &str = "\
usage: turts_client                      (a window with the game menu; see Solo play)
       turts_client --solo PACKAGE [options]
       turts_client --server URL --ws URL [options]
       turts_client --help

Join the match of a server and present it. This is the native client. The browser client
reads ?server=URL&ws=URL from the page address instead.

Server play. Required, and not allowed with --solo:
  --server URL    Base URL of the server HTTP endpoints, for example http://127.0.0.1:7000.
  --ws URL        WebSocket address of the server, for example ws://127.0.0.1:7001.

Solo play. No web address and no running server are needed. --solo and --server/--ws exclude each
other. The client starts turts_server as a child process on 127.0.0.1 with free ports, in a private
temporary folder, waits until it answers, joins it, and stops it at exit. When the client dies for
any reason, the server sees the end of its standard input and stops by itself. With no option at
all the client opens a window with a menu of the games in the folder games/ next to the executable.
  --solo PACKAGE  The game: a package archive (.tar from turts-pack) or a package directory.
  --computer-slot N
                  The slot that the computer plays (default 1). The package must export a
                  public computer profile. The player takes the first free slot.
  --slot-option SLOT,OPTION,CHOICE
                  Pick a lobby choice of the package for a slot, for example 0,faction,machines
                  (API 0.2.27). Repeat it for more choices. The menu form has buttons for this.
  --server-bin PATH
                  The server executable (default: turts_server next to this executable).

Options:
  --headless      Run with no window and no rendering.
  --resync-buffer-batches N
                  Maximum retained delta batches during recovery (default 256; must be positive).
  --reorder-grace-ticks N
                  Test hook: ticks a delta that is ahead of the chain may wait for its predecessor
                  before a resync starts (default: the catch-up limit of one server frame, 5 at
                  20 Hz; 0 asks at the first chain break).
  --player-id N   Use N as the player id. The default is a random id for each run.
  --help, -h      Print this text and exit with 0.

Test hooks:
  --run-secs S    Stop after S seconds. Without it, a joined client runs until it is killed.
  --out PATH      When the run ends, write the final report to PATH as JSON. The report
                  holds the join result, the command results and the final positions.
  --actions PATH  In headless mode, drive the interaction core from a JSON action list.
  --raw-world-log PATH
                  Test-only trusted diagnostic of received Snapshot/WorldDelta DTOs before
                  client validation. It can contain private owner economy fields; keep it local.
  --frame-log PATH
                  Write one record for each presented frame to PATH.
  --move X,Y      Send one MoveTo to the point X,Y. It moves all the units that the slot of
                  this client owns. Add --move-unit to move one unit instead.
  --move-unit ID  Move only the unit with this unit id. The unit does not have to be yours:
                  the server rejects the command for a unit of another slot.
  --move-after-ticks N
                  Wait N ticks after Welcome before the move. The default is 5.
  --move-release-file PATH
                  With --move and --move-unit, wait until this local coordinator signal exists.
  --produce UNIT,TECH
                  Send one Produce command for this unit and technology after joining.
  --produce-when-inventory UNIT,ITEM,N
                  With --produce, wait for this unit's coherent unreserved item count to reach N.
  --live-report PATH
                  Atomically publish the current owner-permitted report when a coherent tick changes.
  --hello-hash H  Send H as the lockfile hash in Hello. The server rejects a wrong hash.
  --protocol-version N
                  Send N as the wire protocol version in Hello.
  --command-trace PATH
                  Run a JSON command trace after Welcome and report its actual sent envelopes.
  --drop-world-changes LIST
                  Ignore the first matching batch: extraction,conversion,charge,refund,spawn,final_change.
  --drop-delta-ticks a,b,c
                  Ignore the WorldDelta of the ticks a, b and c. The numbers are offsets
                  from the Welcome tick.
  --drop-arrival-delta
                  Ignore the first WorldDelta that puts a unit at the --move target.
  --hold-resync-snapshots N
                  Hold Snapshot answers to resync requests back by N WorldDelta ticks.
  --hold-resync-snapshot-count N
                  With --hold-resync-snapshots, delay only the first N answers (positive).

Exit codes:
  0  The run ended well: --run-secs passed, or the window closed.
  1  The client rejected the advertisement, a package, or the join. The reason is on
     stderr and in the --out report. A client with a window exits with 1 only when
     --run-secs ends.
  2  The command line is wrong.";

/// Whether the command line asks for the usage text.
pub fn wants_help(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--help" || arg == "-h")
}

/// Read the command line, without the program name. [`USAGE`] lists the options.
///
/// `--server` and `--ws` are required. The `--drop-delta-ticks` values are offsets from the
/// `Welcome` tick. An unknown flag, a missing value, or a value that does not parse is an error
/// that names the flag.
pub fn parse_cli(args: &[String]) -> Result<ClientOptions, String> {
    let mut options = ClientOptions::default();
    let mut computer_slot = None;
    let mut slot_options: Vec<(u8, String, String)> = Vec::new();
    let mut solo_package = None;
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let mut value = || {
            rest.next()
                .map(String::as_str)
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--server" => options.server_url = value()?.to_string(),
            "--ws" => options.ws_url = value()?.to_string(),
            "--headless" => options.headless = true,
            "--solo" => solo_package = Some(PathBuf::from(value()?)),
            "--computer-slot" => computer_slot = Some(number::<u8>(flag, value()?)?),
            "--slot-option" => {
                let text = value()?;
                let fields = text.split(',').collect::<Vec<_>>();
                if fields.len() != 3 || fields.iter().any(|field| field.trim().is_empty()) {
                    return Err("--slot-option needs SLOT,OPTION,CHOICE".to_string());
                }
                let slot = fields[0]
                    .parse::<u8>()
                    .map_err(|_| "--slot-option slot must be a slot number".to_string())?;
                slot_options.push((slot, fields[1].to_string(), fields[2].to_string()));
            }
            "--server-bin" => options.server_bin = Some(PathBuf::from(value()?)),
            "--resync-buffer-batches" => {
                options.resync_buffer_batches = positive_bound(flag, value()?)?;
            }
            "--reorder-grace-ticks" => {
                options.reorder_grace_ticks = Some(number(flag, value()?)?);
            }
            "--player-id" => options.player_id = Some(number(flag, value()?)?),
            "--frame-log" => options.frame_log = Some(PathBuf::from(value()?)),
            "--out" => options.out = Some(PathBuf::from(value()?)),
            "--actions" => options.actions = Some(PathBuf::from(value()?)),
            "--raw-world-log" => options.raw_world_log = Some(PathBuf::from(value()?)),
            "--move" => options.auto_move = Some(point(flag, value()?)?),
            "--move-after-ticks" => options.auto_move_after_ticks = number(flag, value()?)?,
            "--move-unit" => options.move_unit = Some(number(flag, value()?)?),
            "--produce" => options.produce = Some(parse_produce(flag, value()?)?),
            "--produce-when-inventory" => {
                options.produce_when_inventory = Some(parse_inventory_gate(flag, value()?)?);
            }
            "--live-report" => options.live_report = Some(PathBuf::from(value()?)),
            "--move-release-file" => options.move_release_file = Some(PathBuf::from(value()?)),
            "--hello-hash" => options.hello_hash = Some(value()?.to_string()),
            "--run-secs" => options.run_secs = Some(number(flag, value()?)?),
            "--drop-delta-ticks" => {
                options.drop_delta_offsets = value()?
                    .split(',')
                    .map(|part| number(flag, part))
                    .collect::<Result<_, _>>()?;
            }
            "--drop-arrival-delta" => options.drop_arrival_delta = true,
            "--hold-resync-snapshots" => options.hold_resync_snapshots = number(flag, value()?)?,
            "--hold-resync-snapshot-count" => {
                let count: u32 = number(flag, value()?)?;
                if count == 0 {
                    return Err(format!("{flag} must be positive"));
                }
                options.hold_resync_snapshot_count = Some(count);
            }
            "--protocol-version" => options.protocol_version = Some(number(flag, value()?)?),
            "--command-trace" => options.command_trace = Some(PathBuf::from(value()?)),
            "--drop-world-changes" => {
                options.drop_world_changes = crate::scenario::parse_drop_world_changes(value()?)
                    .map_err(|error| format!("{flag}: {error}"))?;
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if let Some((producer, _, _)) = options.produce_when_inventory
        && options.produce.as_ref().map(|(unit, _)| *unit) != Some(producer)
    {
        return Err("--produce-when-inventory must name the --produce unit".into());
    }
    if options.produce_when_inventory.is_some() && options.produce.is_none() {
        return Err("--produce-when-inventory requires --produce".into());
    }
    if options.move_release_file.is_some()
        && (options.auto_move.is_none() || options.move_unit.is_none())
    {
        return Err("--move-release-file requires --move and --move-unit".into());
    }
    if options.hold_resync_snapshot_count.is_some() && options.hold_resync_snapshots == 0 {
        return Err(
            "--hold-resync-snapshot-count requires --hold-resync-snapshots above zero".into(),
        );
    }
    if let Some(package) = solo_package {
        if !options.server_url.is_empty() || !options.ws_url.is_empty() {
            return Err("--solo cannot be used with --server or --ws".to_string());
        }
        options.solo = Some(SoloOptions {
            package,
            computer_slot: computer_slot.unwrap_or(1),
            slot_options,
        });
    } else {
        if computer_slot.is_some() {
            return Err("--computer-slot requires --solo".to_string());
        }
        if !slot_options.is_empty() {
            return Err("--slot-option requires --solo".to_string());
        }
        if options.server_bin.is_some() {
            return Err("--server-bin requires --solo".to_string());
        }
        if options.server_url.is_empty() {
            return Err("--server is required (or use --solo PACKAGE)".to_string());
        }
        if options.ws_url.is_empty() {
            return Err("--ws is required".to_string());
        }
    }
    if options.actions.is_some() && !options.headless {
        return Err("--actions requires --headless".to_string());
    }
    Ok(options)
}

/// Read the page query of the browser client: `?server=<url>&ws=<url>`. Both keys are
/// required, and the error names the first one that is missing. A value may be percent encoded.
/// Other keys are ignored.
pub fn options_from_query(query: &str) -> Result<ClientOptions, String> {
    let mut options = ClientOptions::default();
    for pair in query.trim_start_matches('?').split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        match key {
            "server" => options.server_url = percent_decode(value)?,
            "ws" => options.ws_url = percent_decode(value)?,
            "resync_buffer_batches" => {
                let decoded = percent_decode(value)?;
                options.resync_buffer_batches =
                    positive_bound("--resync-buffer-batches", &decoded)?;
            }
            _ => {}
        }
    }
    if options.server_url.is_empty() {
        return Err("the page query has no `server` key".to_string());
    }
    if options.ws_url.is_empty() {
        return Err("the page query has no `ws` key".to_string());
    }
    Ok(options)
}

/// Parse a browser sessionStorage player identity without losing u64 precision.
pub fn parse_session_player_id(value: &str) -> Option<u64> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

/// A random player id for one session. It is a placeholder identity (design 5, `Hello`).
/// It needs no `getrandom` dependency: native uses the random keys of the std `RandomState`;
/// the browser uses `Math.random`.
pub fn random_player_id() -> u64 {
    #[cfg(not(target_family = "wasm"))]
    {
        use std::hash::{BuildHasher, Hasher};
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    }
    #[cfg(target_family = "wasm")]
    {
        let half = || (js_sys::Math::random() * 4_294_967_296.0) as u64;
        (half() << 32) | half()
    }
}

fn positive_bound(flag: &str, text: &str) -> Result<usize, String> {
    let bound = number(flag, text)?;
    if bound == 0 {
        return Err(format!("{flag} must be positive"));
    }
    Ok(bound)
}

fn number<T: std::str::FromStr>(flag: &str, text: &str) -> Result<T, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("{flag}: `{text}` is not a valid number"))
}

fn parse_produce(flag: &str, text: &str) -> Result<(u32, String), String> {
    let (unit, technology) = text
        .split_once(',')
        .ok_or_else(|| format!("{flag}: `{text}` must be UNIT,TECH"))?;
    let unit = number(flag, unit)?;
    turts_mod_api::ContentId::parse(technology)
        .map_err(|_| format!("{flag}: `{technology}` is not a valid content reference"))?;
    Ok((unit, technology.to_owned()))
}

fn parse_inventory_gate(flag: &str, text: &str) -> Result<(u32, String, u64), String> {
    let mut fields = text.split(',');
    let unit = fields.next().unwrap_or_default();
    let item = fields.next().unwrap_or_default();
    let amount = fields.next().unwrap_or_default();
    if fields.next().is_some() || unit.is_empty() || item.is_empty() || amount.is_empty() {
        return Err(format!("{flag}: `{text}` must be UNIT,ITEM,N"));
    }
    turts_mod_api::ContentId::parse(item)
        .map_err(|_| format!("{flag}: `{item}` is not a valid content reference"))?;
    Ok((
        number(flag, unit)?,
        item.to_owned(),
        positive_bound(flag, amount)? as u64,
    ))
}

fn point(flag: &str, text: &str) -> Result<(f32, f32), String> {
    let (x, y) = text
        .split_once(',')
        .ok_or_else(|| format!("{flag}: `{text}` must be X,Y"))?;
    Ok((number(flag, x)?, number(flag, y)?))
}

/// Decode `%XX` escapes. Any other character stays as it is.
fn percent_decode(text: &str) -> Result<String, String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let digits = bytes
                .get(i + 1..i + 3)
                .and_then(|pair| std::str::from_utf8(pair).ok())
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| format!("`{text}` has a bad % escape"))?;
            out.push(digits);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| format!("`{text}` is not valid UTF-8 after decoding"))
}
