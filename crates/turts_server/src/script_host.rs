//! The script host (design 4, 5, 8, 9, 14.2 to 14.7).
//!
//! One exclusive system, `script_step`, runs in the set `ScriptStep` (after `Construction`, before
//! `GameOps`). The `Vm` of the match is a `NonSend` resource: it lives on the main thread, and the
//! Rune limits of a call are thread-local. The step turns the events of the tick before
//! (`TickGameEvents`) into one batch of at most 1,024 events, calls `init` once and `on_events`
//! when the batch is not empty, converts the operations that the script returns into
//! `GameOp` values, and queues them in `GameOpQueue`. The simulation applies them in `GameOps` of
//! the same tick, and a refusal comes back as the event `operation_refused` in the next batch.
//!
//! A fault (a budget stop, a runtime error, a bad state, a queue that passed 65,536 events) drops
//! the operations of the call, goes to the server log and to the `--stats` file with the file, the
//! line and the tick, and counts. The third fault switches the script off and queues
//! `GameOp::ScriptFault`: every slot gets a message, and a match with a `Scripted` rule and no
//! built-in defeat ends as a Draw (design 8, 14.11).

use std::collections::{BTreeMap, VecDeque};
use std::io::Write;

use bevy::app::{App, FixedPreUpdate};
use bevy::ecs::{resource::Resource, schedule::IntoScheduleConfigs, world::World};
use serde::{Deserialize, Serialize};
use turts_script::{
    CallOutput, Event, Limits, MAX_ERROR_FILE_BYTES, MAX_ERROR_MESSAGE_BYTES, MAX_EVENTS,
    MAX_FAULTS, ScriptError, ScriptErrorKind, ScriptRuntime, SourceFile, cut_text,
};
use turts_sim::{
    Tick,
    gameops::{GameOp, GameOpQueue, events::TickGameEvents, triggers::GameAreas},
    outcome::MatchOutcomes,
};

use crate::orders::ServerCatalog;
use crate::script_convert::{self, Convert};
use crate::script_hook::ScriptStep;
use crate::script_view::GameView;

/// The most events that wait for a call. Past this the script faults (design 5).
pub(crate) const MAX_PENDING_EVENTS: usize = 65_536;
/// The errors that the status keeps (the newest ones). The log line of each error is not cut.
const MAX_ERRORS_KEPT: usize = 16;

/// How the script runs (design 14.7). The script has its own mode and its own log identity; it
/// does not use `BotExecutionMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScriptExecutionMode {
    /// Run the script and record its operations.
    Live,
    /// Do not run the script. Queue the recorded operations of each tick.
    RecordedOperations,
    /// Run the script again and compare its operations with the recorded ones. A difference is a
    /// replay error.
    RegenerateAndCompare,
}

/// One call of the script, in the log. The identity of every record is `Script`: a script
/// operation never has the identity of a player or of a bot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ScriptLogRecord {
    pub identity: String,
    pub tick: u32,
    /// `init` or `on_events`.
    pub call: String,
    pub events: u32,
    /// The simulation operations that the call queued, in order.
    pub operations: Vec<GameOp>,
}

/// The operations of a recorded run, by tick.
#[derive(Debug, Clone, Default)]
pub(crate) struct ScriptTape {
    operations: BTreeMap<u32, Vec<GameOp>>,
}

impl ScriptTape {
    pub(crate) fn from_records(records: &[ScriptLogRecord]) -> Result<Self, String> {
        let mut tape = ScriptTape::default();
        for record in records {
            if record.identity != "Script" {
                return Err(format!(
                    "script log record at tick {} has the identity {}",
                    record.tick, record.identity
                ));
            }
            tape.operations
                .entry(record.tick)
                .or_default()
                .extend(record.operations.iter().cloned());
        }
        Ok(tape)
    }

    /// Read a log file that `--script-log` wrote (one JSON record on each line).
    #[allow(dead_code)]
    pub(crate) fn from_file(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("cannot read script log {}: {error}", path.display()))?;
        let records = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str::<ScriptLogRecord>(line).map_err(|e| e.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        Self::from_records(&records)
    }
}

/// An error of the script, for the log and the `--stats` file.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScriptErrorRecord {
    pub tick: u32,
    pub kind: String,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub message: String,
}

