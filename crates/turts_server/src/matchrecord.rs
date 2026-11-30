//! The match record (`--record PATH`) and its replay (`--replay PATH`): spec invariant 15, "a
//! replay of a command log reproduces the match on the same build" (design:
//! docs/superpowers/specs/2026-11-29-audit-and-replay.md).
//!
//! The record is a JSON-lines file with the inputs of the match and nothing else:
//!
//! - one `header`: the package hash, the tick rate, the match id, the teams, the owner of each
//!   slot at the first tick;
//! - one `inputs` line for each tick that had an input: the slot claims that changed, the
//!   forfeits of the host, the game operations of the script, and the commands that waited in
//!   `CommandQueue` for the commands step (the commands of players and of bots, after the server
//!   admitted and converted them);
//! - one `check` line every `CHECK_EVERY` ticks, at the end tick of the match, and at the tick of
//!   `--run-ticks`: the hash of the full audited state and of the match statistics, the end tick and the
//!   outcome of each slot.
//!
//! The orders that the engine gives (start orders, spawn orders, rally orders) are not recorded:
//! they come from the package and the state, so the replay derives them again. The audit
//! (`--economy-log`) checks them.
//!
//! The replay needs no client, no bot and no script. It boots the same package, puts the recorded
//! inputs in the same places of the tick, and compares the hash of each `check` line. It stops
//! with an error at the first difference. The record is small: a check is 150 bytes (one for each
//! second), and a tick with commands is about 1 to 2 KB (an order carries its catalog definition).
//! A Holdfast match of 13 minutes is 277 KB. The economy log is about 1 GB for 86 seconds.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use bevy::app::{App, FixedLast, FixedPreUpdate};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::prelude::{Resource, World};
use serde::{Deserialize, Serialize};
use turts_mod_runtime::hash::sha256_hex;
use turts_sim::gameops::{GameOp, GameOpQueue};
use turts_sim::outcome::{MatchOutcomes, OutcomeReason, SlotOutcome};
use turts_sim::receipts::CommandWorkReceipts;
use turts_sim::{Command, CommandQueue, MatchConfig, SimSet, SlotId, Slots, Tick};

use crate::config::HostConfig;
use crate::script_hook::ScriptStep;

