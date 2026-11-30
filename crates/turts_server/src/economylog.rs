//! Task-local trusted JSONL encoding and typed replay checks for economy audits.
//!
//! The optional runtime sink is enabled by `main.rs` only when `--economy-log`
//! is supplied. The Task 15 acceptance harness also includes this module for
//! typed replay and process-level evidence checks.

use std::io::{BufWriter, Write};
use std::path::Path;

use bevy::prelude::Resource;

use turts_audit::{ActorLogRecord, EconomyLogRecord};
use turts_net_protocol::CommandRejectReason;
use turts_sim::{AuditState, AuditTrail, CommandAudit, OperationAudit, TickAudit};

pub(crate) struct EconomyLogWriter<W> {
    output: W,
}

impl<W: Write> EconomyLogWriter<W> {
    pub(crate) fn new(output: W) -> Self {
        Self { output }
    }

    fn write(&mut self, record: &EconomyLogRecord) -> Result<(), std::io::Error> {
        serde_json::to_writer(&mut self.output, record)?;
        self.output.write_all(b"\n")
    }

    #[allow(dead_code)] // The sink writes the first record itself; the standalone tests use this one.
    pub(crate) fn write_initial(
        &mut self,
        trail: &turts_sim::AuditTrail,
        state: AuditState,
    ) -> Result<(), std::io::Error> {
        ensure_valid(trail)?;
        self.write(&EconomyLogRecord::Initial(state))
    }

    #[allow(dead_code)]
    pub(crate) fn write_command(
        &mut self,
        trail: &turts_sim::AuditTrail,
        audit: CommandAudit,
    ) -> Result<(), std::io::Error> {
        ensure_valid(trail)?;
        self.write(&EconomyLogRecord::CommandBoundary(audit))
    }

    #[allow(dead_code)]
    pub(crate) fn write_operation(
        &mut self,
        trail: &turts_sim::AuditTrail,
        audit: OperationAudit,
    ) -> Result<(), std::io::Error> {
        ensure_valid(trail)?;
        self.write(&EconomyLogRecord::Operation(audit))
    }

    #[allow(dead_code)]
    pub(crate) fn write_tick(
        &mut self,
        trail: &turts_sim::AuditTrail,
        audit: TickAudit,
    ) -> Result<(), std::io::Error> {
        ensure_valid(trail)?;
        self.write(&EconomyLogRecord::from_tick(audit))
    }

    pub(crate) fn flush(&mut self) -> Result<(), std::io::Error> {
        self.output.flush()
    }

    #[allow(dead_code)] // Used by the standalone JSONL tests to inspect captured bytes.
    pub(crate) fn into_inner(self) -> W {
        self.output
    }
}

/// Process-local file sink. It is created only when `--economy-log` is present.
#[derive(Resource)]
#[allow(dead_code)] // Standalone logger tests include this module without the server process sink.
pub(crate) struct EconomyLogSink {
    /// The file of `--economy-log` alone. With `--audit` the file is written by the validator thread.
    writer: EconomyLogWriter<Box<dyn Write + Send + Sync>>,
    /// `--audit`: the queue of the records to the coders and the validator thread.
    pipeline: Option<Pipeline>,
    pub(crate) error: Option<String>,
    /// `--audit`: the validator thread that reads the lines of this sink.
    audit: Option<AuditHandle>,
    /// What a record leaves out of its states (`turts_audit::LogElider`): a state that an earlier record
    /// had (written as its place), the catalog of the first record (about 90 percent of the bytes of a
    /// state), the columns of the terrain that did not change.
    elider: turts_audit::LogElider,
}

/// What the validator thread reports when the stream ends well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AuditSummary {
    pub(crate) records: u64,
    pub(crate) ticks: u32,
    /// The `ResearchCompleted` events that the audit checked.
    pub(crate) technologies: u32,
    /// The `UnitConverted` events that the audit checked.
    pub(crate) conversions: u32,
}

/// The validator thread of `--audit`. It parses each line that the sink wrote (the bytes of the file
/// audit, so a stream and a file give the same verdict) and pushes the record into a
/// `turts_audit::StreamValidator`. The first failure goes into `failure` and ends the thread.
struct AuditShared {
    thread: std::sync::Mutex<Option<std::thread::JoinHandle<Result<AuditSummary, String>>>>,
    failure: std::sync::Mutex<Option<String>>,
}