/// What the stats file says about the script: plain data, so a system that is not exclusive can
/// read it.
#[derive(Resource, Debug, Clone, Default, Serialize)]
pub struct ScriptStatus {
    /// The seed of the match. The script's `random` and nothing else comes from it.
    pub match_seed: u64,
    pub calls: u64,
    pub faults: u32,
    pub disabled: bool,
    /// The events that wait for the next call.
    pub pending_events: usize,
    /// The newest errors (at most 16).
    pub errors: Vec<ScriptErrorRecord>,
    /// The first difference of a replay with `RegenerateAndCompare`, or `None`.
    pub replay_error: Option<String>,
}

/// The records of the calls of this match (the log of the script).
#[derive(Resource, Debug, Default)]
pub struct ScriptLog {
    pub(crate) records: Vec<ScriptLogRecord>,
    file: Option<std::io::BufWriter<std::fs::File>>,
}

impl ScriptLog {
    pub(crate) fn with_file(path: &std::path::Path) -> Result<Self, String> {
        let file = std::fs::File::create(path)
            .map_err(|error| format!("cannot create --script-log {}: {error}", path.display()))?;
        Ok(ScriptLog {
            records: Vec::new(),
            file: Some(std::io::BufWriter::new(file)),
        })
    }

    fn push(&mut self, record: ScriptLogRecord) {
        if let Some(file) = &mut self.file {
            let line = serde_json::to_string(&record).expect("a log record is plain data");
            // A write error leaves the log short; the run goes on.
            let _ = writeln!(file, "{line}").and_then(|()| file.flush());
        }
        self.records.push(record);
    }
}

/// What `install` needs.
pub(crate) struct ScriptSetup {
    pub files: Vec<SourceFile>,
    pub seed: u64,
    pub limits: Limits,
    pub mode: ScriptExecutionMode,
    pub tape: Option<ScriptTape>,
    pub log_path: Option<std::path::PathBuf>,
}

/// The script of the match, as a `NonSend` resource.
pub(crate) struct ScriptHost {
    runtime: Option<ScriptRuntime>,
    mode: ScriptExecutionMode,
    tape: ScriptTape,
    pending: VecDeque<Event>,
    last_ingested: Option<u32>,
    /// The script index of each operation that the last step queued: `(tick, indexes)`. The
    /// event `operation_refused` of the simulation names the place in the simulation batch.
    last_map: Option<(u32, Vec<i64>)>,
    /// Refusals that the host made itself (an operation over the cap, an operation that does not
    /// convert). They go to the script in the next batch.
    host_refusals: Vec<Event>,
    faults: u32,
    disabled: bool,
    last_step: Option<u32>,
}

/// Compile the script and add the step to the app. The compile error of a script is the error of
/// the boot: the server does not start the match (design 8).
pub(crate) fn install(app: &mut App, setup: ScriptSetup) -> Result<(), String> {
    let runtime = match setup.mode {
        ScriptExecutionMode::RecordedOperations => None,
        _ => Some(
            ScriptRuntime::new(&setup.files, setup.seed, setup.limits)
                .map_err(|error| format!("script: {error}"))?,
        ),
    };
    crate::script_hook::install(app);
    app.insert_non_send(ScriptHost {
        runtime,
        mode: setup.mode,
        tape: setup.tape.unwrap_or_default(),
        pending: VecDeque::new(),
        last_ingested: None,
        last_map: None,
        host_refusals: Vec::new(),
        faults: 0,
        disabled: false,
        last_step: None,
    });
    app.insert_resource(ScriptStatus {
        match_seed: setup.seed,
        ..ScriptStatus::default()
    });
    let log = match &setup.log_path {
        Some(path) => ScriptLog::with_file(path)?,
        None => ScriptLog::default(),
    };
    app.insert_resource(log);
    app.add_systems(FixedPreUpdate, script_step.in_set(ScriptStep));
    Ok(())
}

/// The exclusive system of the script (design 14.6).
pub(crate) fn script_step(world: &mut World) {
    let Some(mut host) = world.remove_non_send::<ScriptHost>() else {
        return;
    };
    host.step(world);
    world.insert_non_send(host);
}