/// The version of the record format.
pub(crate) const FORMAT: u32 = 1;
/// The distance between two `check` lines, in ticks (one second at 20 ticks).
pub(crate) const CHECK_EVERY: u32 = 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "line", rename_all = "snake_case")]
pub(crate) enum Line {
    Header(Header),
    Inputs(Inputs),
    Check(Check),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Header {
    pub format: u32,
    pub engine_api: String,
    /// SHA-256 of the package archive (not of the lockfile: its URLs depend on the server.ron).
    pub package: String,
    pub tick_hz: u16,
    pub match_id: u64,
    pub teams: Vec<u8>,
    /// The owner of each slot before the first tick (the claims of the bots are in it).
    pub owners: Vec<Option<u64>>,
    /// The host installed the work receipts of the bots. A watched order of Construct keeps its
    /// command member in the state, so the replay needs the same resource.
    pub receipts: bool,
    /// API 0.2.27 (G1): the lobby choice of each option for each slot, as the indexes of
    /// `match.ron`. The replay loads the package with them. Empty: the package has no option.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Inputs {
    pub tick: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claims: Vec<(u8, u64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forfeits: Vec<(u8, OutcomeReason)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub game_ops: Vec<GameOp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<Recorded>,
}

impl Inputs {
    fn is_empty(&self) -> bool {
        self.claims.is_empty()
            && self.forfeits.is_empty()
            && self.game_ops.is_empty()
            && self.commands.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Recorded {
    pub command: Command,
    /// The host watched the envelope (the bots do): see `Header::receipts`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub watched: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Check {
    pub tick: u32,
    /// SHA-256 of the JSON of the audited state (`turts_sim::audit_state`) followed by the JSON of the
    /// match statistics (`turts_sim::MatchStatistics`), so a replay proves the statistics too.
    pub hash: String,
    pub end_tick: Option<u32>,
    pub outcomes: Vec<Option<SlotOutcome>>,
}

/// The hash of the full audited state of the world, and the outcome table.
fn check_at(world: &mut World) -> Result<Check, String> {
    let tick = world.resource::<Tick>().0;
    let state = turts_sim::audit_state(world);
    let mut bytes = serde_json::to_vec(&state).map_err(|error| format!("state hash: {error}"))?;
    // The match statistics are part of the hashed state (they are sim state, but no audit rule
    // reads them), so a replay that reproduces the hash also reproduces every counter.
    if let Some(stats) = world.get_resource::<turts_sim::MatchStatistics>() {
        bytes.extend(serde_json::to_vec(stats).map_err(|error| format!("state hash: {error}"))?);
    }
    // The status effects, the power state, the conversion channels and the survey state are sim
    // state too (the audit log does not carry them). They are hashed as text (empty when unused).
    bytes.extend(turts_sim::hashed_extras(world).as_bytes());
    let outcomes = world.get_resource::<MatchOutcomes>().cloned();
    Ok(Check {
        tick,
        hash: sha256_hex(&bytes),
        end_tick: outcomes.as_ref().and_then(|state| state.end_tick),
        outcomes: outcomes.map(|state| state.slots).unwrap_or_default(),
    })
}

// ---------------------------------------------------------------------------------------------
// Recording
// ---------------------------------------------------------------------------------------------

/// The writer of the record. It is a resource of the live server.
#[derive(Resource)]
pub(crate) struct MatchRecorder {
    out: BufWriter<File>,
    package: String,
    run_ticks: Option<u32>,
    header_done: bool,
    owners: Vec<Option<u64>>,
    /// The game operations that the script queued in this tick, read before `GameOps` took them.
    game_ops: Vec<GameOp>,
    forfeits: Vec<(u8, OutcomeReason)>,
    last_check: Option<u32>,
    pub error: Option<String>,
}

impl MatchRecorder {
    fn write(&mut self, line: &Line) {
        if self.error.is_some() {
            return;
        }
        let result = serde_json::to_writer(&mut self.out, line)
            .map_err(std::io::Error::from)
            .and_then(|()| self.out.write_all(b"\n"))
            .and_then(|()| self.out.flush());
        if let Err(error) = result {
            eprintln!("turts_server: match record failed: {error}");
            self.error = Some(error.to_string());
        }
    }
}

/// Start the record: create the file and install the systems. `package_bytes` are the bytes of
/// the package archive; `run_ticks` is `--run-ticks`, so that the last tick has a check.
pub(crate) fn install(
    app: &mut App,
    path: &Path,
    package_bytes: &[u8],
    run_ticks: Option<u32>,
) -> Result<(), String> {
    let file = File::create(path)
        .map_err(|error| format!("cannot create --record `{}`: {error}", path.display()))?;
    app.insert_resource(MatchRecorder {
        out: BufWriter::new(file),
        package: sha256_hex(package_bytes),
        run_ticks,
        header_done: false,
        owners: Vec::new(),
        game_ops: Vec::new(),
        forfeits: Vec::new(),
        last_check: None,
        error: None,
    });
    crate::script_hook::install(app);
    let running = |world: &World| {
        world.contains_resource::<MatchConfig>()
            && !world
                .get_resource::<MatchOutcomes>()
                .is_some_and(|state| state.end_tick.is_some())
    };
    app.add_systems(
        FixedPreUpdate,
        capture_game_ops
            .after(ScriptStep)
            .before(SimSet::GameOps)
            .run_if(running),
    );
    app.add_systems(
        FixedPreUpdate,
        record_inputs
            .in_set(SimSet::Commands)
            .before(turts_sim::drain_commands),
    );
    app.add_systems(FixedLast, record_check);
    Ok(())
}

/// The host forfeited a slot (`disconnect.rs`). The next `inputs` line holds it.
pub(crate) fn note_forfeit(world: &mut World, slot: u8, reason: OutcomeReason) {
    if let Some(mut recorder) = world.get_resource_mut::<MatchRecorder>() {
        recorder.forfeits.push((slot, reason));
    }
}

fn capture_game_ops(world: &mut World) {
    let ops = world.resource::<GameOpQueue>().0.clone();
    world.resource_mut::<MatchRecorder>().game_ops = ops;
}

fn record_inputs(world: &mut World) {
    let tick = world.resource::<Tick>().0;
    let owners = world.resource::<Slots>().owners();
    let (teams, tick_hz) = world
        .get_resource::<MatchConfig>()
        .map(|config| (config.teams.clone(), config.tick_hz))
        .unwrap_or_default();
    let receipts = world.get_resource::<CommandWorkReceipts>();
    let commands: Vec<Recorded> = world
        .resource::<CommandQueue>()
        .0
        .iter()
        .map(|command| Recorded {
            watched: receipts.is_some_and(|rows| rows.watches(command.slot, command.seq)),
            command: command.clone(),
        })
        .collect();
    let has_receipts = receipts.is_some();
    let match_id = world
        .get_resource::<crate::stats::MatchId>()
        .map_or(0, |id| id.0);
    let options = world
        .get_resource::<turts_sim::MatchOptions>()
        .map_or_else(Vec::new, |options| options.slots.rows().to_vec());
    let mut recorder = world.resource_mut::<MatchRecorder>();
    if !recorder.header_done {
        recorder.header_done = true;
        let header = Header {
            format: FORMAT,
            engine_api: turts_mod_api::ENGINE_API_VERSION.to_string(),
            package: recorder.package.clone(),
            tick_hz,
            match_id,
            teams,
            owners: owners.clone(),
            receipts: has_receipts,
            options,
        };
        recorder.owners = owners.clone();
        recorder.write(&Line::Header(header));
    }
    let claims = owners
        .iter()
        .zip(&recorder.owners)
        .enumerate()
        .filter_map(|(slot, (now, before))| match (now, before) {
            (Some(now), old) if old.as_ref() != Some(now) => Some((slot as u8, *now)),
            _ => None,
        })
        .collect();
    recorder.owners = owners;
    let inputs = Inputs {
        tick,
        claims,
        forfeits: std::mem::take(&mut recorder.forfeits),
        game_ops: std::mem::take(&mut recorder.game_ops),
        commands,
    };
    if !inputs.is_empty() {
        recorder.write(&Line::Inputs(inputs));
    }
}

fn record_check(world: &mut World) {
    let tick = world.resource::<Tick>().0;
    let end = world
        .get_resource::<MatchOutcomes>()
        .is_some_and(|state| state.end_tick == Some(tick));
    let recorder = world.resource::<MatchRecorder>();
    let due = tick != 0
        && recorder.header_done
        && recorder.last_check != Some(tick)
        && (tick.is_multiple_of(CHECK_EVERY)
            || end
            || recorder.run_ticks.is_some_and(|n| tick >= n));
    if !due {
        return;
    }
    match check_at(world) {
        Ok(check) => {
            let mut recorder = world.resource_mut::<MatchRecorder>();
            recorder.last_check = Some(tick);
            recorder.write(&Line::Check(check));
        }
        Err(error) => {
            world.resource_mut::<MatchRecorder>().error = Some(error);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Replay
// ---------------------------------------------------------------------------------------------

/// A record that was read.
#[derive(Debug)]
pub(crate) struct Record {
    pub header: Header,
    pub inputs: BTreeMap<u32, Inputs>,
    pub checks: Vec<Check>,
}

pub(crate) fn read_record(path: &Path) -> Result<Record, String> {
    let file = File::open(path)
        .map_err(|error| format!("cannot read --replay `{}`: {error}", path.display()))?;
    let mut header = None;
    let mut inputs = BTreeMap::new();
    let mut checks: Vec<Check> = Vec::new();
    for (index, line) in BufReader::new(file).lines().enumerate() {
        let line = line.map_err(|error| format!("record line {}: {error}", index + 1))?;
        if line.trim().is_empty() {
            continue;
        }
        let parsed: Line = serde_json::from_str(&line)
            .map_err(|error| format!("record line {}: {error}", index + 1))?;
        match parsed {
            Line::Header(row) if header.is_none() && inputs.is_empty() && checks.is_empty() => {
                header = Some(row);
            }
            Line::Header(_) => return Err(format!("record line {}: a second header", index + 1)),
            Line::Inputs(row) => {
                if inputs.insert(row.tick, row).is_some() {
                    return Err(format!(
                        "record line {}: a tick with two input lines",
                        index + 1
                    ));
                }
            }
            Line::Check(row) => {
                if checks.last().is_some_and(|last| last.tick >= row.tick) {
                    return Err(format!("record line {}: checks out of order", index + 1));
                }
                checks.push(row);
            }
        }
    }
    let header = header.ok_or("the record has no header")?;
    if header.format != FORMAT {
        return Err(format!(
            "the record has format {}, this build reads format {FORMAT}",
            header.format
        ));
    }
    if checks.is_empty() {
        return Err("the record has no check line: nothing to compare".into());
    }
    Ok(Record {
        header,
        inputs,
        checks,
    })
}

/// The recorded inputs, put in the places where the live server put them.
#[derive(Resource)]
struct Playback {
    inputs: BTreeMap<u32, Inputs>,
}

fn playback_running(world: &World) -> bool {
    !world
        .get_resource::<MatchOutcomes>()
        .is_some_and(|state| state.end_tick.is_some())
}

/// Slot claims come between two ticks (the host handles `Hello` before the fixed loop), so the
/// claims of tick N are made before the tick counter moves to N.
fn replay_claims(world: &mut World) {
    let next = world.resource::<Tick>().0.saturating_add(1);
    let claims = world
        .resource_mut::<Playback>()
        .inputs
        .get_mut(&next)
        .map(|inputs| std::mem::take(&mut inputs.claims))
        .unwrap_or_default();
    for (slot, player) in claims {
        if let Err(error) = world.resource_mut::<Slots>().claim_at(SlotId(slot), player) {
            panic!(
                "replay: cannot claim slot {slot} for player {player} at tick {next}: {error:?}"
            );
        }
    }
}

/// The forfeits of the host and the operations of the script, before `GameOps`.
fn replay_game_ops(world: &mut World) {
    let tick = world.resource::<Tick>().0;
    let (forfeits, ops) = {
        let mut playback = world.resource_mut::<Playback>();
        let Some(inputs) = playback.inputs.get_mut(&tick) else {
            return;
        };
        (
            std::mem::take(&mut inputs.forfeits),
            std::mem::take(&mut inputs.game_ops),
        )
    };
    for (slot, reason) in forfeits {
        turts_sim::outcome::forfeit(world, slot, reason);
    }
    world.resource_mut::<GameOpQueue>().0.extend(ops);
}

/// The commands, before the commands step drains the queue.
fn replay_commands(world: &mut World) {
    let tick = world.resource::<Tick>().0;
    let commands = {
        let mut playback = world.resource_mut::<Playback>();
        let Some(inputs) = playback.inputs.get_mut(&tick) else {
            return;
        };
        std::mem::take(&mut inputs.commands)
    };
    for recorded in commands {
        if recorded.watched
            && let Some(mut receipts) = world.get_resource_mut::<CommandWorkReceipts>()
        {
            receipts.watch(recorded.command.slot, recorded.command.seq);
        }
        world
            .resource_mut::<CommandQueue>()
            .0
            .push_back(recorded.command);
    }
}

/// What a good replay reports.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Summary {
    pub ticks: u32,
    pub checks: usize,
    pub end_tick: Option<u32>,
    pub hash: String,
}

/// Run the match again in `app`, which holds the booted package (the same one that the record
/// names) and has the match configuration, the sight context and the claims of the header. It
/// returns the first difference as an error.
pub(crate) fn run_replay(app: &mut App, record: Record) -> Result<Summary, String> {
    let last = record
        .checks
        .last()
        .expect("read_record refuses no checks")
        .clone();
    app.insert_resource(Playback {
        inputs: record.inputs,
    });
    app.add_systems(FixedPreUpdate, replay_claims.before(SimSet::Advance));
    app.add_systems(
        FixedPreUpdate,
        replay_game_ops
            .after(SimSet::Construction)
            .before(SimSet::GameOps)
            .run_if(playback_running),
    );
    app.add_systems(
        FixedPreUpdate,
        replay_commands
            .in_set(SimSet::Commands)
            .before(turts_sim::drain_commands),
    );
    let mut checks = record.checks.iter();
    let mut next = checks.next();
    let mut stalled = 0;
    let mut previous = app.world().resource::<Tick>().0;
    while let Some(check) = next {
        app.update();
        let tick = app.world().resource::<Tick>().0;
        stalled = if tick == previous { stalled + 1 } else { 0 };
        previous = tick;
        if tick == check.tick {
            let actual = check_at(app.world_mut())?;
            compare(check, &actual)?;
            next = checks.next();
        } else if tick > check.tick || stalled > 3 {
            return Err(format!(
                "the replay ended at tick {tick} but the record has a check at tick {} (the match \
                 ended or stopped earlier than the record says)",
                check.tick
            ));
        }
    }
    Ok(Summary {
        ticks: last.tick,
        checks: record.checks.len(),
        end_tick: last.end_tick,
        hash: last.hash,
    })
}

fn compare(expected: &Check, actual: &Check) -> Result<(), String> {
    let tick = expected.tick;
    if expected.end_tick != actual.end_tick {
        return Err(format!(
            "the replay differs at tick {tick}: end tick {:?}, the record says {:?}",
            actual.end_tick, expected.end_tick
        ));
    }
    if expected.outcomes != actual.outcomes {
        return Err(format!(
            "the replay differs at tick {tick}: slot outcomes {:?}, the record says {:?}",
            actual.outcomes, expected.outcomes
        ));
    }
    if expected.hash != actual.hash {
        return Err(format!(
            "the replay differs at tick {tick}: state hash {}, the record says {} (the previous \
             check at most {CHECK_EVERY} ticks before was equal)",
            actual.hash, expected.hash
        ));
    }
    Ok(())
}

/// `turts_server <server.ron> --replay RECORD`: boot the package of `server.ron`, check that it is
/// the package of the record, run the match again with no client, no bot and no script, and
/// compare. A text for the standard output when the replay equals the record.
pub(crate) fn run_replay_command(cfg: &HostConfig, record_path: &Path) -> Result<String, String> {
    let record = read_record(record_path)?;
    let bytes = std::fs::read(&cfg.game_package)
        .map_err(|error| format!("cannot read `{}`: {error}", cfg.game_package))?;
    let hash = sha256_hex(&bytes);
    if hash != record.header.package {
        return Err(format!(
            "the package `{}` has hash {hash}, the record was made with {}",
            cfg.game_package, record.header.package
        ));
    }
    if cfg.tick_hz != record.header.tick_hz {
        return Err(format!(
            "server.ron has tick_hz {}, the record was made with {}",
            cfg.tick_hz, record.header.tick_hz
        ));
    }
    let mut app = turts_sim::headless_app(cfg.tick_hz);
    let chosen = (!record.header.options.is_empty())
        .then(|| turts_mod_api::SlotOptions::from_rows(record.header.options.clone()));
    crate::boot::boot_resolved(app.world_mut(), cfg, &bytes, chosen.as_ref())
        .map_err(|error| error.to_string())?;
    prepare(&mut app, &record.header)?;
    let summary = run_replay(&mut app, record)?;
    Ok(format!(
        "replay equals the record: {} ticks, {} checks, end tick {}, state hash {}",
        summary.ticks,
        summary.checks,
        summary.end_tick.map_or_else(
            || "none (the match was still running)".into(),
            |t| t.to_string()
        ),
        summary.hash
    ))
}

/// The state of the match before the first tick: the same calls as `main.rs` makes after the
/// boot (the match configuration, the sight context, the claims of the slots).
pub(crate) fn prepare(app: &mut App, header: &Header) -> Result<(), String> {
    app.insert_resource(MatchConfig {
        tick_hz: header.tick_hz,
        start_tick: 1,
        teams: header.teams.clone(),
        settings: Vec::new(),
    });
    if header.receipts {
        app.world_mut().init_resource::<CommandWorkReceipts>();
    }
    {
        let mut slots = app.world_mut().resource_mut::<Slots>();
        for (slot, owner) in header.owners.iter().enumerate() {
            if let Some(owner) = owner {
                slots
                    .claim_at(SlotId(slot as u8), *owner)
                    .map_err(|error| format!("cannot claim slot {slot}: {error:?}"))?;
            }
        }
    }
    turts_sim::visibility::initialize_context(app.world_mut(), header.match_id, &header.teams)?;
    turts_sim::initialize_completed_world(app.world_mut());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use turts_mod_api::ContentId;
    use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
    use turts_sim::{CommandKind, OrderCommand, OrderTargetSim, QueueMode};

    /// The package holdfast, loaded as the server loads it, with both slots claimed by players.
    fn holdfast() -> (App, PackageArchive) {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
        let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
        let mut app = turts_sim::headless_app(20);
        turts_pack::load_package(app.world_mut(), &archive).unwrap();
        app.insert_resource(crate::stats::MatchId(77));
        {
            let mut slots = app.world_mut().resource_mut::<Slots>();
            slots.claim_at(SlotId(0), 100).unwrap();
            slots.claim_at(SlotId(1), 101).unwrap();
        }
        let teams = app.world().resource::<MatchConfig>().teams.clone();
        turts_sim::visibility::initialize_context(app.world_mut(), 77, &teams).unwrap();
        turts_sim::initialize_completed_world(app.world_mut());
        (app, archive)
    }

    fn order(
        app: &mut App,
        slot: u8,
        id: &str,
        units: Vec<u32>,
        target: OrderTargetSim,
    ) -> Command {
        let state = turts_sim::audit_state(app.world_mut());
        let definition = state
            .catalog
            .as_ref()
            .unwrap()
            .order_definitions
            .iter()
            .find(|row| row.id.to_string() == id)
            .unwrap()
            .clone();
        Command {
            slot: SlotId(slot),
            seq: 1,
            kind: CommandKind::Order(Box::new(OrderCommand {
                order: definition.id.clone(),
                behaviour: definition.behaviour,
                target_kind: definition.target,
                policy: Some(turts_sim::OrderPolicyAudit {
                    id: definition.id.clone(),
                    behaviour: definition.behaviour,
                    target: definition.target,
                    fire: definition.fire,
                    engage: definition.engage,
                    units: definition.units.clone(),
                    queue_depth: definition.queue_depth,
                    unit_capabilities: definition.unit_capabilities.clone(),
                }),
                units,
                target,
                queue: QueueMode::Replace,
                group: 0,
                allowed_units: definition.units.clone(),
                queue_depth: definition.queue_depth,
            })),
        }
    }

    /// The host forfeits slot 1 at tick 90, in the stage where `disconnect.rs` does it.
    fn forfeit_at_90(world: &mut World, mut done: bevy::prelude::Local<bool>) {
        if !*done && world.resource::<Tick>().0 >= 90 {
            *done = true;
            assert!(turts_sim::outcome::forfeit(
                world,
                1,
                OutcomeReason::Disconnected
            ));
            note_forfeit(world, 1, OutcomeReason::Disconnected);
        }
    }

    /// A match of 100 ticks with a command, a script operation and a forfeit: the record.
    fn record_a_match(name: &str) -> (std::path::PathBuf, PackageArchive) {
        let path = std::env::temp_dir().join(format!("turts-{name}-{}.rec", std::process::id()));
        let (mut app, archive) = holdfast();
        install(&mut app, &path, b"package bytes", Some(100)).unwrap();
        app.add_systems(
            FixedPreUpdate,
            forfeit_at_90
                .after(SimSet::Construction)
                .before(SimSet::Commands),
        );
        let base = turts_sim::audit_state(app.world_mut())
            .units
            .iter()
            .find(|unit| unit.owner_slot == 0 && unit.content_id == "holdfast:base")
            .unwrap()
            .unit_id;
        for tick in 0..100 {
            match tick {
                5 => {
                    let command = order(
                        &mut app,
                        0,
                        "holdfast:order_produce",
                        vec![base],
                        OrderTargetSim::Content(ContentId::parse("holdfast:train_worker").unwrap()),
                    );
                    app.world_mut()
                        .resource_mut::<CommandQueue>()
                        .0
                        .push_back(command);
                }
                40 => app
                    .world_mut()
                    .resource_mut::<GameOpQueue>()
                    .0
                    .push(GameOp::AddBalance {
                        slot: 0,
                        resource: ContentId::parse("holdfast:credits").unwrap(),
                        amount: 7,
                    }),
                _ => {}
            }
            app.update();
        }
        assert!(app.world().resource::<MatchRecorder>().error.is_none());
        (path, archive)
    }

    /// The same match again in a new app, from the record, with no command and no script.
    fn replay(path: &Path, archive: &PackageArchive) -> Result<Summary, String> {
        let record = read_record(path)?;
        let mut app = turts_sim::headless_app(20);
        turts_pack::load_package(app.world_mut(), archive).unwrap();
        prepare(&mut app, &record.header)?;
        run_replay(&mut app, record)
    }

    fn lines(path: &Path) -> Vec<String> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The record holds each kind of input, and the replay of it equals the match. Red when the
    /// recorder drops the commands, the script operations or the forfeits (the state hash differs
    /// at the first check after the input), or when the replay puts an input in another tick.
    #[test]
    fn a_recorded_match_replays_to_the_same_state() {
        let (path, archive) = record_a_match("equal");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"line\":\"header\""));
        assert!(
            text.contains("\"commands\""),
            "the command is in the record"
        );
        assert!(
            text.contains("\"AddBalance\""),
            "the script operation is in the record"
        );
        assert!(
            text.contains("\"forfeits\""),
            "the forfeit is in the record"
        );
        let summary = replay(&path, &archive).unwrap();
        // The forfeit of slot 1 at tick 90 gives slot 0 the victory in the same tick.
        assert_eq!(summary.ticks, 90);
        assert!(
            summary.checks >= 5,
            "a check each second: {}",
            summary.checks
        );
        assert_eq!(summary.end_tick, Some(90), "the forfeit ends the match");
    }

    /// Red when a check compares nothing: each change below must be refused, with the tick.
    #[test]
    fn a_changed_record_is_refused() {
        let (path, archive) = record_a_match("changed");
        let original = lines(&path);
        let write = |rows: &[String]| {
            let changed = path.with_extension("changed");
            std::fs::write(&changed, rows.join("\n")).unwrap();
            changed
        };
        // 1. The command is removed.
        let rows: Vec<String> = original
            .iter()
            .map(|line| {
                if line.contains("\"commands\"") {
                    line.replace("train_worker", "train_workers")
                } else {
                    line.clone()
                }
            })
            .collect();
        let error = replay(&write(&rows), &archive).unwrap_err();
        assert!(
            !error.is_empty(),
            "a changed recipe name is refused: {error}"
        );
        // 2. The script operation gives another amount.
        let rows: Vec<String> = original
            .iter()
            .map(|line| line.replace("\"amount\":7", "\"amount\":8"))
            .collect();
        let error = replay(&write(&rows), &archive).unwrap_err();
        assert!(error.contains("differs at tick"), "{error}");
        // 3. The forfeit is removed.
        let rows: Vec<String> = original
            .iter()
            .filter(|line| !line.contains("\"forfeits\""))
            .cloned()
            .collect();
        let error = replay(&write(&rows), &archive).unwrap_err();
        assert!(error.contains("differs at tick"), "{error}");
        // 4. The recorded hash of the last check changes.
        let mut rows = original.clone();
        let last = rows.len() - 1;
        rows[last] = rows[last].replacen("\"hash\":\"sha256:", "\"hash\":\"sha256:0", 1);
        let error = replay(&write(&rows), &archive).unwrap_err();
        assert!(error.contains("state hash"), "{error}");
        // 5. The record ends with no check: nothing to compare.
        let rows: Vec<String> = original
            .iter()
            .filter(|line| !line.contains("\"line\":\"check\""))
            .cloned()
            .collect();
        let error = replay(&write(&rows), &archive).unwrap_err();
        assert!(error.contains("no check line"), "{error}");
    }

    /// The input of a tick is in the line of its tick: a command moved to the tick before is a
    /// different match. Red when the replay does not use the tick of the line.
    #[test]
    fn an_input_in_another_tick_is_a_different_match() {
        let (path, archive) = record_a_match("tick");
        let rows: Vec<String> = lines(&path)
            .into_iter()
            .map(|line| {
                if line.contains("\"commands\"") {
                    line.replacen("\"tick\":6", "\"tick\":7", 1)
                } else {
                    line
                }
            })
            .collect();
        let changed = path.with_extension("moved");
        std::fs::write(&changed, rows.join("\n")).unwrap();
        assert!(replay(&changed, &archive).is_err());
    }

    /// Item 5a of the audit gaps: a status effect is sim state that `audit_state` does not carry.
    /// The hash of the record must change when a status changes, and the audited state alone must
    /// not (so the test goes red when `check_at` hashes only the audited state).
    #[test]
    fn a_status_effect_changes_the_hash_of_the_record() {
        let (mut app, _) = holdfast();
        app.update();
        let audited = |world: &mut World| {
            let bytes = serde_json::to_vec(&turts_sim::audit_state(world)).unwrap();
            sha256_hex(&bytes)
        };
        let unit = turts_sim::audit_state(app.world_mut()).units[0].unit_id;
        let (check_before, audited_before) = (
            check_at(app.world_mut()).unwrap().hash,
            audited(app.world_mut()),
        );
        turts_sim::economy::status::probe_apply(
            app.world_mut(),
            unit,
            turts_mod_api::StatusEffect::Stun,
            100,
        );
        let (check_after, audited_after) = (
            check_at(app.world_mut()).unwrap().hash,
            audited(app.world_mut()),
        );
        assert_eq!(
            audited_before, audited_after,
            "the audited state holds no status"
        );
        assert_ne!(
            check_before, check_after,
            "the hash of the record holds the status"
        );
    }

    /// Item 5a: the survey state is sim state that the audit log does not carry. After the surveyors of
    /// `showcase_industry` have stood still, the text that the record hashes holds it. Red when
    /// `hashed_extras` leaves the survey out (the text stays empty).
    #[test]
    fn the_survey_state_is_in_the_hash_of_the_record() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_industry");
        let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
        let mut app = turts_sim::headless_app(20);
        turts_pack::load_package_with_terrain_seed(
            app.world_mut(),
            &archive,
            Some(turts_sim::terrain::PrivateTerrainSeed::new(7)),
        )
        .unwrap();
        turts_sim::visibility::initialize_context(
            app.world_mut(),
            9001,
            &(0..turts_mod_api::SLOT_COUNT).collect::<Vec<_>>(),
        )
        .unwrap();
        turts_sim::initialize_completed_world(app.world_mut());
        assert!(!turts_sim::hashed_extras(app.world()).contains("survey="));
        for _ in 0..80 {
            app.update();
        }
        assert!(
            turts_sim::hashed_extras(app.world()).contains("survey="),
            "the surveyors scanned for 80 ticks"
        );
    }
}