/// The handle of the validator thread. `main` keeps a copy: `App::run` empties the app and drops the
/// world (with the sink) when the run ends, so the verdict is read from this copy after the run.
#[derive(Clone)]
pub(crate) struct AuditHandle(std::sync::Arc<AuditShared>);

impl AuditHandle {
    /// The first failure of the validator thread, when it has one.
    pub(crate) fn failure(&self) -> Option<String> {
        self.0
            .failure
            .lock()
            .ok()
            .and_then(|failure| failure.clone())
    }

    /// Wait for the validator thread and return its verdict. The thread ends when the sink is
    /// dropped (the channel closes) and after the checks of the end of the log. `None` after the
    /// first call.
    #[allow(dead_code)] // Standalone logger tests include this module without the server process.
    pub(crate) fn verdict(&self) -> Option<Result<AuditSummary, String>> {
        let thread = self.0.thread.lock().ok()?.take()?;
        Some(
            thread
                .join()
                .unwrap_or_else(|_| Err("the audit thread panicked".to_string())),
        )
    }
}

/// The records that wait for a coder: a bound of about one tick of records for each slot keeps the
/// memory of a long match small.
const AUDIT_QUEUE_RECORDS: usize = 64;

/// A record that a coder has written as a line of the log and read back, with its line (kept only when
/// the host writes the file too) or the reason that it did not go through.
type Coded = (u64, Result<(Option<Vec<u8>>, EconomyLogRecord), String>);

/// How the records go from the host to the validator. The tick of the host only builds the records
/// and moves them into a queue. The coders (several threads) write each record as a JSON line and
/// read the line back, so the validator sees what a file audit sees (the bytes of the file). The
/// validator thread takes the records in the order of the queue (`next_in_order`). Writing and reading
/// the JSON were about 85 percent of the work of the tick of the host and of the audit thread together
/// (measured 2026-11-30, `docs/measurements/audit-speed.md`), and they need nothing from the records
/// before them.
struct Pipeline {
    sender: std::sync::mpsc::SyncSender<Queued>,
    next: u64,
}

/// A record for a coder, and the states that the ring of the sink let go (the coder frees them after it has
/// written the record: the rows of a state of 30 KB are about a tenth of the time of the host thread to free).
type Queued = (u64, EconomyLogRecord, Vec<turts_sim::AuditState>);

impl Pipeline {
    fn submit(
        &mut self,
        record: EconomyLogRecord,
        garbage: Vec<turts_sim::AuditState>,
    ) -> std::io::Result<()> {
        let number = self.next;
        self.next += 1;
        self.sender.send((number, record, garbage)).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "the audit validator stopped",
            )
        })
    }
}

fn coder_count() -> usize {
    std::thread::available_parallelism()
        .map_or(2, |count| count.get())
        .saturating_sub(2)
        .clamp(1, 6)
}

fn code_records(
    records: &std::sync::Mutex<std::sync::mpsc::Receiver<Queued>>,
    coded: &std::sync::mpsc::SyncSender<Coded>,
    keep_lines: bool,
) {
    loop {
        // The lock is held while this thread waits for a record: the other coders wait for the lock.
        let Ok((number, record, garbage)) = records
            .lock()
            .map_or(Err(std::sync::mpsc::RecvError), |records| records.recv())
        else {
            return;
        };
        let mut line = Vec::with_capacity(16 * 1024);
        let result = serde_json::to_writer(&mut line, &record)
            .map_err(|error| format!("encode audit record {}: {error}", number + 1))
            .and_then(|()| {
                line.push(b'\n');
                // The text is what `to_writer` just wrote, so it is valid UTF-8. One check of the whole line
                // lets the reader of `&str` skip the check of each string (about a tenth of the work of a coder).
                std::str::from_utf8(&line)
                    .map_err(|error| format!("audit record {} is not text: {error}", number + 1))
                    .and_then(|text| {
                        serde_json::from_str(text)
                            .map_err(|error| format!("decode audit record {}: {error}", number + 1))
                    })
            })
            .map(|decoded| (keep_lines.then_some(line), decoded));
        // The record that went in, and the states that the ring let go, are freed here, not in the tick of the host.
        drop(record);
        drop(garbage);
        if coded.send((number, result)).is_err() {
            return;
        }
    }
}