impl ScriptHost {
    fn step(&mut self, world: &mut World) {
        let tick = world.resource::<Tick>().0;
        if self.last_step == Some(tick) {
            return;
        }
        self.last_step = Some(tick);
        // The script step stops when the match is over: nothing is queued after the end.
        if world
            .get_resource::<MatchOutcomes>()
            .is_some_and(|state| state.end_tick.is_some())
        {
            return;
        }
        if self.mode == ScriptExecutionMode::RecordedOperations {
            if let Some(operations) = self.tape.operations.get(&tick) {
                world
                    .resource_mut::<GameOpQueue>()
                    .0
                    .extend(operations.iter().cloned());
            }
            return;
        }
        // A script that is off costs nothing: no event is read, no fault is counted or logged.
        if self.disabled {
            return;
        }
        self.ingest(world, tick);
        if self.disabled {
            return;
        }
        let Some(mut runtime) = self.runtime.take() else {
            return;
        };
        self.call(world, &mut runtime, tick);
        self.runtime = Some(runtime);
        let mut status = world.resource_mut::<ScriptStatus>();
        status.pending_events = self.pending.len();
        status.faults = self.faults;
        status.disabled = self.disabled;
    }

    /// Add the events of the tick before to the queue, in order. The queue is the only place where
    /// events wait; one past 65,536 is a fault (design 5).
    fn ingest(&mut self, world: &mut World, tick: u32) {
        let (batch_tick, converted) = {
            let batch = world.resource::<TickGameEvents>();
            if batch.events.is_empty() || self.last_ingested.is_some_and(|last| batch.tick <= last)
            {
                return;
            }
            let map = self.last_map.clone();
            let converted: Vec<Event> = batch
                .events
                .iter()
                .map(|event| {
                    script_convert::event(event, |event_tick, index| match &map {
                        Some((map_tick, indexes)) if *map_tick == event_tick => indexes
                            .get(index as usize)
                            .copied()
                            .unwrap_or(i64::from(index)),
                        _ => i64::from(index),
                    })
                })
                .collect();
            (batch.tick, converted)
        };
        self.last_ingested = Some(batch_tick);
        self.pending.extend(converted);
        self.pending.extend(self.host_refusals.drain(..));
        if self.pending.len() > MAX_PENDING_EVENTS {
            let count = self.pending.len();
            self.pending.clear();
            self.fault(
                world,
                tick,
                &ScriptError::new(
                    ScriptErrorKind::Host,
                    format!(
                        "{count} events wait for the script; the limit is {MAX_PENDING_EVENTS}. The events were dropped."
                    ),
                ),
            );
        }
    }

    fn call(&mut self, world: &mut World, runtime: &mut ScriptRuntime, tick: u32) {
        let need_init = runtime.state().is_none();
        if !need_init && self.pending.is_empty() && self.host_refusals.is_empty() {
            return;
        }
        if !need_init {
            // Refusals of the host go with the next call, so the script learns of them in order.
            self.pending.extend(self.host_refusals.drain(..));
        }
        let take = if need_init {
            0
        } else {
            self.pending.len().min(MAX_EVENTS)
        };
        let events: Vec<Event> = self.pending.drain(..take).collect();
        let result = {
            let view = GameView::new(world);
            if need_init {
                runtime.init(&view)
            } else {
                runtime.on_events(&view, &events)
            }
        };
        world.resource_mut::<ScriptStatus>().calls += 1;
        match result {
            Err(error) => self.fault(world, tick, &error),
            Ok(output) => {
                let name = if need_init { "init" } else { "on_events" };
                self.apply_output(world, tick, name, events.len() as u32, output);
            }
        }
    }

    /// Convert the operations of a good call, queue them, and keep the log and the refusals.
    fn apply_output(
        &mut self,
        world: &mut World,
        tick: u32,
        call: &str,
        events: u32,
        output: CallOutput,
    ) {
        let mut queued: Vec<GameOp> = Vec::new();
        let mut indexes: Vec<i64> = Vec::new();
        let mut refusals: Vec<(i64, String)> = output
            .refused
            .iter()
            .map(|refusal| (refusal.index, refusal.reason.to_owned()))
            .collect();
        {
            let convert = Convert {
                view: &world.resource::<turts_sim::CompletedWorld>().0,
                catalog: &world.resource::<ServerCatalog>().0,
                areas: world.resource::<GameAreas>(),
            };
            for (index, operation) in output.operations.iter().enumerate() {
                match convert.operation(operation) {
                    Ok(ops) => {
                        indexes.extend(std::iter::repeat_n(index as i64, ops.len()));
                        queued.extend(ops);
                    }
                    Err(reason) => refusals.push((index as i64, reason)),
                }
            }
        }
        for (index, reason) in refusals {
            self.host_refusals.push(Event::OperationRefused {
                index,
                tick: i64::from(tick),
                reason,
            });
        }
        let record = ScriptLogRecord {
            identity: "Script".to_owned(),
            tick,
            call: call.to_owned(),
            events,
            operations: queued.clone(),
        };
        if self.mode == ScriptExecutionMode::RegenerateAndCompare {
            let expected = self.tape.operations.get(&tick).cloned().unwrap_or_default();
            let mut status = world.resource_mut::<ScriptStatus>();
            if expected != queued && status.replay_error.is_none() {
                status.replay_error = Some(cut_text(
                    &format!(
                        "tick {tick}: the script made {} operation(s), the log has {}: {:?} against {:?}",
                        queued.len(),
                        expected.len(),
                        queued,
                        expected
                    ),
                    MAX_ERROR_MESSAGE_BYTES,
                ));
            }
        }
        // The queue holds only this step's operations at this point (the host is the only writer
        // before `GameOps`), so the index of the simulation is the index here.
        let base = world.resource::<GameOpQueue>().0.len();
        let mut map = vec![-1; base];
        map.extend(indexes);
        self.last_map = Some((tick, map));
        world.resource_mut::<GameOpQueue>().0.extend(queued);
        world.resource_mut::<ScriptLog>().push(record);
    }

    fn fault(&mut self, world: &mut World, tick: u32, error: &ScriptError) {
        self.faults += 1;
        // The text of an error can be as long as a script makes it (a message, a path in the
        // state). The log and the stats file get a cut text of a fixed size.
        let record = ScriptErrorRecord {
            tick,
            kind: error.kind.name().to_owned(),
            file: error
                .file
                .as_deref()
                .map(|file| cut_text(file, MAX_ERROR_FILE_BYTES)),
            line: error.line,
            message: cut_text(&error.message, MAX_ERROR_MESSAGE_BYTES),
        };
        let place = match (&record.file, record.line) {
            (Some(file), Some(line)) => format!("{file}:{line}: "),
            (Some(file), None) => format!("{file}: "),
            _ => String::new(),
        };
        eprintln!(
            "turts_server: script fault {} of {MAX_FAULTS} at tick {tick}: {place}{} error: {}",
            self.faults, record.kind, record.message
        );
        {
            let mut status = world.resource_mut::<ScriptStatus>();
            status.errors.push(record);
            if status.errors.len() > MAX_ERRORS_KEPT {
                status.errors.remove(0);
            }
            status.faults = self.faults;
        }
        if self.faults >= MAX_FAULTS && !self.disabled {
            self.disabled = true;
            eprintln!("turts_server: the script is off for the rest of the match");
            world
                .resource_mut::<GameOpQueue>()
                .0
                .push(GameOp::ScriptFault);
            world.resource_mut::<ScriptStatus>().disabled = true;
        }
    }
}

#[cfg(test)]
impl ScriptHost {
    /// The state after the last good call.
    pub(crate) fn state(&self) -> Option<&turts_script::PlainValue> {
        self.runtime.as_ref().and_then(ScriptRuntime::state)
    }

    /// Make the script off with `count` events that wait for it, as after three faults in a match
    /// that goes on (a Scripted rule with a defeat list).
    pub(crate) fn force_off_with_pending(&mut self, count: usize) {
        self.disabled = true;
        self.pending = (0..count)
            .map(|_| Event::Timer { id: "x".into() })
            .collect();
    }

    /// Let step run again in the same tick (a measurement loop).
    pub(crate) fn reset_step_guard(&mut self) {
        self.last_step = None;
    }
}