/// The next record in the order of the queue. `None` when the stream ends. A record that never comes
/// (a coder that stopped) leaves later records in `pending`: the caller must refuse that.
fn next_in_order(
    receiver: &std::sync::mpsc::Receiver<Coded>,
    pending: &mut std::collections::BTreeMap<u64, Coded>,
    wanted: &mut u64,
) -> Option<Coded> {
    loop {
        if let Some(record) = pending.remove(wanted) {
            *wanted += 1;
            return Some(record);
        }
        let (number, record) = receiver.recv().ok()?;
        pending.insert(number, (number, record));
    }
}

fn spawn_audit_thread(file: Option<BufWriter<std::fs::File>>) -> (AuditHandle, Pipeline) {
    let (sender, records) = std::sync::mpsc::sync_channel::<Queued>(AUDIT_QUEUE_RECORDS);
    let (coded_sender, receiver) = std::sync::mpsc::sync_channel::<Coded>(AUDIT_QUEUE_RECORDS);
    let records = std::sync::Arc::new(std::sync::Mutex::new(records));
    let keep_lines = file.is_some();
    for index in 0..coder_count() {
        let records = std::sync::Arc::clone(&records);
        let coded = coded_sender.clone();
        std::thread::Builder::new()
            .name(format!("economy-audit-code-{index}"))
            .spawn(move || code_records(&records, &coded, keep_lines))
            .expect("the audit coder starts");
    }
    drop(coded_sender);
    let shared = std::sync::Arc::new(AuditShared {
        thread: std::sync::Mutex::new(None),
        failure: std::sync::Mutex::new(None),
    });
    let thread_shared = std::sync::Arc::clone(&shared);
    let thread = std::thread::Builder::new()
        .name("economy-audit".into())
        .spawn(move || {
            let result = run_audit(&receiver, file);
            // The failure is known before the channels close: a writer that finds the channel
            // closed can tell the end of a failed audit from a broken pipe.
            if let Err(message) = &result {
                *thread_shared.failure.lock().expect("the failure lock") = Some(message.clone());
            }
            // The coders stop at their next send; the last one closes the queue of the host.
            drop(receiver);
            result
        })
        .expect("the audit thread starts");
    *shared.thread.lock().expect("the thread lock") = Some(thread);
    (AuditHandle(shared), Pipeline { sender, next: 0 })
}

fn run_audit(
    receiver: &std::sync::mpsc::Receiver<Coded>,
    mut file: Option<BufWriter<std::fs::File>>,
) -> Result<AuditSummary, String> {
    let mut validator = None::<turts_audit::StreamValidator>;
    let mut summary = AuditSummary {
        records: 0,
        ticks: 0,
        technologies: 0,
        conversions: 0,
    };
    let mut pending = std::collections::BTreeMap::new();
    let mut wanted = 0_u64;
    let mut index = 0_usize;
    while let Some((_, coded)) = next_in_order(receiver, &mut pending, &mut wanted) {
        let (line, record) = coded?;
        index += 1;
        if let (Some(file), Some(line)) = (&mut file, &line) {
            file.write_all(line)
                .map_err(|error| format!("write economy log: {error}"))?;
        }
        summary.records += 1;
        let tick = match &record {
            EconomyLogRecord::Tick { tick, .. } => Some(*tick),
            _ => None,
        };
        let (technologies, conversions) = match &record {
            EconomyLogRecord::Operation(operation) => {
                let count = |wanted: fn(&turts_sim::EconomyEventKind) -> bool| {
                    operation
                        .events
                        .iter()
                        .filter(|event| wanted(&event.kind))
                        .count() as u32
                };
                (
                    count(|kind| {
                        matches!(kind, turts_sim::EconomyEventKind::ResearchCompleted { .. })
                    }),
                    count(|kind| matches!(kind, turts_sim::EconomyEventKind::UnitConverted { .. })),
                )
            }
            _ => (0, 0),
        };
        match (&mut validator, record) {
            (None, EconomyLogRecord::Initial(initial)) => {
                validator = Some(turts_audit::StreamValidator::new(initial)?);
            }
            (None, _) => return Err("the first economy log record must be Initial".into()),
            (Some(validator), record) => {
                validator.push_owned(record).map_err(|error| {
                    format!(
                        "record {} (in the tick after tick {}): {error}",
                        index, summary.ticks
                    )
                })?;
                if let Some(tick) = tick {
                    summary.ticks = tick;
                }
                summary.technologies += technologies;
                summary.conversions += conversions;
            }
        }
    }
    if !pending.is_empty() {
        return Err("the audit coders lost a record of the stream".into());
    }
    if let Some(file) = &mut file {
        file.flush()
            .map_err(|error| format!("flush economy log: {error}"))?;
    }
    validator
        .ok_or_else(|| "the audit stream was empty".to_string())?
        .finish()?;
    Ok(summary)
}

#[allow(dead_code)] // Process-only sink methods are intentionally absent from standalone logger tests.
impl EconomyLogSink {
    pub(crate) fn create(
        path: impl AsRef<Path>,
        trail: &AuditTrail,
        initial: AuditState,
    ) -> Result<Self, std::io::Error> {
        Self::create_with(Some(path.as_ref()), false, trail, initial)
    }

    /// The sink of `--economy-log PATH` (a file), of `--audit` (a validator thread), or of both.
    pub(crate) fn create_with(
        path: Option<&Path>,
        audit: bool,
        trail: &AuditTrail,
        initial: AuditState,
    ) -> Result<Self, std::io::Error> {
        ensure_valid(trail)?;
        let file = path
            .map(|path| std::fs::File::create(path).map(BufWriter::new))
            .transpose()?;
        let (audit, pipeline, output): (_, _, Box<dyn Write + Send + Sync>) = match (file, audit) {
            (Some(file), false) => (None, None, Box::new(file)),
            (file, true) => {
                let (handle, pipeline) = spawn_audit_thread(file);
                (Some(handle), Some(pipeline), Box::new(std::io::sink()))
            }
            (None, false) => {
                return Err(std::io::Error::other("a sink needs a file or an audit"));
            }
        };
        let mut sink = Self {
            writer: EconomyLogWriter::new(output),
            pipeline,
            error: None,
            audit,
            elider: turts_audit::LogElider::new(&initial),
        };
        sink.write_elided(EconomyLogRecord::Initial(initial))?;
        sink.writer.flush()?;
        Ok(sink)
    }

    /// The handle of the validator thread (`--audit`).
    pub(crate) fn audit_handle(&self) -> Option<AuditHandle> {
        self.audit.clone()
    }

    /// The first failure of the validator thread, when it has one. The host reads it after each
    /// tick and stops at once.
    pub(crate) fn audit_failure(&self) -> Option<String> {
        self.audit.as_ref()?.failure()
    }

    pub(crate) fn write_actor(&mut self, record: ActorLogRecord) {
        self.write_record(EconomyLogRecord::Actor(record));
    }

    pub(crate) fn write_claim(&mut self, tick: u32, player_id: u64, slot: u8) {
        self.write_record(EconomyLogRecord::Claim {
            tick,
            player_id,
            slot,
        });
    }

    #[allow(clippy::too_many_arguments)] // Preserve the explicit fields of the trusted admission record.
    pub(crate) fn write_admission(
        &mut self,
        ordinal: u64,
        connection: u64,
        player_id: u64,
        slot: u8,
        seq: u32,
        tick: u32,
        reason: CommandRejectReason,
        raw_envelope: Vec<u8>,
        before: AuditState,
        after: AuditState,
    ) {
        self.write_record(EconomyLogRecord::Admission {
            ordinal,
            connection,
            player_id,
            slot,
            seq,
            tick,
            reason,
            wire_format: "postcard".to_owned(),
            raw_envelope,
            before,
            after,
        });
    }

    pub(crate) fn capture_completed_tick(&mut self, world: &mut bevy::prelude::World) {
        if self.error.is_some() {
            return;
        }
        let (enabled, valid, commands, operations, ticks) = {
            let Some(mut trail) = world.get_resource_mut::<AuditTrail>() else {
                self.fail("economy audit trail is missing".to_owned());
                return;
            };
            let enabled = trail.enabled;
            let valid = trail.valid;
            if !enabled || !valid {
                self.fail("economy audit capture became disabled or invalid".to_owned());
                return;
            }
            (
                enabled,
                valid,
                trail.drain_commands(),
                trail.drain_operations(),
                trail.drain_ticks(),
            )
        };
        if !enabled || !valid {
            self.fail("economy audit capture became disabled or invalid".to_owned());
            return;
        }
        for command in commands {
            if let Err(error) = self.write_elided(EconomyLogRecord::CommandBoundary(command)) {
                self.fail(format!("write command audit: {error}"));
                return;
            }
        }
        for operation in operations {
            if let Err(error) = self.write_elided(EconomyLogRecord::Operation(operation)) {
                self.fail(format!("write operation audit: {error}"));
                return;
            }
        }
        for tick in ticks {
            if let Err(error) = self.write_elided(EconomyLogRecord::from_tick(tick)) {
                self.fail(format!("write tick audit: {error}"));
                return;
            }
        }
        if let Err(error) = self.writer.flush() {
            self.fail(format!("flush economy log: {error}"));
        }
    }

    fn write_elided(&mut self, mut record: EconomyLogRecord) -> Result<(), std::io::Error> {
        let garbage = self.elider.elide(&mut record);
        match &mut self.pipeline {
            Some(pipeline) => pipeline.submit(record, garbage),
            None => self.writer.write(&record),
        }
    }

    fn write_record(&mut self, record: EconomyLogRecord) {
        if self.error.is_some() {
            return;
        }
        if let Err(error) = self.write_elided(record).and_then(|()| self.writer.flush()) {
            self.fail(format!("write economy log: {error}"));
        }
    }

    fn fail(&mut self, message: String) {
        // A write that fails because the validator thread stopped is not a second failure: the
        // verdict of the thread is the reason, and the host exits at the end of this tick.
        if self.audit_failure().is_some() {
            return;
        }
        eprintln!("turts_server: economy log evidence failed: {message}");
        self.error = Some(message);
    }
}

#[allow(dead_code)] // The standalone reader tests include, but do not run, the server process sink.
pub(crate) fn capture_completed_tick(world: &mut bevy::prelude::World) {
    let Some(mut sink) = world.remove_resource::<EconomyLogSink>() else {
        return;
    };
    sink.capture_completed_tick(world);
    world.insert_resource(sink);
}

/// `--audit`: when the validator thread found a violation, stop the host now. The verdict and
/// the exit code come from `main` after the app has stopped.
#[allow(dead_code)] // Standalone logger tests include this module without the server process sink.
pub(crate) fn exit_on_audit_failure(
    sink: Option<bevy::prelude::Res<EconomyLogSink>>,
    mut exit: bevy::prelude::MessageWriter<bevy::app::AppExit>,
) {
    if let Some(message) = sink.and_then(|sink| sink.audit_failure()) {
        eprintln!("turts_server: AUDIT FAILED: {message}");
        exit.write(bevy::app::AppExit::error());
    }
}

fn ensure_valid(trail: &turts_sim::AuditTrail) -> Result<(), std::io::Error> {
    if !trail.enabled || !trail.valid {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "economy audit capture is disabled or invalid",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::EconomyLogWriter;
    use std::io::Cursor;
    use turts_audit::{EconomyLogRecord, read_jsonl, validate_records};
    use turts_mod_api::WorldPos;
    use turts_sim::economy::views::RawUnitAudit;
    use turts_sim::{AuditState, AuditTrail, headless_app};

    fn initial() -> AuditState {
        let mut app = headless_app(10);
        turts_sim::audit_state(app.world_mut())
    }

    #[test]
    fn validator_accepts_an_orders_operation_before_movement() {
        use turts_mod_api::{Footprint, PackageId, UnitDef, UnitRegistry};
        use turts_sim::{
            MapBounds, MoveTarget, Order, OrderTargetSim, Owner, Position, SlotId, UnitId,
            UnitOrders, UnitType, UnitTypes, Vec2,
        };
        let mut app = headless_app(10);
        app.world_mut().insert_resource(MapBounds {
            size: Vec2::new(32.0, 32.0),
        });
        let kind = app
            .world_mut()
            .resource_mut::<UnitTypes>()
            .register_unit_type(
                &PackageId("probe".into()),
                UnitDef {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    vision: None,
                    id: "walker".into(),
                    name: "Walker".into(),
                    movement: Some(turts_mod_api::MovementDef::ground(3.0)),
                    inventory: None,
                    gatherer: None,
                    drop_off: None,
                    producer: None,
                    footprint: Footprint::Circle { radius: 0.5 },
                    output_inventory: None,
                    extractor: None,
                    conveyor: None,
                    inserter: None,
                    machine: None,
                    research: None,
                    health: None,
                    weapon: None,
                    removal: None,
                    armour: None,
                    acquire: None,
                    provides: Vec::new(),
                    consumes: Vec::new(),
                    income: None,
                    spawn_order: None,
                    constructor: None,
                    placement: None,
                    build_area: None,
                    repairer: None,
                    field: None,
                },
            )
            .unwrap();
        app.world_mut().spawn((
            UnitId(1),
            UnitType(kind),
            Owner(SlotId(0)),
            Position(Vec2::ZERO),
            MoveTarget(Vec2::new(10.0, 0.0)),
            UnitOrders::default(),
        ));
        app.world_mut().spawn((
            UnitId(2),
            UnitType(kind),
            Owner(SlotId(0)),
            Position(Vec2::new(1.0, 1.0)),
            UnitOrders {
                current: Some(Order {
                    order: turts_mod_api::ContentId::parse("probe:move").unwrap(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: OrderTargetSim::Point(Vec2::new(1.0, 1.0)),
                    group: 1,
                }),
                ..Default::default()
            },
        ));
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let initial_state = turts_sim::audit_state(app.world_mut());
        app.update();
        let mut trail = app.world_mut().resource_mut::<AuditTrail>();
        let operations = trail.drain_operations();
        assert_eq!(operations.len(), 1);
        assert_eq!(operations[0].unit_id, Some(2));

        let mut writer = EconomyLogWriter::new(Vec::new());
        writer.write_initial(&trail, initial_state).unwrap();
        writer
            .write_operation(&trail, operations[0].clone())
            .unwrap();
        writer.flush().unwrap();
        let mut records = read_jsonl(Cursor::new(writer.output)).unwrap();
        assert!(validate_records(&records).is_ok());

        // Other also permits automatic order work. Command requires a matching command record.
        if let EconomyLogRecord::Operation(operation) = &mut records[1] {
            operation.phase = turts_sim::economy::transaction::AuditPhase::Command;
        } else {
            panic!("captured unit order did not decode as an operation");
        }
        assert!(
            validate_records(&records)
                .unwrap_err()
                .contains("Command phase without a command")
        );
    }

    #[test]
    fn initial_state_round_trips_without_field_loss() {
        let state = initial();
        let original = EconomyLogRecord::Initial(state.clone());
        let mut trail = AuditTrail::default();
        trail.enable();
        let mut writer = EconomyLogWriter::new(Vec::new());
        writer.write_initial(&trail, state.clone()).unwrap();
        writer.flush().unwrap();
        let decoded = read_jsonl(Cursor::new(writer.output)).unwrap();
        assert_eq!(decoded, vec![original]);
        let EconomyLogRecord::Initial(decoded_state) = &decoded[0] else {
            panic!("wrong variant")
        };
        assert_eq!(decoded_state, &state);
        assert_eq!(decoded_state.raw_units, state.raw_units);
        assert_eq!(decoded_state.raw_inventories, state.raw_inventories);
        assert_eq!(decoded_state.raw_orders, state.raw_orders);
        assert_eq!(decoded_state.raw_queues, state.raw_queues);
        assert_eq!(decoded_state.economy, state.economy);
        assert_eq!(decoded_state.allocators, state.allocators);
        assert_eq!(decoded_state.claims, state.claims);
    }

    #[test]
    fn invalid_capture_is_not_written() {
        let mut writer = EconomyLogWriter::new(Vec::new());
        let mut invalid = AuditTrail::default();
        invalid.enable();
        invalid.valid = false;
        let error = writer.write_initial(&invalid, initial()).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(writer.output.is_empty());
    }

    #[test]
    fn tick_records_retain_before_after_and_events() {
        let mut app = headless_app(10);
        let mut trail = AuditTrail::default();
        trail.enable();
        app.world_mut().insert_resource(trail);
        app.update();
        let mut trail = app.world_mut().resource_mut::<AuditTrail>();
        let tick = trail.drain_ticks().pop().expect("completed tick audit");
        let expected = EconomyLogRecord::from_tick(tick.clone());
        let mut writer = EconomyLogWriter::new(Vec::new());
        writer.write_initial(&trail, tick.before.clone()).unwrap();
        writer.write_tick(&trail, tick).unwrap();
        writer.flush().unwrap();
        let decoded = read_jsonl(Cursor::new(writer.output)).unwrap();
        assert_eq!(decoded[1], expected);
    }

    #[test]
    fn raw_non_finite_positions_round_trip_as_exact_bits() {
        let mut state = initial();
        let x = 0x7fc0_0042;
        let y = 0xff80_0001;
        state.raw_units.push(RawUnitAudit {
            unit_id: 31,
            unit_type: 8,
            owner_slot: 2,
            pos: WorldPos {
                x: f32::from_bits(x),
                y: f32::from_bits(y),
            },
            move_target: Some(WorldPos {
                x: f32::from_bits(y),
                y: f32::from_bits(x),
            }),
        });
        let mut writer = EconomyLogWriter::new(Vec::new());
        let mut trail = AuditTrail::default();
        trail.enable();
        writer.write_initial(&trail, state).unwrap();
        let decoded = read_jsonl(Cursor::new(writer.output)).unwrap();
        let EconomyLogRecord::Initial(state) = &decoded[0] else {
            panic!("wrong variant")
        };
        let raw = &state.raw_units[0];
        assert_eq!(raw.pos.x.to_bits(), x);
        assert_eq!(raw.pos.y.to_bits(), y);
        let target = raw.move_target.as_ref().unwrap();
        assert_eq!(target.x.to_bits(), y);
        assert_eq!(target.y.to_bits(), x);
    }

    #[test]
    fn claims_are_modeled_from_initial_slot_state() {
        let state = initial();
        assert_eq!(state.claims, vec![None, None]);
        let mut writer = EconomyLogWriter::new(Vec::new());
        let mut trail = AuditTrail::default();
        trail.enable();
        writer.write_initial(&trail, state).unwrap();
        writer
            .write(&EconomyLogRecord::Claim {
                tick: 0,
                player_id: 902,
                slot: 0,
            })
            .unwrap();
        let decoded = read_jsonl(Cursor::new(writer.into_inner())).unwrap();
        assert!(matches!(
            decoded[1],
            EconomyLogRecord::Claim {
                slot: 0,
                player_id: 902,
                ..
            }
        ));

        let mut wrong_slot = decoded;
        let EconomyLogRecord::Claim { slot, .. } = &mut wrong_slot[1] else {
            panic!("claim record")
        };
        *slot = 1;
        assert!(validate_records(&wrong_slot).is_err());
    }

    #[test]
    fn wire_admission_requires_lossless_neutral_evidence() {
        let state = initial();
        let mut writer = EconomyLogWriter::new(Vec::new());
        let mut trail = AuditTrail::default();
        trail.enable();
        writer.write_initial(&trail, state.clone()).unwrap();
        writer
            .write(&EconomyLogRecord::Admission {
                ordinal: 1,
                connection: 44,
                player_id: 902,
                slot: 0,
                seq: 7,
                tick: 0,
                reason: turts_net_protocol::CommandRejectReason::BadSequence,
                wire_format: "postcard".to_owned(),
                raw_envelope: vec![1, 2, 3],
                before: state.clone(),
                after: state.clone(),
            })
            .unwrap();
        let decoded = read_jsonl(Cursor::new(writer.into_inner())).unwrap();
        assert!(matches!(decoded[1], EconomyLogRecord::Admission { .. }));

        let mut changed = decoded;
        let EconomyLogRecord::Admission { after, .. } = &mut changed[1] else {
            panic!("admission record")
        };
        after.economy.tick = 1;
        assert!(validate_records(&changed).is_err());
    }
}
