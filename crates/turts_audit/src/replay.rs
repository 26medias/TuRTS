use crate::ContentText;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{BufRead, BufReader};

use turts_sim::{AuditState, CommandAudit, EconomyEvent, OperationAudit, terrain::TerrainColumns};

use crate::{ActorLogIdentity, ActorLogRecord, ActorPhase, EconomyLogRecord};

struct ActiveOrderSpan {
    command: CommandAudit,
    prior_plain_candidates: BTreeMap<u32, PlainCandidateReplay>,
    end_id: u64,
    last_unit_id: Option<u32>,
    next_subject_index: usize,
    subjects_with_operations: BTreeSet<u32>,
    repair_hooks: BTreeSet<u32>,
}

struct ActiveQueuedCapacityFailureSpan {
    tick: u32,
    slot: u8,
    group: u32,
    pending_units: usize,
    unit_ids: Vec<u32>,
    member_orders: BTreeMap<u32, turts_sim::Order>,
    next_subject_index: usize,
}

#[derive(Clone)]
struct PendingDispatchReplay {
    request: turts_sim::orders::PendingMovementOrder,
    next_member_index: usize,
}

#[derive(Clone)]
struct PlainCandidatePriorReplay {
    orders: turts_sim::UnitOrders,
    move_target: Option<turts_mod_api::WorldPos>,
    movement_progress: Option<turts_sim::economy::views::RawMovementProgressAudit>,
    plain_progress: Option<turts_sim::economy::views::RawPlainMovementProgressAudit>,
    physical_escape: Option<turts_sim::economy::views::RawPhysicalEscapeAudit>,
    raw_gather: Option<turts_sim::economy::views::RawOrderAudit>,
    public_gather: Option<turts_sim::economy::views::OrderView>,
    identity: Option<turts_sim::Order>,
}

#[derive(Clone)]
struct PlainCandidateReplay {
    order: turts_sim::Order,
    accepted_tick: u32,
    seq: u32,
    arrival_ordinal: u64,
    preceding_pool_id: u64,
    point: bevy::math::Vec2,
    prior: PlainCandidatePriorReplay,
}

fn accepted_plain_candidate_context(
    command: &CommandAudit,
    candidates: &BTreeMap<u32, PlainCandidateReplay>,
) -> BTreeMap<u32, PlainCandidateReplay> {
    command
        .result
        .units
        .accepted
        .iter()
        .filter_map(|unit_id| {
            candidates
                .get(unit_id)
                .map(|candidate| (*unit_id, candidate.clone()))
        })
        .collect()
}

pub type Catalog = Option<std::sync::Arc<turts_sim::economy::views::CatalogAudit>>;

/// Two catalog snapshots are the same: one `Arc` (the usual case, no walk of 87 KB), or equal values.
fn same_catalog(left: &Catalog, right: &Catalog) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => std::sync::Arc::ptr_eq(left, right) || left == right,
        (None, None) => true,
        _ => false,
    }
}

/// A record after `Initial` may leave the catalog out: it does not change in a match, and the sink of
/// the host writes it once (about 90 percent of the bytes of a record). The state says it: its
/// resource presence has the catalog, the field is empty. The catalog of the `Initial` record fills it.
/// A record that has a catalog keeps it, so `operation changed the immutable catalog snapshot` still
/// compares it with the first one.
fn catalog_elided(state: &AuditState, initial: &AuditState) -> bool {
    state.catalog.is_none() && state.resources.catalog && initial.catalog.is_some()
}

fn record_states(record: &EconomyLogRecord) -> Vec<&AuditState> {
    match record {
        EconomyLogRecord::Initial(_)
        | EconomyLogRecord::Actor(_)
        | EconomyLogRecord::Claim { .. } => Vec::new(),
        EconomyLogRecord::CommandBoundary(command) => vec![&command.before, &command.after],
        EconomyLogRecord::Operation(operation) => vec![&operation.before, &operation.after],
        EconomyLogRecord::Tick { before, state, .. } => vec![before, state],
        EconomyLogRecord::Admission { before, after, .. } => vec![before, after],
    }
}

/// The last states of the log, the most recent first. The sink of the host and a reader of the log each keep
/// one and move it by the same rule, so a place in it names the same state on both sides: a state of the
/// text that says `same_as_state: n` is the state that sits at place `n` (`Wire::share`). The sink finds a
/// state by its body (the very `Arc`: the engine hands out one state to the operation that ends and to the
/// operation that starts, and to a command and its operation), so it writes the rows of a state once (a
/// state is about 30 KB of text; 95 of 100 `before` states of a late match are the `after` of the operation
/// before). A state that is in the ring goes to the front; a new state goes in at the front.
#[derive(Default)]
pub struct StateRing {
    states: VecDeque<AuditState>,
}

/// The places that the ring holds. A state that is older than this many distinct states is written whole.
const RING_STATES: usize = 64;

impl StateRing {
    /// A ring that holds the `Initial` state of a log (it is written whole, and later states can be it).
    pub fn new(initial: &AuditState) -> Self {
        let mut ring = Self::default();
        let _ = ring.push(initial.clone().without_wire());
        ring
    }

    /// Put a state in at the front. The state that falls out at the back is given back: the last handle of a
    /// state of 30 KB frees its rows, and the host thread has no time for that (see `LogElider::elide`).
    fn push(&mut self, state: AuditState) -> Option<AuditState> {
        self.states.push_front(state);
        if self.states.len() > RING_STATES {
            self.states.pop_back()
        } else {
            None
        }
    }

    /// The writer: when `state` is in the ring, say so in its `Wire` and move it to the front (`true`); else
    /// put it in at the front (`false`).
    fn share(&mut self, state: &mut AuditState, evicted: &mut Vec<AuditState>) -> bool {
        let Some(place) = self.states.iter().position(|held| held.ptr_eq(state)) else {
            evicted.extend(self.push(state.clone().without_wire()));
            return false;
        };
        let tick = state.economy.tick;
        let wire = state.wire_mut();
        wire.share = Some(place as u32);
        wire.share_tick = Some(tick);
        if let Some(held) = self.states.remove(place) {
            self.states.push_front(held);
        }
        true
    }

    /// `share` for the tests of the ring (the ring is private to the sink and the reader).
    #[doc(hidden)]
    pub fn share_for_test(&mut self, state: &mut AuditState) -> bool {
        self.share(state, &mut Vec::new())
    }

    /// The reader: the state at `place`, moved to the front.
    fn recall(&mut self, place: u32) -> Option<AuditState> {
        let held = self.states.remove(usize::try_from(place).ok()?)?;
        self.states.push_front(held.clone());
        Some(held)
    }
}

/// What the reader of a log does to a record before the rules see it: it puts back what the sink left out
/// (the catalog, the columns of the terrain, a state that the record shares with an earlier one). It walks the
/// states in the order of the log, as the sink did.
pub(crate) struct Restorer {
    ring: StateRing,
    /// The columns of the last state with terrain that was not a shared state (`restore_terrain_state`).
    terrain: Option<TerrainColumns>,
}

impl Restorer {
    pub(crate) fn new(initial: &AuditState) -> Self {
        Self {
            ring: StateRing::new(initial),
            terrain: initial
                .raw_terrain
                .as_ref()
                .map(|raw| raw.columns_state.clone()),
        }
    }

    /// A record that has all its states: the ring and the reference move on.
    pub(crate) fn observe(&mut self, record: &EconomyLogRecord) {
        for state in record_states(record) {
            if let Some(raw) = &state.raw_terrain
                && !raw.columns_state.is_empty()
            {
                self.terrain = Some(raw.columns_state.clone());
            }
            let _ = self.ring.push(state.clone().without_wire());
        }
    }

    pub(crate) fn restore(
        &mut self,
        record: &mut EconomyLogRecord,
        initial: &AuditState,
    ) -> Result<(), String> {
        for state in record_states_mut(record) {
            if let Some(place) = state.wire().share {
                let tick = state.wire().share_tick;
                let held = self.ring.recall(place).ok_or_else(|| {
                    format!(
                        "a state of the log is the state {place} places back, which is not there"
                    )
                })?;
                if let Some(tick) = tick
                    && held.economy.tick != tick
                {
                    return Err(format!(
                        "a state of the log is the state {place} places back and of tick {tick}, but that state is of tick {} (a record of the log is lost, or the list of the reader is out of line)",
                        held.economy.tick
                    ));
                }
                *state = held;
                continue;
            }
            if catalog_elided(state, initial) {
                state.catalog.clone_from(&initial.catalog);
            }
            restore_terrain_state(state, &mut self.terrain);
            let _ = self.ring.push(state.clone().without_wire());
        }
        Ok(())
    }
}

/// Put the columns back into a state that has none. The columns of a state that left them out are the columns
/// of the state before it (the last state of the log that was not shared), with the `column_changes` put in. A
/// change that has no place in the table leaves the columns empty: the terrain rules refuse such a state.
/// `reference` is the columns of the last such state; this moves it on.
fn restore_terrain_state(state: &mut AuditState, reference: &mut Option<TerrainColumns>) {
    let Some(raw) = state.raw_terrain.as_mut() else {
        return;
    };
    if raw.columns_state.is_empty()
        && let Some(base) = reference.as_ref()
    {
        let mut columns = base.clone();
        let width = u64::from(raw.columns);
        let placed = std::mem::take(&mut raw.column_changes)
            .into_iter()
            .all(|change| {
                let index = u64::from(change.cell.y) * width + u64::from(change.cell.x);
                change.cell.x < raw.columns
                    && usize::try_from(index).is_ok_and(|index| columns.set(index, change))
            });
        if placed {
            raw.columns_state = columns;
        }
    }
    if !raw.columns_state.is_empty() {
        *reference = Some(raw.columns_state.clone());
    }
}

/// What the sink of the host does with the columns of the terrain (see `TerrainColumns`). It holds the columns
/// of the state that it saw last (not a shared one). A state whose columns are that very table leaves them out;
/// a state with other columns leaves them out and lists the columns that differ (when they are few: else it keeps
/// all of them). It says so in the `Wire` of the state and changes no body. The reader (`restore_terrain_state`)
/// walks the states in the same order and puts the columns back.
#[derive(Default)]
pub struct TerrainElider {
    reference: Option<TerrainColumns>,
}

impl TerrainElider {
    /// The sink starts from the columns of the `Initial` record, which is written whole.
    pub fn new(initial: &AuditState) -> Self {
        Self {
            reference: initial
                .raw_terrain
                .as_ref()
                .map(|raw| raw.columns_state.clone()),
        }
    }

    pub fn elide(&mut self, record: &mut EconomyLogRecord) {
        for state in record_states_mut(record) {
            self.elide_state(state);
        }
    }

    fn elide_state(&mut self, state: &mut AuditState) {
        let Some(columns) = state
            .raw_terrain
            .as_ref()
            .map(|raw| raw.columns_state.clone())
            .filter(|columns| !columns.is_empty())
        else {
            return;
        };
        let Some(base) = self.reference.as_mut() else {
            self.reference = Some(columns);
            return;
        };
        if columns.ptr_eq(base) {
            state.wire_mut().terrain_changes = Some(std::sync::Arc::new(Vec::new()));
        } else if columns.len() == base.len() {
            let changes: Vec<_> = base
                .iter()
                .zip(columns.iter())
                .filter(|(old, new)| !std::sync::Arc::ptr_eq(old, new) && old != new)
                .map(|(_, new)| (**new).clone())
                .collect();
            // Many changes (a whole new map) cost more as a list than as the table.
            if changes.len() * 4 <= columns.len() {
                state.wire_mut().terrain_changes = Some(std::sync::Arc::new(changes));
            }
            *base = columns;
        } else {
            *base = columns;
        }
    }
}

fn record_states_mut(record: &mut EconomyLogRecord) -> Vec<&mut AuditState> {
    match record {
        EconomyLogRecord::Initial(_)
        | EconomyLogRecord::Actor(_)
        | EconomyLogRecord::Claim { .. } => Vec::new(),
        EconomyLogRecord::CommandBoundary(command) => vec![&mut command.before, &mut command.after],
        EconomyLogRecord::Operation(operation) => vec![&mut operation.before, &mut operation.after],
        EconomyLogRecord::Tick { before, state, .. } => vec![before, state],
        EconomyLogRecord::Admission { before, after, .. } => vec![before, after],
    }
}

/// What the sink of the host does with each state of a record before the text is made: the state that an
/// earlier record had is written as its place in the ring, and any other state leaves out the catalog (when it is
/// the very `Arc` of the first record) and the columns of the terrain that did not change. It changes no state
/// (a body that two records hold is never copied): it says what to leave out in the `Wire` of the handle.
pub struct LogElider {
    catalog: Catalog,
    terrain: TerrainElider,
    ring: StateRing,
}

impl LogElider {
    pub fn new(initial: &AuditState) -> Self {
        Self {
            catalog: initial.catalog.clone(),
            terrain: TerrainElider::new(initial),
            ring: StateRing::new(initial),
        }
    }

    /// Returns the states that fell out of the ring: the sink hands them to a thread that has time to free them.
    #[must_use]
    pub fn elide(&mut self, record: &mut EconomyLogRecord) -> Vec<AuditState> {
        let mut evicted = Vec::new();
        for state in record_states_mut(record) {
            if self.ring.share(state, &mut evicted) {
                continue;
            }
            if let (Some(initial), Some(catalog)) = (&self.catalog, &state.catalog)
                && std::sync::Arc::ptr_eq(catalog, initial)
            {
                state.wire_mut().catalog_elided = true;
            }
            self.terrain.elide_state(state);
        }
        evicted
    }
}

/// `LogElider` for the catalog alone (the first record's catalog, by `Arc`).
pub fn elide_catalog(record: &mut EconomyLogRecord, initial: &Catalog) {
    let Some(initial) = initial else {
        return;
    };
    for state in record_states_mut(record) {
        if state
            .catalog
            .as_ref()
            .is_some_and(|catalog| std::sync::Arc::ptr_eq(catalog, initial))
        {
            state.wire_mut().catalog_elided = true;
        }
    }
}

/// Does a record have anything that the sink left out?
fn needs_restore(record: &EconomyLogRecord, initial: &AuditState) -> bool {
    record_states(record).into_iter().any(|state| {
        state.wire().share.is_some() || catalog_elided(state, initial) || terrain_elided(state)
    })
}

/// A state of the log that has terrain and no columns: the sink left them out (`TerrainElider`).
fn terrain_elided(state: &AuditState) -> bool {
    state
        .raw_terrain
        .as_ref()
        .is_some_and(|raw| raw.columns_state.is_empty())
}

pub fn read_jsonl<R: BufRead>(input: R) -> Result<Vec<EconomyLogRecord>, String> {
    let mut records = Vec::new();
    for (index, line) in input.lines().enumerate() {
        let line = line.map_err(|error| format!("read JSONL line {}: {error}", index + 1))?;
        if line.trim().is_empty() {
            return Err(format!("JSONL line {} is empty", index + 1));
        }
        let record = serde_json::from_str(&line)
            .map_err(|error| format!("decode JSONL line {}: {error}", index + 1))?;
        records.push(record);
    }
    restore_catalogs(&mut records)?;
    validate_records(&records)?;
    Ok(records)
}

/// Put back into every state what the sink left out (`LogElider`: the catalog of the `Initial` record, the
/// columns of the terrain, a state that an earlier record had), so that a reader of a log sees whole states (the
/// replay of a match compares them with the live ones).
///
/// A slice that does not start with the `Initial` record cannot be restored: it is an error when a record in it
/// has something left out (a state by its place, the columns of the terrain, the catalog). The restore of a log that
/// is read in batches keeps one `LogRestorer` between the batches.
pub fn restore_catalogs(records: &mut [EconomyLogRecord]) -> Result<(), String> {
    let Some(EconomyLogRecord::Initial(initial)) = records.first() else {
        return match records.iter().position(needs_initial) {
            Some(index) => Err(format!(
                "record {} has something that the sink left out, and the slice does not start with the Initial record",
                index + 1
            )),
            None => Ok(()),
        };
    };
    let mut restorer = LogRestorer::new(initial);
    for (index, record) in records.iter_mut().enumerate().skip(1) {
        restorer
            .restore(record)
            .map_err(|error| format!("record {}: {error}", index + 1))?;
    }
    Ok(())
}

/// A record that cannot be read without the `Initial` record of its log.
fn needs_initial(record: &EconomyLogRecord) -> bool {
    record_states(record).into_iter().any(|state| {
        state.wire().share.is_some()
            || terrain_elided(state)
            || (state.catalog.is_none() && state.resources.catalog)
    })
}

/// The reader of a log that comes in batches (a log that the server is still writing): it keeps the `Initial` record
/// and the list of states between the calls, so the second batch is restored as if it had been read with the first.
pub struct LogRestorer {
    initial: AuditState,
    restorer: Restorer,
}

impl LogRestorer {
    /// `initial` is the first record of the log (it is written whole).
    pub fn new(initial: &AuditState) -> Self {
        Self {
            initial: initial.clone(),
            restorer: Restorer::new(initial),
        }
    }

    /// The next record of the log, in the order of the log.
    pub fn restore(&mut self, record: &mut EconomyLogRecord) -> Result<(), String> {
        self.restorer.restore(record, &self.initial)
    }
}

#[allow(dead_code)]
pub fn read_jsonl_file(path: impl AsRef<std::path::Path>) -> Result<Vec<EconomyLogRecord>, String> {
    let file = std::fs::File::open(path.as_ref())
        .map_err(|error| format!("open {}: {error}", path.as_ref().display()))?;
    read_jsonl(BufReader::new(file))
}

/// `validate_records`, after a check of the sight policy of the log against the copy that
/// the caller holds from a trusted source (the locked package and the room). `None` means
/// AllVisible. `validate_records` alone trusts the policy of the `Initial` record, as it
/// trusts the catalog there.
pub fn validate_records_with_sight(
    records: &[EconomyLogRecord],
    expected: Option<&turts_sim::visibility::SightPolicy>,
) -> Result<(), String> {
    let Some(EconomyLogRecord::Initial(initial)) = records.first() else {
        return Err("first economy log record must be Initial".into());
    };
    let finalized = crate::sight::finalized_at_start(records, initial)?;
    let initial = match finalized.as_deref().and_then(|records| records.first()) {
        Some(EconomyLogRecord::Initial(initial)) => initial,
        _ => initial,
    };
    if initial.raw_sight.as_ref().map(|sight| &sight.policy) != expected {
        return Err("economy log sight policy differs from the trusted policy".into());
    }
    // A trusted policy belongs to a started match. The placeholder is not one.
    if initial
        .raw_sight
        .as_ref()
        .is_some_and(|sight| !sight.finalized)
    {
        return Err("economy log sight context is not finalized".into());
    }
    validate_records(finalized.as_deref().unwrap_or(records))
}

/// Validate the log against the complete sight inputs from a trusted match setup.
///
/// Unlike [`validate_records_with_sight`], this also checks per-type vision radii
/// and health rules. The expected value must come from the locked package and
/// room, never from the log being validated. A host with a separately created
/// simulation can install the locked package, initialize the room's visibility
/// context, and call `turts_sim::visibility::audit` on that trusted world.
/// `None` means all-visible mode.
pub fn validate_records_with_trusted_sight(
    records: &[EconomyLogRecord],
    expected: Option<&turts_sim::visibility::SightAudit>,
) -> Result<(), String> {
    let Some(EconomyLogRecord::Initial(initial)) = records.first() else {
        return Err("first economy log record must be Initial".into());
    };
    let finalized = crate::sight::finalized_at_start(records, initial)?;
    let effective_records = finalized.as_deref().unwrap_or(records);
    let Some(EconomyLogRecord::Initial(effective_initial)) = effective_records.first() else {
        unreachable!("initial record checked above");
    };
    if effective_initial.raw_sight.as_ref() != expected {
        return Err("economy log sight inputs differ from the trusted inputs".into());
    }
    if expected.is_some_and(|sight| !sight.finalized) {
        return Err("trusted sight context is not finalized".into());
    }
    validate_records(effective_records)
}

/// Check record shape, R14 clock transitions, command-operation association, and
/// the published tick boundary. Operation expectations remain external to this log.
pub fn validate_records(records: &[EconomyLogRecord]) -> Result<(), String> {
    let Some(EconomyLogRecord::Initial(initial)) = records.first() else {
        return Err("first economy log record must be Initial".into());
    };
    if records
        .iter()
        .skip(1)
        .any(|record| matches!(record, EconomyLogRecord::Initial(_)))
    {
        return Err("economy log contains more than one Initial record".into());
    }

    if records
        .iter()
        .skip(1)
        .any(|record| needs_restore(record, initial))
    {
        let mut restored = records.to_vec();
        restore_catalogs(&mut restored)?;
        return validate_restored(&restored);
    }
    validate_restored(records)
}

/// `validate_records` for a log that has all its states (nothing left out by the sink).
fn validate_restored(records: &[EconomyLogRecord]) -> Result<(), String> {
    let Some(EconomyLogRecord::Initial(initial)) = records.first() else {
        return Err("first economy log record must be Initial".into());
    };
    if let Some(finalized) = crate::sight::finalized_at_start(records, initial)? {
        return validate_records(&finalized);
    }
    // The file audit has read ahead for the sight inputs (`finalized_at_start` above): it starts here, not
    // with `new`, which refuses a first record with sight that is not final.
    let mut validator = StreamValidator::start(initial.clone())?;
    for record in records.iter().skip(1) {
        validator.push(record)?;
    }
    validator.finish()
}

/// The validator of an economy log as a state machine: `push` takes the records one at a time and
/// `finish` checks the end of the log. `validate_records` is a loop over the same two calls, so a
/// stream (the host with `--audit`) and a file give the same verdict. The validator keeps the
/// state that the rules carry from one record to the next (the model cursor, the open spans of
/// orders, the pending group dispatches, the witnesses of the actors of one tick); it keeps no
/// record after the rules have used it, so a match of any length needs a bounded memory.
pub struct StreamValidator {
    initial: AuditState,
    /// The terrain rules, when the first record has terrain (`terrain::TerrainStream`); else the flat check.
    terrain: Option<crate::terrain::TerrainStream>,
    /// What the sink left out of the records (`Restorer`): the catalog, the columns of the terrain, a state that an
    /// earlier record had.
    restorer: Restorer,
    cursor: AuditState,
    tick_start: AuditState,
    commands: BTreeMap<u64, CommandAudit>,
    operations: BTreeSet<u64>,
    active_order_command: Option<ActiveOrderSpan>,
    active_queued_capacity_failure: Option<ActiveQueuedCapacityFailureSpan>,
    plain_move_identities: BTreeMap<u32, turts_sim::Order>,
    plain_candidates: BTreeMap<u32, PlainCandidateReplay>,
    pending_dispatch_members: BTreeMap<(u8, u64), PendingDispatchReplay>,
    legacy_pending_move_to: BTreeSet<u32>,
    plain_arrival_ordinal: u64,
    last_operation: Option<u64>,
    /// The `after` of the last operation, whose state rules have run (`before_checked`).
    validated: Option<AuditState>,
    last_tick: u32,
    tick_events: Vec<EconomyEvent>,
    // Movement runs once after command admission and before the automatic systems.
    movement_pending: bool,
    combat: crate::combat_rules::CombatRules,
    actors: ActorStream,
}

impl StreamValidator {
    /// Start the validation of a live stream. `initial` is the first record. The stream
    /// validator refuses what it cannot check without a look-ahead: a start whose sight inputs the
    /// room has not finalized yet (use the file audit for those). A log with terrain is checked
    /// record by record (`terrain::TerrainStream`).
    pub fn new(initial: AuditState) -> Result<Self, String> {
        if initial
            .raw_sight
            .as_ref()
            .is_some_and(|sight| !sight.finalized)
        {
            return Err(
                "the streaming audit needs finalized sight inputs in the first record".into(),
            );
        }
        Self::start(initial)
    }

    fn start(initial: AuditState) -> Result<Self, String> {
        crate::sight::validate_initial(&initial)?;
        crate::paid::validate_published_state(&initial)?;
        validate_operating_state(&initial)?;
        let terrain = initial
            .raw_terrain
            .is_some()
            .then(|| crate::terrain::TerrainStream::new(&initial))
            .transpose()?;
        Ok(Self {
            terrain,
            restorer: Restorer::new(&initial),
            cursor: initial.clone(),
            tick_start: initial.clone(),
            commands: BTreeMap::new(),
            operations: BTreeSet::new(),
            active_order_command: None,
            active_queued_capacity_failure: None,
            plain_move_identities: BTreeMap::new(),
            plain_candidates: BTreeMap::new(),
            pending_dispatch_members: BTreeMap::new(),
            legacy_pending_move_to: BTreeSet::new(),
            plain_arrival_ordinal: 0,
            last_operation: None,
            validated: None,
            last_tick: initial.economy.tick,
            tick_events: initial.pending_events.clone(),
            movement_pending: true,
            combat: crate::combat_rules::CombatRules::new(&initial),
            actors: ActorStream::new(&initial),
            initial,
        })
    }

    /// Check one record against the state that the earlier records left. A record that leaves the
    /// catalog out gets it from the first record: this copies the record (use `push_owned`).
    pub fn push(&mut self, record: &EconomyLogRecord) -> Result<(), String> {
        if needs_restore(record, &self.initial) {
            return self.push_owned(record.clone());
        }
        // A record with whole states still moves the ring and the reference of the next elided state.
        self.restorer.observe(record);
        self.push_checked(record)
    }

    /// `push` for a record that the caller does not need again: no copy.
    pub fn push_owned(&mut self, mut record: EconomyLogRecord) -> Result<(), String> {
        self.restorer.restore(&mut record, &self.initial)?;
        self.push_checked(&record)
    }

    fn push_checked(&mut self, record: &EconomyLogRecord) -> Result<(), String> {
        if matches!(record, EconomyLogRecord::Initial(_)) {
            return Err("economy log contains more than one Initial record".into());
        }
        crate::sight::validate_record(record, &self.initial)?;
        match &mut self.terrain {
            Some(terrain) => terrain.push(record)?,
            None => crate::terrain::validate_flat_record(record)?,
        }
        self.actors.push(record)?;
        self.combat.observe(record, &self.cursor)?;
        crate::stats::observe(record, &self.cursor)?;
        self.step(record)
    }

    /// The checks of the end of the log: no open span, no pending dispatch, every actor submission
    /// has its witness.
    pub fn finish(self) -> Result<(), String> {
        let Self {
            commands,
            active_order_command,
            active_queued_capacity_failure,
            pending_dispatch_members,
            mut actors,
            ..
        } = self;
        actors.finish()?;
        if let Some(operation_id) = commands.keys().next() {
            return Err(format!(
                "command operation id {operation_id} has no matching operation"
            ));
        }
        if active_order_command.is_some() {
            return Err("order command operation span is incomplete".into());
        }
        if active_queued_capacity_failure.is_some() {
            return Err("queued capacity-failure span omitted group members".into());
        }
        if let Some(((slot, pool_id), context)) = pending_dispatch_members.first_key_value() {
            return Err(format!(
                "movement dispatch envelope {pool_id} for slot {slot} ended before members {:?} were dispatched",
                &context.request.unit_ids[context.next_member_index..]
            ));
        }
        Ok(())
    }

    fn step(&mut self, record: &EconomyLogRecord) -> Result<(), String> {
        let Self {
            initial,
            cursor,
            tick_start,
            commands,
            operations,
            active_order_command,
            active_queued_capacity_failure,
            plain_move_identities,
            plain_candidates,
            pending_dispatch_members,
            legacy_pending_move_to,
            plain_arrival_ordinal,
            last_operation,
            validated,
            last_tick,
            tick_events,
            movement_pending,
            ..
        } = self;
        // Actor metadata has already been checked against ordinary evidence. It
        // contributes no gameplay mutation and cannot interrupt an operation span.
        if matches!(record, EconomyLogRecord::Actor(_)) {
            return Ok(());
        }
        if let Some(((slot, pool_id), context)) = pending_dispatch_members.first_key_value() {
            let expected_member = context.request.unit_ids.get(context.next_member_index);
            let next_is_member_dispatch = match record {
                EconomyLogRecord::Operation(operation) => {
                    operation.before.economy.tick == cursor.economy.tick
                        && is_movement_pool_member_dispatch_operation(operation)
                        && operation.unit_id == expected_member.copied()
                        && operation.after.movement_progress.iter().any(|row| {
                            Some(row.unit_id) == expected_member.copied()
                                && row.progress.pool_id == *pool_id
                        })
                        && operation
                            .before
                            .raw_units
                            .iter()
                            .find(|unit| Some(unit.unit_id) == expected_member.copied())
                            .is_some_and(|unit| unit.owner_slot == *slot)
                }
                _ => false,
            };
            if !next_is_member_dispatch {
                return Err(format!(
                    "movement dispatch envelope {pool_id} for slot {slot} was interrupted before member {expected_member:?}"
                ));
            }
        }
        if active_queued_capacity_failure.is_some()
            && !matches!(record, EconomyLogRecord::Operation(_))
        {
            return Err(
                "queued capacity-failure span ended before every group member failed".into(),
            );
        }
        match record {
            EconomyLogRecord::Actor(_) => unreachable!("actor metadata checked separately"),
            EconomyLogRecord::Initial(_) => unreachable!("initial count checked above"),
            EconomyLogRecord::CommandBoundary(command) => {
                if command.result.slot != command.input.slot
                    || command.result.seq != command.input.seq
                {
                    return Err(format!(
                        "command result identity differs from input for operation {}",
                        command.operation_id
                    ));
                }
                if !command.origin.is_player()
                    && !matches!(command.input.kind, turts_sim::CommandKind::Order(_))
                {
                    return Err(format!(
                        "{:?} command {} is not an order",
                        command.origin, command.operation_id
                    ));
                }
                if matches!(command.input.kind, turts_sim::CommandKind::Order(_)) {
                    validate_order_policy(command)?;
                    validate_order_result(command)?;
                }
                if commands
                    .insert(command.operation_id, command.clone())
                    .is_some()
                {
                    return Err(format!(
                        "duplicate command operation id {}",
                        command.operation_id
                    ));
                }
            }
            EconomyLogRecord::Operation(operation) => {
                if active_queued_capacity_failure.is_some()
                    && operation.phase != turts_sim::economy::transaction::AuditPhase::Orders
                {
                    return Err(
                        "queued capacity-failure span left the automatic Orders phase".into(),
                    );
                }
                if active_order_command.is_some() && commands.contains_key(&operation.operation_id)
                {
                    return Err(format!(
                        "overlapping order command span starts at operation {}",
                        operation.operation_id
                    ));
                }
                if let Some(active) = &active_order_command
                    && (operation.operation_id > active.end_id
                        || operation.phase != turts_sim::economy::transaction::AuditPhase::Orders)
                {
                    return Err(format!(
                        "order command operation span ended unexpectedly at {}",
                        operation.operation_id
                    ));
                }
                if !operations.insert(operation.operation_id) {
                    return Err(format!("duplicate operation id {}", operation.operation_id));
                }
                if last_operation
                    .is_some_and(|previous| previous.checked_add(1) != Some(operation.operation_id))
                {
                    return Err(format!(
                        "operation id {} is out of order or discontinuous",
                        operation.operation_id
                    ));
                }
                *last_operation = Some(operation.operation_id);
                // The state rules read one state and nothing else, so a state that was checked once (as the
                // `after` of the operation before, which the engine hands on as the `before` of the next
                // one: the very same state) is not checked again.
                let before_checked = validated
                    .as_ref()
                    .is_some_and(|state| state.ptr_eq(&operation.before));
                if !before_checked {
                    crate::paid::validate_state(&operation.before)?;
                }
                crate::paid::validate_state(&operation.after)?;
                crate::paid::validate_operation(operation)?;
                if !before_checked {
                    validate_operating_state(&operation.before)?;
                }
                validate_operating_state(&operation.after)?;
                *validated = Some(operation.after.clone());
                validate_income_operation(operation)?;
                validate_upkeep_operation(operation)?;

                if operation.before.economy.tick != operation.after.economy.tick {
                    return Err(format!(
                        "operation {} changes the simulation clock",
                        operation.operation_id
                    ));
                }
                if operation.before.construction_limit != initial.construction_limit
                    || operation.after.construction_limit != initial.construction_limit
                {
                    return Err("operation changed the immutable construction limit".into());
                }
                if !same_catalog(&operation.before.catalog, &initial.catalog)
                    || !same_catalog(&operation.after.catalog, &initial.catalog)
                {
                    return Err(format!(
                        "operation {} changed the immutable catalog snapshot",
                        operation.operation_id
                    ));
                }
                let command_start_owned = commands.remove(&operation.operation_id);
                let command_start = command_start_owned.as_ref();
                let is_command = command_start.is_some();
                if let Some(command) = command_start
                    && let turts_sim::CommandKind::Remove { unit_id } = command.input.kind
                    && command.result.outcome.is_ok()
                {
                    validate_remove_order(
                        unit_id,
                        &operation.before,
                        &operation.after,
                        &operation.events,
                    )?;
                }
                let require_direct_winners = is_pending_movement_dispatch_operation(operation)
                    && cursor.movement_dispatch.tick == Some(operation.before.economy.tick);
                let inside_command_span = is_command || active_order_command.is_some();
                if !inside_command_span
                    && operation.phase != turts_sim::economy::transaction::AuditPhase::Command
                {
                    reconcile_plain_candidate_dispatches(
                        cursor,
                        &operation.before,
                        plain_candidates,
                        require_direct_winners,
                    )?;
                }
                match operation.phase {
                    turts_sim::economy::transaction::AuditPhase::Command => {
                        if !is_command {
                            return Err(format!(
                                "operation {} has Command phase without a command",
                                operation.operation_id
                            ));
                        }
                        validate_clock_continuity(cursor, &operation.before, "command operation")?;
                    }
                    turts_sim::economy::transaction::AuditPhase::GameOps => {
                        // A game operation runs in `SimSet::GameOps`, before the movement of
                        // the tick, like income: it leaves the movement pending.
                        if is_command {
                            return Err(format!(
                                "command operation {} has GameOps phase",
                                operation.operation_id
                            ));
                        }
                        validate_clock_continuity(cursor, &operation.before, "game operation")?;
                        crate::script::validate_game_op(operation)?;
                    }
                    turts_sim::economy::transaction::AuditPhase::Orders => {
                        validate_operation_phase(
                            cursor,
                            &operation.before,
                            *movement_pending,
                            operation.phase,
                        )?;
                    }
                    turts_sim::economy::transaction::AuditPhase::Construction => {
                        // The placement of a held construction request: before the commands and
                        // the movement of its tick, so it leaves the movement pending (like
                        // the income). The change of the operation is a new site; the
                        // operation rules of `paid` check its accounting.
                        if is_command {
                            return Err(format!(
                                "command operation {} has Construction phase",
                                operation.operation_id
                            ));
                        }
                        validate_clock_continuity(
                            cursor,
                            &operation.before,
                            "construction operation",
                        )?;
                    }
                    turts_sim::economy::transaction::AuditPhase::Forfeit => {
                        // The forfeit of the host runs before the commands and the movement of its
                        // tick: it leaves the movement pending (like the income).
                        if is_command {
                            return Err(format!(
                                "command operation {} has Forfeit phase",
                                operation.operation_id
                            ));
                        }
                        validate_clock_continuity(cursor, &operation.before, "forfeit operation")?;
                        crate::outcome::validate_outcome_operation(operation)?;
                    }
                    turts_sim::economy::transaction::AuditPhase::Outcome => {
                        if is_command {
                            return Err(format!(
                                "command operation {} has Outcome phase",
                                operation.operation_id
                            ));
                        }
                        validate_operation_phase(
                            cursor,
                            &operation.before,
                            *movement_pending,
                            operation.phase,
                        )?;
                        *movement_pending = false;
                        crate::outcome::validate_outcome_operation(operation)?;
                    }
                    turts_sim::economy::transaction::AuditPhase::Other => {
                        if is_command {
                            return Err(format!(
                                "command operation {} has Other phase",
                                operation.operation_id
                            ));
                        }
                        // Successful income is independently derived above and runs
                        // before Movement. It must not consume that tick's movement.
                        let income = !operation.events.is_empty()
                            && operation.events.iter().all(|event| {
                                matches!(
                                    event.kind,
                                    turts_sim::EconomyEventKind::IncomeCredited { .. }
                                )
                            });
                        // API 0.2.25 (G13): an upkeep payment or clock step runs after the income
                        // clocks and before the movement, in the same set.
                        let upkeep = if operation.events.is_empty() {
                            upkeep_clock_only(operation)
                        } else {
                            operation.events.iter().all(|event| {
                                matches!(event.kind, turts_sim::EconomyEventKind::UpkeepPaid { .. })
                            })
                        };
                        let income = income || upkeep;
                        let before_movement_hold = is_income_hold_operation(operation);
                        let unchanged_before_movement = operation.before == operation.after
                            && clock_continuous(cursor, &operation.before).unwrap_or(false);
                        if income || before_movement_hold || unchanged_before_movement {
                            validate_clock_continuity(
                                cursor,
                                &operation.before,
                                "income operation",
                            )?;
                        } else {
                            validate_operation_phase(
                                cursor,
                                &operation.before,
                                *movement_pending,
                                operation.phase,
                            )?;
                            *movement_pending = false;
                        }
                    }
                    turts_sim::economy::transaction::AuditPhase::PostMovementOrders => {
                        if is_command {
                            return Err(format!(
                                "command operation {} has PostMovementOrders phase",
                                operation.operation_id
                            ));
                        }
                        if operation.unit_id.is_none() {
                            return Err(format!(
                                "PostMovementOrders operation {} omits its Attack point subject",
                                operation.operation_id
                            ));
                        }
                        validate_operation_phase(
                            cursor,
                            &operation.before,
                            *movement_pending,
                            operation.phase,
                        )?;
                        *movement_pending = false;
                    }
                }
                // A finished match runs no more systems of the tick (`SimSet::Movement` and the
                // other sets of `FixedUpdate` have the run condition `match_running`). A script
                // can end the match in `SimSet::GameOps`, before the movement: nothing moves after it.
                if operation
                    .after
                    .economy
                    .match_outcomes
                    .as_ref()
                    .is_some_and(|outcomes| outcomes.end_tick.is_some())
                {
                    *movement_pending = false;
                }
                if operation
                    .events
                    .iter()
                    .any(|event| event.tick != operation.before.economy.tick)
                {
                    return Err(format!(
                        "operation {} contains an event from another tick",
                        operation.operation_id
                    ));
                }
                let mut expected_pending = operation.before.pending_events.clone();
                expected_pending.extend(operation.events.iter().cloned());
                if operation.after.pending_events != expected_pending {
                    return Err(format!(
                        "operation {} event contribution differs from its after state",
                        operation.operation_id
                    ));
                }
                validate_plain_gather_goal_annotation(operation)?;
                validate_gather_reach_transition(operation)?;
                let was_active_order_span = active_order_command.is_some();
                let mut started_order_span = false;
                let mut completed_order_span = false;
                if let Some(command) = command_start {
                    match operation.phase {
                        turts_sim::economy::transaction::AuditPhase::Command => {
                            if command.operation_end_id.is_some()
                                || command.before != operation.before
                                || command.after != operation.after
                                || !clock_continuous(cursor, &operation.before).unwrap_or(false)
                            {
                                return Err(format!(
                                    "command/operation state mismatch for id {}",
                                    operation.operation_id
                                ));
                            }
                            if matches!(command.input.kind, turts_sim::CommandKind::Order(_)) {
                                validate_command_phase_order(command, operation)?;
                            }
                            if matches!(command.input.kind, turts_sim::CommandKind::MoveTo { .. }) {
                                validate_legacy_move_to_command(
                                    command,
                                    operation,
                                    plain_candidates,
                                )?;
                            }
                            if let turts_sim::CommandKind::Gather { unit_id, .. } =
                                &command.input.kind
                            {
                                let accepted = command.result.outcome.is_ok();
                                let before = unit_orders_for(&operation.before, *unit_id);
                                let after = unit_orders_for(&operation.after, *unit_id);
                                let expected = if accepted {
                                    turts_sim::UnitOrders::default()
                                } else {
                                    before
                                };
                                if after != expected {
                                    return Err(format!(
                                        "legacy Gather command for unit {unit_id} did not model its accepted Replace reset"
                                    ));
                                }
                            }
                        }
                        turts_sim::economy::transaction::AuditPhase::Orders => {
                            if active_order_command.is_some() {
                                return Err(format!(
                                    "overlapping order command span starts at operation {}",
                                    operation.operation_id
                                ));
                            }
                            let end_id = command.operation_end_id.unwrap_or(command.operation_id);
                            if end_id < command.operation_id
                                || (command.operation_end_id.is_some()
                                    && end_id == command.operation_id)
                                || command.before != operation.before
                            {
                                return Err(format!(
                                    "order command {} has an invalid operation span start",
                                    command.operation_id
                                ));
                            }
                            if end_id == operation.operation_id {
                                let mut span = ActiveOrderSpan {
                                    command: command.clone(),
                                    prior_plain_candidates: accepted_plain_candidate_context(
                                        command,
                                        plain_candidates,
                                    ),
                                    end_id,
                                    last_unit_id: None,
                                    next_subject_index: 0,
                                    subjects_with_operations: BTreeSet::new(),
                                    repair_hooks: BTreeSet::new(),
                                };
                                validate_order_operation(&mut span, operation)?;
                                validate_order_span_end(&span, operation)?;
                                completed_order_span = true;
                            } else {
                                let mut span = ActiveOrderSpan {
                                    command: command.clone(),
                                    prior_plain_candidates: accepted_plain_candidate_context(
                                        command,
                                        plain_candidates,
                                    ),
                                    end_id,
                                    last_unit_id: None,
                                    next_subject_index: 0,
                                    subjects_with_operations: BTreeSet::new(),
                                    repair_hooks: BTreeSet::new(),
                                };
                                validate_order_operation(&mut span, operation)?;
                                *active_order_command = Some(span);
                                started_order_span = true;
                            }
                        }
                        turts_sim::economy::transaction::AuditPhase::Other
                        | turts_sim::economy::transaction::AuditPhase::GameOps
                        | turts_sim::economy::transaction::AuditPhase::Outcome
                        | turts_sim::economy::transaction::AuditPhase::Construction
                        | turts_sim::economy::transaction::AuditPhase::Forfeit
                        | turts_sim::economy::transaction::AuditPhase::PostMovementOrders => {
                            unreachable!()
                        }
                    }
                }
                if !started_order_span && let Some(mut span) = active_order_command.take() {
                    validate_order_operation(&mut span, operation)?;
                    if operation.operation_id == span.end_id {
                        validate_order_span_end(&span, operation)?;
                        completed_order_span = true;
                    } else {
                        *active_order_command = Some(span);
                    }
                }
                if let Some(command) = command_start
                    && (operation.phase == turts_sim::economy::transaction::AuditPhase::Command
                        || completed_order_span)
                {
                    let candidate = plain_candidate_from_command(
                        command,
                        plain_move_identities,
                        plain_arrival_ordinal,
                    );
                    update_plain_move_identities(command, plain_move_identities);
                    if is_deferred_move_replace(&command.input.kind) {
                        for unit_id in &command.result.units.accepted {
                            if let Some(candidate) = plain_candidates.get(unit_id) {
                                if let Some(identity) = &candidate.prior.identity {
                                    plain_move_identities.insert(*unit_id, identity.clone());
                                } else {
                                    plain_move_identities.remove(unit_id);
                                }
                            }
                        }
                    }
                    if let turts_sim::CommandKind::MoveTo { unit_ids, .. } = &command.input.kind
                        && unit_ids.len() > 1
                    {
                        for unit_id in &command.result.units.accepted {
                            // If a provisional authored singleton was replaced
                            // by this deferred legacy envelope, production
                            // restores the candidate's prior execution (and
                            // its identity) until the envelope activates.
                            if let Some(candidate) = plain_candidates.get(unit_id) {
                                if let Some(identity) = &candidate.prior.identity {
                                    plain_move_identities.insert(*unit_id, identity.clone());
                                } else {
                                    plain_move_identities.remove(unit_id);
                                }
                            }
                            if operation
                                .after
                                .pending_movement_orders
                                .pending_member_counts
                                .contains_key(unit_id)
                            {
                                legacy_pending_move_to.insert(*unit_id);
                            }
                        }
                    }
                    let candidate_unit = candidate.as_ref().map(|(unit_id, _)| *unit_id);
                    for unit_id in accepted_replacement_units(command) {
                        if candidate_unit != Some(unit_id) {
                            plain_candidates.remove(&unit_id);
                        }
                    }
                    if let Some((unit_id, mut candidate)) = candidate {
                        if let Some(previous) = plain_candidates.get(&unit_id) {
                            candidate.prior = previous.prior.clone();
                        }
                        plain_candidates.insert(unit_id, candidate);
                    }
                }
                if matches!(
                    operation.phase,
                    turts_sim::economy::transaction::AuditPhase::Orders
                        | turts_sim::economy::transaction::AuditPhase::PostMovementOrders
                ) && !is_command
                    && !was_active_order_span
                    && active_order_command.is_none()
                {
                    if operation.unit_id.is_none() {
                        validate_pending_dead_member_prune(operation)?;
                    } else {
                        if let Some(mut span) = active_queued_capacity_failure.take() {
                            let expected_id = span.unit_ids[span.next_subject_index];
                            if operation.unit_id != Some(expected_id)
                                || operation.before.economy.tick != span.tick
                            {
                                return Err(format!(
                                    "queued capacity-failure span expected unit {expected_id} at its original tick"
                                ));
                            }
                            let order = span.member_orders.get(&expected_id).ok_or_else(|| {
                                format!(
                                    "queued capacity-failure span omitted order for {expected_id}"
                                )
                            })?;
                            validate_queued_movement_capacity_failure(
                                operation,
                                expected_id,
                                order,
                                span.slot,
                                span.group,
                                span.pending_units,
                                span.unit_ids.len(),
                            )?;
                            span.next_subject_index += 1;
                            if span.next_subject_index < span.unit_ids.len() {
                                *active_queued_capacity_failure = Some(span);
                            }
                        } else if let Some(span) = queued_capacity_failure_span(operation)? {
                            let first_id = span.unit_ids[0];
                            let order = span.member_orders.get(&first_id).ok_or_else(|| {
                                format!("queued capacity-failure span omitted order for {first_id}")
                            })?;
                            validate_queued_movement_capacity_failure(
                                operation,
                                first_id,
                                order,
                                span.slot,
                                span.group,
                                span.pending_units,
                                span.unit_ids.len(),
                            )?;
                            if span.unit_ids.len() > 1 {
                                *active_queued_capacity_failure =
                                    Some(ActiveQueuedCapacityFailureSpan {
                                        next_subject_index: 1,
                                        ..span
                                    });
                            }
                        } else {
                            let unit_id = operation.unit_id.ok_or_else(|| {
                                format!(
                                    "automatic Orders operation {} omits its unit subject",
                                    operation.operation_id
                                )
                            })?;
                            let plain_blocked_ack =
                                operation.before.plain_movement_progress.iter().any(|row| {
                                    row.unit_id == unit_id
                                        && row.progress.activity
                                            == turts_sim::movement::MovementActivity::Blocked
                                        && !row.progress.failure_recorded
                                });
                            let replaced_by_group_move = operation
                                .before
                                .plain_movement_progress
                                .iter()
                                .any(|row| row.unit_id == unit_id)
                                && operation
                                    .after
                                    .movement_progress
                                    .iter()
                                    .any(|row| row.unit_id == unit_id);
                            let fresh_rate_limit = unit_orders_for(&operation.after, unit_id)
                                .last_failure
                                .is_some_and(|failure| {
                                    failure.reason == turts_sim::RejectReason::RateLimited
                                        && unit_orders_for(&operation.before, unit_id)
                                            .last_failure
                                            .as_ref()
                                            != Some(&failure)
                                });
                            let candidate_promoted =
                                plain_candidates.get(&unit_id).is_some_and(|candidate| {
                                    operation
                                        .after
                                        .pending_movement_orders
                                        .queues
                                        .values()
                                        .flatten()
                                        .any(|request| {
                                            request.unit_ids.contains(&unit_id)
                                                && request.order_for_unit(unit_id)
                                                    == Some(&candidate.order)
                                                && !operation
                                                    .before
                                                    .pending_movement_orders
                                                    .pending_member_counts
                                                    .contains_key(&unit_id)
                                        })
                                });
                            let initial_dispatch_winners =
                                if is_pending_movement_dispatch_operation(operation)
                                    && operation.before.movement_dispatch.tick
                                        != Some(operation.before.economy.tick)
                                {
                                    operation
                                        .before
                                        .pending_movement_orders
                                        .queues
                                        .get(
                                            &operation
                                                .before
                                                .raw_units
                                                .iter()
                                                .find(|raw| raw.unit_id == unit_id)
                                                .map_or(0, |raw| raw.owner_slot),
                                        )
                                        .and_then(|queue| {
                                            queue
                                                .iter()
                                                .find(|request| request.unit_ids.contains(&unit_id))
                                        })
                                        .and_then(|request| {
                                            let start_slot = dispatch_start_slot_for_tick(
                                                &operation.before.pending_movement_orders,
                                                &operation.before.movement_dispatch,
                                                operation.before.economy.tick,
                                            );
                                            independent_plain_winners_before_request(
                                                &operation.before,
                                                plain_candidates,
                                                start_slot,
                                                request,
                                            )
                                        })
                                        .unwrap_or_default()
                                } else {
                                    Vec::new()
                                };
                            validate_automatic_order_operation(
                                operation,
                                plain_move_identities.get(&unit_id),
                                plain_candidates.get(&unit_id),
                                plain_candidates,
                                legacy_pending_move_to.contains(&unit_id),
                                pending_dispatch_members,
                                tick_start,
                            )?;
                            if legacy_pending_move_to.contains(&unit_id)
                                && is_movement_pool_member_dispatch_operation(operation)
                            {
                                legacy_pending_move_to.remove(&unit_id);
                            }
                            for winner in initial_dispatch_winners {
                                plain_candidates.remove(&winner);
                            }
                            if candidate_promoted
                                && let Some(candidate) = plain_candidates.remove(&unit_id)
                            {
                                if let Some(identity) = candidate.prior.identity {
                                    plain_move_identities.insert(unit_id, identity);
                                } else {
                                    plain_move_identities.remove(&unit_id);
                                }
                            }
                            if plain_blocked_ack || replaced_by_group_move || fresh_rate_limit {
                                plain_move_identities.remove(&unit_id);
                            }
                        }
                    }
                }
                *cursor = operation.after.clone();
                if operation.phase == turts_sim::economy::transaction::AuditPhase::Command
                    && operation.before.economy.tick == *last_tick
                {
                    // A command applied outside FixedPreUpdate belongs to the next tick's
                    // baseline. Commands drained after the clock advances are inside the
                    // tick and leave its pre-command snapshot unchanged.
                    *tick_start = operation.after.clone();
                }
                if completed_order_span && operation.before.economy.tick == *last_tick {
                    *tick_start = operation.after.clone();
                }
                tick_events.extend(operation.events.iter().cloned());
            }
            EconomyLogRecord::Claim {
                tick,
                player_id,
                slot,
            } => {
                if *tick != cursor.economy.tick {
                    return Err(format!(
                        "claim for player {player_id} has a discontinuous tick"
                    ));
                }
                if cursor.claims.contains(&Some(*player_id)) {
                    return Err(format!("player {player_id} claimed more than one slot"));
                }
                let expected_slot = cursor.claims.iter().position(Option::is_none);
                if expected_slot != Some(usize::from(*slot)) {
                    return Err(format!(
                        "player {player_id} claim is not the first open slot"
                    ));
                }
                let Some(claim) = cursor.claims.get_mut(usize::from(*slot)) else {
                    return Err(format!(
                        "player {player_id} claimed out-of-range slot {slot}"
                    ));
                };
                *claim = Some(*player_id);
                let Some(tick_claim) = tick_start.claims.get_mut(usize::from(*slot)) else {
                    return Err(format!(
                        "tick baseline has no slot {slot} for player {player_id}"
                    ));
                };
                *tick_claim = Some(*player_id);
            }
            EconomyLogRecord::Admission {
                ordinal,
                connection: _,
                player_id,
                slot,
                seq: _,
                tick,
                reason: _,
                wire_format,
                raw_envelope,
                before,
                after,
            } => {
                if *ordinal == 0 || wire_format != "postcard" || raw_envelope.is_empty() {
                    return Err(
                        "admission evidence is missing its ordinal or raw wire bytes".into(),
                    );
                }
                if before != after {
                    return Err(format!(
                        "wire-only rejection for player {player_id}, slot {slot}, tick {tick} changed audited state"
                    ));
                }
                validate_clock_continuity(cursor, before, "wire admission")?;
                if before.economy.tick != *tick {
                    return Err(format!(
                        "wire admission tick {tick} differs from its snapshot"
                    ));
                }
                *cursor = after.clone();
            }
            EconomyLogRecord::Tick {
                tick,
                before,
                state,
                events,
            } => {
                crate::paid::validate_published_state(state)?;
                validate_operating_state(state)?;
                reconcile_plain_candidate_dispatches(cursor, state, plain_candidates, true)?;
                if last_tick.checked_add(1) != Some(*tick) {
                    return Err(format!("tick {tick} is out of order or discontinuous"));
                }
                if before != &*tick_start {
                    return Err(format!(
                        "tick {tick} before snapshot differs from prior tick state"
                    ));
                }
                if before.economy.tick.checked_add(1) != Some(*tick) || state.economy.tick != *tick
                {
                    return Err(format!("tick {tick} state clock is inconsistent"));
                }
                tick_events.sort_by_key(|event| event.ordinal);
                if events != &*tick_events {
                    return Err(format!(
                        "tick {tick} published events differ from operation contributions"
                    ));
                }
                if !events
                    .windows(2)
                    .all(|pair| pair[0].ordinal < pair[1].ordinal)
                    || events.iter().any(|event| event.tick != *tick)
                {
                    return Err(format!(
                        "tick {tick} events are misordered or from another tick"
                    ));
                }
                if !state.pending_events.is_empty() || state.next_event_ordinal != Some(0) {
                    return Err(format!(
                        "tick {tick} did not drain and reset pending events"
                    ));
                }
                validate_tick_state(cursor, state, *tick, *movement_pending)?;
                crate::outcome::validate_stalemate_tick(before, state, events)?;
                reconcile_plain_move_identities(state, plain_move_identities);
                plain_candidates.clear();
                *cursor = state.clone();
                *tick_start = state.clone();
                tick_events.clear();
                *last_tick = *tick;
                *movement_pending = true;
            }
        }
        Ok(())
    }
}

/// Actor metadata never replaces the ordinary state-transition evidence. Each
/// attempt and complete result must have one independently validated witness.
///
/// The check is a state machine like the validator that owns it. The submissions and results of
/// the actor records are checked as they arrive. The witnesses (the player commands and the wire
/// refusals) of the last two ticks are kept until the Tick record that follows their tick, and
/// then each submission of those ticks needs exactly one unused matching witness.
struct ActorStream {
    installation: Option<crate::ActorInstallation>,
    installed_bots: BTreeMap<u8, turts_mod_api::ContentId>,
    human_connections: BTreeMap<u64, (u64, u8)>,
    lifecycle: Option<u32>,
    previous_phase: Option<ActorPhase>,
    last_ordinal: u64,
    submissions: BTreeMap<(u32, u64), (ActorLogIdentity, u32, turts_net_protocol::PlayerCommand)>,
    results: BTreeMap<(u32, u64), turts_net_protocol::OrderResult>,
    claims: Vec<Option<u64>>,
    initial_claims: Vec<Option<u64>>,
    bindings: BTreeMap<u8, ActorLogIdentity>,
    latest_actor_tick: u32,
    /// The number of the record in the stream: the order of the witnesses.
    arrival: u64,
    witnesses: BTreeMap<(u32, u8, u32), Vec<(u64, EconomyLogRecord)>>,
    used: BTreeSet<u64>,
    last_command_witness: BTreeMap<u32, u64>,
}

impl ActorStream {
    fn new(initial: &AuditState) -> Self {
        Self {
            installation: None,
            installed_bots: BTreeMap::new(),
            human_connections: BTreeMap::new(),
            lifecycle: None,
            previous_phase: None,
            last_ordinal: 0,
            submissions: BTreeMap::new(),
            results: BTreeMap::new(),
            claims: initial.claims.clone(),
            initial_claims: initial.claims.clone(),
            bindings: BTreeMap::new(),
            latest_actor_tick: initial.economy.tick,
            arrival: 0,
            witnesses: BTreeMap::new(),
            used: BTreeSet::new(),
            last_command_witness: BTreeMap::new(),
        }
    }

    fn push(&mut self, record: &EconomyLogRecord) -> Result<(), String> {
        self.arrival += 1;
        self.record(record)?;
        if self.installation.is_some() {
            let key = match record {
                // A command of a script or of the engine is not an actor submission: it has no
                // witness duty, and it must not take the place of the command of a player with the
                // same slot and sequence (design 14.5, A16).
                EconomyLogRecord::CommandBoundary(command) if !command.origin.is_player() => None,
                EconomyLogRecord::CommandBoundary(command) => Some((
                    command.before.economy.tick,
                    command.input.slot.0,
                    command.input.seq,
                )),
                EconomyLogRecord::Admission {
                    tick, slot, seq, ..
                } => Some((*tick, *slot, *seq)),
                _ => None,
            };
            if let Some(key) = key {
                self.witnesses
                    .entry(key)
                    .or_default()
                    .push((self.arrival, record.clone()));
            }
        }
        if let EconomyLogRecord::Tick { tick, .. } = record {
            self.resolve(tick.saturating_sub(1))?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), String> {
        self.resolve(u32::MAX)
    }

    /// The check of the submission and result records themselves.
    fn record(&mut self, record: &EconomyLogRecord) -> Result<(), String> {
        let Self {
            installation,
            installed_bots,
            human_connections,
            lifecycle,
            previous_phase,
            last_ordinal,
            submissions,
            results,
            claims,
            initial_claims,
            bindings,
            latest_actor_tick,
            ..
        } = self;
        let actor_record = match record {
            EconomyLogRecord::Claim {
                player_id, slot, ..
            } => {
                // The ordinary validator separately checks claim order and ownership.
                if let Some(claim) = claims.get_mut(usize::from(*slot)) {
                    *claim = Some(*player_id);
                }
                return Ok(());
            }
            EconomyLogRecord::Actor(record) => record,
            _ => return Ok(()),
        };
        if let ActorLogRecord::Installation(header) = actor_record {
            if installation.is_some() || lifecycle.is_some() {
                return Err("actor installation is duplicated or follows runtime inputs".into());
            }
            let hash_valid = |value: &str| {
                value.len() == 64
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            };
            if header.engine_api != turts_mod_api::ENGINE_API_VERSION
                || header.protocol != turts_net_protocol::NET_PROTOCOL_VERSION
                || header
                    .locked_package_hash
                    .strip_prefix("sha256:")
                    .is_none_or(|digest| !hash_valid(digest))
                || header.bots.is_empty()
                || header.limits.projection_rows == 0
                || header.limits.lease_steps == 0
                || header.limits.page_rows == 0
                || header.limits.cursor_records == 0
            {
                return Err(
                    "actor installation has unsupported versions, digests or limits".into(),
                );
            }
            for bot in &header.bots {
                if turts_mod_api::ContentId::parse(&bot.profile.to_string()).as_ref()
                    != Ok(&bot.profile)
                    || !hash_valid(&bot.profile_hash)
                    || initial_claims.get(usize::from(bot.slot))
                        != Some(&Some(u64::MAX - u64::from(bot.slot)))
                    || installed_bots
                        .insert(bot.slot, bot.profile.clone())
                        .is_some()
                {
                    return Err(
                        "actor installation has an invalid bot identity or reserved slot claim"
                            .into(),
                    );
                }
            }
            *installation = Some(header.clone());
            return Ok(());
        }
        if installation.is_none() {
            return Err("actor record has no preceding installation".into());
        }
        let tick = match actor_record {
            ActorLogRecord::Installation(_) => unreachable!("installation handled above"),
            ActorLogRecord::Lifecycle { tick, .. }
            | ActorLogRecord::Submission { tick, .. }
            | ActorLogRecord::Result { tick, .. } => *tick,
        };
        if tick < *latest_actor_tick {
            return Err("actor records have decreasing admission ticks".into());
        }
        *latest_actor_tick = tick;
        match actor_record {
            ActorLogRecord::Installation(_) => unreachable!("installation handled above"),
            ActorLogRecord::Lifecycle { tick, phase, .. } => {
                if lifecycle.is_some_and(|old| *tick <= old) {
                    return Err("actor lifecycle tick is duplicated or out of order".into());
                }
                let rank = |phase| match phase {
                    ActorPhase::Waiting => 0,
                    ActorPhase::Running => 1,
                    ActorPhase::Ended => 2,
                };
                if previous_phase.is_some_and(|old| rank(*phase) < rank(old)) {
                    return Err("actor lifecycle phase moved backwards".into());
                }
                *previous_phase = Some(*phase);
                *lifecycle = Some(*tick);
                *last_ordinal = 0;
            }
            ActorLogRecord::Submission {
                tick,
                ordinal,
                actor,
                sequence,
                task,
                envelope,
            } => {
                if *lifecycle != Some(*tick) {
                    return Err(
                        "actor submission has no preceding lifecycle input for its tick".into(),
                    );
                }
                if *ordinal == 0 || *ordinal <= *last_ordinal {
                    return Err(
                        "actor submission admission ordinal is duplicated or out of order".into(),
                    );
                }
                *last_ordinal = *ordinal;
                if envelope.seq != *sequence {
                    return Err("actor submission sequence differs from its envelope".into());
                }
                let slot = actor_slot(actor);
                if usize::from(slot) >= claims.len() {
                    return Err("actor submission has an out-of-range slot".into());
                }
                match actor {
                    ActorLogIdentity::Human {
                        player_id,
                        slot,
                        connection,
                    } => {
                        if *connection == 0
                            || installed_bots.contains_key(slot)
                            || claims[usize::from(*slot)] != Some(*player_id)
                            || task.is_some()
                        {
                            return Err(
                                "human actor differs from its trusted claim or carries a bot task"
                                    .into(),
                            );
                        }
                        if human_connections
                            .insert(*connection, (*player_id, *slot))
                            .is_some_and(|old| old != (*player_id, *slot))
                        {
                            return Err(
                                "a human connection token changed its player or slot".into()
                            );
                        }
                    }
                    ActorLogIdentity::Bot { profile, slot } => {
                        if installed_bots.get(slot) != Some(profile)
                            || claims[usize::from(*slot)] != Some(u64::MAX - u64::from(*slot))
                            || turts_mod_api::ContentId::parse(&profile.to_string()).as_ref()
                                != Ok(profile)
                            || task.as_ref().is_none_or(|task| {
                                task.controller.is_empty()
                                    || task.goal.is_empty()
                                    || task.instance.is_empty()
                            })
                        {
                            return Err("bot actor has an invalid profile or task identity".into());
                        }
                    }
                }
                if bindings
                    .insert(slot, actor.clone())
                    .is_some_and(|old| !same_actor_slot_identity(&old, actor))
                {
                    return Err("a trusted actor slot changed identity within one log".into());
                }
                if submissions
                    .insert(
                        (*tick, *ordinal),
                        (actor.clone(), *sequence, envelope.clone()),
                    )
                    .is_some()
                {
                    return Err("duplicate actor submission association".into());
                }
            }
            ActorLogRecord::Result {
                tick,
                ordinal,
                actor,
                sequence,
                result,
            } => {
                let Some((submitted_actor, submitted_sequence, _)) =
                    submissions.get(&(*tick, *ordinal))
                else {
                    return Err("actor result has no preceding submission".into());
                };
                if submitted_actor != actor
                    || *submitted_sequence != *sequence
                    || result.seq != *sequence
                    || result.tick != *tick
                {
                    return Err("actor result identity differs from its submission".into());
                }
                if results.insert((*tick, *ordinal), result.clone()).is_some() {
                    return Err("duplicate actor result association".into());
                }
            }
        }
        Ok(())
    }

    /// Each submission of a tick up to `through` has one unique ordinary witness, in the order of
    /// the execution of the commands. The witnesses of those ticks are then forgotten.
    fn resolve(&mut self, through: u32) -> Result<(), String> {
        let due: Vec<(u32, u64)> = self
            .submissions
            .range(..=(through, u64::MAX))
            .map(|(key, _)| *key)
            .collect();
        for (tick, ordinal) in due {
            let (actor, sequence, envelope) = self
                .submissions
                .remove(&(tick, ordinal))
                .expect("a due submission exists");
            let Some(result) = self.results.remove(&(tick, ordinal)) else {
                return Err("actor submission has no complete result".into());
            };
            let (actor, envelope, result) = (&actor, &envelope, &result);
            let mut witnesses = Vec::new();
            for (index, record) in self
                .witnesses
                .get(&(tick, actor_slot(actor), sequence))
                .into_iter()
                .flatten()
            {
                let matches = match record {
                    EconomyLogRecord::CommandBoundary(command) => {
                        command.before.economy.tick == tick
                            && command.input.slot.0 == actor_slot(actor)
                            && command.input.seq == sequence
                            && actor_command_matches(envelope, command)
                            && actor_result_matches(result, command)
                    }
                    EconomyLogRecord::Admission {
                        ordinal: admission_ordinal,
                        player_id,
                        slot,
                        seq,
                        tick: admission_tick,
                        reason,
                        raw_envelope,
                        wire_format,
                        connection,
                        ..
                    } => {
                        let identity_matches = match actor {
                            ActorLogIdentity::Human {
                                player_id: expected,
                                connection: expected_connection,
                                ..
                            } => {
                                *connection != 0
                                    && connection == expected_connection
                                    && player_id == expected
                            }
                            ActorLogIdentity::Bot { slot, .. } => {
                                *connection == 0 && *player_id == u64::MAX - u64::from(*slot)
                            }
                        };
                        *admission_ordinal == ordinal
                            && *admission_tick == tick
                            && *slot == actor_slot(actor)
                            && *seq == sequence
                            && identity_matches
                            && wire_format == "postcard"
                            && postcard::from_bytes::<turts_net_protocol::PlayerCommand>(
                                raw_envelope,
                            )
                            .as_ref()
                                == Ok(envelope)
                            && actor_refusal_matches(result, envelope, *reason)
                    }
                    _ => false,
                };
                if matches {
                    witnesses.push((
                        *index,
                        matches!(record, EconomyLogRecord::CommandBoundary(_)),
                    ));
                }
            }
            if witnesses.len() != 1 || !self.used.insert(witnesses[0].0) {
                return Err(format!(
                    "actor admission {tick}/{ordinal} does not have one unique ordinary witness"
                ));
            }
            if witnesses[0].1
                && self
                    .last_command_witness
                    .insert(tick, witnesses[0].0)
                    .is_some_and(|old| old >= witnesses[0].0)
            {
                return Err(
                    "actor admission order differs from ordinary command execution order".into(),
                );
            }
        }
        self.witnesses.retain(|key, _| key.0 > through);
        Ok(())
    }
}

fn same_actor_slot_identity(a: &ActorLogIdentity, b: &ActorLogIdentity) -> bool {
    match (a, b) {
        (
            ActorLogIdentity::Human {
                player_id: a,
                slot: sa,
                ..
            },
            ActorLogIdentity::Human {
                player_id: b,
                slot: sb,
                ..
            },
        ) => a == b && sa == sb,
        (ActorLogIdentity::Bot { .. }, ActorLogIdentity::Bot { .. }) => a == b,
        _ => false,
    }
}
fn actor_slot(actor: &ActorLogIdentity) -> u8 {
    match actor {
        ActorLogIdentity::Human { slot, .. } | ActorLogIdentity::Bot { slot, .. } => *slot,
    }
}
fn actor_refusal_matches(
    result: &turts_net_protocol::OrderResult,
    envelope: &turts_net_protocol::PlayerCommand,
    reason: turts_net_protocol::CommandRejectReason,
) -> bool {
    result.accepted.is_empty()
        && result.job_id.is_none()
        && result.envelope == envelope.order.units.is_empty().then_some(reason)
        && result.refused
            == envelope
                .order
                .units
                .iter()
                .map(|unit| turts_net_protocol::UnitRefusal {
                    unit: *unit,
                    reason,
                })
                .collect::<Vec<_>>()
}
fn actor_command_matches(
    envelope: &turts_net_protocol::PlayerCommand,
    command: &CommandAudit,
) -> bool {
    use turts_net_protocol::OrderTarget as W;
    use turts_sim::orders::OrderTargetSim as S;
    let turts_sim::CommandKind::Order(order) = &command.input.kind else {
        return false;
    };
    let target_matches = match (&envelope.order.target, &order.target) {
        (W::None, S::None) => true,
        (W::Point(a), S::Point(b)) => {
            a.x.to_bits() == b.x.to_bits() && a.y.to_bits() == b.y.to_bits()
        }
        (W::Unit(a), S::Unit(b)) => a.0 == *b,
        (W::Node(a), S::Node(b)) => a.0 == b.0,
        (W::Job(a), S::Job(b)) => a.0 == b.0,
        (W::Content(a), S::Content(b)) => turts_mod_api::ContentId::parse(a).as_ref() == Ok(b),
        (
            W::ContentAtPoint {
                content: a,
                point: ap,
                facing: af,
            },
            S::ContentAtPoint {
                content: b,
                point: bp,
                facing: bf,
            },
        ) => {
            af == bf
                && turts_mod_api::ContentId::parse(a).as_ref() == Ok(b)
                && ap.x.to_bits() == bp.x.to_bits()
                && ap.y.to_bits() == bp.y.to_bits()
        }
        (W::Content(a) | W::ContentAtPoint { content: a, .. }, S::Invalid) => {
            turts_mod_api::ContentId::parse(a).is_err()
        }
        _ => false,
    };
    let queue_matches = matches!(
        (envelope.order.queue, order.queue),
        (
            turts_net_protocol::QueueMode::Replace,
            turts_sim::orders::QueueMode::Replace
        ) | (
            turts_net_protocol::QueueMode::Append,
            turts_sim::orders::QueueMode::Append
        )
    );
    turts_mod_api::ContentId::parse(&envelope.order.order).as_ref() == Ok(&order.order)
        && envelope
            .order
            .units
            .iter()
            .map(|unit| unit.0)
            .eq(order.units.iter().copied())
        && envelope.order.group == order.group
        && queue_matches
        && target_matches
}
fn actor_result_matches(result: &turts_net_protocol::OrderResult, command: &CommandAudit) -> bool {
    let mut expected = turts_net_protocol::OrderResult {
        seq: command.input.seq,
        tick: command.before.economy.tick,
        accepted: Vec::new(),
        refused: Vec::new(),
        envelope: None,
        job_id: None,
    };
    let turts_sim::CommandKind::Order(order) = &command.input.kind else {
        return false;
    };
    if !command.result.units.accepted.is_empty() || !command.result.units.refused.is_empty() {
        expected.accepted = command
            .result
            .units
            .accepted
            .iter()
            .copied()
            .map(turts_net_protocol::UnitId)
            .collect();
        expected.refused = command
            .result
            .units
            .refused
            .iter()
            .map(|(unit, reason)| turts_net_protocol::UnitRefusal {
                unit: turts_net_protocol::UnitId(*unit),
                reason: actor_wire_reason(*reason),
            })
            .collect();
        expected.job_id = command
            .result
            .outcome
            .as_ref()
            .ok()
            .and_then(|applied| applied.job_id)
            .map(|id| turts_net_protocol::JobId(id.0));
        if expected.accepted.is_empty() && order.units.is_empty() {
            expected.envelope = expected.refused.first().map(|row| row.reason);
        }
    } else {
        match command.result.outcome {
            Ok(applied) => {
                expected.accepted = order
                    .units
                    .iter()
                    .copied()
                    .map(turts_net_protocol::UnitId)
                    .collect();
                expected.job_id = applied.job_id.map(|id| turts_net_protocol::JobId(id.0));
            }
            Err(reason) => {
                let reason = actor_wire_reason(reason);
                expected.refused = order
                    .units
                    .iter()
                    .map(|unit| turts_net_protocol::UnitRefusal {
                        unit: turts_net_protocol::UnitId(*unit),
                        reason,
                    })
                    .collect();
                expected.envelope = order.units.is_empty().then_some(reason);
            }
        }
    }
    result == &expected
}

fn actor_wire_reason(reason: turts_sim::RejectReason) -> turts_net_protocol::CommandRejectReason {
    use turts_net_protocol::CommandRejectReason;
    use turts_sim::RejectReason as R;
    match reason {
        R::MatchOver => CommandRejectReason::MatchOver,
        R::UtilityNotObserved => CommandRejectReason::UtilityNotObserved,
        R::UtilityLimitReached => CommandRejectReason::UtilityLimitReached,
        R::SlotDefeated => CommandRejectReason::SlotDefeated,
        R::SiteOutsideMap => CommandRejectReason::SiteOutsideMap,
        R::SiteOutOfArea => CommandRejectReason::SiteOutOfArea,
        R::SiteBlocked => CommandRejectReason::SiteBlocked,
        R::SiteNearBuilding => CommandRejectReason::SiteNearBuilding,
        R::SiteNearResource => CommandRejectReason::SiteNearResource,
        R::ConstructionQueueFull => CommandRejectReason::ConstructionQueueFull,
        R::EmptyCommand => CommandRejectReason::EmptyCommand,
        R::TooManyUnits => CommandRejectReason::TooManyUnits,
        R::DuplicateUnit => CommandRejectReason::DuplicateUnit,
        R::UnknownUnit => CommandRejectReason::UnknownUnit,
        R::NotOwner => CommandRejectReason::NotOwner,
        R::NotMobile => CommandRejectReason::NotMobile,
        R::TargetNotFinite => CommandRejectReason::TargetNotFinite,
        R::TargetOutsideMap => CommandRejectReason::TargetOutsideMap,
        R::MissingCapability => CommandRejectReason::MissingCapability,
        R::UnknownNode => CommandRejectReason::UnknownNode,
        R::IncompatibleItem => CommandRejectReason::IncompatibleItem,
        R::NodeDepleted => CommandRejectReason::NodeDepleted,
        R::UnknownRecipe => CommandRejectReason::UnknownRecipe,
        R::RecipeNotEnabled => CommandRejectReason::RecipeNotEnabled,
        R::QueueFull => CommandRejectReason::QueueFull,
        R::RateLimited => CommandRejectReason::RateLimited,
        R::InsufficientBalance | R::UnknownBalance => CommandRejectReason::InsufficientBalance,
        R::InsufficientItems | R::UnknownInventory | R::InvalidAmount => {
            CommandRejectReason::InsufficientItems
        }
        R::UnknownJob => CommandRejectReason::UnknownJob,
        R::RefundDestinationFull => CommandRejectReason::RefundDestinationFull,
        R::RefundDestinationOverflow => CommandRejectReason::RefundDestinationOverflow,
        R::ArithmeticOverflow => CommandRejectReason::ArithmeticOverflow,
        R::IdExhausted => CommandRejectReason::IdExhausted,
        R::BadSequence => CommandRejectReason::BadSequence,
        R::NotRemovable => CommandRejectReason::NotRemovable,
        R::NotToggleable => CommandRejectReason::NotToggleable,
        R::PrerequisitesMissing => CommandRejectReason::PrerequisitesMissing,
        R::AlreadyResearched => CommandRejectReason::AlreadyResearched,
        R::ResearchInProgress => CommandRejectReason::ResearchInProgress,
        R::IntegrityViolation => CommandRejectReason::Internal,
        R::NotApplicable => CommandRejectReason::NotApplicable,
        R::TargetInvalid => CommandRejectReason::TargetInvalid,
        R::TargetGone => CommandRejectReason::TargetGone,
        R::OutOfRange => CommandRejectReason::OutOfRange,
        R::NotQueueable => CommandRejectReason::NotQueueable,
        R::Blocked => CommandRejectReason::Blocked,
    }
}

fn validate_order_result(command: &CommandAudit) -> Result<(), String> {
    let turts_sim::CommandKind::Order(order) = &command.input.kind else {
        return Ok(());
    };
    if order.behaviour == turts_mod_api::Behaviour::Surrender {
        return crate::outcome::validate_surrender_result(command);
    }
    if let Some(result) = crate::outcome::command_level_refusal(command) {
        return result;
    }
    if order.units.is_empty() {
        return if command.result.units.accepted.is_empty()
            && command.result.units.refused.is_empty()
            && command.result.outcome == Err(turts_sim::RejectReason::EmptyCommand)
        {
            Ok(())
        } else {
            Err("empty order envelope has nonempty results or wrong outcome".into())
        };
    }
    if order.units.len() > turts_net_protocol::MAX_ORDER_UNITS {
        return if command.result.units.accepted.is_empty()
            && command.result.units.refused.is_empty()
            && command.result.outcome == Err(turts_sim::RejectReason::TooManyUnits)
        {
            Ok(())
        } else {
            Err("oversized order envelope has nonempty results or wrong outcome".into())
        };
    }
    let requested = order.units.iter().copied().collect::<BTreeSet<_>>();
    if requested.len() != order.units.len() {
        return if command.result.units.accepted.is_empty()
            && command.result.units.refused.is_empty()
            && command.result.outcome == Err(turts_sim::RejectReason::DuplicateUnit)
        {
            Ok(())
        } else {
            Err("duplicate order envelope has nonempty results or wrong outcome".into())
        };
    }
    let accepted = &command.result.units.accepted;
    let refused = &command.result.units.refused;
    let mut outcomes = BTreeMap::new();
    if !accepted.windows(2).all(|pair| pair[0] < pair[1]) {
        return Err("accepted order subjects are not in unit-id order".into());
    }
    for unit in accepted {
        if outcomes.insert(*unit, None).is_some() {
            return Err(format!("order result duplicates unit {unit}"));
        }
    }
    if !refused.windows(2).all(|pair| pair[0].0 < pair[1].0) {
        return Err("refused order subjects are not in unit-id order".into());
    }
    for (unit, reason) in refused {
        if outcomes.insert(*unit, Some(*reason)).is_some() {
            return Err(format!("order result duplicates unit {unit}"));
        }
    }
    if outcomes.keys().copied().collect::<BTreeSet<_>>() != requested {
        return Err("order results do not partition the unique requested subjects".into());
    }
    let expected_outcome = if accepted.is_empty() {
        Err(refused
            .first()
            .map_or(turts_sim::RejectReason::NotApplicable, |(_, reason)| {
                *reason
            }))
    } else {
        Ok(turts_sim::Applied {
            job_id: command
                .result
                .outcome
                .as_ref()
                .ok()
                .and_then(|applied| applied.job_id),
        })
    };
    if command.result.outcome != expected_outcome {
        return Err("order aggregate outcome disagrees with the per-unit result model".into());
    }
    Ok(())
}

fn update_plain_move_identities(
    command: &CommandAudit,
    identities: &mut BTreeMap<u32, turts_sim::Order>,
) {
    match &command.input.kind {
        turts_sim::CommandKind::Gather { unit_id, .. } => {
            if command.result.outcome.is_ok() {
                identities.remove(unit_id);
            }
        }
        turts_sim::CommandKind::MoveTo { unit_ids, .. } => {
            if unit_ids.len() == 1 && command.result.outcome.is_ok() {
                // A successful legacy singleton replaces the current execution
                // immediately, so its previous authored identity is no longer
                // eligible to explain a later Blocked result.
                identities.remove(&unit_ids[0]);
            }
            // A multi-unit legacy MoveTo can wait for an atomic spread turn.
            // Its prior execution continues during that wait, so retain those
            // identities until the actual per-unit activation operation.
        }
        turts_sim::CommandKind::Remove { unit_id } => {
            if command.result.outcome.is_ok() {
                identities.remove(unit_id);
            }
        }
        turts_sim::CommandKind::Order(order) => {
            for unit_id in &command.result.units.accepted {
                if order.queue == turts_sim::QueueMode::Append {
                    continue;
                }
                let deferred_move = (order.behaviour == turts_mod_api::Behaviour::Move
                    || (order.behaviour == turts_mod_api::Behaviour::Attack
                        && matches!(order.target, turts_sim::OrderTargetSim::Point(_))))
                    && (((order.group != 0 || order.units.len() > 1)
                        && matches!(
                            &order.target,
                            turts_sim::OrderTargetSim::Point(_)
                                | turts_sim::OrderTargetSim::Unit(_)
                        ))
                        || matches!(&order.target, turts_sim::OrderTargetSim::Unit(_)));
                if deferred_move {
                    continue;
                }
                if order.behaviour == turts_mod_api::Behaviour::Move
                    && order.group == 0
                    && order.units.len() == 1
                    && matches!(&order.target, turts_sim::OrderTargetSim::Point(_))
                {
                    identities.insert(
                        *unit_id,
                        turts_sim::Order {
                            order: order.order.clone(),
                            behaviour: order.behaviour,
                            target: order.target.clone(),
                            group: order.group,
                        },
                    );
                } else {
                    identities.remove(unit_id);
                }
            }
        }
        _ => {}
    }
}

fn accepted_replacement_units(command: &CommandAudit) -> Vec<u32> {
    match &command.input.kind {
        turts_sim::CommandKind::MoveTo { unit_ids, .. }
            if unit_ids.len() == 1 && command.result.outcome.is_ok() =>
        {
            unit_ids.clone()
        }
        turts_sim::CommandKind::MoveTo { .. } => command.result.units.accepted.clone(),
        turts_sim::CommandKind::Gather { unit_id, .. }
        | turts_sim::CommandKind::Remove { unit_id }
            if command.result.outcome.is_ok() =>
        {
            vec![*unit_id]
        }
        turts_sim::CommandKind::Order(order) if order.queue == turts_sim::QueueMode::Replace => {
            command.result.units.accepted.clone()
        }
        _ => Vec::new(),
    }
}

fn is_deferred_move_replace(kind: &turts_sim::CommandKind) -> bool {
    let turts_sim::CommandKind::Order(order) = kind else {
        return false;
    };
    (order.behaviour == turts_mod_api::Behaviour::Move
        || (order.behaviour == turts_mod_api::Behaviour::Attack
            && matches!(order.target, turts_sim::OrderTargetSim::Point(_))))
        && order.queue == turts_sim::QueueMode::Replace
        && (((order.group != 0 || order.units.len() > 1)
            && matches!(
                order.target,
                turts_sim::OrderTargetSim::Point(_) | turts_sim::OrderTargetSim::Unit(_)
            ))
            || matches!(order.target, turts_sim::OrderTargetSim::Unit(_)))
}

fn plain_candidate_from_command(
    command: &CommandAudit,
    identities: &BTreeMap<u32, turts_sim::Order>,
    arrival_ordinal: &mut u64,
) -> Option<(u32, PlainCandidateReplay)> {
    let turts_sim::CommandKind::Order(input) = &command.input.kind else {
        return None;
    };
    if input.behaviour != turts_mod_api::Behaviour::Move
        || input.queue != turts_sim::QueueMode::Replace
        || input.group != 0
        || input.units.len() != 1
        || !matches!(&input.target, turts_sim::OrderTargetSim::Point(_))
    {
        return None;
    }
    let unit_id = input.units[0];
    if command.result.units.accepted != [unit_id] {
        return None;
    }
    let actor = command
        .before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)?;
    let turts_sim::OrderTargetSim::Point(authored_point) = &input.target else {
        return None;
    };
    let point = clamped_audit_point(
        &command.before,
        *authored_point,
        audit_unit_radius(&command.before, unit_id),
    );
    *arrival_ordinal = arrival_ordinal.saturating_add(1);
    let prior = PlainCandidatePriorReplay {
        orders: unit_orders_for(&command.before, unit_id),
        move_target: actor.move_target,
        movement_progress: command
            .before
            .movement_progress
            .iter()
            .find(|row| row.unit_id == unit_id)
            .cloned(),
        plain_progress: command
            .before
            .plain_movement_progress
            .iter()
            .find(|row| row.unit_id == unit_id)
            .cloned(),
        physical_escape: command
            .before
            .physical_escapes
            .iter()
            .find(|row| row.unit_id == unit_id)
            .cloned(),
        raw_gather: command
            .before
            .raw_orders
            .iter()
            .find(|row| row.unit == unit_id)
            .cloned(),
        public_gather: command
            .before
            .economy
            .orders
            .iter()
            .find(|row| row.unit == unit_id)
            .cloned(),
        identity: identities.get(&unit_id).cloned(),
    };
    Some((
        unit_id,
        PlainCandidateReplay {
            order: turts_sim::Order {
                order: input.order.clone(),
                behaviour: input.behaviour,
                target: input.target.clone(),
                group: input.group,
            },
            accepted_tick: command.before.economy.tick,
            seq: command.input.seq,
            arrival_ordinal: *arrival_ordinal,
            preceding_pool_id: command.before.pending_movement_orders.next_pool_id,
            point: bevy::math::Vec2::new(point.x, point.y),
            prior,
        },
    ))
}

fn reconcile_plain_move_identities(
    state: &AuditState,
    identities: &mut BTreeMap<u32, turts_sim::Order>,
) {
    identities.retain(|unit_id, _| {
        let Some(unit) = state.raw_units.iter().find(|unit| unit.unit_id == *unit_id) else {
            return false;
        };
        let has_plain_progress = state
            .plain_movement_progress
            .iter()
            .any(|progress| progress.unit_id == *unit_id);
        let has_group_progress = state
            .movement_progress
            .iter()
            .any(|progress| progress.unit_id == *unit_id);
        let has_pending_move = state
            .pending_movement_orders
            .pending_member_counts
            .contains_key(unit_id);
        if has_group_progress {
            return false;
        }
        unit.move_target.is_some() || has_plain_progress || has_pending_move
    });
}

// Independent execution priority from captured source facts. Result DTOs remain ID-sorted.
fn financial_order_anchor(
    order: &turts_sim::OrderCommand,
    unit_id: u32,
    state: &AuditState,
    slot: u8,
) -> Option<turts_mod_api::WorldPos> {
    use turts_mod_api::{Behaviour, TargetKind};
    let target_valid = matches!(
        (&order.behaviour, &order.target_kind, &order.target),
        (
            Behaviour::Produce,
            TargetKind::Content,
            turts_sim::OrderTargetSim::Content(_)
        )
    ) || matches!((&order.behaviour, &order.target_kind, &order.target),
            (Behaviour::Construct, TargetKind::ContentAtPoint, turts_sim::OrderTargetSim::ContentAtPoint {point, ..}) if point.is_finite());
    if !target_valid {
        return None;
    }
    let unit = state
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)?;
    if unit.owner_slot != slot
        || state.economy.construction.sites.contains_key(&unit_id)
        || !unit.pos.x.is_finite()
        || !unit.pos.y.is_finite()
    {
        return None;
    }
    let content = &state
        .unit_types
        .iter()
        .find(|kind| kind.type_id == unit.unit_type)?
        .content_id;
    let catalog = state.catalog.as_ref()?;
    let definition = catalog
        .order_definitions
        .iter()
        .find(|entry| entry.id == order.order)?;
    if !definition.units.is_empty() && !definition.units.contains(content) {
        return None;
    }
    let capable = match order.behaviour {
        Behaviour::Produce => definition
            .unit_capabilities
            .iter()
            .any(|entry| entry.unit == *content && (entry.producer || entry.research)),
        Behaviour::Construct => crate::paid::has_constructor(state, unit_id),
        _ => false,
    };
    capable.then_some(unit.pos)
}
fn order_subject_schedule(
    order: &turts_sim::OrderCommand,
    state: &AuditState,
    slot: u8,
) -> Vec<u32> {
    let mut requested = order.units.clone();
    requested.sort_unstable();
    if matches!(
        order.behaviour,
        turts_mod_api::Behaviour::Produce | turts_mod_api::Behaviour::Construct
    ) {
        let anchors = requested
            .iter()
            .filter_map(|unit| {
                financial_order_anchor(order, *unit, state, slot).map(|anchor| (*unit, anchor))
            })
            .collect::<BTreeMap<_, _>>();
        let coordinate = |value: f32| if value == 0.0 { 0.0 } else { value };
        requested.sort_by(
            |left, right| match (anchors.get(left), anchors.get(right)) {
                (Some(left), Some(right)) => coordinate(left.x)
                    .total_cmp(&coordinate(right.x))
                    .then_with(|| coordinate(left.y).total_cmp(&coordinate(right.y))),
                (None, None) => left.cmp(right),
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
            },
        );
    }
    requested
}

fn expected_order_refusal(
    order: &turts_sim::OrderCommand,
    unit_id: u32,
    before: &AuditState,
    sender_slot: u8,
) -> Result<Option<turts_sim::RejectReason>, String> {
    use turts_sim::RejectReason as R;
    let Some(unit) = before.raw_units.iter().find(|unit| unit.unit_id == unit_id) else {
        return Ok(Some(R::UnknownUnit));
    };
    if unit.owner_slot != sender_slot {
        return Ok(Some(R::NotOwner));
    }
    // A site takes a rally and no other order (the same rule as `turts_sim::orders::apply`).
    if order.behaviour != turts_mod_api::Behaviour::SetRally
        && before.economy.construction.sites.contains_key(&unit_id)
    {
        return Ok(Some(R::NotApplicable));
    }
    let content_id = before
        .unit_types
        .iter()
        .find(|ty| ty.type_id == unit.unit_type)
        .map(|ty| ty.content_id.as_str());
    let catalog = before
        .catalog
        .as_ref()
        .ok_or_else(|| format!("order {} has no immutable catalog", order.order))?;
    let catalog_order = catalog
        .order_definitions
        .iter()
        .find(|definition| definition.id == order.order)
        .ok_or_else(|| format!("order {} is absent from the immutable catalog", order.order))?;
    let capability = content_id.and_then(|content| {
        catalog_order
            .unit_capabilities
            .iter()
            .find(|entry| entry.unit == content)
    });
    let has_capability = match order.behaviour {
        turts_mod_api::Behaviour::Move => capability.is_some_and(|entry| entry.movement),
        turts_mod_api::Behaviour::Stop | turts_mod_api::Behaviour::Hold => {
            capability.is_some_and(|entry| entry.movement || entry.weapon)
                || crate::paid::has_repairer(before, unit_id)
                || crate::paid::has_constructor(before, unit_id)
                || crate::terrain::has_capability(before, unit_id, false)
                || crate::terrain::has_capability(before, unit_id, true)
        }
        turts_mod_api::Behaviour::Attack => match &order.target {
            turts_sim::OrderTargetSim::Unit(_) => capability.is_some_and(|entry| entry.weapon),
            turts_sim::OrderTargetSim::Point(_) => capability.is_some_and(|entry| entry.movement),
            _ => false,
        },
        turts_mod_api::Behaviour::Gather => capability.is_some_and(|entry| entry.gatherer),
        turts_mod_api::Behaviour::Produce => {
            capability.is_some_and(|entry| entry.producer || entry.research)
        }
        turts_mod_api::Behaviour::CancelProduction => {
            capability.is_some_and(|entry| entry.producer || entry.research)
                || content_id.is_some_and(|content| {
                    catalog
                        .units
                        .iter()
                        .any(|unit| unit.id.is_text(content) && unit.machine_recipe.is_some())
                })
        }
        turts_mod_api::Behaviour::Remove => capability.is_some_and(|entry| entry.removable),
        turts_mod_api::Behaviour::SetEnabled(_) => capability.is_some_and(|entry| entry.toggleable),
        turts_mod_api::Behaviour::SetRally => capability.is_some_and(|entry| entry.producer),
        turts_mod_api::Behaviour::Construct => crate::paid::has_constructor(before, unit_id),
        turts_mod_api::Behaviour::TerrainWork => {
            crate::terrain::has_capability(before, unit_id, false)
        }
        turts_mod_api::Behaviour::UnloadCargo => {
            crate::terrain::has_capability(before, unit_id, true)
        }
        turts_mod_api::Behaviour::Repair => crate::paid::has_repairer(before, unit_id),
        turts_mod_api::Behaviour::CancelConstruction
        | turts_mod_api::Behaviour::Surrender
        | turts_mod_api::Behaviour::UtilityRoute => false,
    };
    if !has_capability {
        return Ok(Some(match order.behaviour {
            turts_mod_api::Behaviour::Gather
            | turts_mod_api::Behaviour::Produce
            | turts_mod_api::Behaviour::CancelProduction
            | turts_mod_api::Behaviour::Repair
            | turts_mod_api::Behaviour::Construct => R::MissingCapability,
            turts_mod_api::Behaviour::Remove => R::NotRemovable,
            turts_mod_api::Behaviour::SetEnabled(_) => R::NotToggleable,
            _ => R::NotApplicable,
        }));
    }
    if !catalog_order.units.is_empty()
        && !content_id.is_some_and(|id| catalog_order.units.iter().any(|allowed| allowed == id))
    {
        return Ok(Some(R::NotApplicable));
    }
    let target_matches = match (&order.target_kind, &order.target) {
        (turts_mod_api::TargetKind::Point, turts_sim::OrderTargetSim::Point(_))
        | (turts_mod_api::TargetKind::Unit, turts_sim::OrderTargetSim::Unit(_))
        | (turts_mod_api::TargetKind::PointOrUnit, turts_sim::OrderTargetSim::Point(_))
        | (turts_mod_api::TargetKind::PointOrUnit, turts_sim::OrderTargetSim::Unit(_))
        | (turts_mod_api::TargetKind::Node, turts_sim::OrderTargetSim::Node(_))
        | (turts_mod_api::TargetKind::Job, turts_sim::OrderTargetSim::Job(_))
        | (turts_mod_api::TargetKind::Content, turts_sim::OrderTargetSim::Content(_))
        | (turts_mod_api::TargetKind::None, turts_sim::OrderTargetSim::None)
        | (
            turts_mod_api::TargetKind::TerrainDesignation,
            turts_sim::OrderTargetSim::TerrainWork { .. },
        )
        | (
            turts_mod_api::TargetKind::ContentAtPoint,
            turts_sim::OrderTargetSim::ContentAtPoint { .. },
        ) => true,
        (turts_mod_api::TargetKind::Content, turts_sim::OrderTargetSim::Invalid)
            if order.behaviour == turts_mod_api::Behaviour::Produce =>
        {
            true
        }
        _ => false,
    };
    if !target_matches {
        return Ok(Some(R::TargetInvalid));
    }
    if matches!(
        order.behaviour,
        turts_mod_api::Behaviour::Produce | turts_mod_api::Behaviour::Construct
    ) {
        if let Some(anchor) = financial_order_anchor(order, unit_id, before, sender_slot) {
            if order
                .units
                .iter()
                .filter(|candidate| {
                    financial_order_anchor(order, **candidate, before, sender_slot) == Some(anchor)
                })
                .count()
                > 1
            {
                return Ok(Some(R::Blocked));
            }
        } else if !unit.pos.x.is_finite() || !unit.pos.y.is_finite() {
            return Ok(Some(R::IntegrityViolation));
        }
    }
    match (&order.behaviour, &order.target) {
        (turts_mod_api::Behaviour::TerrainWork, _) => {
            return crate::terrain::target_refusal(before, unit_id, &order.target, false);
        }
        (turts_mod_api::Behaviour::UnloadCargo, _) => {
            return crate::terrain::target_refusal(before, unit_id, &order.target, true);
        }
        (
            turts_mod_api::Behaviour::Construct,
            turts_sim::OrderTargetSim::ContentAtPoint {
                content,
                point,
                facing,
            },
        ) => {
            return expected_construct_refusal(
                before,
                unit_id,
                sender_slot,
                content,
                *point,
                *facing,
            );
        }
        (turts_mod_api::Behaviour::SetRally, turts_sim::OrderTargetSim::Point(point)) => {
            if !point.is_finite() {
                return Ok(Some(R::TargetNotFinite));
            }
            if let Some(bounds) = &before.bounds
                && (point.x < 0.0 || point.y < 0.0 || point.x > bounds.x || point.y > bounds.y)
            {
                return Ok(Some(R::TargetInvalid));
            }
        }
        (turts_mod_api::Behaviour::SetRally, turts_sim::OrderTargetSim::Node(node))
            if !before.nodes.iter().any(|entry| entry.id == *node) =>
        {
            return Ok(Some(R::UnknownNode));
        }
        (turts_mod_api::Behaviour::Move, turts_sim::OrderTargetSim::Point(point))
            if !point.is_finite() =>
        {
            return Ok(Some(R::TargetNotFinite));
        }
        (turts_mod_api::Behaviour::Move, turts_sim::OrderTargetSim::Unit(target))
        | (turts_mod_api::Behaviour::Attack, turts_sim::OrderTargetSim::Unit(target))
            if !before.raw_units.iter().any(|unit| unit.unit_id == *target) =>
        {
            return Ok(Some(R::TargetGone));
        }
        (turts_mod_api::Behaviour::Repair, turts_sim::OrderTargetSim::Unit(target)) => {
            return Ok(crate::repair_rules::refusal(before, unit_id, *target));
        }
        (turts_mod_api::Behaviour::Gather, turts_sim::OrderTargetSim::Node(node))
            if !before.nodes.iter().any(|entry| entry.id == *node) =>
        {
            return Ok(Some(R::UnknownNode));
        }
        (turts_mod_api::Behaviour::Gather, turts_sim::OrderTargetSim::Node(node)) => {
            let node_state = before
                .nodes
                .iter()
                .find(|entry| entry.id == *node)
                .expect("the preceding guard found the node");
            if node_state.remaining == 0 {
                return Ok(Some(R::NodeDepleted));
            }
            if order.queue == turts_sim::QueueMode::Replace {
                let Some(catalog) = &before.catalog else {
                    return Ok(Some(R::UnknownNode));
                };
                let Some(node_definition) = catalog
                    .nodes
                    .iter()
                    .find(|definition| definition.id == node_state.content_id)
                else {
                    return Ok(Some(R::UnknownNode));
                };
                let Some(gatherer) = content_id
                    .and_then(|content| {
                        catalog
                            .units
                            .iter()
                            .find(|definition| definition.id.is_text(content))
                    })
                    .and_then(|definition| definition.gatherer.as_ref())
                else {
                    return Ok(Some(R::MissingCapability));
                };
                if !gatherer.items.contains(&node_definition.item) {
                    return Ok(Some(R::IncompatibleItem));
                }
            }
        }
        (turts_mod_api::Behaviour::Produce, turts_sim::OrderTargetSim::Invalid) => {
            return Ok(Some(R::UnknownRecipe));
        }
        (turts_mod_api::Behaviour::Produce, turts_sim::OrderTargetSim::Content(recipe)) => {
            let Some(catalog) = &before.catalog else {
                return Ok(Some(R::UnknownRecipe));
            };
            let unit_definition = content_id
                .and_then(|content| catalog.units.iter().find(|unit| unit.id.is_text(content)));
            let Some(unit_definition) = unit_definition else {
                return Ok(Some(R::MissingCapability));
            };
            if let Some((technologies, capacity)) = &unit_definition.research {
                if !technologies.contains(recipe) {
                    return Ok(Some(R::RecipeNotEnabled));
                }
                let Some(technology) = catalog
                    .technologies
                    .iter()
                    .find(|entry| entry.id == *recipe)
                else {
                    return Ok(Some(R::UnknownRecipe));
                };
                if technology.prerequisites.iter().any(|prerequisite| {
                    !before
                        .research
                        .iter()
                        .any(|entry| entry.slot == sender_slot && entry.technology == *prerequisite)
                }) {
                    return Ok(Some(R::PrerequisitesMissing));
                }
                if before
                    .research
                    .iter()
                    .any(|entry| entry.slot == sender_slot && entry.technology == *recipe)
                {
                    return Ok(Some(R::AlreadyResearched));
                }
                let stations = before
                    .raw_units
                    .iter()
                    .filter(|raw| raw.owner_slot == sender_slot)
                    .filter(|raw| {
                        before.unit_types.iter().any(|ty| {
                            ty.type_id == raw.unit_type
                                && catalog.units.iter().any(|unit| {
                                    unit.id.is_text(&ty.content_id)
                                        && unit
                                            .research
                                            .as_ref()
                                            .is_some_and(|(enabled, _)| enabled.contains(recipe))
                                })
                        })
                    })
                    .map(|raw| raw.unit_id)
                    .collect::<BTreeSet<_>>();
                if before.raw_queues.iter().any(|queue| {
                    stations.contains(&queue.producer)
                        && queue.jobs.iter().any(|job| job.recipe == *recipe)
                }) {
                    return Ok(Some(R::ResearchInProgress));
                }
                let queue_len = before
                    .raw_queues
                    .iter()
                    .find(|queue| queue.producer == unit_id)
                    .map_or(0, |queue| queue.jobs.len());
                if queue_len >= usize::from(*capacity) {
                    return Ok(Some(R::QueueFull));
                }
                if before.allocators.next_values().2.checked_add(1).is_none() {
                    return Ok(Some(R::IdExhausted));
                }
                if let Some(reason) =
                    expected_job_cost_refusal(before, unit_id, sender_slot, &technology.costs)
                {
                    return Ok(Some(reason));
                }
                return Ok(expected_event_ordinal_refusal(before));
            }
            let Some((recipes, capacity, _)) = unit_definition.producer.as_ref() else {
                return Ok(Some(R::MissingCapability));
            };
            let Some(recipe_definition) = catalog.recipes.iter().find(|entry| entry.id == *recipe)
            else {
                return Ok(Some(R::UnknownRecipe));
            };
            if !recipes.contains(recipe) {
                return Ok(Some(R::RecipeNotEnabled));
            }
            if requirement_missing(before, sender_slot, &recipe_definition.requires) {
                return Ok(Some(R::PrerequisitesMissing));
            }
            let queue_len = before
                .raw_queues
                .iter()
                .find(|queue| queue.producer == unit_id)
                .map_or(0, |queue| queue.jobs.len());
            if queue_len >= usize::from(*capacity) {
                return Ok(Some(R::QueueFull));
            }
            if before.allocators.next_values().2.checked_add(1).is_none() {
                return Ok(Some(R::IdExhausted));
            }
            if let Some(reason) = expected_job_cost_refusal(
                before,
                unit_id,
                sender_slot,
                &crate::stats::job_costs(before, unit_id, recipe_definition),
            ) {
                return Ok(Some(reason));
            }
            return Ok(expected_event_ordinal_refusal(before));
        }
        (turts_mod_api::Behaviour::CancelProduction, turts_sim::OrderTargetSim::Job(job))
            if !before.raw_queues.iter().any(|queue| {
                queue.producer == unit_id && queue.jobs.iter().any(|entry| entry.id == job.0)
            }) =>
        {
            return Ok(Some(R::UnknownJob));
        }
        (turts_mod_api::Behaviour::CancelProduction, turts_sim::OrderTargetSim::Job(job)) => {
            return expected_cancel_refusal(before, unit_id, *job);
        }
        (turts_mod_api::Behaviour::Remove, turts_sim::OrderTargetSim::None) => {
            if before
                .raw_queues
                .iter()
                .find(|queue| queue.producer == unit_id)
                .is_some_and(|queue| !queue.jobs.is_empty())
            {
                return Ok(Some(R::NotRemovable));
            }
            if before.ledger_claims.iter().any(|claim| {
                matches!(claim, turts_sim::ReservationClaimView::Active { lines, .. } if lines.iter().any(|line| matches!(line.endpoint, turts_sim::ReservationEndpointView::Inventory(id) | turts_sim::ReservationEndpointView::Output(id) if id == unit_id)))
            }) {
                return Ok(Some(R::IntegrityViolation));
            }
            if before
                .economy
                .inventories
                .iter()
                .find(|inventory| inventory.unit == unit_id)
                .is_some_and(|inventory| inventory.items.iter().any(|item| item.reserved > 0))
                || before
                    .raw_output_inventories
                    .iter()
                    .find(|inventory| inventory.unit == unit_id)
                    .is_some_and(|inventory| {
                        inventory
                            .items
                            .iter()
                            .any(|(_, account)| account.reserved > 0)
                    })
            {
                return Ok(Some(R::IntegrityViolation));
            }
            return Ok(expected_event_ordinal_refusal(before));
        }
        (turts_mod_api::Behaviour::SetEnabled(enabled), turts_sim::OrderTargetSim::None) => {
            let was_enabled = before.disabled.binary_search(&unit_id).is_err();
            if was_enabled == *enabled {
                return Ok(None);
            }
            return Ok(expected_event_ordinal_refusal(before));
        }
        _ => {}
    }
    if matches!(
        order.behaviour,
        turts_mod_api::Behaviour::Produce
            | turts_mod_api::Behaviour::SetRally
            | turts_mod_api::Behaviour::CancelProduction
            | turts_mod_api::Behaviour::Remove
            | turts_mod_api::Behaviour::SetEnabled(_)
    ) {
        return Ok(None);
    }
    if order.queue == turts_sim::QueueMode::Append {
        let unit_orders = unit_orders_for(before, unit_id);
        let pending_move = before
            .pending_movement_orders
            .pending_member_counts
            .contains_key(&unit_id);
        let effective_behaviour = if pending_move {
            Some(turts_mod_api::Behaviour::Move)
        } else {
            unit_orders
                .current
                .as_ref()
                .map(|current| current.behaviour)
        };
        if effective_behaviour.is_some_and(|behaviour| {
            matches!(
                behaviour,
                turts_mod_api::Behaviour::Hold | turts_mod_api::Behaviour::Gather
            )
        }) || unit_orders.queue.iter().any(|queued| {
            matches!(
                queued.behaviour,
                turts_mod_api::Behaviour::Hold | turts_mod_api::Behaviour::Gather
            )
        }) || (!pending_move
            && before
                .raw_orders
                .iter()
                .any(|entry| entry.unit == unit_id && entry.node.is_some()))
        {
            return Ok(Some(R::NotQueueable));
        }
        if unit_orders.queue.len() >= usize::from(catalog_order.queue_depth) {
            return Ok(Some(R::QueueFull));
        }
    }
    Ok(None)
}

fn expected_job_cost_refusal(
    before: &AuditState,
    producer: u32,
    owner_slot: u8,
    costs: &[turts_sim::CostView],
) -> Option<turts_sim::RejectReason> {
    use turts_mod_api::CostSource;
    use turts_sim::RejectReason as R;
    let costs = canonical_order_costs(costs);
    for cost in &costs {
        match cost.source {
            CostSource::SlotBalance => {
                let Some(balance) = before.economy.balances.iter().find(|balance| {
                    balance.slot == owner_slot && balance.resource == cost.resource
                }) else {
                    return Some(R::UnknownBalance);
                };
                if balance.on_hand.saturating_sub(balance.reserved) < cost.amount {
                    return Some(R::InsufficientBalance);
                }
            }
            CostSource::ProducerInventory => {
                let Some(inventory) = before
                    .economy
                    .inventories
                    .iter()
                    .find(|inventory| inventory.unit == producer)
                else {
                    return Some(R::UnknownInventory);
                };
                let Some(item) = inventory
                    .items
                    .iter()
                    .find(|item| item.resource == cost.resource)
                else {
                    return Some(R::InsufficientItems);
                };
                if item.on_hand.saturating_sub(item.reserved) < cost.amount {
                    return Some(R::InsufficientItems);
                }
            }
        }
    }
    None
}

fn canonical_order_costs(costs: &[turts_sim::CostView]) -> Vec<turts_sim::CostView> {
    let mut canonical = costs.to_vec();
    canonical
        .sort_by(|left, right| (left.source, &left.resource).cmp(&(right.source, &right.resource)));
    canonical
}

fn expected_event_ordinal_refusal(before: &AuditState) -> Option<turts_sim::RejectReason> {
    before
        .next_event_ordinal
        .filter(|ordinal| ordinal.checked_add(1).is_some())
        .is_none()
        .then_some(turts_sim::RejectReason::ArithmeticOverflow)
}

fn expected_cancel_refusal(
    before: &AuditState,
    producer: u32,
    job_id: turts_sim::JobId,
) -> Result<Option<turts_sim::RejectReason>, String> {
    use turts_sim::{RejectReason as R, economy::production::JobStage};
    let Some(job) = before
        .raw_queues
        .iter()
        .find(|queue| queue.producer == producer)
        .and_then(|queue| queue.jobs.iter().find(|job| job.id == job_id.0))
    else {
        return Ok(Some(R::UnknownJob));
    };
    let policy = captured_order_job_policy(before, producer, &job.recipe)?;
    let is_machine = before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == producer)
        .and_then(|actor| {
            before
                .unit_types
                .iter()
                .find(|kind| kind.type_id == actor.unit_type)
        })
        .and_then(|kind| {
            before.catalog.as_ref().and_then(|catalog| {
                catalog
                    .units
                    .iter()
                    .find(|unit| unit.id.is_text(&kind.content_id))
            })
        })
        .is_some_and(|unit| unit.machine_recipe.is_some());
    let (ratio, refunds, reservation) = match job.stage {
        JobStage::Queued if is_machine => return Ok(Some(R::IntegrityViolation)),
        JobStage::Queued => (
            policy.refunds.queued,
            if policy.payment == turts_mod_api::PaymentPolicy::ChargeOnQueue {
                job.charged.clone()
            } else {
                Vec::new()
            },
            job.reservation.as_ref(),
        ),
        JobStage::Running => (policy.refunds.running, job.charged.clone(), None),
        JobStage::OutputBlocked => (policy.refunds.output_blocked, job.charged.clone(), None),
    };
    if let Some(reservation) = reservation {
        let mut expected_lines = reservation.lines.clone();
        expected_lines.sort_by(|left, right| {
            (reservation_endpoint_order(&left.endpoint), &left.resource)
                .cmp(&(reservation_endpoint_order(&right.endpoint), &right.resource))
        });
        if expected_lines.windows(2).any(|pair| {
            pair[0].endpoint == pair[1].endpoint && pair[0].resource == pair[1].resource
        }) {
            return Ok(Some(R::InvalidAmount));
        }
        let claim_exists = before.ledger_claims.iter().any(|claim| {
            matches!(claim, turts_sim::ReservationClaimView::Active { map_job_id, token_job_id, lines }
                if *map_job_id == job_id.0
                    && *token_job_id == reservation.job_id
                    && lines == &expected_lines)
        });
        if !claim_exists {
            return Ok(Some(R::UnknownJob));
        }
        for line in &expected_lines {
            let reserved = match line.endpoint {
                turts_sim::ReservationEndpointView::Slot(slot) => before
                    .economy
                    .balances
                    .iter()
                    .find(|balance| balance.slot == slot && balance.resource == line.resource)
                    .map(|balance| balance.reserved)
                    .unwrap_or(0),
                turts_sim::ReservationEndpointView::Inventory(unit) => before
                    .economy
                    .inventories
                    .iter()
                    .find(|inventory| inventory.unit == unit)
                    .and_then(|inventory| {
                        inventory
                            .items
                            .iter()
                            .find(|item| item.resource == line.resource)
                    })
                    .map_or(0, |item| item.reserved),
                turts_sim::ReservationEndpointView::Output(unit) => before
                    .raw_output_inventories
                    .iter()
                    .find(|inventory| inventory.unit == unit)
                    .and_then(|inventory| {
                        inventory
                            .items
                            .iter()
                            .find(|(item, _)| item == &line.resource)
                    })
                    .map_or(0, |(_, account)| account.reserved),
            };
            if reserved < line.amount {
                return Ok(Some(R::ArithmeticOverflow));
            }
        }
    }
    if let Some(reason) = expected_refund_refusal(before, &refunds, ratio) {
        return Ok(Some(reason));
    }
    Ok(expected_event_ordinal_refusal(before))
}

fn reservation_endpoint_order(endpoint: &turts_sim::ReservationEndpointView) -> u8 {
    match endpoint {
        turts_sim::ReservationEndpointView::Slot(_) => 0,
        turts_sim::ReservationEndpointView::Inventory(_) => 1,
        turts_sim::ReservationEndpointView::Output(_) => 2,
    }
}

fn expected_refund_refusal(
    before: &AuditState,
    costs: &[turts_sim::ReservationLineView],
    ratio: turts_mod_api::RefundRatio,
) -> Option<turts_sim::RejectReason> {
    use turts_sim::{RejectReason as R, ReservationEndpointView as E};
    if ratio.denominator == 0 || ratio.numerator > ratio.denominator {
        return Some(R::InvalidAmount);
    }
    let mut lines = costs.to_vec();
    lines.sort_by(|left, right| {
        (reservation_endpoint_order(&left.endpoint), &left.resource)
            .cmp(&(reservation_endpoint_order(&right.endpoint), &right.resource))
    });
    if lines
        .windows(2)
        .any(|pair| pair[0].endpoint == pair[1].endpoint && pair[0].resource == pair[1].resource)
    {
        return Some(R::InvalidAmount);
    }
    let mut inventory_credits = BTreeMap::<(u8, u32), u128>::new();
    for line in lines {
        let refund = match u64::try_from(
            u128::from(line.amount) * u128::from(ratio.numerator) / u128::from(ratio.denominator),
        ) {
            Ok(refund) => refund,
            Err(_) => return Some(R::ArithmeticOverflow),
        };
        match line.endpoint {
            E::Slot(slot) => {
                let Some(balance) = before
                    .economy
                    .balances
                    .iter()
                    .find(|balance| balance.slot == slot && balance.resource == line.resource)
                else {
                    return Some(R::UnknownBalance);
                };
                if balance.on_hand.checked_add(refund).is_none() {
                    return Some(R::RefundDestinationOverflow);
                }
            }
            E::Inventory(unit) => {
                let Some(inventory) = before
                    .economy
                    .inventories
                    .iter()
                    .find(|inventory| inventory.unit == unit)
                else {
                    return Some(R::UnknownInventory);
                };
                if !before
                    .raw_inventories
                    .iter()
                    .find(|row| row.unit == unit)
                    .is_some_and(|row| row.accepted_items.contains(&line.resource))
                {
                    return Some(R::IncompatibleItem);
                }
                let on_hand = inventory
                    .items
                    .iter()
                    .find(|item| item.resource == line.resource)
                    .map_or(0, |item| item.on_hand);
                if on_hand.checked_add(refund).is_none() {
                    return Some(R::RefundDestinationOverflow);
                }
                *inventory_credits.entry((0, unit)).or_default() += u128::from(refund);
            }
            E::Output(unit) => {
                let Some(inventory) = before
                    .raw_output_inventories
                    .iter()
                    .find(|inventory| inventory.unit == unit)
                else {
                    return Some(R::IntegrityViolation);
                };
                if !inventory.accepted_items.contains(&line.resource) {
                    return Some(R::IncompatibleItem);
                }
                let on_hand = inventory
                    .items
                    .iter()
                    .find(|(item, _)| item == &line.resource)
                    .map_or(0, |(_, account)| account.on_hand);
                if on_hand.checked_add(refund).is_none() {
                    return Some(R::RefundDestinationOverflow);
                }
                *inventory_credits.entry((1, unit)).or_default() += u128::from(refund);
            }
        }
    }
    for ((endpoint_kind, unit), credit) in inventory_credits {
        let (used, capacity) = match endpoint_kind {
            0 => {
                let Some(inventory) = before
                    .economy
                    .inventories
                    .iter()
                    .find(|row| row.unit == unit)
                else {
                    return Some(R::UnknownInventory);
                };
                (
                    inventory
                        .items
                        .iter()
                        .map(|item| u128::from(item.on_hand))
                        .sum::<u128>(),
                    u128::from(inventory.capacity),
                )
            }
            1 => {
                let Some(inventory) = before
                    .raw_output_inventories
                    .iter()
                    .find(|row| row.unit == unit)
                else {
                    return Some(R::IntegrityViolation);
                };
                (
                    inventory
                        .items
                        .iter()
                        .map(|(_, account)| u128::from(account.on_hand))
                        .sum::<u128>(),
                    u128::from(inventory.capacity),
                )
            }
            _ => unreachable!(),
        };
        if used
            .checked_add(credit)
            .is_none_or(|total| total > capacity)
        {
            return Some(R::RefundDestinationFull);
        }
    }
    None
}

fn construct_actor_definition(
    state: &AuditState,
    unit: u32,
) -> Result<&turts_sim::economy::views::CatalogUnitAudit, String> {
    let actor = state
        .raw_units
        .iter()
        .find(|row| row.unit_id == unit)
        .ok_or("Construct actor missing")?;
    let kind = state
        .unit_types
        .iter()
        .find(|row| row.type_id == actor.unit_type)
        .ok_or("Construct actor type missing")?;
    state
        .catalog
        .as_ref()
        .and_then(|catalog| {
            catalog
                .units
                .iter()
                .find(|row| row.id.is_text(&kind.content_id))
        })
        .ok_or_else(|| "Construct actor definition missing".into())
}
fn construct_has_room(before: &AuditState, unit: u32, owner: u8) -> Result<bool, String> {
    let capability = construct_actor_definition(before, unit)?
        .constructor
        .as_ref()
        .ok_or("Construct capability missing")?;
    let limit = before
        .construction_limit
        .ok_or("Construct audit is missing its immutable construction limit")?;
    let state = &before.economy.construction;
    Ok(state
        .sites
        .values()
        .filter(|site| site.owner_slot == owner)
        .count()
        < usize::from(limit)
        && state
            .sites
            .values()
            .filter(|site| site.constructor == unit)
            .count()
            < usize::from(capability.concurrent_sites)
        && state.held.get(&unit).is_none_or(Vec::is_empty))
}
fn construct_placement_refusal(
    before: &AuditState,
    unit: u32,
    owner: u8,
    output: &turts_sim::economy::views::CatalogUnitAudit,
    point: bevy::math::Vec2,
) -> Result<Option<turts_sim::RejectReason>, String> {
    use turts_sim::RejectReason as R;
    let Some(placement) = output.placement else {
        return Ok(Some(R::MissingCapability));
    };
    // The server checks the foundation first (`construction::check_placement`): a footprint over a height
    // step is `SiteBlocked`, before the map edge and before every unit, held order and node.
    if crate::terrain::foundation_refused(before, point, output.radius)? {
        return Ok(Some(R::SiteBlocked));
    }
    let bounds = before
        .bounds
        .as_ref()
        .ok_or("Construct audit has no map bounds")?;
    let radius = output.radius;
    if !point.is_finite()
        || !radius.is_finite()
        || point.x - radius < 0.0
        || point.y - radius < 0.0
        || point.x + radius > bounds.x
        || point.y + radius > bounds.y
    {
        return Ok(Some(R::SiteOutsideMap));
    }
    let distance = |x: f32, y: f32| {
        let dx = point.x - x;
        let dy = point.y - y;
        dx * dx + dy * dy
    };
    if placement.in_build_area {
        let mut covered = false;
        let tables = crate::stats::Tables::of(before);
        for candidate in &before.raw_units {
            if candidate.owner_slot != owner
                || before
                    .economy
                    .construction
                    .sites
                    .contains_key(&candidate.unit_id)
            {
                continue;
            }
            let definition = construct_actor_definition(before, candidate.unit_id)?;
            if let Some(area) = definition.build_area {
                // API 0.2.31: research changes the build radius that a unit type of the slot gives.
                let area = tables.f32(
                    owner,
                    turts_mod_api::StatKind::BuildRadius,
                    &definition.id.to_string(),
                    area,
                );
                let reach = definition.radius + area;
                covered |= distance(candidate.pos.x, candidate.pos.y) <= reach * reach;
            }
        }
        if !covered {
            return Ok(Some(R::SiteOutOfArea));
        }
    }
    // The spot of a held order of the owner is taken, as the spot of a building is (API 0.2.33:
    // `construction::check_placement`). Only the held orders of the own slot count.
    let mut held_spots = Vec::new();
    for (constructor, queue) in &before.economy.construction.held {
        if !before
            .raw_units
            .iter()
            .any(|raw| raw.unit_id == *constructor && raw.owner_slot == owner)
        {
            continue;
        }
        let catalog = before.catalog.as_ref().ok_or("Construct catalog missing")?;
        for held in queue {
            let held_output = catalog
                .recipes
                .iter()
                .find(|row| row.id == held.recipe)
                .and_then(|row| catalog.units.iter().find(|unit| unit.id == row.output_unit))
                .ok_or("Construct held output missing")?;
            held_spots.push((
                held.point,
                held_output.radius,
                held_output.placement.map_or(0.0, |placement| placement.gap),
            ));
        }
    }
    for candidate in &before.raw_units {
        let definition = construct_actor_definition(before, candidate.unit_id)?;
        let reach = radius + definition.radius;
        if distance(candidate.pos.x, candidate.pos.y) < reach * reach {
            return Ok(Some(R::SiteBlocked));
        }
    }
    for (spot, held_radius, _) in &held_spots {
        let reach = radius + held_radius;
        if distance(spot.x, spot.y) < reach * reach {
            return Ok(Some(R::SiteBlocked));
        }
    }
    for candidate in &before.raw_units {
        let definition = construct_actor_definition(before, candidate.unit_id)?;
        let mobile = definition.movement_speed.is_some()
            && !before
                .economy
                .construction
                .sites
                .contains_key(&candidate.unit_id);
        if mobile {
            continue;
        }
        let gap = placement
            .gap
            .max(definition.placement.map_or(0.0, |placement| placement.gap));
        let reach = radius + definition.radius + gap;
        if reach > 0.0 && distance(candidate.pos.x, candidate.pos.y) < reach * reach {
            return Ok(Some(R::SiteNearBuilding));
        }
    }
    for (spot, held_radius, held_gap) in &held_spots {
        let reach = radius + held_radius + placement.gap.max(*held_gap);
        if reach > 0.0 && distance(spot.x, spot.y) < reach * reach {
            return Ok(Some(R::SiteNearBuilding));
        }
    }
    for node in before.nodes.iter().filter(|node| node.remaining > 0) {
        let radius_node = before
            .catalog
            .as_ref()
            .and_then(|catalog| {
                catalog
                    .nodes
                    .iter()
                    .find(|definition| definition.id == node.content_id)
            })
            .ok_or("Construct node definition missing")?
            .radius;
        let reach = radius + radius_node + placement.node_clearance;
        if reach > 0.0 && distance(node.pos.x, node.pos.y) < reach * reach {
            return Ok(Some(R::SiteNearResource));
        }
    }
    let capability = construct_actor_definition(before, unit)?
        .constructor
        .as_ref()
        .ok_or("Construct capability missing")?;
    if before
        .economy
        .construction
        .held
        .get(&unit)
        .map_or(0, Vec::len)
        >= usize::from(capability.queue_capacity)
    {
        return Ok(Some(R::ConstructionQueueFull));
    }
    Ok(None)
}
/// API 0.2.28 (G7), independent of `construction::directed_output_refusal`: a belt piece or an arm
/// needs a facing, and a drill needs a node of an accepted item within its reach.
fn construct_directed_refusal(
    before: &AuditState,
    catalog: &turts_sim::economy::views::CatalogAudit,
    output: &turts_sim::economy::views::CatalogUnitAudit,
    point: bevy::math::Vec2,
    facing: Option<turts_mod_api::Facing>,
) -> Option<turts_sim::RejectReason> {
    if output.directed && facing.is_none() {
        return Some(turts_sim::RejectReason::TargetInvalid);
    }
    let (Some(reach), Some((_, accepts))) = (output.extractor_reach, &output.inventory) else {
        return None;
    };
    let nearest = before
        .nodes
        .iter()
        .filter_map(|node| {
            let radius = catalog.nodes.iter().find(|row| row.id == node.content_id)?;
            let dx = point.x - node.pos.x;
            let dy = point.y - node.pos.y;
            let distance = dx * dx + dy * dy;
            let limit = output.radius + radius.radius + reach;
            (distance <= limit * limit).then_some((distance, node.id, radius.item.clone()))
        })
        .min_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(&right.1)));
    match nearest {
        Some((_, _, item)) if accepts.contains(&item) => None,
        _ => Some(turts_sim::RejectReason::TargetInvalid),
    }
}

fn expected_construct_refusal(
    before: &AuditState,
    unit: u32,
    owner: u8,
    recipe: &turts_mod_api::ContentId,
    point: bevy::math::Vec2,
    facing: Option<turts_mod_api::Facing>,
) -> Result<Option<turts_sim::RejectReason>, String> {
    use turts_sim::RejectReason as R;
    if !point.is_finite() {
        return Ok(Some(R::TargetNotFinite));
    }
    if before.economy.construction.sites.contains_key(&unit) {
        return Ok(Some(R::NotApplicable));
    }
    let capability = construct_actor_definition(before, unit)?
        .constructor
        .as_ref()
        .ok_or("Construct capability missing")?;
    if !capability.buildings.contains(recipe) {
        return Ok(Some(R::RecipeNotEnabled));
    }
    let catalog = before.catalog.as_ref().ok_or("Construct catalog missing")?;
    let Some(recipe) = catalog.recipes.iter().find(|row| row.id == *recipe) else {
        return Ok(Some(R::UnknownRecipe));
    };
    let Some(output) = catalog
        .units
        .iter()
        .find(|row| row.id == recipe.output_unit)
    else {
        return Ok(Some(R::UnknownRecipe));
    };
    if let Some(reason) = construct_directed_refusal(before, catalog, output, point, facing) {
        return Ok(Some(reason));
    }
    if requirement_missing(before, owner, &recipe.requires) {
        return Ok(Some(R::PrerequisitesMissing));
    }
    if let Some(reason) = construct_placement_refusal(before, unit, owner, output, point)? {
        return Ok(Some(reason));
    }
    if before.construction_limit.is_none() {
        return Ok(Some(R::NotApplicable));
    }
    if !construct_has_room(before, unit, owner)? {
        return Ok(None);
    }
    if !before
        .unit_types
        .iter()
        .any(|row| row.content_id == output.id.to_string())
    {
        return Ok(Some(R::MissingCapability));
    }
    let Some(duration) = before
        .compiled_durations
        .iter()
        .find(|row| row.recipe == recipe.id)
    else {
        return Ok(Some(R::UnknownRecipe));
    };
    let q = before
        .raw_operating
        .as_ref()
        .map_or(1, |operating| operating.rate_q);
    if duration.ticks.checked_mul(q).is_none() {
        return Ok(Some(R::ArithmeticOverflow));
    }
    let (next_unit, _, next_job) = before.allocators.next_values();
    if next_job.checked_add(1).is_none() {
        return Ok(Some(R::IdExhausted));
    }
    if recipe.payment != turts_mod_api::PaymentPolicy::ChargeOverTime
        && let Some(reason) = expected_job_cost_refusal(
            before,
            unit,
            owner,
            &crate::stats::job_costs(before, unit, recipe),
        )
    {
        return Ok(Some(reason));
    }
    if next_unit.checked_add(1).is_none() {
        return Ok(Some(R::IdExhausted));
    }
    Ok(None)
}
fn checked_construct_origin(
    actual: Option<turts_sim::receipts::CommandMember>,
    owner: u8,
    seq: u32,
    unit: u32,
) -> Result<Option<turts_sim::receipts::CommandMember>, String> {
    if actual.is_some_and(|origin| {
        origin
            != turts_sim::receipts::CommandMember {
                slot: owner,
                sequence: seq,
                unit,
            }
    }) {
        return Err("Construct tracking origin differs from its ordinary command member".into());
    }
    // Tracking is optional and does not authorize gameplay. Its fields are fully checked.
    Ok(actual)
}
fn validate_construct_operation(
    operation: &OperationAudit,
    order: &turts_sim::OrderCommand,
    unit: u32,
    owner: u8,
    seq: u32,
) -> Result<(), String> {
    use turts_mod_api::PaymentPolicy;
    let turts_sim::OrderTargetSim::ContentAtPoint {
        content,
        point,
        facing,
    } = &order.target
    else {
        return Err("accepted Construct has no content/point target".into());
    };
    let before = &operation.before;
    if let Some(reason) = expected_construct_refusal(before, unit, owner, content, *point, *facing)?
    {
        return Err(format!(
            "accepted Construct violates independent admission: {reason:?}"
        ));
    }
    if !operation.events.is_empty() {
        return Err("Construct admission fabricated an economy event".into());
    }
    let mut expected = before.clone();
    if !construct_has_room(before, unit, owner)? {
        let previous = before
            .economy
            .construction
            .held
            .get(&unit)
            .map_or(0, Vec::len);
        let actual = operation
            .after
            .economy
            .construction
            .held
            .get(&unit)
            .and_then(|held| held.get(previous))
            .ok_or("Construct failed to append its held request")?;
        let origin = checked_construct_origin(actual.origin, owner, seq, unit)?;
        expected
            .economy
            .construction
            .held
            .entry(unit)
            .or_default()
            .push(turts_sim::economy::construction::HeldConstruction {
                origin,
                recipe: content.clone(),
                point: *point,
                facing: *facing,
            });
    } else {
        let catalog = before.catalog.as_ref().ok_or("Construct catalog missing")?;
        let recipe = catalog
            .recipes
            .iter()
            .find(|row| row.id == *content)
            .ok_or("Construct recipe missing")?;
        let output = catalog
            .units
            .iter()
            .find(|row| row.id == recipe.output_unit)
            .ok_or("Construct output missing")?;
        let capability = construct_actor_definition(before, unit)?
            .constructor
            .as_ref()
            .ok_or("Construct capability missing")?;
        let (next_unit, next_node, next_job) = before.allocators.next_values();
        let next_unit_after = next_unit
            .checked_add(1)
            .ok_or("Construct unit allocator overflow")?;
        let next_job_after = next_job
            .checked_add(1)
            .ok_or("Construct job allocator overflow")?;
        let base_ticks = before
            .compiled_durations
            .iter()
            .find(|row| row.recipe == *content)
            .ok_or("Construct duration missing")?
            .ticks;
        // API 0.2.31: research changes the time and the cost that a constructor of the slot has.
        let total = crate::stats::job_ticks(before, unit, content, base_ticks)
            .checked_mul(
                before
                    .raw_operating
                    .as_ref()
                    .map_or(1, |operating| operating.rate_q),
            )
            .ok_or("Construct scaled duration overflow")?;
        let kind = before
            .unit_types
            .iter()
            .find(|row| row.content_id == output.id.to_string())
            .ok_or("Construct output type missing")?;
        let actual = operation
            .after
            .economy
            .construction
            .sites
            .get(&next_unit)
            .ok_or("Construct did not create the next allocated site")?;
        let origin = checked_construct_origin(actual.origin, owner, seq, unit)?;
        let lines = crate::stats::job_costs(before, unit, recipe)
            .iter()
            .map(|cost| turts_sim::ReservationLineView {
                endpoint: match cost.source {
                    turts_mod_api::CostSource::SlotBalance => {
                        turts_sim::ReservationEndpointView::Slot(owner)
                    }
                    turts_mod_api::CostSource::ProducerInventory => {
                        turts_sim::ReservationEndpointView::Inventory(unit)
                    }
                },
                resource: cost.resource.clone(),
                amount: cost.amount,
            })
            .collect::<Vec<_>>();
        let charged = if recipe.payment == PaymentPolicy::ChargeOverTime {
            vec![]
        } else {
            lines.clone()
        };
        // Site's private charged rows use their public serde encoding. Every
        // value comes from immutable costs and the original constructor endpoint.
        let site=serde_json::from_value(serde_json::json!({"origin":origin,"constructor":unit,"owner_slot":owner,"recipe":content,"job":next_job,"done":0,"total":total,"facing":facing,"charged":charged,"funding":(recipe.payment==PaymentPolicy::ChargeOverTime).then(turts_sim::economy::production::FundingState::default),"constructor_when_short":if before.raw_operating.is_some() {capability.when_short.clone()}else{vec![]}})).map_err(|error|format!("encode independently modeled Construct site: {error}"))?;
        expected.economy.construction.sites.insert(next_unit, site);
        expected
            .allocators
            .set_next_values(next_unit_after, next_node, next_job_after);
        expected
            .raw_units
            .push(turts_sim::economy::views::RawUnitAudit {
                unit_id: next_unit,
                unit_type: kind.type_id,
                owner_slot: owner,
                pos: turts_mod_api::WorldPos {
                    x: point.x,
                    y: point.y,
                },
                move_target: None,
            });
        expected.units.push(turts_sim::UnitView {
            unit_id: next_unit,
            content_id: output.id.to_string(),
            owner_slot: owner,
            pos: turts_mod_api::WorldPos {
                x: point.x,
                y: point.y,
            },
        });
        expected.economy.units.push(turts_sim::world::UnitState {
            unit_id: next_unit,
            content_id: output.id.to_string(),
            owner_slot: owner,
            facing: *facing,
            pos: *point,
        });
        if output.health_max.is_none()
            && operation
                .after
                .raw_healths
                .iter()
                .any(|row| row.unit == next_unit)
        {
            return Err("Construct health row has no immutable output health maximum".into());
        }
        if let Some(max) = output.health_max {
            let max = crate::stats::Tables::of(before).u64(
                owner,
                turts_mod_api::StatKind::MaxHealth,
                &output.id.to_string(),
                None,
                None,
                max,
            );
            let ratio = output
                .placement
                .ok_or("Construct output placement missing")?
                .site_health;
            if ratio.denominator == 0 {
                return Err("Construct site health denominator is zero".into());
            }
            let current = (u128::from(max) * u128::from(ratio.numerator.min(ratio.denominator))
                / u128::from(ratio.denominator)) as u64;
            expected
                .raw_healths
                .push(turts_sim::economy::views_m3::RawHealthAudit {
                    unit: next_unit,
                    current,
                    max,
                });
            expected
                .economy
                .m3
                .raw_healths
                .push(turts_sim::economy::views_m3::RawHealthAudit {
                    unit: next_unit,
                    current,
                    max,
                });
        }
        if let Some(operating) = &mut expected.economy.operating
            && (output.producer.is_some() || output.constructor.is_some())
        {
            operating
                .rates
                .push(turts_sim::economy::views::OperatingRateView {
                    unit: next_unit,
                    producer: construct_capability_rate(
                        before,
                        owner,
                        &output.producer_when_short,
                    )?,
                    constructor: construct_capability_rate(
                        before,
                        owner,
                        output
                            .constructor
                            .as_ref()
                            .map_or(&[], |capability| capability.when_short.as_slice()),
                    )?,
                });
        }
        if recipe.payment != PaymentPolicy::ChargeOverTime {
            for line in &lines {
                adjust_order_cost(
                    &mut expected,
                    &line.endpoint,
                    &line.resource,
                    -i128::from(line.amount),
                    0,
                )?;
            }
            if recipe.payment == PaymentPolicy::ReserveThenCharge {
                expected
                    .ledger_claims
                    .push(turts_sim::ReservationClaimView::Closed {
                        map_job_id: next_job,
                    });
            }
        }
    }
    if expected != operation.after {
        return Err(format!(
            "Construct changed state outside its independently derived placement, costs and site: {:?}",
            audit_differences(
                &serde_json::to_value(&expected).map_err(|e| e.to_string())?,
                &serde_json::to_value(&operation.after).map_err(|e| e.to_string())?,
                ""
            )
        ));
    }
    Ok(())
}
/// API 0.2.25 (G11), derived from the audited state and not from the engine helper: a required
/// technology counts when the slot researched it; a required unit counts when the slot owns a
/// finished one (not a site) with health above 0.
fn requirement_missing(
    before: &AuditState,
    owner: u8,
    requires: &[turts_mod_api::ContentId],
) -> bool {
    let Some(catalog) = &before.catalog else {
        return false;
    };
    requires.iter().any(|required| {
        if catalog.technologies.iter().any(|row| row.id == *required) {
            return !before
                .research
                .iter()
                .any(|entry| entry.slot == owner && entry.technology == *required);
        }
        let name = required.to_string();
        !before.raw_units.iter().any(|raw| {
            raw.owner_slot == owner
                && before
                    .unit_types
                    .iter()
                    .any(|kind| kind.type_id == raw.unit_type && kind.content_id == name)
                && !before.economy.construction.sites.contains_key(&raw.unit_id)
                && before
                    .raw_healths
                    .iter()
                    .find(|health| health.unit == raw.unit_id)
                    .is_none_or(|health| health.current > 0)
        })
    })
}
fn construct_capability_rate(
    before: &AuditState,
    owner: u8,
    rules: &[turts_mod_api::WhenShort],
) -> Result<(u64, u64), String> {
    capability_rate_with(rules, |rule| {
        before.raw_operating.as_ref().is_some_and(|operating| {
            operating.effects.iter().any(|row| {
                row.slot == owner
                    && row.resource.is_text(&rule.resource)
                    && row.consumed > row.provided
            })
        })
    })
}

/// The rate of the work of one unit when a rule on a resource that a utility carries is short for the
/// network of the unit (`unit_short` of the effective rows), and on the slot totals for any other
/// resource (`power::shortage`).
fn unit_capability_rate(
    state: &AuditState,
    unit: u32,
    owner: u8,
    definition: &turts_sim::economy::views::CatalogUnitAudit,
    rules: &[turts_mod_api::WhenShort],
) -> Result<(u64, u64), String> {
    let carried = |resource: &str| {
        state.catalog.as_ref().is_some_and(|catalog| {
            catalog
                .utilities
                .iter()
                .any(|utility| utility.carries.is_text(resource))
        })
    };
    capability_rate_with(rules, |rule| {
        if carried(&rule.resource) {
            let row = state.economy.utilities.as_ref().and_then(|shared| {
                shared.0.unit_short.get(&unit).and_then(|rows| {
                    rows.iter()
                        .find(|(resource, _)| resource.is_text(&rule.resource))
                })
            });
            match row {
                Some((_, short)) => *short,
                // A unit with no row (it completed after the last pass) is a network of its own:
                // short when its own consumption is above its own supply (`utilities::network_short`).
                None => {
                    let amount = |rows: &[turts_mod_api::SupplyAmount]| {
                        rows.iter()
                            .filter(|row| row.resource == rule.resource)
                            .map(|row| u128::from(row.amount))
                            .sum::<u128>()
                    };
                    amount(&definition.consumes) > amount(&definition.provides)
                }
            }
        } else {
            state.raw_operating.as_ref().is_some_and(|operating| {
                operating.effects.iter().any(|row| {
                    row.slot == owner
                        && row.resource.is_text(&rule.resource)
                        && row.consumed > row.provided
                })
            })
        }
    })
}

fn capability_rate_with(
    rules: &[turts_mod_api::WhenShort],
    short: impl Fn(&turts_mod_api::WhenShort) -> bool,
) -> Result<(u64, u64), String> {
    let mut result = (1u64, 1u64);
    for rule in rules {
        let short = short(rule);
        if short && let turts_mod_api::ShortEffect::Rate(rate) = rule.effect {
            let rate = (u64::from(rate.numerator), u64::from(rate.denominator));
            if rate.1 == 0 {
                return Err("Construct output rate denominator is zero".into());
            }
            if u128::from(rate.0) * u128::from(result.1) < u128::from(result.0) * u128::from(rate.1)
            {
                result = rate;
            }
        }
    }
    let (mut a, mut b) = result;
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    Ok((result.0 / a, result.1 / a))
}

fn validate_order_policy(command: &CommandAudit) -> Result<(), String> {
    let turts_sim::CommandKind::Order(order) = &command.input.kind else {
        return Ok(());
    };
    let catalog = command.before.catalog.as_ref().ok_or_else(|| {
        format!(
            "order command {} has no immutable content catalog",
            command.operation_id
        )
    })?;
    let definitions: Vec<_> = catalog
        .order_definitions
        .iter()
        .filter(|definition| definition.id == order.order)
        .collect();
    if definitions.len() != 1 {
        return Err(format!(
            "order command {} has a missing or duplicate catalog definition",
            command.operation_id
        ));
    }
    let definition = definitions[0];
    let canonical_units = canonical_order_units(&definition.units);
    let command_units = canonical_order_units(&order.allowed_units);
    let definition_capabilities = canonical_capabilities(&definition.unit_capabilities);
    if definition_capabilities
        .windows(2)
        .any(|pair| pair[0].unit == pair[1].unit)
    {
        return Err(format!(
            "order command {} has duplicate capability entries",
            command.operation_id
        ));
    }
    if order.behaviour == turts_mod_api::Behaviour::Remove {
        for subject in &order.units {
            let Some(actor) = command
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == *subject)
            else {
                continue;
            };
            let Some(content) = command
                .before
                .unit_types
                .iter()
                .find(|unit_type| unit_type.type_id == actor.unit_type)
                .map(|unit_type| unit_type.content_id.as_str())
            else {
                continue;
            };
            let Some(loaded_unit) = catalog.units.iter().find(|unit| unit.id.is_text(content))
            else {
                continue;
            };
            let catalog_removable = loaded_unit
                .removal
                .as_ref()
                .is_some_and(|policy| policy.by_command);
            let captured_removable = definition_capabilities
                .iter()
                .find(|capability| capability.unit == content)
                .is_some_and(|capability| capability.removable);
            if catalog_removable != captured_removable {
                return Err(format!(
                    "order command {} has Remove capability inconsistent with loaded unit policy",
                    command.operation_id
                ));
            }
        }
    }
    if order.behaviour != definition.behaviour
        || order.target_kind != definition.target
        || command_units != canonical_units
        || order.queue_depth != definition.queue_depth
    {
        return Err(format!(
            "order command {} differs from its immutable catalog definition",
            command.operation_id
        ));
    }
    let policy = order.policy.as_ref().ok_or_else(|| {
        format!(
            "order command {} omits its captured catalog definition",
            command.operation_id
        )
    })?;
    if policy.id != definition.id
        || policy.behaviour != definition.behaviour
        || policy.target != definition.target
        || policy.fire != definition.fire
        || policy.engage != definition.engage
        || canonical_order_units(&policy.units) != canonical_units
        || policy.queue_depth != definition.queue_depth
        || canonical_capabilities(&policy.unit_capabilities) != definition_capabilities
    {
        return Err(format!(
            "order command {} differs from its immutable catalog definition",
            command.operation_id
        ));
    }
    let target_allowed = match order.behaviour {
        turts_mod_api::Behaviour::Move => matches!(
            policy.target,
            turts_mod_api::TargetKind::Point
                | turts_mod_api::TargetKind::Unit
                | turts_mod_api::TargetKind::PointOrUnit
        ),
        turts_mod_api::Behaviour::Attack => matches!(
            policy.target,
            turts_mod_api::TargetKind::Point
                | turts_mod_api::TargetKind::Unit
                | turts_mod_api::TargetKind::PointOrUnit
        ),
        turts_mod_api::Behaviour::Stop
        | turts_mod_api::Behaviour::Hold
        | turts_mod_api::Behaviour::Remove
        | turts_mod_api::Behaviour::SetEnabled(_) => {
            policy.target == turts_mod_api::TargetKind::None
        }
        turts_mod_api::Behaviour::Gather => policy.target == turts_mod_api::TargetKind::Node,
        // A rally has a point or a resource node as its target (the node form since API 0.2.19).
        turts_mod_api::Behaviour::SetRally => matches!(
            policy.target,
            turts_mod_api::TargetKind::Point | turts_mod_api::TargetKind::Node
        ),
        turts_mod_api::Behaviour::Produce => policy.target == turts_mod_api::TargetKind::Content,
        turts_mod_api::Behaviour::CancelProduction => {
            policy.target == turts_mod_api::TargetKind::Job
        }
        turts_mod_api::Behaviour::Construct => {
            policy.target == turts_mod_api::TargetKind::ContentAtPoint
        }
        turts_mod_api::Behaviour::TerrainWork => {
            policy.target == turts_mod_api::TargetKind::TerrainDesignation
        }
        turts_mod_api::Behaviour::UnloadCargo => policy.target == turts_mod_api::TargetKind::Unit,
        // A surrender lists no unit and has no target.
        turts_mod_api::Behaviour::Surrender => policy.target == turts_mod_api::TargetKind::None,
        turts_mod_api::Behaviour::Repair => policy.target == turts_mod_api::TargetKind::Unit,
        turts_mod_api::Behaviour::CancelConstruction | turts_mod_api::Behaviour::UtilityRoute => {
            false
        }
    };
    if !target_allowed {
        return Err(format!(
            "order command {} has an invalid behavior/target policy pair",
            command.operation_id
        ));
    }
    Ok(())
}

fn canonical_order_units(units: &[String]) -> Vec<String> {
    let mut canonical = units.to_vec();
    canonical.sort();
    canonical
}

fn canonical_capabilities(
    capabilities: &[turts_sim::OrderUnitCapabilitiesAudit],
) -> Vec<turts_sim::OrderUnitCapabilitiesAudit> {
    let mut canonical = capabilities.to_vec();
    canonical.sort_by(|left, right| left.unit.cmp(&right.unit));
    canonical
}

fn validate_order_operation(
    span: &mut ActiveOrderSpan,
    operation: &OperationAudit,
) -> Result<(), String> {
    let turts_sim::CommandKind::Order(order) = &span.command.input.kind else {
        return Err("order operation span is attached to a non-order command".into());
    };
    let unit_id = operation.unit_id.ok_or_else(|| {
        format!(
            "order operation {} omits its unit subject",
            operation.operation_id
        )
    })?;
    if !order.units.contains(&unit_id) {
        return Err(format!(
            "order operation {} names unit {unit_id} outside its envelope",
            operation.operation_id
        ));
    }
    if span.subjects_with_operations.contains(&unit_id)
        && span
            .command
            .result
            .units
            .accepted
            .iter()
            .all(|unit| span.subjects_with_operations.contains(unit))
        && span.command.result.units.accepted.contains(&unit_id)
        && crate::paid::has_repairer(&operation.before, unit_id)
    {
        if !span.repair_hooks.insert(unit_id) {
            return Err("accepted repairer player hook was duplicated".into());
        }
        return validate_repair_player_hook(operation, order, unit_id);
    }
    let requested = order_subject_schedule(order, &span.command.before, span.command.input.slot.0);
    while span.next_subject_index < requested.len() && requested[span.next_subject_index] != unit_id
    {
        let prior_subject = requested[span.next_subject_index];
        if span
            .command
            .result
            .units
            .accepted
            .binary_search(&prior_subject)
            .is_ok()
        {
            return Err(format!(
                "accepted order for unit {prior_subject} has no per-unit operation"
            ));
        }
        let reason = span
            .command
            .result
            .units
            .refused
            .iter()
            .find(|(subject, _)| *subject == prior_subject)
            .map(|(_, reason)| *reason)
            .ok_or_else(|| format!("order subject {prior_subject} has no result"))?;
        let expected = expected_order_refusal(
            order,
            prior_subject,
            &operation.before,
            span.command.input.slot.0,
        )?;
        if expected != Some(reason) {
            return Err(format!(
                "refusal for unit {prior_subject} differs from independent validation: expected {expected:?}, got {reason:?}"
            ));
        }
        span.next_subject_index += 1;
    }
    if span.last_unit_id.is_some_and(|last| {
        requested.iter().position(|unit| *unit == last)
            >= requested.iter().position(|unit| *unit == unit_id)
    }) {
        return Err(format!(
            "order operation subjects violate independent execution priority at {unit_id}"
        ));
    }
    let accepted_count = span
        .command
        .result
        .units
        .accepted
        .iter()
        .filter(|id| **id == unit_id)
        .count();
    let refusal = span
        .command
        .result
        .units
        .refused
        .iter()
        .find(|(id, _)| *id == unit_id)
        .map(|(_, reason)| *reason);
    let refused_count = usize::from(refusal.is_some());
    if accepted_count + refused_count != 1 {
        return Err(format!(
            "order operation {unit_id} is absent or duplicated in per-unit results"
        ));
    }
    span.last_unit_id = Some(unit_id);
    if requested.get(span.next_subject_index) == Some(&unit_id) {
        span.next_subject_index += 1;
    }
    if !span.subjects_with_operations.insert(unit_id) {
        return Err(format!(
            "unit {unit_id} has multiple order operations in one envelope"
        ));
    }

    let expected_refusal =
        expected_order_refusal(order, unit_id, &operation.before, span.command.input.slot.0)?;
    if accepted_count == 1 && expected_refusal.is_some() {
        return Err(format!(
            "accepted order for unit {unit_id} should be refused as {expected_refusal:?}"
        ));
    }
    if accepted_count == 0 && refusal != expected_refusal {
        return Err(format!(
            "refusal for unit {unit_id} differs from independent validation: expected {expected_refusal:?}, got {refusal:?}"
        ));
    }

    if accepted_count == 0 {
        if operation.before != operation.after {
            return Err(format!(
                "refused unit {unit_id} changed state inside its order operation"
            ));
        }
        return Ok(());
    }

    if order.behaviour == turts_mod_api::Behaviour::Construct {
        return validate_construct_operation(
            operation,
            order,
            unit_id,
            span.command.input.slot.0,
            span.command.input.seq,
        );
    }
    // Keep the actor's position check ahead of the deferred Replace Move
    // branch so malformed audit spans retain the named semantic rejection.
    if order.behaviour != turts_mod_api::Behaviour::Remove
        && let (Some(before), Some(after)) = (
            operation
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == unit_id),
            operation
                .after
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == unit_id),
        )
        && before.pos != after.pos
    {
        return Err(format!(
            "Orders operation for unit {unit_id} moved its actor before Movement"
        ));
    }

    if (order.behaviour == turts_mod_api::Behaviour::Move
        || (order.behaviour == turts_mod_api::Behaviour::Attack
            && matches!(order.target, turts_sim::OrderTargetSim::Point(_))))
        && order.queue == turts_sim::QueueMode::Replace
        && (((order.group != 0 || order.units.len() > 1)
            && matches!(
                order.target,
                turts_sim::OrderTargetSim::Point(_) | turts_sim::OrderTargetSim::Unit(_)
            ))
            || matches!(order.target, turts_sim::OrderTargetSim::Unit(_)))
    {
        return validate_deferred_move_admission_operation(span, operation, unit_id);
    }

    let before_orders = unit_orders_for(&operation.before, unit_id);
    let after_orders = unit_orders_for(&operation.after, unit_id);
    let before_target = raw_move_target(&operation.before, unit_id);
    let after_target = raw_move_target(&operation.after, unit_id);
    let mut expected_orders = before_orders.clone();
    let mut expected_target = before_target;
    match order.behaviour {
        turts_mod_api::Behaviour::SetRally => {
            // A rally on a point, or on a resource node (the node form since API 0.2.19): the
            // node keeps its id, and the rally point is the position of the node.
            let (point, node) = match order.target {
                turts_sim::OrderTargetSim::Point(point) => (point, None),
                turts_sim::OrderTargetSim::Node(node) => {
                    let row = operation
                        .before
                        .nodes
                        .iter()
                        .find(|row| row.id == node)
                        .ok_or("accepted rally names a node that does not exist")?;
                    (bevy::math::Vec2::new(row.pos.x, row.pos.y), Some(node))
                }
                _ => return Err("rally target is not a point or a node".into()),
            };
            expected_orders.rally = Some(point);
            expected_orders.rally_node = node;
        }
        turts_mod_api::Behaviour::Move => {
            let point = match &order.target {
                turts_sim::OrderTargetSim::Point(point) => *point,
                turts_sim::OrderTargetSim::Unit(target_id) => {
                    let Some(target) = operation
                        .before
                        .raw_units
                        .iter()
                        .find(|unit| unit.unit_id == *target_id)
                    else {
                        return Err(format!(
                            "accepted Move for unit {unit_id} has a missing unit target"
                        ));
                    };
                    bevy::math::Vec2::new(target.pos.x, target.pos.y)
                }
                _ => {
                    return Err(format!(
                        "accepted Move for unit {unit_id} has an invalid target"
                    ));
                }
            };
            let plain_cleanup = order.queue == turts_sim::QueueMode::Replace
                && order.group == 0
                && order.units.len() == 1
                && matches!(order.target, turts_sim::OrderTargetSim::Point(_));
            if plain_cleanup {
                expected_orders = Default::default();
                expected_target = Some(clamped_audit_point(
                    &operation.before,
                    point,
                    audit_unit_radius(&operation.before, unit_id),
                ));
            } else if order.queue == turts_sim::QueueMode::Replace {
                expected_orders = turts_sim::UnitOrders {
                    current: Some(order_record(order)),
                    ..Default::default()
                };
                expected_target = Some(clamped_audit_point(
                    &operation.before,
                    point,
                    audit_unit_radius(&operation.before, unit_id),
                ));
            } else if before_orders.current.is_none()
                && before_target.is_none()
                && !operation
                    .before
                    .pending_movement_orders
                    .pending_member_counts
                    .contains_key(&unit_id)
            {
                expected_orders.current = Some(order_record(order));
                expected_target = Some(clamped_audit_point(
                    &operation.before,
                    point,
                    audit_unit_radius(&operation.before, unit_id),
                ));
            } else {
                expected_orders.queue.push_back(order_record(order));
            }
        }
        turts_mod_api::Behaviour::Stop => {
            crate::paid::validate_constructor_stop(operation, unit_id)?;
            expected_orders = Default::default();
            expected_target = None;
        }
        turts_mod_api::Behaviour::Hold => {
            if order.queue == turts_sim::QueueMode::Replace {
                expected_orders = turts_sim::UnitOrders {
                    current: Some(order_record(order)),
                    ..Default::default()
                };
                expected_target = None;
            } else {
                expected_orders.queue.push_back(order_record(order));
            }
        }
        turts_mod_api::Behaviour::Gather => {
            if order.queue == turts_sim::QueueMode::Replace {
                expected_orders = turts_sim::UnitOrders {
                    current: Some(order_record(order)),
                    ..Default::default()
                };
                expected_target = None;
            } else if before_orders.current.is_none()
                && before_target.is_none()
                && !operation
                    .before
                    .pending_movement_orders
                    .pending_member_counts
                    .contains_key(&unit_id)
            {
                expected_orders.current = Some(order_record(order));
                expected_target = None;
            } else {
                expected_orders.queue.push_back(order_record(order));
            }
        }
        turts_mod_api::Behaviour::Produce
        | turts_mod_api::Behaviour::CancelProduction
        | turts_mod_api::Behaviour::SetEnabled(_) => {}
        turts_mod_api::Behaviour::Attack => {
            let point = match &order.target {
                turts_sim::OrderTargetSim::Point(point) => Some(*point),
                turts_sim::OrderTargetSim::Unit(target_id) => {
                    let target = operation
                        .before
                        .raw_units
                        .iter()
                        .find(|unit| unit.unit_id == *target_id)
                        .ok_or_else(|| {
                            format!("accepted Attack for unit {unit_id} has a missing unit target")
                        })?;
                    let target_position = bevy::math::Vec2::new(target.pos.x, target.pos.y);
                    let goal =
                        audit_attack_goal(&operation.before, unit_id, target_position, *target_id)?;
                    goal.map(|point| bevy::math::Vec2::new(point.x, point.y))
                }
                _ => {
                    return Err(format!(
                        "accepted Attack for unit {unit_id} has an invalid target"
                    ));
                }
            };
            let target = point.map(|point| {
                clamped_audit_point(
                    &operation.before,
                    point,
                    audit_unit_radius(&operation.before, unit_id),
                )
            });
            let starts_now = order.queue == turts_sim::QueueMode::Replace
                || (before_orders.current.is_none()
                    && before_target.is_none()
                    && !operation
                        .before
                        .pending_movement_orders
                        .pending_member_counts
                        .contains_key(&unit_id));
            if order.queue == turts_sim::QueueMode::Replace {
                expected_orders = turts_sim::UnitOrders {
                    current: Some(order_record(order)),
                    ..Default::default()
                };
                expected_target = target;
            } else if starts_now {
                expected_orders.current = Some(order_record(order));
                expected_target = target;
            } else {
                expected_orders.queue.push_back(order_record(order));
            }
        }
        turts_mod_api::Behaviour::Remove => expected_orders = Default::default(),
        turts_mod_api::Behaviour::Construct => {
            unreachable!("Construct uses its complete independent state model")
        }
        // A repair order takes the same place in the orders as terrain work: it replaces the work of the
        // unit, or waits in the queue behind it (`apply.rs`, `Behaviour::Repair | TerrainWork | UnloadCargo`).
        turts_mod_api::Behaviour::TerrainWork
        | turts_mod_api::Behaviour::UnloadCargo
        | turts_mod_api::Behaviour::Repair => {
            let active = before_orders.current.is_some()
                || before_target.is_some()
                || operation
                    .before
                    .pending_movement_orders
                    .pending_member_counts
                    .contains_key(&unit_id);
            if order.queue == turts_sim::QueueMode::Append && active {
                if order.behaviour == turts_mod_api::Behaviour::UnloadCargo
                    && before_orders.current.as_ref().is_some_and(|current| {
                        current.behaviour == turts_mod_api::Behaviour::TerrainWork
                    })
                {
                    expected_orders.queue.push_front(
                        expected_orders
                            .current
                            .replace(order_record(order))
                            .unwrap(),
                    );
                    expected_target = None;
                } else {
                    expected_orders.queue.push_back(order_record(order));
                }
            } else {
                expected_orders = turts_sim::UnitOrders {
                    current: Some(order_record(order)),
                    ..Default::default()
                };
                expected_target = None;
            }
        }
        turts_mod_api::Behaviour::CancelConstruction
        | turts_mod_api::Behaviour::Surrender
        | turts_mod_api::Behaviour::UtilityRoute => {
            return Err(format!(
                "accepted order operation {} uses the behaviour {:?}, which has no replay rule yet",
                operation.operation_id, order.behaviour
            ));
        }
    }
    if crate::paid::has_repairer(&operation.before, unit_id) {
        // The accepted-player hook is a separate, independently modeled operation.
        expected_orders.repair_stopped = before_orders.repair_stopped;
    }
    if order.behaviour != turts_mod_api::Behaviour::SetRally
        && order.behaviour != turts_mod_api::Behaviour::Remove
    {
        expected_orders.rally = before_orders.rally;
    }
    if after_orders != expected_orders {
        return Err(format!(
            "accepted order operation {} for unit {unit_id} produced unexpected UnitOrders: expected {expected_orders:?}, actual {after_orders:?}",
            operation.operation_id
        ));
    }
    if order.behaviour != turts_mod_api::Behaviour::Remove
        && let (Some(before), Some(after)) = (
            operation
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == unit_id),
            operation
                .after
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == unit_id),
        )
        && before.pos != after.pos
    {
        return Err(format!(
            "Orders operation for unit {unit_id} moved its actor before Movement"
        ));
    }
    if order.behaviour != turts_mod_api::Behaviour::Remove
        && operation
            .before
            .units
            .iter()
            .find(|unit| unit.unit_id == unit_id)
            != operation
                .after
                .units
                .iter()
                .find(|unit| unit.unit_id == unit_id)
    {
        return Err(format!(
            "Orders operation for unit {unit_id} changed its public position/state view"
        ));
    }
    let replacing = order.queue == turts_sim::QueueMode::Replace
        || order.behaviour == turts_mod_api::Behaviour::Stop;
    let mut expected_pending = operation.before.pending_movement_orders.clone();
    let owner = operation
        .before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .map_or(0, |unit| unit.owner_slot);
    if replacing {
        expected_pending.cancel_units(owner, &[unit_id]);
    }
    if operation.after.pending_movement_orders != expected_pending {
        return Err(format!(
            "replacement order for unit {unit_id} did not cancel its pending movement membership exactly"
        ));
    }
    let mut expected_progress = operation.before.movement_progress.clone();
    if replacing {
        expected_progress.retain(|row| row.unit_id != unit_id);
    }
    if operation.after.movement_progress != expected_progress {
        return Err(format!(
            "replacement order for unit {unit_id} changed unexpected movement progress"
        ));
    }
    let mut expected_plain_progress = operation.before.plain_movement_progress.clone();
    if replacing
        && !(order.behaviour == turts_mod_api::Behaviour::Move
            && (order.group != 0 || order.units.len() > 1)
            && matches!(&order.target, turts_sim::OrderTargetSim::Point(_)))
    {
        expected_plain_progress.retain(|row| row.unit_id != unit_id);
    }
    if operation.after.plain_movement_progress != expected_plain_progress {
        return Err(format!(
            "replacement order for unit {unit_id} changed plain movement progress unexpectedly"
        ));
    }
    if operation.after.movement_pools != operation.before.movement_pools
        || operation.after.movement_dispatch != operation.before.movement_dispatch
    {
        return Err(format!(
            "order operation for unit {unit_id} changed scheduler or movement pool state"
        ));
    }
    if order.behaviour == turts_mod_api::Behaviour::Remove {
        if operation
            .after
            .raw_units
            .iter()
            .any(|unit| unit.unit_id == unit_id)
        {
            return Err(format!(
                "accepted Remove for unit {unit_id} retained the unit"
            ));
        }
    } else if after_target != expected_target {
        return Err(format!(
            "accepted order for unit {unit_id} produced an unexpected MoveTarget"
        ));
    }
    for old in &operation.before.unit_orders {
        if old.unit_id != unit_id && unit_orders_for(&operation.after, old.unit_id) != old.orders {
            return Err(format!(
                "order operation for unit {unit_id} changed unit {} orders",
                old.unit_id
            ));
        }
    }
    for old in &operation.before.raw_units {
        if old.unit_id != unit_id
            && operation
                .after
                .raw_units
                .iter()
                .find(|new| new.unit_id == old.unit_id)
                != Some(old)
        {
            return Err(format!(
                "order operation for unit {unit_id} changed unit {} movement",
                old.unit_id
            ));
        }
    }
    validate_legacy_gather_order_state(order, unit_id, &operation.before, &operation.after)?;
    validate_attack_weapon_target_reset(order, unit_id, &operation.before, &operation.after)?;
    validate_set_enabled_state(
        order,
        unit_id,
        &operation.before,
        &operation.after,
        &operation.events,
    )?;
    validate_immediate_economy_order(
        order,
        unit_id,
        &operation.before,
        &operation.after,
        &operation.events,
    )?;
    Ok(())
}

/// The automatic acquisition of a unit with an acquire capability (`turts_sim::economy::acquire`):
/// a unit with no order engages an enemy in reach, chases it inside its leash, and goes home
/// again. The operation of the phase `PostMovementOrders` writes the acquired target of the
/// unit, its move target, and the progress rows of its move. The audit checks the shape of the
/// change, as it does for the victory rule (`outcome.rs`): nothing else changes, no event is
/// made, a unit with an order of its own has its acquired target cleared and never set, and a
/// target that is set exists. Which enemy a unit picks is not decided here: the replay of the
/// match (`turts_server --replay`) reproduces it with a state hash.
/// `None`: the unit has no acquired target before or after the operation, so this is not such an
/// operation.
fn validate_acquire_transition(
    operation: &OperationAudit,
    unit_id: u32,
) -> Option<Result<(), String>> {
    let before_orders = unit_orders_for(&operation.before, unit_id);
    let after_orders = unit_orders_for(&operation.after, unit_id);
    if before_orders.acquired.is_none() && after_orders.acquired.is_none() {
        return None;
    }
    let has_order = before_orders.current.is_some() || !before_orders.queue.is_empty();
    if has_order && after_orders.acquired.is_some() {
        return Some(Err(format!(
            "operation {}: unit {unit_id} has an order of its own and was given an acquired target",
            operation.operation_id
        )));
    }
    if let Some(acquired) = after_orders.acquired
        && acquired.target != 0
        && !operation
            .before
            .raw_units
            .iter()
            .any(|unit| unit.unit_id == acquired.target)
    {
        return Some(Err(format!(
            "operation {}: unit {unit_id} acquired the absent unit {}",
            operation.operation_id, acquired.target
        )));
    }
    let mut expected = operation.before.clone();
    let mut orders = before_orders;
    orders.acquired = after_orders.acquired;
    store_audited_unit_orders(&mut expected, unit_id, orders);
    if let Err(error) = set_audit_move_target(
        &mut expected,
        unit_id,
        raw_move_target(&operation.after, unit_id),
    ) {
        return Some(Err(error));
    }
    // The move rows of the unit can only go away or stay: a new move has no row until it runs.
    expected
        .movement_progress
        .retain(|row| row.unit_id != unit_id || operation.after.movement_progress.contains(row));
    expected.plain_movement_progress.retain(|row| {
        row.unit_id != unit_id || operation.after.plain_movement_progress.contains(row)
    });
    if !operation.events.is_empty() || expected != operation.after {
        return Some(Err(format!(
            "acquisition operation {} for unit {unit_id} changed state beyond the acquired target, the move target and the move rows of the unit",
            operation.operation_id
        )));
    }
    Some(Ok(()))
}

fn validate_automatic_order_operation(
    operation: &OperationAudit,
    plain_identity: Option<&turts_sim::Order>,
    plain_candidate: Option<&PlainCandidateReplay>,
    plain_candidates: &BTreeMap<u32, PlainCandidateReplay>,
    legacy_pending_move_to: bool,
    pending_dispatch_members: &mut BTreeMap<(u8, u64), PendingDispatchReplay>,
    tick_start: &AuditState,
) -> Result<(), String> {
    if operation.phase == turts_sim::economy::transaction::AuditPhase::PostMovementOrders
        && operation.unit_id.is_some_and(|unit| {
            unit_orders_for(&operation.before, unit)
                .current
                .is_some_and(|order| order.behaviour == turts_mod_api::Behaviour::UnloadCargo)
        })
    {
        return Ok(());
    }
    let unit_id = operation.unit_id.ok_or_else(|| {
        format!(
            "automatic Orders operation {} omits its unit subject",
            operation.operation_id
        )
    })?;
    let actor = operation
        .before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .ok_or_else(|| format!("automatic Orders operation names absent unit {unit_id}"))?;
    let orders_before = unit_orders_for(&operation.before, unit_id);
    let mut orders_after = orders_before.clone();
    let tick = operation.before.economy.tick;
    let mut expected = operation.before.clone();
    let current = orders_before.current.clone();
    if current.as_ref().is_some_and(|order| {
        matches!(
            order.behaviour,
            turts_mod_api::Behaviour::TerrainWork | turts_mod_api::Behaviour::UnloadCargo
        )
    }) {
        if operation.before == operation.after {
            return Ok(());
        }
        let complete = match current.as_ref().unwrap().behaviour {
            turts_mod_api::Behaviour::TerrainWork => {
                crate::terrain::order_complete(&operation.before, current.as_ref().unwrap())?
            }
            turts_mod_api::Behaviour::UnloadCargo => operation
                .before
                .economy
                .inventories
                .iter()
                .find(|inventory| inventory.unit == unit_id)
                .is_some_and(|inventory| {
                    inventory
                        .items
                        .iter()
                        .all(|item| item.on_hand == item.reserved)
                }),
            _ => false,
        };
        if complete {
            orders_after.current = None;
            set_audit_move_target(&mut expected, unit_id, None)?;
            expected
                .movement_progress
                .retain(|row| row.unit_id != unit_id);
            expected
                .plain_movement_progress
                .retain(|row| row.unit_id != unit_id);
            expected
                .pending_movement_orders
                .cancel_units(actor.owner_slot, &[unit_id]);
            start_next_audited_order_if_not_pending(&mut expected, unit_id, &mut orders_after)?;
            store_audited_unit_orders(&mut expected, unit_id, orders_after);
            crate::terrain::reconcile_verified(&mut expected, &operation.after);
            if !operation.events.is_empty() || expected != operation.after {
                return Err("terrain completion differs from ordinary queue transition".into());
            }
            return Ok(());
        }
    }
    let actor_target_before = raw_move_target(&operation.before, unit_id);
    let actor_target_after = raw_move_target(&operation.after, unit_id);
    let plain_before = operation
        .before
        .plain_movement_progress
        .iter()
        .find(|row| row.unit_id == unit_id);
    // The order phase ends an order whose plain walk is found blocked before it looks at the sight or at
    // the behaviour of that order (`run_orders`, `plain_blocked`). The rules of the plain walk below model
    // that end, so the rules of an order on a unit do not apply to such an operation.
    let plain_block_unrecorded = plain_before.is_some_and(|row| {
        row.progress.activity == turts_sim::movement::MovementActivity::Blocked
            && !row.progress.failure_recorded
    });
    // A legal body can stop after projection fails in a crowded cohort. The
    // server acknowledges that terminal movement state before other behaviours.
    let cohort_blocked = operation.before.movement_progress.iter().any(|row| {
        row.unit_id == unit_id
            && row.progress.activity == turts_sim::movement::MovementActivity::Blocked
    }) && actor_target_before.is_none();
    if cohort_blocked && let Some(current) = current.as_ref() {
        orders_after.current = None;
        orders_after.last_failure = Some(turts_sim::OrderFailure {
            order: current.order.clone(),
            reason: turts_sim::RejectReason::Blocked,
            tick,
        });
        start_next_audited_order_if_not_pending(&mut expected, unit_id, &mut orders_after)?;
        store_audited_unit_orders(&mut expected, unit_id, orders_after);
        if !operation.events.is_empty() || expected != operation.after {
            return Err(format!(
                "cohort Blocked acknowledgement for unit {unit_id} differs from its independently modeled transition"
            ));
        }
        return Ok(());
    }

    if operation.phase == turts_sim::economy::transaction::AuditPhase::PostMovementOrders
        && let Some(result) = validate_acquire_transition(operation, unit_id)
    {
        return result;
    }

    // A repairer: its current repair order (an approach each tick), or the walk of an automatic repair.
    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders {
        if let Some(order) = current
            .as_ref()
            .filter(|order| order.behaviour == turts_mod_api::Behaviour::Repair)
            && let Some(result) =
                crate::repair_rules::validate_order_operation(operation, unit_id, order)
        {
            return result;
        }
        if let Some(result) = crate::repair_rules::validate_walk_operation(operation, unit_id) {
            return result;
        }
    }

    if operation.phase == turts_sim::economy::transaction::AuditPhase::PostMovementOrders
        && !current.as_ref().is_some_and(|order| {
            order.behaviour == turts_mod_api::Behaviour::Attack
                && matches!(order.target, turts_sim::OrderTargetSim::Point(_))
        })
    {
        return Err(format!(
            "post-movement order operation {} is not an Attack point pause",
            operation.operation_id
        ));
    }

    // Lost sight is not proof of death (`run_orders`, `visibility::validate_target`). A current order
    // that names a unit which the slot may not see in the Start basis of the tick ends with no
    // failure: its movement, its gather work and its acquired target go, and the next queued order
    // starts. The Start basis is the one that `SimSet::Orders` reads.
    // A dispatch of a pending group order (a deferred Replace) is an operation of its own: it
    // replaces the current order, whatever that is, and `validate_pending_movement_dispatch` models it.
    let pool_dispatch = is_movement_pool_member_dispatch_operation(operation);
    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
        && !pool_dispatch
        && !plain_block_unrecorded
        && let Some(order) = current.as_ref().filter(|order| {
            matches!(
                order.behaviour,
                turts_mod_api::Behaviour::Attack | turts_mod_api::Behaviour::Move
            ) && matches!(order.target, turts_sim::OrderTargetSim::Unit(_))
        })
        && let turts_sim::OrderTargetSim::Unit(target_id) = order.target
        && crate::sight::target_hidden_at_start(
            tick_start,
            &operation.before,
            actor.owner_slot,
            target_id,
        )?
    {
        orders_after.current = None;
        orders_after.last_failure = None;
        orders_after.acquired = None;
        set_audit_move_target(&mut expected, unit_id, None)?;
        expected
            .movement_progress
            .retain(|row| row.unit_id != unit_id);
        expected
            .plain_movement_progress
            .retain(|row| row.unit_id != unit_id);
        expected
            .pending_movement_orders
            .cancel_units(actor.owner_slot, &[unit_id]);
        clear_audit_gather(&mut expected, unit_id);
        start_next_audited_order(&mut expected, unit_id, &mut orders_after)?;
        store_audited_unit_orders(&mut expected, unit_id, orders_after);
        if !operation.events.is_empty() || expected != operation.after {
            let differences = match (
                serde_json::to_value(&expected),
                serde_json::to_value(&operation.after),
            ) {
                (Ok(left), Ok(right)) => format!("{:?}", audit_differences(&left, &right, "")),
                _ => String::from("the states cannot be encoded"),
            };
            return Err(format!(
                "automatic Orders operation {} differs from the order end for a target that the slot does not see (differing paths {differences})",
                operation.operation_id
            ));
        }
        return Ok(());
    }

    let settled_plain = operation
        .before
        .plain_movement_progress
        .iter()
        .find(|row| row.unit_id == unit_id)
        .is_some_and(|row| {
            row.progress.activity == turts_sim::movement::MovementActivity::Resting
                && (row.progress.claim_count > 0
                    || row.progress.slot != row.progress.original_point)
                && actor_target_before.is_none()
                && row.progress.slot == bevy::math::Vec2::new(actor.pos.x, actor.pos.y)
        });
    let gathering = operation.before.raw_orders.iter().any(|row| {
        row.unit == unit_id
            && matches!(
                row.stage,
                turts_sim::GatherStage::MovingToNode | turts_sim::GatherStage::MovingToReceiver
            )
    });
    let unit_follow = current.as_ref().is_some_and(|order| {
        matches!(
            order.behaviour,
            turts_mod_api::Behaviour::Move | turts_mod_api::Behaviour::Attack
        ) && matches!(order.target, turts_sim::OrderTargetSim::Unit(_))
    });
    if settled_plain && !gathering && !unit_follow && operation.events.is_empty() {
        let mut cleanup = operation.before.clone();
        cleanup
            .plain_movement_progress
            .retain(|row| row.unit_id != unit_id);
        if cleanup == operation.after {
            return Ok(());
        }
    }

    if !pool_dispatch
        && !plain_block_unrecorded
        && let Some(order) = current.as_ref().filter(|order| {
            order.behaviour == turts_mod_api::Behaviour::Attack
                && matches!(order.target, turts_sim::OrderTargetSim::Unit(_))
        })
    {
        let turts_sim::OrderTargetSim::Unit(target_id) = order.target else {
            unreachable!()
        };
        let target = operation
            .before
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == target_id);
        let weapon = operation
            .before
            .raw_weapons
            .iter()
            .find(|weapon| weapon.unit == unit_id);
        let fired = weapon.is_some_and(|weapon| weapon.ordered_target_fired == Some(target_id));
        match target {
            None => {
                orders_after.current = None;
                if !fired {
                    orders_after.last_failure = Some(turts_sim::OrderFailure {
                        order: order.order.clone(),
                        reason: turts_sim::RejectReason::TargetGone,
                        tick,
                    });
                }
                set_audit_move_target(&mut expected, unit_id, None)?;
                expected
                    .movement_progress
                    .retain(|row| row.unit_id != unit_id);
                expected
                    .plain_movement_progress
                    .retain(|row| row.unit_id != unit_id);
                if !expected
                    .pending_movement_orders
                    .pending_member_counts
                    .contains_key(&unit_id)
                {
                    start_next_audited_order(&mut expected, unit_id, &mut orders_after)?;
                }
            }
            Some(target) => {
                let point = bevy::math::Vec2::new(target.pos.x, target.pos.y);
                let can_move = operation
                    .before
                    .unit_types
                    .iter()
                    .find(|kind| kind.type_id == actor.unit_type)
                    .is_some_and(|kind| kind.movement_speed.is_some());
                let goal = audit_attack_goal(&operation.before, unit_id, point, target.unit_id)?;
                match goal {
                    Some(_) if !can_move => {
                        orders_after.current = None;
                        orders_after.last_failure = Some(turts_sim::OrderFailure {
                            order: order.order.clone(),
                            reason: turts_sim::RejectReason::OutOfRange,
                            tick,
                        });
                        if !expected
                            .pending_movement_orders
                            .pending_member_counts
                            .contains_key(&unit_id)
                        {
                            start_next_audited_order(&mut expected, unit_id, &mut orders_after)?;
                        }
                    }
                    Some(goal) if actor_target_before.as_ref() != Some(&goal) => {
                        expected
                            .movement_progress
                            .retain(|row| row.unit_id != unit_id);
                        expected
                            .plain_movement_progress
                            .retain(|row| row.unit_id != unit_id);
                        set_audit_move_target(&mut expected, unit_id, Some(goal))?;
                    }
                    None if actor_target_before.is_some() => {
                        set_audit_move_target(&mut expected, unit_id, None)?;
                        expected
                            .movement_progress
                            .retain(|row| row.unit_id != unit_id);
                        expected
                            .plain_movement_progress
                            .retain(|row| row.unit_id != unit_id);
                    }
                    _ => {
                        return Err(format!(
                            "automatic Orders operation {} records no Attack pursuit transition for unit {unit_id}",
                            operation.operation_id
                        ));
                    }
                }
            }
        }
        store_audited_unit_orders(&mut expected, unit_id, orders_after);
        if !operation.events.is_empty() || expected != operation.after {
            let differences = match (
                serde_json::to_value(&expected),
                serde_json::to_value(&operation.after),
            ) {
                (Ok(left), Ok(right)) => format!("{:?}", audit_differences(&left, &right, "")),
                _ => String::from("the states cannot be encoded"),
            };
            return Err(format!(
                "automatic Orders operation {} changed state beyond the independently modeled Attack Unit transition (events {}, differing paths {differences})",
                operation.operation_id,
                operation.events.len()
            ));
        }
        return Ok(());
    }

    let attack_point_schedule_transition = is_movement_pool_member_dispatch_operation(operation)
        || queued_capacity_failure_span(operation)?.is_some()
        || operation
            .after
            .pending_movement_orders
            .queues
            .values()
            .flat_map(|queue| queue.iter())
            .any(|request| {
                request.unit_ids.contains(&unit_id)
                    && !operation
                        .before
                        .pending_movement_orders
                        .queues
                        .values()
                        .flat_map(|queue| queue.iter())
                        .any(|before_request| before_request == request)
            })
        // A later member of a group whose request the operation of the first member
        // queued: its move target goes away while it waits for the dispatch.
        || (actor_target_before.is_some()
            && actor_target_after.is_none()
            && operation
                .before
                .pending_movement_orders
                .queues
                .values()
                .flat_map(|queue| queue.iter())
                .any(|request| request.unit_ids.contains(&unit_id)));
    if (!attack_point_schedule_transition
        || operation.phase == turts_sim::economy::transaction::AuditPhase::PostMovementOrders)
        && let Some(order) = current.as_ref().filter(|order| {
            order.behaviour == turts_mod_api::Behaviour::Attack
                && matches!(order.target, turts_sim::OrderTargetSim::Point(_))
        })
    {
        let turts_sim::OrderTargetSim::Point(point) = order.target else {
            unreachable!()
        };
        let point_world = turts_mod_api::WorldPos {
            x: point.x,
            y: point.y,
        };
        let engage = operation
            .before
            .catalog
            .as_ref()
            .and_then(|catalog| {
                catalog
                    .order_definitions
                    .iter()
                    .find(|definition| definition.id == order.order)
            })
            .and_then(|definition| definition.engage);
        let target_in_range = audit_attack_point_target_in_range(&operation.before, unit_id)?;
        match (actor_target_before.as_ref(), actor_target_after.as_ref()) {
            (Some(_), None)
                if operation.phase
                    == turts_sim::economy::transaction::AuditPhase::PostMovementOrders
                    && engage == Some(turts_mod_api::EngagePolicy::StopAndFire)
                    && target_in_range =>
            {
                set_audit_move_target(&mut expected, unit_id, None)?;
            }
            (None, Some(after))
                if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                    && engage == Some(turts_mod_api::EngagePolicy::StopAndFire)
                    && !target_in_range =>
            {
                let progress = operation
                    .before
                    .movement_progress
                    .iter()
                    .find(|row| row.unit_id == unit_id);
                let resume = progress
                    .map(|row| row.progress.slot)
                    .unwrap_or_else(|| bevy::math::Vec2::new(point_world.x, point_world.y));
                let expected_target = clamped_audit_point(
                    &operation.before,
                    resume,
                    audit_unit_radius(&operation.before, unit_id),
                );
                if after != &expected_target {
                    return Err(format!(
                        "Attack-move resume for unit {unit_id} did not restore its audited slot"
                    ));
                }
                set_audit_move_target(&mut expected, unit_id, Some(expected_target))?;
            }
            (None, None)
                if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                    && !target_in_range =>
            {
                let progress = operation
                    .before
                    .movement_progress
                    .iter()
                    .find(|row| row.unit_id == unit_id);
                let point_vec = bevy::math::Vec2::new(point_world.x, point_world.y);
                let arrived = progress.is_some_and(|row| {
                    row.progress.activity == turts_sim::movement::MovementActivity::Resting
                        && actor.pos.x == row.progress.slot.x
                        && actor.pos.y == row.progress.slot.y
                }) || (progress.is_none()
                    && actor.pos.x == point_vec.x
                    && actor.pos.y == point_vec.y);
                let blocked = progress.is_some_and(|row| {
                    row.progress.activity == turts_sim::movement::MovementActivity::Blocked
                });
                if arrived || blocked {
                    orders_after.current = None;
                    if blocked {
                        orders_after.last_failure = Some(turts_sim::OrderFailure {
                            order: order.order.clone(),
                            reason: turts_sim::RejectReason::Blocked,
                            tick,
                        });
                    }
                    if !expected
                        .pending_movement_orders
                        .pending_member_counts
                        .contains_key(&unit_id)
                    {
                        start_next_audited_order(&mut expected, unit_id, &mut orders_after)?;
                    }
                } else if engage == Some(turts_mod_api::EngagePolicy::StopAndFire) {
                    let resume = progress.map_or(point_vec, |row| row.progress.slot);
                    let expected_target = clamped_audit_point(
                        &operation.before,
                        resume,
                        audit_unit_radius(&operation.before, unit_id),
                    );
                    set_audit_move_target(&mut expected, unit_id, Some(expected_target))?;
                } else {
                    return Err(format!(
                        "Attack point operation for unit {unit_id} has no arrival or engagement transition"
                    ));
                }
            }
            _ => {
                return Err(format!(
                    "automatic Attack point operation {} has no valid pause, resume, completion or failure transition for unit {unit_id} (phase {:?}, target {:?} to {:?}, in range {target_in_range})",
                    operation.operation_id,
                    operation.phase,
                    actor_target_before,
                    actor_target_after
                ));
            }
        }
        store_audited_unit_orders(&mut expected, unit_id, orders_after);
        if !operation.events.is_empty() || expected != operation.after {
            return Err(format!(
                "automatic Attack point operation {} differs from its independently modeled transition",
                operation.operation_id
            ));
        }
        return Ok(());
    }

    let admitted_request = operation
        .after
        .pending_movement_orders
        .queues
        .values()
        .flat_map(|queue| queue.iter())
        .find(|request| request.unit_ids.contains(&unit_id));
    let newly_admitted_request = admitted_request.filter(|after_request| {
        !operation
            .before
            .pending_movement_orders
            .queues
            .values()
            .flat_map(|queue| queue.iter())
            .any(|before_request| before_request == *after_request)
    });
    let pending_before = operation
        .before
        .pending_movement_orders
        .queues
        .values()
        .flat_map(|queue| queue.iter())
        .find(|request| request.unit_ids.contains(&unit_id));
    let recorded_orders_after = unit_orders_for(&operation.after, unit_id);
    let prior_plain_failure_ack = plain_before.is_some_and(|before| {
        plain_block_unrecorded
            && operation
                .after
                .pending_movement_orders
                .pending_member_counts
                .contains_key(&unit_id)
            && operation
                .after
                .plain_movement_progress
                .iter()
                .find(|row| row.unit_id == unit_id)
                .is_some_and(|after| {
                    after.progress.original_point == before.progress.original_point
                        && after.progress.slot == before.progress.slot
                        && after.progress.pool_slots == before.progress.pool_slots
                        && after.progress.claim_count == before.progress.claim_count
                        && after.progress.activity == turts_sim::movement::MovementActivity::Blocked
                        && after.progress.failure_recorded
                })
    });
    if let Some(candidate) = plain_candidate
        && actor_target_before
            .as_ref()
            .is_some_and(|target| target.x == candidate.point.x && target.y == candidate.point.y)
        && operation
            .after
            .pending_movement_orders
            .pending_member_counts
            .contains_key(&unit_id)
        && !operation
            .before
            .pending_movement_orders
            .pending_member_counts
            .contains_key(&unit_id)
    {
        return validate_plain_candidate_promotion(
            operation,
            unit_id,
            candidate,
            plain_candidates,
            &mut expected,
        );
    }
    let gather_approaching = matches!(
        operation
            .before
            .raw_orders
            .iter()
            .find(|order| order.unit == unit_id)
            .map(|order| order.stage),
        Some(
            turts_sim::economy::gather::GatherStage::MovingToNode
                | turts_sim::economy::gather::GatherStage::MovingToReceiver
        )
    );
    let blocked_trip = plain_before.is_some_and(|row| {
        plain_block_unrecorded
            || (row.progress.activity == turts_sim::movement::MovementActivity::Resting
                && (row.progress.claim_count > 0
                    || row.progress.slot != row.progress.original_point))
    });
    if blocked_trip && gather_approaching {
        // M2 design 5 and ruling O16: a blocked gather trip waits and keeps its order, its
        // cargo and its cycle; only the plain movement state ends.
        expected
            .plain_movement_progress
            .retain(|row| row.unit_id != unit_id);
        set_audit_move_target(&mut expected, unit_id, None)?;
        let waiting = turts_sim::economy::gather::GatherStage::Waiting {
            reason: turts_sim::economy::gather::WaitReason::Blocked,
        };
        if let Some(raw) = expected
            .raw_orders
            .iter_mut()
            .find(|entry| entry.unit == unit_id)
        {
            raw.stage = waiting;
            raw.receiver = None;
            raw.rate_carry = 0;
        }
        if let Some(public) = expected
            .economy
            .orders
            .iter_mut()
            .find(|entry| entry.unit == unit_id)
        {
            public.stage = waiting;
            public.receiver = None;
        }
        if expected != operation.after {
            return Err(format!(
                "blocked gather trip of unit {unit_id} differs from its independently replayed wait"
            ));
        }
        return Ok(());
    }
    let plain_removed = plain_before.is_some()
        && !operation
            .after
            .plain_movement_progress
            .iter()
            .any(|row| row.unit_id == unit_id);
    if plain_removed {
        let progress = &plain_before.expect("checked above").progress;
        let gather_stage = operation
            .before
            .raw_orders
            .iter()
            .find(|order| order.unit == unit_id)
            .map(|order| order.stage);
        let gather_reached = matches!(
            gather_stage,
            Some(
                turts_sim::economy::gather::GatherStage::Gathering
                    | turts_sim::economy::gather::GatherStage::Unloading
            )
        ) && gather_stage.is_some_and(|stage| {
            audit_gather_interaction_reached(&operation.before, unit_id, stage)
        });
        let endpoint_changed = progress
            .gather_goal
            .is_some_and(|goal| Some(goal) != audit_plain_gather_goal(&operation.before, unit_id));
        let completed_fallback = progress.activity
            == turts_sim::movement::MovementActivity::Resting
            && (progress.claim_count > 0 || progress.slot != progress.original_point);
        if let Some(order) = current.as_ref().filter(|order| {
            order.behaviour == turts_mod_api::Behaviour::Move
                && matches!(order.target, turts_sim::OrderTargetSim::Unit(_))
        }) {
            let turts_sim::OrderTargetSim::Unit(target_id) = order.target else {
                unreachable!()
            };
            let mut expected = operation.before.clone();
            expected
                .plain_movement_progress
                .retain(|row| row.unit_id != unit_id);
            match operation
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == target_id)
            {
                None => {
                    set_audit_move_target(&mut expected, unit_id, None)?;
                    expected
                        .movement_progress
                        .retain(|row| row.unit_id != unit_id);
                    orders_after.current = None;
                    orders_after.last_failure = Some(turts_sim::OrderFailure {
                        order: order.order.clone(),
                        reason: turts_sim::RejectReason::TargetGone,
                        tick,
                    });
                    clear_audited_gather_cycle(&mut expected, unit_id)?;
                    start_next_audited_order_if_not_pending(
                        &mut expected,
                        unit_id,
                        &mut orders_after,
                    )?;
                }
                Some(target) => {
                    let goal = clamped_audit_point(
                        &operation.before,
                        bevy::math::Vec2::new(target.pos.x, target.pos.y),
                        audit_unit_radius(&operation.before, unit_id),
                    );
                    if completed_fallback
                        && progress.original_point.x == goal.x
                        && progress.original_point.y == goal.y
                        && progress.slot == bevy::math::Vec2::new(actor.pos.x, actor.pos.y)
                        && raw_move_target(&operation.before, unit_id).is_none()
                        && !operation
                            .before
                            .physical_escapes
                            .iter()
                            .any(|escape| escape.unit_id == unit_id)
                    {
                        set_audit_move_target(&mut expected, unit_id, None)?;
                        orders_after.current = None;
                        start_next_audited_order_if_not_pending(
                            &mut expected,
                            unit_id,
                            &mut orders_after,
                        )?;
                    } else if progress.original_point.x != goal.x
                        || progress.original_point.y != goal.y
                    {
                        set_audit_move_target(&mut expected, unit_id, Some(goal))?;
                    } else {
                        return Err(format!(
                            "Orders operation {} removed active Unit-follow fallback without reaching or changing its live goal",
                            operation.operation_id
                        ));
                    }
                }
            }
            store_audited_unit_orders(&mut expected, unit_id, orders_after);
            if !operation.events.is_empty() || expected != operation.after {
                return Err(format!(
                    "Orders operation {} changed state beyond the independently modeled Unit-follow fallback transition",
                    operation.operation_id
                ));
            }
            return Ok(());
        }
        let still_approaching = matches!(
            gather_stage,
            Some(
                turts_sim::economy::gather::GatherStage::MovingToNode
                    | turts_sim::economy::gather::GatherStage::MovingToReceiver
            )
        );
        if !(gather_reached || endpoint_changed || (completed_fallback && !still_approaching)) {
            return Err(format!(
                "Orders operation {} removed plain movement progress without a completed fallback, reached Gather interaction, or changed endpoint",
                operation.operation_id
            ));
        }
        expected
            .plain_movement_progress
            .retain(|row| row.unit_id != unit_id);
        if !operation.events.is_empty() || expected != operation.after {
            return Err(format!(
                "Orders operation {} changed state beyond the independent plain fallback completion",
                operation.operation_id
            ));
        }
        return Ok(());
    }
    if let Some(order) = current.as_ref().filter(|order| {
        matches!(
            order.behaviour,
            turts_mod_api::Behaviour::Move | turts_mod_api::Behaviour::Attack
        ) && matches!(order.target, turts_sim::OrderTargetSim::Point(_))
    }) && recorded_orders_after
        .last_failure
        .as_ref()
        .is_some_and(|failure| {
            failure.reason == turts_sim::RejectReason::RateLimited
                && orders_before.last_failure.as_ref() != Some(failure)
        })
    {
        let span = queued_capacity_failure_span(operation)?
            .ok_or("rate-limited queued movement has no complete group-failure span")?;
        return validate_queued_movement_capacity_failure(
            operation,
            unit_id,
            order,
            span.slot,
            span.group,
            span.pending_units,
            span.unit_ids.len(),
        );
    }
    if !prior_plain_failure_ack
        && let Some(request) = pending_before
        && request.plain
        && request.member_orders.is_empty()
        && request.order.is_none()
        && operation.after.plain_movement_progress.iter().any(|row| {
            row.unit_id == unit_id
                && row.progress.activity == turts_sim::movement::MovementActivity::Blocked
                && row.progress.failure_recorded
        })
    {
        validate_pending_movement_failure(operation, unit_id, request, tick_start, &mut expected)?;
        return Ok(());
    }
    if !prior_plain_failure_ack
        && let Some(request) = pending_before
        && recorded_orders_after
            .last_failure
            .as_ref()
            .is_some_and(|failure| orders_before.last_failure.as_ref() != Some(failure))
    {
        match recorded_orders_after.last_failure.as_ref().unwrap().reason {
            turts_sim::RejectReason::Blocked => {
                validate_pending_movement_failure(
                    operation,
                    unit_id,
                    request,
                    tick_start,
                    &mut expected,
                )?;
                return Ok(());
            }
            turts_sim::RejectReason::TargetGone => {
                validate_pending_target_gone(operation, unit_id, request, &mut expected)?;
                return Ok(());
            }
            _ => {}
        }
    }
    let plain_failure_pending = plain_before.is_some_and(|row| {
        plain_block_unrecorded
            || (row.progress.activity == turts_sim::movement::MovementActivity::Resting
                && (row.progress.claim_count > 0
                    || row.progress.slot != row.progress.original_point)
                && matches!(
                    operation
                        .before
                        .raw_orders
                        .iter()
                        .find(|order| order.unit == unit_id)
                        .map(|order| order.stage),
                    Some(
                        turts_sim::economy::gather::GatherStage::MovingToNode
                            | turts_sim::economy::gather::GatherStage::MovingToReceiver
                    )
                ))
    });
    if plain_failure_pending {
        let Some(progress) = expected
            .plain_movement_progress
            .iter_mut()
            .find(|row| row.unit_id == unit_id)
        else {
            return Err(format!(
                "plain movement Blocked acknowledgement for unit {unit_id} lost its progress row"
            ));
        };
        progress.progress.activity = turts_sim::movement::MovementActivity::Blocked;
        progress.progress.failure_recorded = true;
        let failure_order = current
            .as_ref()
            .map(|order| order.order.clone())
            .or_else(|| plain_identity.map(|order| order.order.clone()));
        let has_queue = !orders_before.queue.is_empty();
        if let Some(order) = failure_order {
            orders_after.current = None;
            orders_after.last_failure = Some(turts_sim::OrderFailure {
                order,
                reason: turts_sim::RejectReason::Blocked,
                tick,
            });
        }
        clear_audited_gather_cycle(&mut expected, unit_id)?;
        if current.is_some() || has_queue {
            start_next_audited_order_if_not_pending(&mut expected, unit_id, &mut orders_after)?;
        }
        store_audited_unit_orders(&mut expected, unit_id, orders_after);
        if expected != operation.after {
            return Err(format!(
                "plain movement Blocked acknowledgement for unit {unit_id} differs from its independently replayed transition"
            ));
        }
        return Ok(());
    }
    if actor_target_before.is_some()
        && actor_target_after.is_none()
        && let Some(admitted_request) = newly_admitted_request
    {
        validate_queued_movement_admission(operation, unit_id, admitted_request)?;
        return Ok(());
    }
    if is_movement_pool_member_dispatch_operation(operation) {
        validate_pending_movement_dispatch(
            operation,
            unit_id,
            plain_candidates,
            legacy_pending_move_to,
            pending_dispatch_members,
            tick_start,
            &mut expected,
        )?;
        return Ok(());
    }

    match current {
        Some(order)
            if order.behaviour == turts_mod_api::Behaviour::Move
                && let turts_sim::OrderTargetSim::Unit(target_id) = order.target =>
        {
            let target = operation
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == target_id);
            match target {
                None => {
                    orders_after.current = None;
                    orders_after.last_failure = Some(turts_sim::OrderFailure {
                        order: order.order.clone(),
                        reason: turts_sim::RejectReason::TargetGone,
                        tick,
                    });
                    set_audit_move_target(&mut expected, unit_id, None)?;
                    expected
                        .movement_progress
                        .retain(|row| row.unit_id != unit_id);
                    expected
                        .plain_movement_progress
                        .retain(|row| row.unit_id != unit_id);
                    clear_audited_gather_cycle(&mut expected, unit_id)?;
                    start_next_audited_order_if_not_pending(
                        &mut expected,
                        unit_id,
                        &mut orders_after,
                    )?;
                }
                Some(target) => {
                    let goal = clamped_audit_point(
                        &operation.before,
                        bevy::math::Vec2::new(target.pos.x, target.pos.y),
                        audit_unit_radius(&operation.before, unit_id),
                    );
                    let goal_vec = bevy::math::Vec2::new(goal.x, goal.y);
                    let actor_position = bevy::math::Vec2::new(actor.pos.x, actor.pos.y);
                    let cohort_progress = operation
                        .before
                        .movement_progress
                        .iter()
                        .find(|row| row.unit_id == unit_id);
                    let cohort_goal = cohort_progress
                        .and_then(|row| row.progress.follow_origin)
                        .filter(|origin| origin.target_unit_id == target_id)
                        .map(|origin| origin.goal)
                        .or_else(|| {
                            cohort_progress.and_then(|row| {
                                operation
                                    .before
                                    .movement_pools
                                    .iter()
                                    .find(|pool| pool.pool_id == row.progress.pool_id)
                                    .map(|pool| pool.point)
                            })
                        });
                    let plain_progress = operation
                        .before
                        .plain_movement_progress
                        .iter()
                        .find(|row| row.unit_id == unit_id);
                    let physical_escape_active = operation
                        .before
                        .physical_escapes
                        .iter()
                        .any(|escape| escape.unit_id == unit_id);
                    let cohort_fallback_reached = cohort_progress.is_some_and(|row| {
                        cohort_goal == Some(goal_vec)
                            && row.progress.activity
                                == turts_sim::movement::MovementActivity::Resting
                            && row.progress.slot == actor_position
                            && actor_target_before.is_none()
                            && !physical_escape_active
                    });
                    let plain_fallback_reached = plain_progress.is_some_and(|row| {
                        row.progress.original_point == goal_vec
                            && row.progress.activity
                                == turts_sim::movement::MovementActivity::Resting
                            && row.progress.slot == actor_position
                            && actor_target_before.is_none()
                            && !physical_escape_active
                    });
                    if (actor_position == goal_vec && !physical_escape_active)
                        || cohort_fallback_reached
                        || plain_fallback_reached
                    {
                        orders_after.current = None;
                        set_audit_move_target(&mut expected, unit_id, None)?;
                        if cohort_progress.is_some() {
                            expected
                                .movement_progress
                                .retain(|row| row.unit_id != unit_id);
                        }
                        if plain_progress.is_some() {
                            expected
                                .plain_movement_progress
                                .retain(|row| row.unit_id != unit_id);
                        }
                        start_next_audited_order_if_not_pending(
                            &mut expected,
                            unit_id,
                            &mut orders_after,
                        )?;
                    } else {
                        let same_cohort_goal = cohort_progress.is_some_and(|row| {
                            row.progress.follow_origin.is_some_and(|origin| {
                                origin.target_unit_id == target_id && origin.goal == goal_vec
                            }) || (row.progress.follow_origin.is_none()
                                && cohort_goal == Some(goal_vec))
                        });
                        let same_plain_goal = plain_progress
                            .is_some_and(|row| row.progress.original_point == goal_vec);
                        if same_cohort_goal || same_plain_goal {
                            return Err(format!(
                                "automatic Orders operation for unit {unit_id} records an unchanged follow target"
                            ));
                        }
                        expected
                            .movement_progress
                            .retain(|row| row.unit_id != unit_id);
                        expected
                            .plain_movement_progress
                            .retain(|row| row.unit_id != unit_id);
                        set_audit_move_target(&mut expected, unit_id, Some(goal))?;
                    }
                }
            }
        }
        Some(order)
            if order.behaviour == turts_mod_api::Behaviour::Move
                && matches!(order.target, turts_sim::OrderTargetSim::Point(_))
                && actor.move_target.is_none() =>
        {
            orders_after.current = None;
            start_next_audited_order_if_not_pending(&mut expected, unit_id, &mut orders_after)?;
        }
        Some(order)
            if order.behaviour == turts_mod_api::Behaviour::Gather
                && let turts_sim::OrderTargetSim::Node(node) = order.target
                && operation
                    .before
                    .nodes
                    .iter()
                    .any(|entry| entry.id == node && entry.remaining == 0)
                && !audited_gather_delivers_cargo(&operation.before, unit_id) =>
        {
            orders_after.current = None;
            orders_after.last_failure = Some(turts_sim::OrderFailure {
                order: order.order,
                reason: turts_sim::RejectReason::NodeDepleted,
                tick,
            });
            clear_audited_gather_cycle(&mut expected, unit_id)?;
            start_next_audited_order_if_not_pending(&mut expected, unit_id, &mut orders_after)?;
        }
        None if !orders_before.queue.is_empty() && actor.move_target.is_none() => {
            start_next_audited_order_if_not_pending(&mut expected, unit_id, &mut orders_after)?;
        }
        // A later member of a group whose request the operation of the first member queued
        // in this tick: its move target goes away while it waits for the dispatch.
        Some(order)
            if matches!(
                order.behaviour,
                turts_mod_api::Behaviour::Move | turts_mod_api::Behaviour::Attack
            ) && matches!(order.target, turts_sim::OrderTargetSim::Point(_))
                && actor.move_target.is_some()
                && actor_target_after.is_none()
                && pending_before.is_some_and(|request| request.accepted_tick == tick) =>
        {
            set_audit_move_target(&mut expected, unit_id, None)?;
        }
        _ => {
            return Err(format!(
                "automatic Orders operation {} for unit {unit_id} has no valid completion, failure or queued-start transition (current {:?}, queue {}, target {:?}, pending {}, progress {}, dispatch tick {:?}/used {})",
                operation.operation_id,
                current
                    .as_ref()
                    .map(|order| (&order.order, order.behaviour, &order.target)),
                orders_before.queue.len(),
                actor_target_before,
                pending_before.is_some(),
                operation
                    .before
                    .movement_progress
                    .iter()
                    .any(|row| row.unit_id == unit_id),
                operation.before.movement_dispatch.tick,
                operation.before.movement_dispatch.used,
            ));
        }
    }

    store_audited_unit_orders(&mut expected, unit_id, orders_after);
    if !operation.events.is_empty() {
        return Err(format!(
            "automatic Orders operation for unit {unit_id} emitted an economy event"
        ));
    }
    if expected != operation.after {
        return Err(format!(
            "automatic Orders operation for unit {unit_id} differs from its independently modeled transition (target {:?}->{:?}, orders {:?}->{:?}, pending {:?}->{:?}, progress {:?}->{:?})",
            raw_move_target(&operation.before, unit_id),
            raw_move_target(&operation.after, unit_id),
            unit_orders_for(&operation.before, unit_id),
            unit_orders_for(&operation.after, unit_id),
            operation.before.pending_movement_orders,
            operation.after.pending_movement_orders,
            operation.before.movement_progress,
            operation.after.movement_progress
        ));
    }
    Ok(())
}

fn validate_queued_movement_capacity_failure(
    operation: &OperationAudit,
    unit_id: u32,
    failed_order: &turts_sim::Order,
    original_slot: u8,
    original_group: u32,
    original_pending_units: usize,
    original_group_len: usize,
) -> Result<(), String> {
    let actor = operation
        .before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .ok_or_else(|| format!("rate-limited queued Move names absent unit {unit_id}"))?;
    let pending = operation
        .before
        .pending_movement_orders
        .pending_units
        .get(&actor.owner_slot)
        .copied()
        .unwrap_or_default();
    if actor.owner_slot != original_slot
        || failed_order.group != original_group
        || pending != original_pending_units
        || pending.saturating_add(original_group_len) <= 16_384
    {
        return Err(format!(
            "queued Move for unit {unit_id} was marked RateLimited without its original whole-group capacity refusal"
        ));
    }
    if unit_orders_for(&operation.before, unit_id).current.as_ref() != Some(failed_order) {
        return Err(format!(
            "queued RateLimited failure for unit {unit_id} does not preserve its accepted order identity"
        ));
    }
    let mut expected = operation.before.clone();
    set_audit_move_target(&mut expected, unit_id, None)?;
    expected
        .movement_progress
        .retain(|progress| progress.unit_id != unit_id);
    expected
        .plain_movement_progress
        .retain(|progress| progress.unit_id != unit_id);
    let mut orders = unit_orders_for(&expected, unit_id);
    orders.current = None;
    orders.last_failure = Some(turts_sim::OrderFailure {
        order: failed_order.order.clone(),
        reason: turts_sim::RejectReason::RateLimited,
        tick: operation.before.economy.tick,
    });
    clear_audited_gather_cycle(&mut expected, unit_id)?;
    start_next_audited_order_if_not_pending(&mut expected, unit_id, &mut orders)?;
    store_audited_unit_orders(&mut expected, unit_id, orders);
    if !operation.events.is_empty() {
        return Err(format!(
            "rate-limited queued Move for unit {unit_id} emitted an economy event"
        ));
    }
    if expected != operation.after {
        return Err(format!(
            "rate-limited queued Move for unit {unit_id} differs from the independent atomic failure and queue-continuation transition"
        ));
    }
    Ok(())
}

fn queued_capacity_failure_span(
    operation: &OperationAudit,
) -> Result<Option<ActiveQueuedCapacityFailureSpan>, String> {
    let Some(unit_id) = operation.unit_id else {
        return Ok(None);
    };
    let after_failure = unit_orders_for(&operation.after, unit_id).last_failure;
    let fresh_failure = after_failure.as_ref().is_some_and(|failure| {
        failure.reason == turts_sim::RejectReason::RateLimited
            && unit_orders_for(&operation.before, unit_id)
                .last_failure
                .as_ref()
                != Some(failure)
    });
    if !fresh_failure {
        return Ok(None);
    }
    let Some(order) = unit_orders_for(&operation.before, unit_id).current else {
        return Ok(None);
    };
    let turts_sim::OrderTargetSim::Point(_) = order.target else {
        return Ok(None);
    };
    if !matches!(
        order.behaviour,
        turts_mod_api::Behaviour::Move | turts_mod_api::Behaviour::Attack
    ) {
        return Ok(None);
    }
    let Some(actor) = operation
        .before
        .raw_units
        .binary_search_by_key(&unit_id, |unit| unit.unit_id)
        .ok()
        .map(|index| &operation.before.raw_units[index])
    else {
        return Err(format!(
            "queued RateLimited failure names absent unit {unit_id}"
        ));
    };
    let mut member_orders = BTreeMap::new();
    for raw in &operation.before.raw_units {
        if raw.owner_slot != actor.owner_slot
            || operation
                .before
                .pending_movement_orders
                .pending_member_counts
                .contains_key(&raw.unit_id)
            || operation
                .before
                .movement_progress
                .iter()
                .any(|progress| progress.unit_id == raw.unit_id)
            || raw.move_target.is_none()
        {
            continue;
        }
        let Some(candidate) = unit_orders_for(&operation.before, raw.unit_id).current else {
            continue;
        };
        if !matches!(
            candidate.behaviour,
            turts_mod_api::Behaviour::Move | turts_mod_api::Behaviour::Attack
        ) || candidate.group != order.group
            || (order.group == 0 && raw.unit_id != unit_id)
        {
            continue;
        }
        let turts_sim::OrderTargetSim::Point(point) = candidate.target else {
            continue;
        };
        let radius = audit_unit_radius(&operation.before, raw.unit_id);
        let effective = clamped_audit_point(&operation.before, point, radius);
        if raw
            .move_target
            .as_ref()
            .is_some_and(|target| target.x == effective.x && target.y == effective.y)
        {
            member_orders.insert(raw.unit_id, candidate);
        }
    }
    if !member_orders.contains_key(&unit_id) {
        return Err(format!(
            "RateLimited queued Move for unit {unit_id} is not a ready unallocated group member"
        ));
    }
    let unit_ids: Vec<_> = member_orders.keys().copied().collect();
    let pending_units = operation
        .before
        .pending_movement_orders
        .pending_units
        .get(&actor.owner_slot)
        .copied()
        .unwrap_or_default();
    if pending_units.saturating_add(unit_ids.len()) <= 16_384 {
        return Err(format!(
            "queued Move group for unit {unit_id} fits the pending cap but failed"
        ));
    }
    Ok(Some(ActiveQueuedCapacityFailureSpan {
        tick: operation.before.economy.tick,
        slot: actor.owner_slot,
        group: order.group,
        pending_units,
        unit_ids,
        member_orders,
        next_subject_index: 0,
    }))
}

fn validate_queued_movement_admission(
    operation: &OperationAudit,
    unit_id: u32,
    request: &turts_sim::orders::PendingMovementOrder,
) -> Result<(), String> {
    let actor = operation
        .before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .ok_or_else(|| format!("queued movement names absent unit {unit_id}"))?;
    let order = unit_orders_for(&operation.before, unit_id)
        .current
        .ok_or_else(|| format!("queued movement unit {unit_id} has no current order"))?;
    let resolved_goal = |order: &turts_sim::Order| -> Option<bevy::math::Vec2> {
        match order.target {
            turts_sim::OrderTargetSim::Point(point) => Some(point),
            turts_sim::OrderTargetSim::Unit(target_id) => operation
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == target_id)
                .map(|unit| bevy::math::Vec2::new(unit.pos.x, unit.pos.y)),
            _ => None,
        }
    };
    if resolved_goal(&order).is_none() {
        return Err(format!(
            "queued movement unit {unit_id} has no live move target"
        ));
    }
    let mut expected_ids = operation
        .before
        .raw_units
        .iter()
        .filter_map(|raw| {
            if raw.owner_slot != actor.owner_slot
                || operation
                    .before
                    .movement_progress
                    .iter()
                    .any(|progress| progress.unit_id == raw.unit_id)
            {
                return None;
            }
            let candidate = unit_orders_for(&operation.before, raw.unit_id).current?;
            let candidate_point = resolved_goal(&candidate)?;
            let same_group = (candidate.behaviour == turts_mod_api::Behaviour::Move
                || (candidate.behaviour == turts_mod_api::Behaviour::Attack
                    && matches!(candidate.target, turts_sim::OrderTargetSim::Point(_))))
                && candidate.group == order.group;
            let radius = audit_unit_radius(&operation.before, raw.unit_id);
            let effective = clamped_audit_point(&operation.before, candidate_point, radius);
            let has_unallocated_target = raw
                .move_target
                .as_ref()
                .is_some_and(|target| target.x == effective.x && target.y == effective.y);
            (same_group && has_unallocated_target).then_some(raw.unit_id)
        })
        .collect::<Vec<_>>();
    if order.group == 0 {
        expected_ids.retain(|candidate| *candidate == unit_id);
    }
    expected_ids.sort_unstable();
    let anchor_order = expected_ids
        .first()
        .and_then(|first| unit_orders_for(&operation.before, *first).current)
        .unwrap_or_else(|| order.clone());
    let anchor_point = resolved_goal(&anchor_order)
        .ok_or_else(|| format!("queued movement anchor for unit {unit_id} has no live target"))?;
    let max_radius = expected_ids
        .iter()
        .map(|candidate| audit_unit_radius(&operation.before, *candidate))
        .fold(0.0_f32, f32::max);
    let effective_point = clamped_audit_point(&operation.before, anchor_point, max_radius);
    let member_orders = expected_ids
        .iter()
        .filter_map(|candidate| {
            unit_orders_for(&operation.before, *candidate)
                .current
                .map(|order| (*candidate, order))
        })
        .collect();
    let expected_request = turts_sim::orders::PendingMovementOrder {
        slot: turts_sim::SlotId(actor.owner_slot),
        accepted_tick: operation.before.economy.tick,
        seq: *expected_ids.first().unwrap_or(&unit_id),
        group: order.group,
        pool_id: 0,
        point: bevy::math::Vec2::new(effective_point.x, effective_point.y),
        unit_ids: expected_ids,
        order: Some(anchor_order),
        member_orders,
        plain: false,
    };
    if request.slot.0 != actor.owner_slot
        || request.accepted_tick != operation.before.economy.tick
        || request.group != order.group
        || request.plain
        || request.unit_ids.windows(2).any(|pair| pair[0] >= pair[1])
        || !request.unit_ids.contains(&unit_id)
    {
        return Err(format!(
            "queued movement request for unit {unit_id} does not match its active order"
        ));
    }
    let mut expected = operation.before.clone();
    let mut admission = request.clone();
    admission.pool_id = 0;
    if !expected.pending_movement_orders.queue(admission) {
        return Err(format!(
            "queued movement request for unit {unit_id} exceeds the pending-unit cap"
        ));
    }
    let replayed_request = expected
        .pending_movement_orders
        .queues
        .get(&actor.owner_slot)
        .and_then(|queue| {
            queue.iter().find(|candidate| {
                candidate.unit_ids.contains(&unit_id)
                    && candidate.group == order.group
                    && candidate.point == expected_request.point
                    && candidate.order == expected_request.order
            })
        });
    if replayed_request != Some(request) {
        return Err(format!(
            "queued movement request for unit {unit_id} does not match the independently grouped effective order (actual={request:?}, expected={replayed_request:?})"
        ));
    }
    let raw = expected
        .raw_units
        .iter_mut()
        .find(|unit| unit.unit_id == unit_id)
        .unwrap();
    raw.move_target = None;
    if expected != operation.after {
        return Err(format!(
            "queued movement admission for unit {unit_id} differs from its independent queue transition"
        ));
    }
    Ok(())
}

fn validate_plain_candidate_promotion(
    operation: &OperationAudit,
    unit_id: u32,
    candidate: &PlainCandidateReplay,
    plain_candidates: &BTreeMap<u32, PlainCandidateReplay>,
    expected: &mut AuditState,
) -> Result<(), String> {
    if !plain_candidate_lost_to_tick_budget(operation, unit_id, candidate, plain_candidates) {
        return Err(format!(
            "plain Move candidate promotion for unit {unit_id} was eligible for direct dispatch"
        ));
    }
    let actor = operation
        .before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .ok_or_else(|| format!("plain Move candidate names absent unit {unit_id}"))?;
    if actor
        .move_target
        .as_ref()
        .is_none_or(|target| target.x != candidate.point.x || target.y != candidate.point.y)
        || operation
            .before
            .pending_movement_orders
            .pending_member_counts
            .contains_key(&unit_id)
    {
        return Err(format!(
            "plain Move candidate promotion for unit {unit_id} has no matching unallocated accepted target"
        ));
    }
    let request = turts_sim::orders::PendingMovementOrder {
        slot: turts_sim::SlotId(actor.owner_slot),
        accepted_tick: candidate.accepted_tick,
        seq: candidate.seq,
        group: 0,
        pool_id: 0,
        point: candidate.point,
        unit_ids: vec![unit_id],
        order: Some(candidate.order.clone()),
        member_orders: BTreeMap::from([(unit_id, candidate.order.clone())]),
        plain: false,
    };
    if !expected.pending_movement_orders.queue(request) {
        return Err(format!(
            "plain Move candidate for unit {unit_id} exceeded reserved pending capacity"
        ));
    }
    let queue = expected
        .pending_movement_orders
        .queues
        .get_mut(&actor.owner_slot)
        .ok_or("plain candidate queue insertion omitted its slot")?;
    let promoted = queue
        .pop_back()
        .ok_or("plain candidate queue insertion omitted its appended request")?;
    let insert_at = queue
        .iter()
        .position(|existing| {
            existing.accepted_tick > candidate.accepted_tick
                || (existing.accepted_tick == candidate.accepted_tick
                    && existing.pool_id > candidate.preceding_pool_id)
        })
        .unwrap_or(queue.len());
    queue.insert(insert_at, promoted);

    set_audit_move_target(expected, unit_id, candidate.prior.move_target)?;
    expected
        .movement_progress
        .retain(|row| row.unit_id != unit_id);
    if let Some(progress) = &candidate.prior.movement_progress {
        expected.movement_progress.push(progress.clone());
        expected.movement_progress.sort_by_key(|row| row.unit_id);
    }
    expected
        .plain_movement_progress
        .retain(|row| row.unit_id != unit_id);
    if let Some(progress) = &candidate.prior.plain_progress {
        expected.plain_movement_progress.push(progress.clone());
        expected
            .plain_movement_progress
            .sort_by_key(|row| row.unit_id);
    }
    expected
        .physical_escapes
        .retain(|row| row.unit_id != unit_id);
    if let Some(escape) = &candidate.prior.physical_escape {
        expected.physical_escapes.push(escape.clone());
        expected.physical_escapes.sort_by_key(|row| row.unit_id);
    }
    let mut prior_orders = candidate.prior.orders.clone();
    // Accepted Replace clears the old future queue; only validated Appends
    // admitted after that command remain behind its Pending replacement.
    prior_orders.queue = unit_orders_for(&operation.before, unit_id).queue;
    store_audited_unit_orders(expected, unit_id, prior_orders);

    expected.raw_orders.retain(|row| row.unit != unit_id);
    if let Some(gather) = &candidate.prior.raw_gather {
        expected.raw_orders.push(gather.clone());
        expected.raw_orders.sort_by_key(|row| row.unit);
    }
    expected.economy.orders.retain(|row| row.unit != unit_id);
    if let Some(gather) = &candidate.prior.public_gather {
        expected.economy.orders.push(gather.clone());
        expected.economy.orders.sort_by_key(|row| row.unit);
    }
    if !operation.events.is_empty() || *expected != operation.after {
        return Err(format!(
            "plain Move candidate promotion for unit {unit_id} differs from independently restored prior execution and Pending admission"
        ));
    }
    Ok(())
}

fn plain_candidate_lost_to_tick_budget(
    operation: &OperationAudit,
    unit_id: u32,
    candidate: &PlainCandidateReplay,
    candidates: &BTreeMap<u32, PlainCandidateReplay>,
) -> bool {
    if candidate.arrival_ordinal == 0 {
        return false;
    }
    let Some(actor) = operation
        .before
        .raw_units
        .binary_search_by_key(&unit_id, |unit| unit.unit_id)
        .ok()
        .map(|index| &operation.before.raw_units[index])
    else {
        return false;
    };
    if actor
        .move_target
        .as_ref()
        .is_none_or(|target| target.x != candidate.point.x || target.y != candidate.point.y)
        || operation
            .before
            .pending_movement_orders
            .pending_member_counts
            .contains_key(&unit_id)
    {
        return false;
    }
    !independent_plain_candidate_winners(&operation.before, candidates, true).contains(&unit_id)
}

fn independent_plain_candidate_winners(
    state: &AuditState,
    candidates: &BTreeMap<u32, PlainCandidateReplay>,
    process_pending_requests: bool,
) -> Vec<u32> {
    const SPREAD_CAP: usize = 2048;
    let raw_by_id: BTreeMap<_, _> = state
        .raw_units
        .iter()
        .map(|unit| (unit.unit_id, unit))
        .collect();
    let live_ids = raw_by_id.keys().copied().collect::<BTreeSet<_>>();
    let mut by_slot = BTreeMap::<u8, VecDeque<(u32, &PlainCandidateReplay)>>::new();
    for (&unit_id, candidate) in candidates {
        if !live_ids.contains(&unit_id)
            || state
                .pending_movement_orders
                .pending_member_counts
                .contains_key(&unit_id)
        {
            continue;
        }
        let Some(actor) = raw_by_id.get(&unit_id) else {
            continue;
        };
        if actor
            .move_target
            .as_ref()
            .is_none_or(|target| target.x != candidate.point.x || target.y != candidate.point.y)
        {
            continue;
        }
        by_slot
            .entry(actor.owner_slot)
            .or_default()
            .push_back((unit_id, candidate));
    }
    for queue in by_slot.values_mut() {
        let mut ordered: Vec<_> = queue.drain(..).collect();
        ordered.sort_by_key(|(unit_id, candidate)| {
            (candidate.accepted_tick, candidate.arrival_ordinal, *unit_id)
        });
        queue.extend(ordered);
    }

    let tick = state.economy.tick;
    let start_slot = dispatch_start_slot_for_tick(
        &state.pending_movement_orders,
        &state.movement_dispatch,
        tick,
    );
    let mut used = if state.movement_dispatch.tick == Some(tick) {
        state.movement_dispatch.used
    } else {
        0
    };
    let mut winners = Vec::new();
    for offset in 0..8_u8 {
        let slot = (start_slot + offset) % 8;
        let candidate_queue = by_slot.entry(slot).or_default();
        let requests = state
            .pending_movement_orders
            .queues
            .get(&slot)
            .cloned()
            .unwrap_or_default();
        let mut request_index = 0;
        loop {
            let candidate = candidate_queue.front().copied();
            let request = requests.get(request_index);
            let choose_candidate = match (candidate, request) {
                (Some((_unit_id, candidate)), Some(request)) => {
                    candidate.accepted_tick < request.accepted_tick
                        || (candidate.accepted_tick == request.accepted_tick
                            && request.pool_id > candidate.preceding_pool_id)
                }
                (Some(_), None) => true,
                _ => false,
            };
            if choose_candidate {
                if used > 0 && used.saturating_add(1) > SPREAD_CAP {
                    break;
                }
                let (unit_id, _) = candidate_queue.pop_front().unwrap();
                winners.push(unit_id);
                used = used.saturating_add(1);
                continue;
            }
            let Some(request) = request else {
                break;
            };
            let count = request
                .unit_ids
                .iter()
                .filter(|member| {
                    live_ids.contains(member)
                        && audit_pending_target_is_live(request, **member, &live_ids)
                })
                .count();
            if count == 0 {
                request_index += 1;
                continue;
            }
            if used > 0 && used.saturating_add(count) > SPREAD_CAP {
                break;
            }
            if !process_pending_requests {
                return winners;
            }
            used = used.saturating_add(count);
            request_index += 1;
        }
    }
    winners
}

fn reconcile_plain_candidate_dispatches(
    expected: &mut AuditState,
    observed: &AuditState,
    candidates: &mut BTreeMap<u32, PlainCandidateReplay>,
    require_accounted: bool,
) -> Result<(), String> {
    let tick = if expected.economy.tick == observed.economy.tick {
        expected.economy.tick
    } else if expected.economy.tick.checked_add(1) == Some(observed.economy.tick) {
        observed.economy.tick
    } else {
        return Ok(());
    };
    if expected.pending_movement_orders.queues != observed.pending_movement_orders.queues
        || expected.pending_movement_orders.pending_units
            != observed.pending_movement_orders.pending_units
        || expected.pending_movement_orders.pending_member_counts
            != observed.pending_movement_orders.pending_member_counts
        || expected.pending_movement_orders.next_pool_id
            != observed.pending_movement_orders.next_pool_id
    {
        return Ok(());
    }
    let prior_scheduler_initialized = expected.movement_dispatch.tick.is_some()
        || expected.pending_movement_orders.next_pool_id != 0
        || expected.pending_movement_orders.next_slot != 0
        || !expected.pending_movement_orders.queues.is_empty();
    if expected.pending_movement_orders.queues.is_empty()
        && (candidates.is_empty() || !prior_scheduler_initialized)
    {
        return Ok(());
    }
    let start_slot = dispatch_start_slot_for_tick(
        &expected.pending_movement_orders,
        &expected.movement_dispatch,
        tick,
    );
    let mut arbitration_state = expected.clone();
    arbitration_state.economy.tick = tick;
    let winners = independent_plain_candidate_winners(&arbitration_state, candidates, false);
    if winners.is_empty() {
        return Ok(());
    }

    let mut modeled = expected.movement_dispatch.clone();
    let mut next_slot = expected.pending_movement_orders.next_slot;
    if modeled.tick != Some(tick) {
        modeled.tick = Some(tick);
        modeled.start_slot = start_slot;
        modeled.used = 0;
        modeled.cursor_advanced = false;
    }
    modeled.used = modeled.used.saturating_add(winners.len());
    if !modeled.cursor_advanced {
        modeled.cursor_advanced = true;
        next_slot = (modeled.start_slot + 1) % 8;
    }

    if observed.movement_dispatch == expected.movement_dispatch
        && observed.pending_movement_orders.next_slot == expected.pending_movement_orders.next_slot
    {
        return if require_accounted {
            Err(format!(
                "direct-winner accounting mismatch at tick {tick} for {:?}: expected used {}, observed used {}",
                winners, modeled.used, observed.movement_dispatch.used
            ))
        } else {
            Ok(())
        };
    }
    if observed.movement_dispatch != modeled
        || observed.pending_movement_orders.next_slot != next_slot
    {
        return Err(format!(
            "direct-winner accounting mismatch: expected used {}, observed used {}",
            modeled.used, observed.movement_dispatch.used
        ));
    }

    expected.movement_dispatch = modeled;
    expected.pending_movement_orders.next_slot = next_slot;
    for unit_id in winners {
        candidates.remove(&unit_id);
    }
    Ok(())
}

fn is_pending_movement_dispatch_operation(operation: &OperationAudit) -> bool {
    if operation.phase != turts_sim::economy::transaction::AuditPhase::Orders {
        return false;
    }
    let Some(unit_id) = operation.unit_id else {
        return false;
    };
    operation
        .before
        .pending_movement_orders
        .pending_member_counts
        .contains_key(&unit_id)
        && !operation
            .after
            .pending_movement_orders
            .pending_member_counts
            .contains_key(&unit_id)
        && operation
            .after
            .movement_progress
            .iter()
            .any(|row| row.unit_id == unit_id)
}

fn is_movement_pool_member_dispatch_operation(operation: &OperationAudit) -> bool {
    if operation.phase != turts_sim::economy::transaction::AuditPhase::Orders {
        return false;
    }
    let Some(unit_id) = operation.unit_id else {
        return false;
    };
    let Some(after_progress) = operation
        .after
        .movement_progress
        .iter()
        .find(|row| row.unit_id == unit_id)
    else {
        return false;
    };
    let before_progress = operation
        .before
        .movement_progress
        .iter()
        .find(|row| row.unit_id == unit_id);
    if before_progress == Some(after_progress) {
        return false;
    }
    let pending_member = is_pending_movement_dispatch_operation(operation);
    let Some(pool) = operation
        .after
        .movement_pools
        .iter()
        .find(|pool| pool.pool_id == after_progress.progress.pool_id)
    else {
        return false;
    };
    let Some(target) = operation
        .after
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .and_then(|unit| unit.move_target.as_ref())
    else {
        return false;
    };
    let target = bevy::math::Vec2::new(target.x, target.y);
    let primary_slot = pool
        .slots
        .iter()
        .take(pool.primary_count as usize)
        .any(|slot| *slot == target);
    let slot_was_assigned = operation.before.movement_progress.iter().any(|row| {
        row.progress.pool_id == after_progress.progress.pool_id && row.progress.slot == target
    });
    let pool_was_active = operation
        .before
        .movement_pools
        .iter()
        .any(|before_pool| before_pool.pool_id == after_progress.progress.pool_id);
    pending_member || (pool_was_active && primary_slot && !slot_was_assigned)
}

fn validate_pending_movement_dispatch(
    operation: &OperationAudit,
    unit_id: u32,
    plain_candidates: &BTreeMap<u32, PlainCandidateReplay>,
    legacy_pending_move_to: bool,
    pending_dispatch_members: &mut BTreeMap<(u8, u64), PendingDispatchReplay>,
    tick_start: &AuditState,
    expected: &mut AuditState,
) -> Result<(), String> {
    use turts_sim::movement::{MoveProgress, MovementActivity, SpreadMember};

    let actor = operation
        .before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .ok_or_else(|| format!("movement dispatch names absent unit {unit_id}"))?;
    let movement = operation
        .after
        .movement_progress
        .iter()
        .find(|row| row.unit_id == unit_id)
        .ok_or_else(|| format!("movement dispatch omitted progress for unit {unit_id}"))?;
    let target = operation
        .after
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .and_then(|unit| unit.move_target.as_ref())
        .ok_or_else(|| format!("movement dispatch omitted target for unit {unit_id}"))?;
    let slot = actor.owner_slot;
    let request = operation
        .before
        .pending_movement_orders
        .queues
        .get(&slot)
        .and_then(|queue| queue.front())
        .filter(|request| request.unit_ids.contains(&unit_id))
        .cloned();
    let pool_id = movement.progress.pool_id;
    let dispatch_key = (slot, pool_id);
    let next_member_index = pending_dispatch_members
        .get(&dispatch_key)
        .map_or(0, |context| context.next_member_index);
    let dispatch_request = request.clone().or_else(|| {
        pending_dispatch_members
            .get(&dispatch_key)
            .map(|context| context.request.clone())
    });
    if let Some(dispatch_request) = &dispatch_request
        && dispatch_request.unit_ids.get(next_member_index) != Some(&unit_id)
    {
        return Err(format!(
            "movement dispatch for unit {unit_id} is not the next member of its validated envelope"
        ));
    }
    let mut pool = operation
        .before
        .movement_pools
        .iter()
        .find(|pool| pool.pool_id == pool_id)
        .cloned();
    if let Some(request) = &request {
        if request.slot.0 != slot || request.pool_id != pool_id {
            return Err(format!(
                "movement dispatch for unit {unit_id} does not match its pending envelope"
            ));
        }
        // Under restricted sight, the live spread leaves out each body that the ordering
        // slot may not see. The auditor computes that set; the log does not supply it.
        let mut moving: std::collections::BTreeSet<_> = request.unit_ids.iter().copied().collect();
        moving.extend(crate::sight::hidden_bodies(
            tick_start,
            &operation.before,
            slot,
        )?);
        let members: Vec<_> = request
            .unit_ids
            .iter()
            .map(|id| {
                let raw = operation
                    .before
                    .raw_units
                    .iter()
                    .find(|unit| unit.unit_id == *id)
                    .ok_or_else(|| format!("pending movement envelope names absent unit {id}"))?;
                let kind = operation
                    .before
                    .unit_types
                    .iter()
                    .find(|kind| kind.type_id == raw.unit_type);
                Ok(SpreadMember {
                    id: *id,
                    position: bevy::math::Vec2::new(raw.pos.x, raw.pos.y),
                    radius: kind.map_or(0.5, |kind| kind.radius),
                })
            })
            .collect::<Result<_, String>>()?;
        let (reserved, static_footprints) = spread_obstacles(&operation.before, &members, &moving);
        let bounds = operation
            .before
            .bounds
            .as_ref()
            .ok_or("pending movement dispatch has no map bounds")?;
        let max_radius = members
            .iter()
            .map(|member| member.radius)
            .fold(0.0_f32, f32::max);
        let anchor_order = request
            .unit_ids
            .first()
            .and_then(|id| request.order_for_unit(*id));
        let allocation_point = match anchor_order.map(|order| &order.target) {
            Some(turts_sim::OrderTargetSim::Unit(target_id)) => {
                let target = operation
                    .before
                    .raw_units
                    .iter()
                    .find(|unit| unit.unit_id == *target_id)
                    .ok_or("pending Unit target disappeared before allocation")?;
                let point = clamped_audit_point(
                    &operation.before,
                    bevy::math::Vec2::new(target.pos.x, target.pos.y),
                    max_radius,
                );
                bevy::math::Vec2::new(point.x, point.y)
            }
            Some(turts_sim::OrderTargetSim::Point(_)) => request.point,
            _ => request.point,
        };
        let (mut computed_pool, assignments) = turts_sim::movement::spread_destinations(
            &members,
            allocation_point,
            &reserved,
            &static_footprints,
            bevy::math::Vec2::new(bounds.x, bounds.y),
        );
        computed_pool.pool_id = request.pool_id;
        let expected_target = assignments
            .iter()
            .find(|(id, _)| *id == unit_id)
            .map(|(_, point)| *point)
            .ok_or_else(|| format!("pending movement envelope did not assign unit {unit_id}"))?;
        if (target.x - expected_target.x).abs() > 1.0e-5
            || (target.y - expected_target.y).abs() > 1.0e-5
        {
            return Err(format!(
                "movement dispatch target for unit {unit_id} differs from its deterministic spread slot"
            ));
        }
        pool = Some(computed_pool);
        let pending = &mut expected.pending_movement_orders;
        let queue = pending
            .queues
            .get_mut(&slot)
            .ok_or("movement dispatch lost its pending slot queue")?;
        let popped = queue
            .pop_front()
            .ok_or("movement dispatch lost its pending envelope")?;
        if popped != *request {
            return Err(format!(
                "movement dispatch for unit {unit_id} popped a different envelope"
            ));
        }
        if queue.is_empty() {
            pending.queues.remove(&slot);
        }
        for id in &request.unit_ids {
            if let Some(count) = pending.pending_member_counts.get_mut(id) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    pending.pending_member_counts.remove(id);
                }
            }
        }
        let remaining = pending
            .pending_units
            .get(&slot)
            .copied()
            .unwrap_or_default()
            .saturating_sub(request.unit_ids.len());
        pending.pending_units.insert(slot, remaining);

        let tick = operation.before.economy.tick;
        if expected.movement_dispatch.tick != Some(tick) {
            let start_slot = dispatch_start_slot_for_tick(
                &expected.pending_movement_orders,
                &expected.movement_dispatch,
                tick,
            );
            let direct_plain_winners = independent_plain_winners_before_request(
                &operation.before,
                plain_candidates,
                start_slot,
                request,
            )
            .ok_or_else(|| {
                format!(
                    "movement dispatch for unit {unit_id} is absent from independent FIFO arbitration"
                )
            })?;
            expected.movement_dispatch.tick = Some(tick);
            expected.movement_dispatch.start_slot = start_slot;
            expected.movement_dispatch.used = direct_plain_winners.len();
            expected.movement_dispatch.cursor_advanced = !direct_plain_winners.is_empty();
        }
        expected.movement_dispatch.used = expected
            .movement_dispatch
            .used
            .saturating_add(request.unit_ids.len());
        if !expected.movement_dispatch.cursor_advanced {
            expected.movement_dispatch.cursor_advanced = true;
            expected.pending_movement_orders.next_slot =
                (expected.movement_dispatch.start_slot + 1) % 8;
        }
    } else if let Some(existing) = pool.as_ref() {
        let target_pos = bevy::math::Vec2::new(target.x, target.y);
        if !existing
            .slots
            .iter()
            .take(existing.primary_count as usize)
            .any(|slot| *slot == target_pos)
        {
            return Err(format!(
                "movement dispatch target for unit {unit_id} is outside its primary pool slots"
            ));
        }
        if operation
            .before
            .movement_progress
            .iter()
            .any(|row| row.progress.pool_id == pool_id && row.progress.slot == target_pos)
        {
            return Err(format!(
                "movement dispatch reused an assigned pool slot for unit {unit_id}"
            ));
        }
    } else {
        return Err(format!(
            "movement dispatch for unit {unit_id} has neither a pending envelope nor an existing pool"
        ));
    }

    let pool = pool.ok_or_else(|| format!("movement dispatch for unit {unit_id} has no pool"))?;
    let target_pos = bevy::math::Vec2::new(target.x, target.y);
    let follow_origin = match dispatch_request
        .as_ref()
        .and_then(|request| request.order_for_unit(unit_id))
        .map(|order| &order.target)
    {
        Some(turts_sim::OrderTargetSim::Unit(target_unit_id)) => {
            let live_target = operation
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == *target_unit_id)
                .ok_or("pending Unit target disappeared before follow origin capture")?;
            let goal = clamped_audit_point(
                &operation.before,
                bevy::math::Vec2::new(live_target.pos.x, live_target.pos.y),
                audit_unit_radius(&operation.before, unit_id),
            );
            Some(turts_sim::movement::FollowMoveOrigin {
                target_unit_id: *target_unit_id,
                goal: bevy::math::Vec2::new(goal.x, goal.y),
            })
        }
        _ => operation
            .before
            .movement_progress
            .iter()
            .find(|row| row.unit_id == unit_id)
            .and_then(|row| row.progress.follow_origin),
    };
    let expected_pool = expected
        .movement_pools
        .iter_mut()
        .find(|candidate| candidate.pool_id == pool_id);
    if let Some(existing) = expected_pool {
        *existing = pool.clone();
    } else {
        expected.movement_pools.push(pool.clone());
    }
    expected.movement_pools.sort_by_key(|pool| pool.pool_id);
    // A successful replacement dispatch installs fresh progress for the new
    // envelope, replacing any still-active progress retained while it waited.
    expected
        .movement_progress
        .retain(|row| row.unit_id != unit_id);
    expected
        .plain_movement_progress
        .retain(|row| row.unit_id != unit_id);
    expected
        .movement_progress
        .push(turts_sim::economy::views::RawMovementProgressAudit {
            unit_id,
            progress: MoveProgress {
                pool_id,
                slot: target_pos,
                activity: MovementActivity::Moving,
                pass_mode: false,
                stalling_on_group: false,
                stalled_ticks: 0,
                best_distance: bevy::math::Vec2::new(actor.pos.x, actor.pos.y).distance(target_pos),
                claim_count: 0,
                follow_origin,
            },
        });
    expected.movement_progress.sort_by_key(|row| row.unit_id);
    if let Some(request) = request {
        if let Some(order) = request.order_for_unit(unit_id).cloned() {
            let mut orders = unit_orders_for(expected, unit_id);
            orders.current = Some(order);
            orders.last_failure = None;
            store_audited_unit_orders(expected, unit_id, orders);
            clear_audited_gather_cycle(expected, unit_id)?;
        } else if request.plain && request.member_orders.is_empty() {
            let mut orders = unit_orders_for(expected, unit_id);
            orders.current = None;
            orders.last_failure = None;
            store_audited_unit_orders(expected, unit_id, orders);
            clear_audited_gather_cycle(expected, unit_id)?;
        }
    } else if legacy_pending_move_to {
        let mut orders = unit_orders_for(expected, unit_id);
        orders.current = None;
        orders.last_failure = None;
        store_audited_unit_orders(expected, unit_id, orders);
        clear_audited_gather_cycle(expected, unit_id)?;
    } else if operation
        .before
        .movement_progress
        .iter()
        .any(|row| row.progress.pool_id == pool_id)
        && let Some(order) = dispatch_request
            .as_ref()
            .and_then(|request| request.order_for_unit(unit_id))
            .cloned()
            .or_else(|| unit_orders_for(&operation.before, unit_id).current)
    {
        let mut orders = unit_orders_for(expected, unit_id);
        orders.current = Some(order);
        orders.last_failure = None;
        store_audited_unit_orders(expected, unit_id, orders);
        clear_audited_gather_cycle(expected, unit_id)?;
    }
    // Clearing the gather cycle also clears its old MoveTarget. The newly
    // dispatched spread slot is authoritative for this operation.
    expected
        .raw_units
        .iter_mut()
        .find(|unit| unit.unit_id == unit_id)
        .unwrap()
        .move_target = Some(*target);
    if *expected != operation.after {
        let changed_raw_units: Vec<_> = expected
            .raw_units
            .iter()
            .zip(&operation.after.raw_units)
            .filter_map(|(left, right)| (left != right).then_some((left.unit_id, left, right)))
            .map(|(id, left, right)| (id, left.move_target, right.move_target))
            .collect();
        return Err(format!(
            "movement dispatch for unit {unit_id} differs from its independently modeled envelope and slot (pool={}, progress={}, target={}, raw_diff={changed_raw_units:?}, orders={} expected_orders={:?} actual_orders={:?}, pending={} expected_pending={:?} actual_pending={:?}, scheduler={} expected={:?} actual={:?}, economy={}, units={})",
            expected.movement_pools == operation.after.movement_pools,
            expected.movement_progress == operation.after.movement_progress,
            expected.raw_units == operation.after.raw_units,
            expected.unit_orders == operation.after.unit_orders,
            unit_orders_for(expected, unit_id),
            unit_orders_for(&operation.after, unit_id),
            expected.pending_movement_orders == operation.after.pending_movement_orders,
            expected.pending_movement_orders,
            operation.after.pending_movement_orders,
            expected.movement_dispatch == operation.after.movement_dispatch,
            expected.movement_dispatch,
            operation.after.movement_dispatch,
            expected.economy == operation.after.economy,
            expected.units == operation.after.units,
        ));
    }
    if let Some(request) = dispatch_request {
        let next_member_index = next_member_index.saturating_add(1);
        if next_member_index >= request.unit_ids.len() {
            pending_dispatch_members.remove(&dispatch_key);
        } else {
            pending_dispatch_members.insert(
                dispatch_key,
                PendingDispatchReplay {
                    request,
                    next_member_index,
                },
            );
        }
    }
    Ok(())
}

fn audit_pending_target_is_live(
    request: &turts_sim::orders::PendingMovementOrder,
    unit_id: u32,
    live_ids: &BTreeSet<u32>,
) -> bool {
    match request.order_for_unit(unit_id).map(|order| &order.target) {
        Some(turts_sim::OrderTargetSim::Unit(target_id)) => live_ids.contains(target_id),
        Some(turts_sim::OrderTargetSim::Point(_)) | None => true,
        _ => false,
    }
}

fn independent_plain_winners_before_request(
    state: &AuditState,
    candidates: &BTreeMap<u32, PlainCandidateReplay>,
    start_slot: u8,
    target_request: &turts_sim::orders::PendingMovementOrder,
) -> Option<Vec<u32>> {
    use std::collections::VecDeque;

    const SPREAD_CAP: usize = 2048;
    let raw_by_id: BTreeMap<_, _> = state
        .raw_units
        .iter()
        .map(|unit| (unit.unit_id, unit))
        .collect();
    let live_ids = raw_by_id.keys().copied().collect::<BTreeSet<_>>();
    let mut by_slot = BTreeMap::<u8, VecDeque<(u32, &PlainCandidateReplay)>>::new();
    for (unit_id, candidate) in candidates {
        if state
            .pending_movement_orders
            .pending_member_counts
            .contains_key(unit_id)
            || !live_ids.contains(unit_id)
        {
            continue;
        }
        let Some(actor) = raw_by_id.get(unit_id) else {
            continue;
        };
        by_slot
            .entry(actor.owner_slot)
            .or_default()
            .push_back((*unit_id, candidate));
    }
    for queue in by_slot.values_mut() {
        let mut ordered: Vec<_> = queue.drain(..).collect();
        ordered.sort_by_key(|(unit_id, candidate)| {
            (candidate.accepted_tick, candidate.arrival_ordinal, *unit_id)
        });
        queue.extend(ordered);
    }

    let mut used = if state.movement_dispatch.tick == Some(state.economy.tick) {
        state.movement_dispatch.used
    } else {
        0
    };
    let mut winners = Vec::new();
    for offset in 0..8_u8 {
        let slot = (start_slot + offset) % 8;
        let candidate_queue = by_slot.entry(slot).or_default();
        let pending_queue = state
            .pending_movement_orders
            .queues
            .get(&slot)
            .cloned()
            .unwrap_or_default();
        let mut pending_index = 0_usize;
        loop {
            let candidate = candidate_queue.front().copied();
            let request = pending_queue.get(pending_index);
            let choose_candidate = match (candidate, request) {
                (Some((_unit_id, candidate)), Some(request)) => {
                    candidate.accepted_tick < request.accepted_tick
                        || (candidate.accepted_tick == request.accepted_tick
                            && request.pool_id > candidate.preceding_pool_id)
                }
                (Some(_), None) => true,
                _ => false,
            };
            if choose_candidate {
                if used > 0 && used.saturating_add(1) > SPREAD_CAP {
                    break;
                }
                let (unit_id, _) = candidate_queue.pop_front().unwrap();
                used = used.saturating_add(1);
                winners.push(unit_id);
                continue;
            }
            let Some(request) = request else {
                break;
            };
            if request.slot == target_request.slot
                && request.pool_id == target_request.pool_id
                && request.unit_ids == target_request.unit_ids
            {
                return Some(winners);
            }
            let count = request
                .unit_ids
                .iter()
                .filter(|id| {
                    live_ids.contains(id) && audit_pending_target_is_live(request, **id, &live_ids)
                })
                .count();
            pending_index += 1;
            if count == 0 {
                continue;
            }
            if used > 0 && used.saturating_add(count) > SPREAD_CAP {
                break;
            }
            used = used.saturating_add(count);
        }
    }
    None
}

fn validate_pending_target_gone(
    operation: &OperationAudit,
    unit_id: u32,
    request: &turts_sim::orders::PendingMovementOrder,
    expected: &mut AuditState,
) -> Result<(), String> {
    if !request.unit_ids.contains(&unit_id) {
        return Err(format!(
            "TargetGone actor {unit_id} is outside its pending envelope"
        ));
    }
    let order = request
        .order_for_unit(unit_id)
        .ok_or("TargetGone pending actor has no accepted order identity")?;
    let turts_sim::OrderTargetSim::Unit(target_id) = &order.target else {
        return Err("TargetGone pending movement is not a Unit-target order".into());
    };
    if operation
        .before
        .raw_units
        .iter()
        .any(|unit| unit.unit_id == *target_id)
    {
        return Err(format!(
            "pending Unit target {target_id} still exists before TargetGone failure"
        ));
    }
    if operation.before.economy.tick
        != unit_orders_for(&operation.after, unit_id)
            .last_failure
            .as_ref()
            .map_or(u32::MAX, |failure| failure.tick)
        || unit_orders_for(&operation.after, unit_id)
            .last_failure
            .as_ref()
            .is_none_or(|failure| {
                failure.order != order.order
                    || failure.reason != turts_sim::RejectReason::TargetGone
            })
    {
        return Err(format!(
            "TargetGone failure identity or tick is wrong for unit {unit_id}"
        ));
    }
    let queue = expected
        .pending_movement_orders
        .queues
        .get(&request.slot.0)
        .ok_or("TargetGone envelope disappeared before failure")?;
    let head = queue
        .front()
        .ok_or("TargetGone envelope has no pending head")?;
    if head.pool_id != request.pool_id || !head.unit_ids.contains(&unit_id) {
        return Err("TargetGone failure did not refer to the pending head".into());
    }
    let pending = &mut expected.pending_movement_orders;
    let queue = pending
        .queues
        .get_mut(&request.slot.0)
        .ok_or("TargetGone member has no slot queue")?;
    let head = queue
        .front_mut()
        .ok_or("TargetGone member has no queue head")?;
    if head.pool_id != request.pool_id || !head.unit_ids.contains(&unit_id) {
        return Err("TargetGone member did not match the current pending envelope".into());
    }
    head.unit_ids.retain(|member_id| *member_id != unit_id);
    head.member_orders.remove(&unit_id);
    if head.unit_ids.is_empty() {
        let popped = pending
            .queues
            .get_mut(&request.slot.0)
            .and_then(VecDeque::pop_front)
            .ok_or("TargetGone final member has no queue head")?;
        if popped.pool_id != request.pool_id {
            return Err("TargetGone final member popped a different pending envelope".into());
        }
        if pending
            .queues
            .get(&request.slot.0)
            .is_some_and(VecDeque::is_empty)
        {
            pending.queues.remove(&request.slot.0);
        }
    }
    if let Some(count) = pending.pending_member_counts.get_mut(&unit_id) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            pending.pending_member_counts.remove(&unit_id);
        }
    }
    let remaining = pending
        .pending_units
        .get(&request.slot.0)
        .copied()
        .unwrap_or_default()
        .saturating_sub(1);
    pending.pending_units.insert(request.slot.0, remaining);
    set_audit_move_target(expected, unit_id, None)?;
    expected
        .movement_progress
        .retain(|row| row.unit_id != unit_id);
    expected
        .plain_movement_progress
        .retain(|row| row.unit_id != unit_id);
    let mut orders = unit_orders_for(&operation.before, unit_id);
    orders.current = None;
    orders.last_failure = Some(turts_sim::OrderFailure {
        order: order.order.clone(),
        reason: turts_sim::RejectReason::TargetGone,
        tick: operation.before.economy.tick,
    });
    clear_audited_gather_cycle(expected, unit_id)?;
    start_next_audited_order_if_not_pending(expected, unit_id, &mut orders)?;
    store_audited_unit_orders(expected, unit_id, orders);
    if !operation.events.is_empty() || *expected != operation.after {
        return Err(format!(
            "TargetGone pending transition for unit {unit_id} changed unrelated state"
        ));
    }
    Ok(())
}

/// The bodies that a group spread avoids (the rule of `orders::pending::dispatch_pending_movement`): a ground
/// group avoids the ground bodies that stand (the static ones) and the mobile ground bodies; an air group
/// (API 0.2.26: every member is in the Air layer) avoids only the air bodies. A body that moves in this
/// envelope, or that the slot may not see, is left out.
fn spread_obstacles(
    state: &AuditState,
    members: &[turts_sim::movement::SpreadMember],
    moving: &std::collections::BTreeSet<u32>,
) -> (
    Vec<turts_sim::movement::ReservedFootprint>,
    Vec<turts_sim::movement::StaticFootprint>,
) {
    use turts_sim::movement::{ReservedFootprint, StaticFootprint};
    let is_air = |unit_type: u32| {
        state
            .unit_types
            .iter()
            .find(|kind| kind.type_id == unit_type)
            .and_then(|kind| {
                state
                    .catalog
                    .as_ref()?
                    .units
                    .iter()
                    .find(|unit| unit.id.is_text(&kind.content_id))
            })
            .is_some_and(|unit| unit.air)
    };
    let air_group = !members.is_empty()
        && members.iter().all(|member| {
            state
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == member.id)
                .is_some_and(|unit| is_air(unit.unit_type))
        });
    let mut reserved = Vec::new();
    let mut static_footprints = Vec::new();
    for raw in &state.raw_units {
        if moving.contains(&raw.unit_id) || is_air(raw.unit_type) != air_group {
            continue;
        }
        let kind = state
            .unit_types
            .iter()
            .find(|kind| kind.type_id == raw.unit_type);
        let radius = kind.map_or(0.5, |kind| kind.radius);
        if kind.is_some_and(|kind| kind.movement_speed.is_none()) {
            static_footprints.push(StaticFootprint {
                position: bevy::math::Vec2::new(raw.pos.x, raw.pos.y),
                radius,
            });
        } else {
            reserved.push(ReservedFootprint {
                position: bevy::math::Vec2::new(raw.pos.x, raw.pos.y),
                radius,
            });
        }
    }
    (reserved, static_footprints)
}

fn validate_pending_movement_failure(
    operation: &OperationAudit,
    unit_id: u32,
    request: &turts_sim::orders::PendingMovementOrder,
    tick_start: &AuditState,
    expected: &mut AuditState,
) -> Result<(), String> {
    use turts_sim::movement::SpreadMember;

    let slot = request.slot.0;
    let mut moving: std::collections::BTreeSet<_> = request.unit_ids.iter().copied().collect();
    moving.extend(crate::sight::hidden_bodies(
        tick_start,
        &operation.before,
        slot,
    )?);
    let members: Vec<_> = request
        .unit_ids
        .iter()
        .map(|id| {
            let raw = operation
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == *id)
                .ok_or_else(|| format!("failed movement envelope names absent unit {id}"))?;
            let kind = operation
                .before
                .unit_types
                .iter()
                .find(|kind| kind.type_id == raw.unit_type);
            Ok(SpreadMember {
                id: *id,
                position: bevy::math::Vec2::new(raw.pos.x, raw.pos.y),
                radius: kind.map_or(0.5, |kind| kind.radius),
            })
        })
        .collect::<Result<_, String>>()?;
    let (reserved, static_footprints) = spread_obstacles(&operation.before, &members, &moving);
    let bounds = operation
        .before
        .bounds
        .as_ref()
        .ok_or("failed movement envelope has no map bounds")?;
    let allocation_point = request
        .unit_ids
        .first()
        .and_then(|anchor| request.order_for_unit(*anchor))
        .and_then(|order| match order.target {
            turts_sim::OrderTargetSim::Unit(target_id) => operation
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == target_id)
                .map(|target| {
                    let point = clamped_audit_point(
                        &operation.before,
                        bevy::math::Vec2::new(target.pos.x, target.pos.y),
                        members
                            .iter()
                            .map(|member| member.radius)
                            .fold(0.0_f32, f32::max),
                    );
                    bevy::math::Vec2::new(point.x, point.y)
                }),
            _ => None,
        })
        .unwrap_or(request.point);
    let (_, assignments) = turts_sim::movement::spread_destinations(
        &members,
        allocation_point,
        &reserved,
        &static_footprints,
        bevy::math::Vec2::new(bounds.x, bounds.y),
    );
    if assignments.len() == request.unit_ids.len() {
        return Err(format!(
            "movement envelope for unit {unit_id} was marked Blocked despite having all primary slots"
        ));
    }
    if !request.unit_ids.contains(&unit_id) {
        return Err(format!(
            "failed movement envelope does not contain unit {unit_id}"
        ));
    }

    let after_still_pending = operation
        .after
        .pending_movement_orders
        .queues
        .values()
        .flat_map(|queue| queue.iter())
        .any(|candidate| candidate == request);
    if !after_still_pending {
        if request.unit_ids.last().copied() != Some(unit_id) {
            return Err(format!(
                "failed movement envelope was removed before every member was marked Blocked (unit {unit_id})"
            ));
        }
        let pending = &mut expected.pending_movement_orders;
        let queue = pending
            .queues
            .get_mut(&slot)
            .ok_or("failed movement envelope lost its pending slot queue")?;
        let popped = queue
            .pop_front()
            .ok_or("failed movement envelope lost its pending head")?;
        if popped != *request {
            return Err(format!(
                "failed movement operation for unit {unit_id} popped a different envelope"
            ));
        }
        if queue.is_empty() {
            pending.queues.remove(&slot);
        }
        for id in &request.unit_ids {
            if let Some(count) = pending.pending_member_counts.get_mut(id) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    pending.pending_member_counts.remove(id);
                }
            }
        }
        let remaining = pending
            .pending_units
            .get(&slot)
            .copied()
            .unwrap_or_default()
            .saturating_sub(request.unit_ids.len());
        pending.pending_units.insert(slot, remaining);
    }

    set_audit_move_target(expected, unit_id, None)?;
    expected
        .movement_progress
        .retain(|row| row.unit_id != unit_id);
    if let Some(order) = request.order_for_unit(unit_id) {
        let mut orders = unit_orders_for(expected, unit_id);
        orders.current = None;
        orders.last_failure = Some(turts_sim::OrderFailure {
            order: order.order.clone(),
            reason: turts_sim::RejectReason::Blocked,
            tick: operation.before.economy.tick,
        });
        store_audited_unit_orders(expected, unit_id, orders);
        clear_audited_gather_cycle(expected, unit_id)?;
    } else if request.plain && request.member_orders.is_empty() {
        let actor_position = operation
            .before
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == unit_id)
            .map(|unit| bevy::math::Vec2::new(unit.pos.x, unit.pos.y))
            .ok_or("failed legacy movement actor disappeared")?;
        let mut orders = unit_orders_for(expected, unit_id);
        orders.current = None;
        orders.last_failure = None;
        store_audited_unit_orders(expected, unit_id, orders);
        expected
            .plain_movement_progress
            .retain(|row| row.unit_id != unit_id);
        expected.plain_movement_progress.push(
            turts_sim::economy::views::RawPlainMovementProgressAudit {
                unit_id,
                progress: turts_sim::movement::PlainMoveProgress {
                    arrival_yield: false,
                    original_point: request.point,
                    slot: actor_position,
                    pool_slots: Vec::new(),
                    gather_goal: None,
                    activity: turts_sim::movement::MovementActivity::Blocked,
                    stalled_ticks: 0,
                    best_distance: actor_position.distance(request.point),
                    claim_count: 0,
                    failure_recorded: true,
                },
            },
        );
        expected
            .plain_movement_progress
            .sort_by_key(|row| row.unit_id);
        clear_audited_gather_cycle(expected, unit_id)?;
    } else {
        return Err(format!(
            "failed movement envelope for unit {unit_id} omits its accepted order"
        ));
    }
    if !operation.events.is_empty() {
        return Err(format!(
            "failed movement operation for unit {unit_id} emitted an economy event"
        ));
    }
    if *expected != operation.after {
        return Err(format!(
            "failed movement operation for unit {unit_id} differs from the independent atomic blocked transition"
        ));
    }
    Ok(())
}

fn validate_pending_dead_member_prune(operation: &OperationAudit) -> Result<(), String> {
    if operation.unit_id.is_some() {
        return Err("subjectless pending-member prune names a unit subject".into());
    }
    if !operation.events.is_empty() {
        return Err("pending-member prune emitted an economy event".into());
    }
    let live_ids: std::collections::HashSet<_> = operation
        .before
        .raw_units
        .iter()
        .map(|unit| unit.unit_id)
        .collect();
    let mut matching_heads = Vec::new();
    for slot in 0..8_u8 {
        let Some(request) = operation
            .before
            .pending_movement_orders
            .queues
            .get(&slot)
            .and_then(|queue| queue.front())
        else {
            continue;
        };
        let live: Vec<_> = request
            .unit_ids
            .iter()
            .copied()
            .filter(|id| live_ids.contains(id))
            .collect();
        let removed: Vec<_> = request
            .unit_ids
            .iter()
            .copied()
            .filter(|id| !live_ids.contains(id))
            .collect();
        let live_members: std::collections::HashSet<_> = live.iter().copied().collect();
        if removed.is_empty() {
            continue;
        }
        let mut expected = operation.before.clone();
        let pending = &mut expected.pending_movement_orders;
        if live.is_empty() {
            let queue = pending.queues.get_mut(&slot).unwrap();
            let popped = queue.pop_front().unwrap();
            if popped != *request {
                return Err("all-dead prune removed a different envelope".into());
            }
            if queue.is_empty() {
                pending.queues.remove(&slot);
            }
            for id in &request.unit_ids {
                if let Some(count) = pending.pending_member_counts.get_mut(id) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        pending.pending_member_counts.remove(id);
                    }
                }
            }
            let remaining = pending
                .pending_units
                .get(&slot)
                .copied()
                .unwrap_or_default()
                .saturating_sub(request.unit_ids.len());
            pending.pending_units.insert(slot, remaining);
        } else {
            pending
                .queues
                .get_mut(&slot)
                .unwrap()
                .front_mut()
                .unwrap()
                .unit_ids = live;
            pending
                .queues
                .get_mut(&slot)
                .unwrap()
                .front_mut()
                .unwrap()
                .member_orders
                .retain(|unit_id, _| live_members.contains(unit_id));
            for id in &removed {
                if let Some(count) = pending.pending_member_counts.get_mut(id) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        pending.pending_member_counts.remove(id);
                    }
                }
            }
            let remaining = pending
                .pending_units
                .get(&slot)
                .copied()
                .unwrap_or_default()
                .saturating_sub(removed.len());
            pending.pending_units.insert(slot, remaining);
        }
        if expected == operation.after {
            matching_heads.push(slot);
        }
    }
    match matching_heads.as_slice() {
        [_] => {}
        [] => {
            return Err(
                "pending-member prune changed unrelated state or retained an absent ID".into(),
            );
        }
        _ => return Err("pending-member prune changed an ambiguous pending head".into()),
    }
    Ok(())
}

fn start_next_audited_order(
    state: &mut AuditState,
    unit_id: u32,
    orders: &mut turts_sim::UnitOrders,
) -> Result<(), String> {
    loop {
        let Some(next) = orders.current.take().or_else(|| orders.queue.pop_front()) else {
            return Ok(());
        };
        orders.current = Some(next.clone());
        state
            .plain_movement_progress
            .retain(|progress| progress.unit_id != unit_id);
        let actor = state
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == unit_id)
            .ok_or_else(|| format!("queued order starts on absent unit {unit_id}"))?;
        match (next.behaviour, &next.target) {
            (
                turts_mod_api::Behaviour::TerrainWork,
                turts_sim::OrderTargetSim::TerrainWork { .. },
            )
            | (turts_mod_api::Behaviour::UnloadCargo, turts_sim::OrderTargetSim::Unit(_)) => {
                if let Some(reason) = crate::terrain::target_refusal(
                    state,
                    unit_id,
                    &next.target,
                    next.behaviour == turts_mod_api::Behaviour::UnloadCargo,
                )? {
                    orders.current = None;
                    orders.last_failure = Some(turts_sim::OrderFailure {
                        order: next.order,
                        reason,
                        tick: state.economy.tick,
                    });
                    continue;
                }
                return Ok(());
            }
            (turts_mod_api::Behaviour::Move, turts_sim::OrderTargetSim::Point(point)) => {
                state
                    .movement_progress
                    .retain(|progress| progress.unit_id != unit_id);
                set_audit_move_target(
                    state,
                    unit_id,
                    Some(clamped_audit_point(
                        state,
                        *point,
                        audit_unit_radius(state, unit_id),
                    )),
                )?;
                return Ok(());
            }
            (turts_mod_api::Behaviour::Move, turts_sim::OrderTargetSim::Unit(target_id)) => {
                if let Some(target_pos) = state
                    .raw_units
                    .iter()
                    .find(|unit| unit.unit_id == *target_id)
                    .map(|target| target.pos)
                {
                    state
                        .movement_progress
                        .retain(|progress| progress.unit_id != unit_id);
                    let point = clamped_audit_point(
                        state,
                        bevy::math::Vec2::new(target_pos.x, target_pos.y),
                        audit_unit_radius(state, unit_id),
                    );
                    set_audit_move_target(state, unit_id, Some(point))?;
                    return Ok(());
                }
                orders.current = None;
                orders.last_failure = Some(turts_sim::OrderFailure {
                    order: next.order,
                    reason: turts_sim::RejectReason::TargetGone,
                    tick: state.economy.tick,
                });
            }
            (turts_mod_api::Behaviour::Attack, turts_sim::OrderTargetSim::Unit(target_id)) => {
                if let Some(target_position) = state
                    .raw_units
                    .iter()
                    .find(|unit| unit.unit_id == *target_id)
                    .map(|target| bevy::math::Vec2::new(target.pos.x, target.pos.y))
                {
                    reset_audited_weapon_target(state, unit_id);
                    state
                        .movement_progress
                        .retain(|progress| progress.unit_id != unit_id);
                    let point = audit_attack_goal(state, unit_id, target_position, *target_id)?;
                    set_audit_move_target(state, unit_id, point)?;
                    return Ok(());
                }
                orders.current = None;
                orders.last_failure = Some(turts_sim::OrderFailure {
                    order: next.order,
                    reason: turts_sim::RejectReason::TargetGone,
                    tick: state.economy.tick,
                });
            }
            (turts_mod_api::Behaviour::Attack, turts_sim::OrderTargetSim::Point(point)) => {
                reset_audited_weapon_target(state, unit_id);
                state
                    .movement_progress
                    .retain(|progress| progress.unit_id != unit_id);
                set_audit_move_target(
                    state,
                    unit_id,
                    Some(clamped_audit_point(
                        state,
                        *point,
                        audit_unit_radius(state, unit_id),
                    )),
                )?;
                return Ok(());
            }
            (turts_mod_api::Behaviour::Hold, _) => {
                set_audit_move_target(state, unit_id, None)?;
                return Ok(());
            }
            (turts_mod_api::Behaviour::Repair, turts_sim::OrderTargetSim::Unit(_)) => {
                // The start of a queued repair order is one approach (`queue.rs`): a failure ends the
                // order at once, the next queued order starts.
                match crate::repair_rules::run_order_approach(state, unit_id, &next)? {
                    crate::repair_rules::Progress::Failed(reason) => {
                        orders.current = None;
                        orders.last_failure = Some(turts_sim::OrderFailure {
                            order: next.order,
                            reason,
                            tick: state.economy.tick,
                        });
                        continue;
                    }
                    _ => return Ok(()),
                }
            }
            (turts_mod_api::Behaviour::Gather, turts_sim::OrderTargetSim::Node(node)) => {
                let failure = audited_gather_start_failure(state, actor, *node);
                if let Some(reason) = failure {
                    orders.current = None;
                    orders.last_failure = Some(turts_sim::OrderFailure {
                        order: next.order,
                        reason,
                        tick: state.economy.tick,
                    });
                    continue;
                }
                let node_view = state.nodes.iter().find(|entry| entry.id == *node).unwrap();
                let item = state
                    .catalog
                    .as_ref()
                    .and_then(|catalog| {
                        catalog
                            .nodes
                            .iter()
                            .find(|definition| definition.id == node_view.content_id)
                    })
                    .map(|definition| definition.item.clone())
                    .ok_or_else(|| format!("queued Gather node {node:?} has no catalog item"))?;
                let inventory = state
                    .economy
                    .inventories
                    .iter()
                    .find(|inventory| inventory.unit == unit_id)
                    .ok_or_else(|| format!("queued Gather unit {unit_id} has no inventory"))?;
                let used = inventory
                    .items
                    .iter()
                    .map(|entry| u128::from(entry.on_hand))
                    .sum::<u128>();
                let has_other_item = inventory
                    .items
                    .iter()
                    .any(|entry| entry.on_hand > entry.reserved && entry.resource != item);
                let must_deliver = used >= u128::from(inventory.capacity) || has_other_item;
                set_audited_gather_cycle(state, unit_id, *node, must_deliver)?;
                set_audit_move_target(state, unit_id, None)?;
                return Ok(());
            }
            _ => {
                orders.current = None;
                orders.last_failure = Some(turts_sim::OrderFailure {
                    order: next.order,
                    reason: turts_sim::RejectReason::NotApplicable,
                    tick: state.economy.tick,
                });
            }
        }
    }
}

pub(super) fn start_next_audited_order_if_not_pending(
    state: &mut AuditState,
    unit_id: u32,
    orders: &mut turts_sim::UnitOrders,
) -> Result<(), String> {
    if state
        .pending_movement_orders
        .pending_member_counts
        .contains_key(&unit_id)
    {
        return Ok(());
    }
    start_next_audited_order(state, unit_id, orders)
}

fn audited_gather_start_failure(
    state: &AuditState,
    actor: &turts_sim::economy::views::RawUnitAudit,
    node: turts_sim::NodeId,
) -> Option<turts_sim::RejectReason> {
    use turts_sim::RejectReason as R;
    if !state
        .unit_types
        .iter()
        .find(|unit_type| unit_type.type_id == actor.unit_type)
        .is_some_and(|unit_type| unit_type.movement_speed.is_some())
    {
        return Some(R::NotMobile);
    }
    let Some(node_view) = state.nodes.iter().find(|entry| entry.id == node) else {
        return Some(R::TargetGone);
    };
    if node_view.remaining == 0 {
        return Some(R::NodeDepleted);
    }
    let Some(catalog) = &state.catalog else {
        return Some(R::MissingCapability);
    };
    let unit_content = state
        .unit_types
        .iter()
        .find(|entry| entry.type_id == actor.unit_type)
        .map(|entry| entry.content_id.as_str());
    let gatherer =
        unit_content.and_then(|content| catalog.units.iter().find(|unit| unit.id.is_text(content)));
    let Some(gatherer) = gatherer.and_then(|unit| unit.gatherer.as_ref()) else {
        return Some(R::MissingCapability);
    };
    let Some(node_def) = catalog
        .nodes
        .iter()
        .find(|definition| definition.id == node_view.content_id)
    else {
        return Some(R::TargetGone);
    };
    if !gatherer.items.contains(&node_def.item) {
        return Some(R::IncompatibleItem);
    }
    if !state
        .raw_orders
        .iter()
        .any(|entry| entry.unit == actor.unit_id)
        || !state
            .economy
            .inventories
            .iter()
            .any(|entry| entry.unit == actor.unit_id)
    {
        return Some(R::MissingCapability);
    }
    None
}

fn set_audited_gather_cycle(
    state: &mut AuditState,
    unit_id: u32,
    node: turts_sim::NodeId,
    must_deliver: bool,
) -> Result<(), String> {
    // One borrow of the body (a state is a handle: `DerefMut` borrows all of it), so that two rows can be held.
    let state = &mut **state;
    let raw = state
        .raw_orders
        .iter_mut()
        .find(|entry| entry.unit == unit_id)
        .ok_or_else(|| format!("queued Gather unit {unit_id} has no raw EconomyOrders row"))?;
    raw.node = Some(node);
    raw.deposit = Some(node);
    raw.receiver = None;
    raw.stage = if must_deliver {
        turts_sim::economy::gather::GatherStage::MovingToReceiver
    } else {
        turts_sim::economy::gather::GatherStage::MovingToNode
    };
    raw.rate_carry = 0;
    let public = state
        .economy
        .orders
        .iter_mut()
        .find(|entry| entry.unit == unit_id)
        .ok_or_else(|| format!("queued Gather unit {unit_id} has no public EconomyOrders row"))?;
    public.node = Some(node);
    public.receiver = None;
    public.stage = raw.stage;
    Ok(())
}

/// The audited form of the depletion rule (design 5.3 with M2 design 5): a gather cycle that
/// is active and holds unreserved cargo delivers it before its order fails with
/// `node_depleted`.
fn audited_gather_delivers_cargo(state: &AuditState, unit_id: u32) -> bool {
    let active = state.raw_orders.iter().any(|entry| {
        entry.unit == unit_id && entry.stage != turts_sim::economy::gather::GatherStage::Idle
    });
    let cargo = state
        .economy
        .inventories
        .iter()
        .find(|inventory| inventory.unit == unit_id)
        .is_some_and(|inventory| {
            inventory
                .items
                .iter()
                .any(|item| item.on_hand > item.reserved)
        });
    active && cargo
}

fn clear_audited_gather_cycle(state: &mut AuditState, unit_id: u32) -> Result<(), String> {
    if let Some(raw) = state
        .raw_orders
        .iter_mut()
        .find(|entry| entry.unit == unit_id)
    {
        raw.node = None;
        raw.deposit = None;
        raw.receiver = None;
        raw.stage = turts_sim::economy::gather::GatherStage::Idle;
        raw.rate_carry = 0;
    }
    if let Some(public) = state
        .economy
        .orders
        .iter_mut()
        .find(|entry| entry.unit == unit_id)
    {
        public.node = None;
        public.receiver = None;
        public.stage = turts_sim::economy::gather::GatherStage::Idle;
    }
    set_audit_move_target(state, unit_id, None)
}

pub(super) fn set_audit_move_target(
    state: &mut AuditState,
    unit_id: u32,
    target: Option<turts_mod_api::WorldPos>,
) -> Result<(), String> {
    let unit = state
        .raw_units
        .iter_mut()
        .find(|unit| unit.unit_id == unit_id)
        .ok_or_else(|| format!("order transition names absent unit {unit_id}"))?;
    unit.move_target = target;
    Ok(())
}

fn reset_audited_weapon_target(state: &mut AuditState, unit_id: u32) {
    if let Some(weapon) = state
        .raw_weapons
        .iter_mut()
        .find(|weapon| weapon.unit == unit_id)
    {
        weapon.last_target = None;
        weapon.ordered_target_fired = None;
    }
    let body = &mut **state;
    body.economy.m3.raw_weapons.clone_from(&body.raw_weapons);
}

fn clear_audit_gather(state: &mut AuditState, unit_id: u32) {
    if let Some(row) = state.raw_orders.iter_mut().find(|row| row.unit == unit_id) {
        row.node = None;
        row.deposit = None;
        row.receiver = None;
        row.stage = turts_sim::economy::gather::GatherStage::Idle;
        row.rate_carry = 0;
    }
    if let Some(row) = state
        .economy
        .orders
        .iter_mut()
        .find(|row| row.unit == unit_id)
    {
        row.node = None;
        row.receiver = None;
        row.stage = turts_sim::economy::gather::GatherStage::Idle;
    }
}

pub(super) fn store_audited_unit_orders(
    state: &mut AuditState,
    unit_id: u32,
    orders: turts_sim::UnitOrders,
) {
    state.unit_orders.retain(|entry| entry.unit_id != unit_id);
    if orders != Default::default() {
        state
            .unit_orders
            .push(turts_sim::economy::views::RawUnitOrdersAudit { unit_id, orders });
        state.unit_orders.sort_by_key(|entry| entry.unit_id);
    }
}

fn validate_legacy_gather_order_state(
    order: &turts_sim::OrderCommand,
    unit_id: u32,
    before: &AuditState,
    after: &AuditState,
) -> Result<(), String> {
    use turts_mod_api::Behaviour;
    let preserves_pending_gather = order.behaviour == Behaviour::Attack
        && order.queue == turts_sim::QueueMode::Append
        && before
            .pending_movement_orders
            .pending_member_counts
            .contains_key(&unit_id);
    let should_clear = matches!(order.behaviour, Behaviour::Move | Behaviour::Stop)
        || (order.behaviour == Behaviour::Attack && !preserves_pending_gather);
    let mut expected_raw = before
        .raw_orders
        .iter()
        .find(|row| row.unit == unit_id)
        .cloned();
    let mut expected_view = before
        .economy
        .orders
        .iter()
        .find(|row| row.unit == unit_id)
        .cloned();
    if should_clear {
        if let Some(row) = &mut expected_raw {
            row.node = None;
            row.deposit = None;
            row.receiver = None;
            row.stage = turts_sim::economy::gather::GatherStage::Idle;
            row.rate_carry = 0;
        }
        if let Some(row) = &mut expected_view {
            row.node = None;
            row.receiver = None;
            row.stage = turts_sim::economy::gather::GatherStage::Idle;
        }
    }
    if order.behaviour == Behaviour::Gather {
        let turts_sim::OrderTargetSim::Node(node) = &order.target else {
            if after.raw_orders.iter().find(|row| row.unit == unit_id) != expected_raw.as_ref() {
                return Err(format!(
                    "Gather for unit {unit_id} changed M2 order state with a wrong target"
                ));
            }
            return Ok(());
        };
        let after_orders = unit_orders_for(after, unit_id);
        let current_is_gather = after_orders.current.as_ref().is_some_and(|current| {
            current.behaviour == Behaviour::Gather
                && current.target == turts_sim::OrderTargetSim::Node(*node)
        });
        if current_is_gather {
            let depleted = before
                .nodes
                .iter()
                .any(|entry| entry.id == *node && entry.remaining == 0);
            if !depleted {
                if let Some(row) = &mut expected_raw {
                    row.node = Some(*node);
                    row.deposit = Some(*node);
                    row.receiver = None;
                    row.stage = turts_sim::economy::gather::GatherStage::MovingToNode;
                    row.rate_carry = 0;
                } else {
                    return Err(format!(
                        "Gather for unit {unit_id} has no M2 EconomyOrders row"
                    ));
                }
                if let Some(row) = &mut expected_view {
                    row.node = Some(*node);
                    row.receiver = None;
                    row.stage = turts_sim::economy::gather::GatherStage::MovingToNode;
                }
            } else if let Some(row) = &mut expected_raw {
                row.node = None;
                row.deposit = None;
                row.receiver = None;
                row.stage = turts_sim::economy::gather::GatherStage::Idle;
                row.rate_carry = 0;
                if let Some(view) = &mut expected_view {
                    view.node = None;
                    view.receiver = None;
                    view.stage = turts_sim::economy::gather::GatherStage::Idle;
                }
            }
        }
    }
    if after.raw_orders.iter().find(|row| row.unit == unit_id) != expected_raw.as_ref()
        || after.economy.orders.iter().find(|row| row.unit == unit_id) != expected_view.as_ref()
    {
        let reason = if order.behaviour == Behaviour::Gather {
            "did not assign the M2 gather cycle"
        } else {
            "did not clear the M2 gather cycle"
        };
        return Err(format!("order for unit {unit_id} {reason}"));
    }
    Ok(())
}

fn validate_attack_weapon_target_reset(
    order: &turts_sim::OrderCommand,
    unit_id: u32,
    before: &AuditState,
    after: &AuditState,
) -> Result<(), String> {
    if order.behaviour != turts_mod_api::Behaviour::Attack {
        return Ok(());
    }
    let before_orders = unit_orders_for(before, unit_id);
    let starts_now = order.queue == turts_sim::QueueMode::Replace
        || (before_orders.current.is_none()
            && raw_move_target(before, unit_id).is_none()
            && !before
                .pending_movement_orders
                .pending_member_counts
                .contains_key(&unit_id));
    let mut expected = before.raw_weapons.clone();
    if starts_now && let Some(weapon) = expected.iter_mut().find(|weapon| weapon.unit == unit_id) {
        weapon.last_target = None;
        weapon.ordered_target_fired = None;
    }
    if after.raw_weapons != expected || after.economy.m3.raw_weapons != expected {
        return Err(format!(
            "Attack for unit {unit_id} changed weapon target history outside its accepted start"
        ));
    }
    Ok(())
}

fn validate_set_enabled_state(
    order: &turts_sim::OrderCommand,
    unit_id: u32,
    before: &AuditState,
    after: &AuditState,
    operation_events: &[EconomyEvent],
) -> Result<(), String> {
    let turts_mod_api::Behaviour::SetEnabled(enabled) = order.behaviour else {
        return Ok(());
    };
    let was_enabled = before.disabled.binary_search(&unit_id).is_err();
    let changed = was_enabled != enabled;
    let mut expected = before.clone();
    if enabled {
        expected.disabled.retain(|unit| *unit != unit_id);
    } else if !expected.disabled.contains(&unit_id) {
        expected.disabled.push(unit_id);
        expected.disabled.sort_unstable();
    }
    for row in expected
        .raw_extractors
        .iter_mut()
        .filter(|row| row.unit == unit_id)
    {
        row.enabled = enabled;
        if changed && !enabled {
            row.rate_carry = 0;
        }
    }
    for row in expected
        .raw_inserters
        .iter_mut()
        .filter(|row| row.unit == unit_id)
    {
        row.enabled = enabled;
    }
    for row in expected
        .raw_weapons
        .iter_mut()
        .filter(|row| row.unit == unit_id)
    {
        row.enabled = enabled;
    }
    {
        let body = &mut *expected;
        body.economy.m3.disabled.clone_from(&body.disabled);
        body.economy
            .m3
            .raw_extractors
            .clone_from(&body.raw_extractors);
        body.economy
            .m3
            .raw_inserters
            .clone_from(&body.raw_inserters);
        body.economy.m3.raw_weapons.clone_from(&body.raw_weapons);
    }
    let expected_event = if changed {
        let ordinal = before
            .next_event_ordinal
            .ok_or("SetEnabled has no event ordinal")?;
        expected.next_event_ordinal = Some(
            ordinal
                .checked_add(1)
                .ok_or("SetEnabled event ordinal overflow")?,
        );
        let event = EconomyEvent {
            tick: before.economy.tick,
            ordinal,
            owner_slot: before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == unit_id)
                .map_or(0, |unit| unit.owner_slot),
            kind: turts_sim::EconomyEventKind::EnabledChanged {
                unit: unit_id,
                enabled,
            },
        };
        expected.pending_events.push(event.clone());
        Some(event)
    } else {
        None
    };
    if operation_events != expected_event.iter().cloned().collect::<Vec<_>>() {
        return Err(format!(
            "SetEnabled for unit {unit_id} has the wrong state-change event"
        ));
    }
    if expected != *after {
        return Err(format!(
            "SetEnabled for unit {unit_id} changed state outside enabled policy"
        ));
    }
    Ok(())
}

fn validate_immediate_economy_order(
    order: &turts_sim::OrderCommand,
    unit_id: u32,
    before: &AuditState,
    after: &AuditState,
    operation_events: &[EconomyEvent],
) -> Result<(), String> {
    match (&order.behaviour, &order.target) {
        (turts_mod_api::Behaviour::Produce, turts_sim::OrderTargetSim::Content(recipe)) => {
            validate_produce_order(unit_id, recipe, before, after, operation_events)
        }
        (turts_mod_api::Behaviour::CancelProduction, turts_sim::OrderTargetSim::Job(job)) => {
            validate_cancel_order(unit_id, *job, order, before, after, operation_events)
        }
        (turts_mod_api::Behaviour::Remove, turts_sim::OrderTargetSim::None) => {
            validate_remove_order(unit_id, before, after, operation_events)
        }
        _ => Ok(()),
    }
}

fn validate_remove_order(
    unit_id: u32,
    before: &AuditState,
    after: &AuditState,
    events: &[EconomyEvent],
) -> Result<(), String> {
    use turts_sim::economy::events::{DestroyedLine, DestroyedLocation, RemoveCause};

    let actor = before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .ok_or("Remove actor is absent from prior state")?;
    let content_id = before
        .unit_types
        .iter()
        .find(|kind| kind.type_id == actor.unit_type)
        .map(|kind| kind.content_id.as_str())
        .ok_or("Remove actor type is absent from prior state")?;
    let unit_policy = before
        .catalog
        .as_ref()
        .and_then(|catalog| {
            catalog
                .units
                .iter()
                .find(|unit| unit.id.is_text(content_id))
        })
        .ok_or("Remove actor is absent from immutable catalog")?;
    if !unit_policy
        .removal
        .as_ref()
        .is_some_and(|policy| policy.by_command)
    {
        return Err("accepted Remove lacks catalog command-removal permission".into());
    }

    let mut destroyed = Vec::<DestroyedLine>::new();
    if let Some(inventory) = before
        .economy
        .inventories
        .iter()
        .find(|inventory| inventory.unit == unit_id)
    {
        for item in &inventory.items {
            if item.on_hand > 0 {
                destroyed.push(DestroyedLine {
                    location: DestroyedLocation::Inventory(unit_id),
                    item: item.resource.clone(),
                    amount: item.on_hand,
                });
            }
        }
    }
    if let Some(inventory) = before
        .raw_output_inventories
        .iter()
        .find(|inventory| inventory.unit == unit_id)
    {
        for (item, account) in &inventory.items {
            if account.on_hand > 0 {
                destroyed.push(DestroyedLine {
                    location: DestroyedLocation::Output(unit_id),
                    item: item.clone(),
                    amount: account.on_hand,
                });
            }
        }
    }
    for belt_record in &before.raw_belts {
        if let Some(piece) = belt_record
            .pieces
            .iter()
            .find(|piece| piece.unit == unit_id)
        {
            let mut items_by_id = BTreeMap::<turts_mod_api::ContentId, u64>::new();
            for slot in &piece.slots {
                if let Some(item) = &slot.item {
                    *items_by_id.entry(item.clone()).or_default() += 1;
                }
            }
            destroyed.extend(items_by_id.into_iter().map(|(item, amount)| DestroyedLine {
                location: DestroyedLocation::BeltPiece(unit_id),
                item,
                amount,
            }));
        }
    }
    destroyed
        .sort_by(|left, right| (left.location, &left.item).cmp(&(right.location, &right.item)));
    let mut event_base = before.clone();
    for prefix in events.iter().take(events.len().saturating_sub(1)) {
        if !matches!(prefix.kind,turts_sim::EconomyEventKind::ProgressCharged{unit,..}|turts_sim::EconomyEventKind::DestructionRefunded{unit,..} if unit==unit_id)
            || prefix.owner_slot != actor.owner_slot
            || Some(prefix.ordinal) != event_base.next_event_ordinal
            || prefix.tick != before.economy.tick
        {
            return Err("Remove has an unrelated or misordered accounting prefix".into());
        }
        event_base.append_order_event(prefix.clone());
    }
    let event = event_for_order(
        &event_base,
        unit_id,
        turts_sim::EconomyEventKind::Destroyed {
            unit: unit_id,
            cause: RemoveCause::Removed,
            items: destroyed,
        },
    )?;
    if events.last() != Some(&event) {
        return Err("Remove destruction event differs from captured unit contents".into());
    }

    let mut expected = before.clone();
    for prefix in events.iter().take(events.len().saturating_sub(1)) {
        if let turts_sim::EconomyEventKind::DestructionRefunded { credited, .. } = &prefix.kind {
            for row in credited {
                let endpoint = match row.source {
                    turts_sim::economy::events::EventSource::Slot(id) => {
                        turts_sim::ReservationEndpointView::Slot(id)
                    }
                    turts_sim::economy::events::EventSource::Inventory(id) => {
                        turts_sim::ReservationEndpointView::Inventory(id)
                    }
                    turts_sim::economy::events::EventSource::Output(id) => {
                        turts_sim::ReservationEndpointView::Output(id)
                    }
                };
                adjust_order_cost(
                    &mut expected,
                    &endpoint,
                    &row.resource,
                    i128::from(row.amount),
                    0,
                )?;
            }
        }
        expected.append_order_event(prefix.clone());
    }
    for job in before
        .raw_queues
        .iter()
        .filter(|queue| queue.producer == unit_id)
        .flat_map(|queue| &queue.jobs)
    {
        if let Some(reservation) = &job.reservation {
            for row in &reservation.lines {
                adjust_order_cost(
                    &mut expected,
                    &row.endpoint,
                    &row.resource,
                    0,
                    -i128::from(row.amount),
                )?;
            }
            for claim in &mut expected.ledger_claims {
                if matches!(claim,turts_sim::ReservationClaimView::Active{map_job_id,..} if *map_job_id==job.id)
                {
                    *claim = turts_sim::ReservationClaimView::Closed { map_job_id: job.id };
                }
            }
        }
    }
    expected.economy.construction.sites.remove(&unit_id);
    expected.economy.construction.held.remove(&unit_id);
    expected.raw_repairs.retain(|row| row.repairer != unit_id);
    for row in &mut expected.raw_repairs {
        if row
            .action
            .as_ref()
            .is_some_and(|action| action.target == unit_id)
        {
            row.action = None;
            row.hold = None;
        }
    }
    expected
        .raw_repairs
        .retain(|row| row.action.is_some() || row.hold.is_some() || !row.remainders.is_empty());
    expected
        .economy
        .repairs
        .retain(|row| row.repairer != unit_id && row.target != unit_id);
    expected.raw_units.retain(|unit| unit.unit_id != unit_id);
    expected.units.retain(|unit| unit.unit_id != unit_id);
    expected
        .economy
        .units
        .retain(|unit| unit.unit_id != unit_id);
    expected
        .unit_orders
        .retain(|orders| orders.unit_id != unit_id);
    expected
        .raw_inventories
        .retain(|inventory| inventory.unit != unit_id);
    expected
        .economy
        .inventories
        .retain(|inventory| inventory.unit != unit_id);
    expected.raw_orders.retain(|order| order.unit != unit_id);
    expected
        .economy
        .orders
        .retain(|order| order.unit != unit_id);
    for order in expected
        .raw_orders
        .iter_mut()
        .filter(|order| order.unit != unit_id)
    {
        if order.receiver == Some(unit_id) {
            order.receiver = None;
        }
    }
    for order in expected
        .economy
        .orders
        .iter_mut()
        .filter(|order| order.unit != unit_id)
    {
        if order.receiver == Some(unit_id) {
            order.receiver = None;
        }
    }
    expected
        .raw_queues
        .retain(|queue| queue.producer != unit_id);
    expected
        .economy
        .queues
        .retain(|queue| queue.producer != unit_id);
    expected
        .raw_output_inventories
        .retain(|inventory| inventory.unit != unit_id);
    expected.raw_belts = remove_audit_belt_piece(&before.raw_belts, unit_id)?;
    expected
        .raw_inserters
        .retain(|inserter| inserter.unit != unit_id);
    for inserter in &mut expected.raw_inserters {
        if inserter.source == Some(unit_id) {
            inserter.source = None;
        }
        if inserter.destination == Some(unit_id) {
            inserter.destination = None;
        }
    }
    expected
        .raw_extractors
        .retain(|extractor| extractor.unit != unit_id);
    expected.raw_weapons.retain(|weapon| weapon.unit != unit_id);
    for weapon in &mut expected.raw_weapons {
        if weapon.last_target == Some(unit_id) {
            weapon.last_target = None;
        }
    }
    expected.raw_healths.retain(|health| health.unit != unit_id);
    remove_operating_contribution(&mut expected, unit_id)?;
    expected.disabled.retain(|unit| *unit != unit_id);
    if !expected.removed_units.contains(&unit_id) {
        expected.removed_units.push(unit_id);
        expected.removed_units.sort_unstable();
    }
    expected.economy.m3.raw_output_inventories = expected.raw_output_inventories.clone();
    expected.economy.m3.raw_belts = expected.raw_belts.clone();
    expected.economy.m3.raw_inserters = expected.raw_inserters.clone();
    expected.economy.m3.raw_extractors = expected.raw_extractors.clone();
    expected.economy.m3.raw_weapons = expected.raw_weapons.clone();
    expected.economy.m3.raw_healths = expected
        .raw_healths
        .iter()
        .filter(|health| {
            expected
                .raw_units
                .iter()
                .any(|unit| unit.unit_id == health.unit)
        })
        .cloned()
        .collect();
    expected.economy.m3.disabled = expected.disabled.clone();
    expected.economy.m3.removed_units.clear();
    expected.append_order_event(event);
    if expected != *after {
        let expected_json = serde_json::to_value(&expected).unwrap_or_default();
        let after_json = serde_json::to_value(after).unwrap_or_default();
        let differing_fields = expected_json
            .as_object()
            .into_iter()
            .flat_map(|expected_fields| expected_fields.keys())
            .filter(|field| expected_json.get(*field) != after_json.get(*field))
            .cloned()
            .collect::<Vec<_>>();
        let expected_economy = serde_json::to_value(&expected.economy).unwrap_or_default();
        let after_economy = serde_json::to_value(&after.economy).unwrap_or_default();
        let differing_economy_fields = expected_economy
            .as_object()
            .into_iter()
            .flat_map(|expected_fields| expected_fields.keys())
            .filter(|field| expected_economy.get(*field) != after_economy.get(*field))
            .cloned()
            .collect::<Vec<_>>();
        return Err(format!(
            "Remove changed state outside its catalog-derived destruction delta: {differing_fields:?}, economy {differing_economy_fields:?}"
        ));
    }
    Ok(())
}

fn remove_audit_belt_piece(
    belts: &[turts_sim::economy::views_m3::RawBeltAudit],
    unit_id: u32,
) -> Result<Vec<turts_sim::economy::views_m3::RawBeltAudit>, String> {
    use turts_sim::economy::views_m3::RawBeltAudit;
    let mut result = Vec::new();
    for belt_record in belts {
        let Some(index) = belt_record
            .pieces
            .iter()
            .position(|piece| piece.unit == unit_id)
        else {
            result.push(belt_record.clone());
            continue;
        };
        let slots_per_piece = usize::from(belt_record.slots_per_piece);
        if slots_per_piece == 0
            || belt_record.raw_slots.len() != belt_record.pieces.len() * slots_per_piece
        {
            return Err("Remove encountered malformed captured conveyor slots".into());
        }
        let split = |start: usize, end: usize| -> Option<RawBeltAudit> {
            (start < end).then(|| RawBeltAudit {
                first_piece: belt_record.pieces[start].unit,
                definition: belt_record.definition.clone(),
                owner_slot: belt_record.owner_slot,
                slots_per_piece: belt_record.slots_per_piece,
                slots_per_second: belt_record.slots_per_second,
                rate_carry: belt_record.rate_carry,
                raw_slots: belt_record.raw_slots[start * slots_per_piece..end * slots_per_piece]
                    .to_vec(),
                pieces: belt_record.pieces[start..end].to_vec(),
            })
        };
        if let Some(left) = split(0, index) {
            result.push(left);
        }
        if let Some(right) = split(index + 1, belt_record.pieces.len()) {
            result.push(right);
        }
    }
    result.sort_by_key(|belt_record| belt_record.first_piece);
    Ok(result)
}

fn validate_produce_order(
    producer: u32,
    recipe_id: &turts_mod_api::ContentId,
    before: &AuditState,
    after: &AuditState,
    events: &[EconomyEvent],
) -> Result<(), String> {
    before
        .catalog
        .as_ref()
        .ok_or("Produce has no captured immutable catalog")?;
    let job_policy = captured_order_job_policy(before, producer, recipe_id)?;
    let actor = before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == producer)
        .ok_or("Produce producer is absent from prior state")?;
    let owner = actor.owner_slot;
    let next_job = before.allocators.next_values().2;
    let next_job_after = next_job.checked_add(1).ok_or("Produce JobId overflow")?;
    let duration = before
        .compiled_durations
        .iter()
        .find(|duration| duration.recipe == *recipe_id)
        .map(|duration| duration.ticks)
        .ok_or("Produce duration is absent from captured catalog")?;
    // API 0.2.31: research changes the time that a producer of the slot needs.
    let duration = crate::stats::job_ticks(before, producer, recipe_id, duration);
    let new_job = match job_policy.payment {
        turts_mod_api::PaymentPolicy::ChargeOnQueue => next_raw_job(
            producer,
            owner,
            recipe_id,
            &job_policy.costs,
            next_job,
            duration,
            true,
        )?,
        turts_mod_api::PaymentPolicy::ReserveThenCharge => next_raw_job(
            producer,
            owner,
            recipe_id,
            &job_policy.costs,
            next_job,
            duration,
            false,
        )?,
        turts_mod_api::PaymentPolicy::ChargeOverTime => {
            let mut job = next_raw_job(producer, owner, recipe_id, &[], next_job, duration, true)?;
            job.0.funding = Some(Default::default());
            job
        }
    };
    let expected_event = event_for_order(
        before,
        producer,
        turts_sim::EconomyEventKind::ProductionQueued {
            producer,
            job: next_job,
            recipe: recipe_id.clone(),
        },
    )?;
    if events != [expected_event.clone()] {
        return Err("Produce event differs from requested recipe and allocated JobId".into());
    }
    let mut expected = before.clone();
    let queue = expected
        .raw_queues
        .iter_mut()
        .find(|queue| queue.producer == producer)
        .ok_or("Produce producer has no raw queue")?;
    queue.jobs.push(new_job.0.clone());
    expected.raw_queues.sort_by_key(|queue| queue.producer);
    let public_queue = expected
        .economy
        .queues
        .iter_mut()
        .find(|queue| queue.producer == producer)
        .ok_or("Produce producer has no public queue")?;
    public_queue.jobs.push(new_job.1.clone());
    expected.economy.queues.sort_by_key(|queue| queue.producer);
    let (next_unit, next_node, _) = before.allocators.next_values();
    expected
        .allocators
        .set_next_values(next_unit, next_node, next_job_after);
    for cost in job_policy
        .costs
        .iter()
        .filter(|_| job_policy.payment != turts_mod_api::PaymentPolicy::ChargeOverTime)
    {
        let endpoint = match cost.source {
            turts_mod_api::CostSource::SlotBalance => {
                turts_sim::ReservationEndpointView::Slot(owner)
            }
            turts_mod_api::CostSource::ProducerInventory => {
                turts_sim::ReservationEndpointView::Inventory(producer)
            }
        };
        let reserved = job_policy.payment == turts_mod_api::PaymentPolicy::ReserveThenCharge;
        adjust_order_cost(
            &mut expected,
            &endpoint,
            &cost.resource,
            if reserved {
                0
            } else {
                -i128::from(cost.amount)
            },
            if reserved { i128::from(cost.amount) } else { 0 },
        )?;
    }
    if job_policy.payment == turts_mod_api::PaymentPolicy::ReserveThenCharge {
        let lines = canonical_order_costs(&job_policy.costs)
            .iter()
            .map(|cost| turts_sim::ReservationLineView {
                endpoint: match cost.source {
                    turts_mod_api::CostSource::SlotBalance => {
                        turts_sim::ReservationEndpointView::Slot(owner)
                    }
                    turts_mod_api::CostSource::ProducerInventory => {
                        turts_sim::ReservationEndpointView::Inventory(producer)
                    }
                },
                resource: cost.resource.clone(),
                amount: cost.amount,
            })
            .collect();
        expected
            .ledger_claims
            .push(turts_sim::ReservationClaimView::Active {
                map_job_id: next_job,
                token_job_id: next_job,
                lines,
            });
    }
    if let Some(view) = &mut expected.economy.operating {
        let q = view.rate_q;
        view.jobs.push(turts_sim::economy::views::OperatingJobView {
            unit: producer,
            job: next_job,
            done: 0,
            total: duration.checked_mul(q).ok_or("paid job total overflows")?,
            held: false,
            held_since_tick: 0,
            funding: job_policy
                .payment
                .eq(&turts_mod_api::PaymentPolicy::ChargeOverTime)
                .then(Default::default),
        });
        view.jobs.sort_by_key(|row| (row.unit, row.job));
    }
    expected.append_order_event(expected_event);
    if expected != *after {
        return Err(
            "Produce changed state outside the catalog-derived job, payment and event delta".into(),
        );
    }
    Ok(())
}

struct ExpectedQueuedJob(turts_sim::economy::views::RawJobAudit, turts_sim::JobView);

#[derive(Debug, Clone)]
struct OrderJobPolicy {
    costs: Vec<turts_sim::CostView>,
    payment: turts_mod_api::PaymentPolicy,
    refunds: turts_mod_api::CancelRefunds,
}

fn captured_order_job_policy(
    before: &AuditState,
    producer: u32,
    id: &turts_mod_api::ContentId,
) -> Result<OrderJobPolicy, String> {
    let catalog = before
        .catalog
        .as_ref()
        .ok_or("order job has no captured catalog")?;
    let unit_type = before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == producer)
        .and_then(|unit| {
            before
                .unit_types
                .iter()
                .find(|kind| kind.type_id == unit.unit_type)
        })
        .ok_or("order job producer type is absent")?;
    let unit = catalog
        .units
        .iter()
        .find(|unit| unit.id.is_text(&unit_type.content_id))
        .ok_or("order job producer definition is absent")?;
    if unit.research.is_some() {
        let technology = catalog
            .technologies
            .iter()
            .find(|technology| technology.id == *id)
            .ok_or("order job technology is absent from captured catalog")?;
        Ok(OrderJobPolicy {
            costs: technology.costs.clone(),
            payment: technology.payment,
            refunds: technology.refunds,
        })
    } else if unit.machine_recipe.as_ref() == Some(id) {
        let recipe = catalog
            .item_recipes
            .iter()
            .find(|recipe| recipe.id == *id)
            .ok_or("order machine recipe is absent from captured catalog")?;
        Ok(OrderJobPolicy {
            costs: recipe
                .inputs
                .iter()
                .map(|input| turts_sim::CostView {
                    source: turts_mod_api::CostSource::ProducerInventory,
                    resource: input.item.clone(),
                    amount: input.amount,
                })
                .collect(),
            payment: turts_mod_api::PaymentPolicy::ChargeOnQueue,
            refunds: turts_mod_api::CancelRefunds {
                queued: turts_mod_api::RefundRatio {
                    numerator: 0,
                    denominator: 1,
                },
                running: recipe.refunds.running,
                output_blocked: recipe.refunds.output_blocked,
                destroyed: turts_mod_api::RefundRatio::ZERO,
            },
        })
    } else {
        let recipe = catalog
            .recipes
            .iter()
            .find(|recipe| recipe.id == *id)
            .ok_or("order job recipe is absent from captured catalog")?;
        Ok(OrderJobPolicy {
            // API 0.2.31: research changes the cost that a producer of the slot pays.
            costs: crate::stats::job_costs(before, producer, recipe),
            payment: recipe.payment,
            refunds: recipe.refunds,
        })
    }
}

fn next_raw_job(
    producer: u32,
    owner_slot: u8,
    recipe_id: &turts_mod_api::ContentId,
    costs: &[turts_sim::CostView],
    id: u64,
    duration: u64,
    charge_now: bool,
) -> Result<ExpectedQueuedJob, String> {
    let reservation_costs = if charge_now {
        costs.to_vec()
    } else {
        canonical_order_costs(costs)
    };
    let charged = if charge_now {
        costs
            .iter()
            .map(|cost| turts_sim::CostView {
                source: cost.source,
                resource: cost.resource.clone(),
                amount: cost.amount,
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let reserved = if charge_now {
        Vec::new()
    } else {
        reservation_costs
            .iter()
            .map(|cost| turts_sim::CostView {
                source: cost.source,
                resource: cost.resource.clone(),
                amount: cost.amount,
            })
            .collect::<Vec<_>>()
    };
    let raw_lines = |reserved: bool| {
        (if charge_now {
            costs
        } else {
            &reservation_costs
        })
        .iter()
        .filter(|_| reserved)
        .map(|cost| turts_sim::ReservationLineView {
            endpoint: match cost.source {
                turts_mod_api::CostSource::SlotBalance => {
                    turts_sim::ReservationEndpointView::Slot(owner_slot)
                }
                turts_mod_api::CostSource::ProducerInventory => {
                    turts_sim::ReservationEndpointView::Inventory(producer)
                }
            },
            resource: cost.resource.clone(),
            amount: cost.amount,
        })
        .collect::<Vec<_>>()
    };
    let raw_charged = if charge_now {
        raw_lines(true)
    } else {
        Vec::new()
    };
    let reservation_lines = if charge_now {
        Vec::new()
    } else {
        raw_lines(true)
    };
    let raw = turts_sim::economy::views::RawJobAudit {
        funding: None,

        id,
        recipe: recipe_id.clone(),
        stage: turts_sim::economy::production::JobStage::Queued,
        elapsed_ticks: 0,
        duration_ticks: duration,
        charged: raw_charged,
        reservation: (!charge_now).then_some(turts_sim::economy::views::RawReservationAudit {
            job_id: id,
            lines: reservation_lines,
        }),
    };
    let public = turts_sim::JobView {
        id,
        recipe: recipe_id.clone(),
        stage: turts_sim::economy::production::JobStage::Queued,
        elapsed_ticks: 0,
        duration_ticks: duration,
        charged,
        reserved,
    };
    Ok(ExpectedQueuedJob(raw, public))
}

fn adjust_order_cost(
    state: &mut AuditState,
    endpoint: &turts_sim::ReservationEndpointView,
    resource: &turts_mod_api::ContentId,
    on_hand_delta: i128,
    reserved_delta: i128,
) -> Result<(), String> {
    let add = |value: u64, delta: i128| -> Result<u64, String> {
        u64::try_from(
            i128::from(value)
                .checked_add(delta)
                .ok_or("order cost overflow")?,
        )
        .map_err(|_| "order cost balance underflow/overflow".into())
    };
    match endpoint {
        turts_sim::ReservationEndpointView::Slot(slot) => {
            let balance = state
                .economy
                .balances
                .iter_mut()
                .find(|row| row.slot == *slot && row.resource == *resource)
                .ok_or("order cost slot balance missing")?;
            balance.on_hand = add(balance.on_hand, on_hand_delta)?;
            balance.reserved = add(balance.reserved, reserved_delta)?;
        }
        turts_sim::ReservationEndpointView::Inventory(unit) => {
            let inventory = state
                .economy
                .inventories
                .iter_mut()
                .find(|row| row.unit == *unit)
                .ok_or("order cost inventory missing")?;
            let item = inventory
                .items
                .iter_mut()
                .find(|item| item.resource == *resource)
                .ok_or("order cost inventory item missing")?;
            item.on_hand = add(item.on_hand, on_hand_delta)?;
            item.reserved = add(item.reserved, reserved_delta)?;
        }
        turts_sim::ReservationEndpointView::Output(_) => {
            return Err("production cost cannot use output inventory".into());
        }
    }
    Ok(())
}

fn validate_cancel_order(
    producer: u32,
    job: turts_sim::JobId,
    _order: &turts_sim::OrderCommand,
    before: &AuditState,
    after: &AuditState,
    events: &[EconomyEvent],
) -> Result<(), String> {
    let queue = before
        .raw_queues
        .iter()
        .find(|queue| queue.producer == producer)
        .ok_or("Cancel producer queue is absent")?;
    let job_index = queue
        .jobs
        .iter()
        .position(|entry| entry.id == job.0)
        .ok_or("Cancel target job is absent from prior state")?;
    let target = &queue.jobs[job_index];
    let job_policy = captured_order_job_policy(before, producer, &target.recipe)?;
    let (ratio, refunds, releases) = match target.stage {
        turts_sim::economy::production::JobStage::Queued => (
            job_policy.refunds.queued,
            if job_policy.payment == turts_mod_api::PaymentPolicy::ChargeOnQueue {
                target.charged.clone()
            } else {
                Vec::new()
            },
            target
                .reservation
                .as_ref()
                .map_or_else(Vec::new, |reservation| reservation.lines.clone()),
        ),
        turts_sim::economy::production::JobStage::Running => (
            job_policy.refunds.running,
            target.charged.clone(),
            Vec::new(),
        ),
        turts_sim::economy::production::JobStage::OutputBlocked => (
            job_policy.refunds.output_blocked,
            target.charged.clone(),
            Vec::new(),
        ),
    };
    let owner = before
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == producer)
        .map(|unit| unit.owner_slot)
        .ok_or("Cancel producer is absent from prior state")?;
    let refund_events = refunds
        .iter()
        .map(|line| {
            Ok(turts_sim::CostLine {
                source: event_source_from_endpoint(&line.endpoint),
                resource: line.resource.clone(),
                amount: refund_amount(line.amount, ratio)?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let released_events = releases
        .iter()
        .map(|line| turts_sim::CostLine {
            source: event_source_from_endpoint(&line.endpoint),
            resource: line.resource.clone(),
            amount: line.amount,
        })
        .collect::<Vec<_>>();
    let expected_event = event_for_order(
        before,
        producer,
        turts_sim::EconomyEventKind::ProductionCancelled {
            producer,
            job: job.0,
            released: released_events,
            refunded: refund_events.clone(),
        },
    )?;
    if events != [expected_event.clone()] {
        return Err("Cancel event differs from the prior job and catalog refund policy".into());
    }
    let mut expected = before.clone();
    expected
        .raw_queues
        .iter_mut()
        .find(|queue| queue.producer == producer)
        .unwrap()
        .jobs
        .remove(job_index);
    expected
        .economy
        .queues
        .iter_mut()
        .find(|queue| queue.producer == producer)
        .ok_or("Cancel public queue is absent")?
        .jobs
        .retain(|entry| entry.id != job.0);
    for (line, event_line) in refunds.iter().zip(&refund_events) {
        if event_line.amount != 0 {
            adjust_order_cost(
                &mut expected,
                &line.endpoint,
                &line.resource,
                i128::from(event_line.amount),
                0,
            )?;
        }
    }
    for line in &releases {
        adjust_order_cost(
            &mut expected,
            &line.endpoint,
            &line.resource,
            0,
            -i128::from(line.amount),
        )?;
    }
    if target.reservation.is_some() {
        for claim in &mut expected.ledger_claims {
            if matches!(claim, turts_sim::ReservationClaimView::Active { map_job_id, .. } if *map_job_id == job.0)
            {
                *claim = turts_sim::ReservationClaimView::Closed { map_job_id: job.0 };
            }
        }
    }
    expected.append_order_event(expected_event);
    if expected != *after {
        return Err("Cancel changed state outside requested job removal, refund, reservation release and event".into());
    }
    let _ = owner;
    Ok(())
}

fn refund_amount(amount: u64, ratio: turts_mod_api::RefundRatio) -> Result<u64, String> {
    if ratio.denominator == 0 {
        return Err("refund ratio denominator is zero".into());
    }
    u64::try_from(
        u128::from(amount)
            .checked_mul(u128::from(ratio.numerator))
            .ok_or("refund multiplication overflow")?
            / u128::from(ratio.denominator),
    )
    .map_err(|_| "refund amount overflow".into())
}

fn event_source_from_endpoint(
    endpoint: &turts_sim::ReservationEndpointView,
) -> turts_sim::EventSource {
    match endpoint {
        turts_sim::ReservationEndpointView::Slot(slot) => turts_sim::EventSource::Slot(*slot),
        turts_sim::ReservationEndpointView::Inventory(unit) => {
            turts_sim::EventSource::Inventory(*unit)
        }
        turts_sim::ReservationEndpointView::Output(unit) => turts_sim::EventSource::Output(*unit),
    }
}

fn event_for_order(
    before: &AuditState,
    unit_id: u32,
    kind: turts_sim::EconomyEventKind,
) -> Result<EconomyEvent, String> {
    Ok(EconomyEvent {
        tick: before.economy.tick,
        ordinal: before
            .next_event_ordinal
            .ok_or("order event has no event ordinal")?,
        owner_slot: before
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == unit_id)
            .map_or(0, |unit| unit.owner_slot),
        kind,
    })
}

trait AppendOrderEvent {
    fn append_order_event(&mut self, event: EconomyEvent);
}

impl AppendOrderEvent for AuditState {
    fn append_order_event(&mut self, event: EconomyEvent) {
        self.next_event_ordinal = event.ordinal.checked_add(1);
        self.pending_events.push(event);
    }
}

fn validate_deferred_move_admission_operation(
    span: &ActiveOrderSpan,
    operation: &OperationAudit,
    unit_id: u32,
) -> Result<(), String> {
    let turts_sim::CommandKind::Order(order) = &span.command.input.kind else {
        return Err("deferred Move operation is attached to a non-order command".into());
    };
    let accepted = &span.command.result.units.accepted;
    let mut expected = operation.before.clone();
    if accepted.first().copied() == Some(unit_id) {
        let owner = operation
            .before
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == unit_id)
            .map_or(span.command.input.slot.0, |unit| unit.owner_slot);
        expected
            .pending_movement_orders
            .cancel_units(owner, accepted);
        let point = match &order.target {
            turts_sim::OrderTargetSim::Point(point) => *point,
            turts_sim::OrderTargetSim::Unit(target_id) => operation
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == *target_id)
                .map(|unit| bevy::math::Vec2::new(unit.pos.x, unit.pos.y))
                .ok_or("deferred Move admission has a missing unit target")?,
            _ => return Err("deferred Move admission has an invalid target".into()),
        };
        let max_radius = accepted
            .iter()
            .map(|unit_id| audit_unit_radius(&operation.before, *unit_id))
            .fold(0.0_f32, f32::max);
        let point = clamped_audit_point(&operation.before, point, max_radius);
        let request = turts_sim::orders::PendingMovementOrder {
            slot: span.command.input.slot,
            accepted_tick: operation.before.economy.tick,
            seq: span.command.input.seq,
            group: order.group,
            pool_id: 0,
            point: bevy::math::Vec2::new(point.x, point.y),
            unit_ids: accepted.clone(),
            order: Some(order_record(order)),
            member_orders: Default::default(),
            plain: false,
        };
        if !expected.pending_movement_orders.queue(request) {
            return Err("deferred Move admission exceeds its pending-unit cap".into());
        }
    }
    if let Some(candidate) = span.prior_plain_candidates.get(&unit_id) {
        restore_plain_candidate_prior_audit(&mut expected, unit_id, candidate);
    }
    let mut expected_orders = unit_orders_for(&expected, unit_id);
    expected_orders.queue.clear();
    store_audited_unit_orders(&mut expected, unit_id, expected_orders);
    if expected != operation.after {
        return Err(format!(
            "deferred Replace Move admission for unit {unit_id} changed state outside pending membership and its future-order queue"
        ));
    }
    Ok(())
}

fn validate_order_span_end(
    span: &ActiveOrderSpan,
    operation: &OperationAudit,
) -> Result<(), String> {
    if span.command.after != operation.after {
        return Err(format!(
            "order command/operation state mismatch for id {}",
            operation.operation_id
        ));
    }
    let expected_hooks = span
        .command
        .result
        .units
        .accepted
        .iter()
        .copied()
        .filter(|unit| {
            crate::paid::has_repairer(&span.command.before, *unit)
                && span
                    .command
                    .after
                    .raw_units
                    .iter()
                    .any(|row| row.unit_id == *unit)
        })
        .collect::<BTreeSet<_>>();
    if span.repair_hooks != expected_hooks {
        return Err("accepted player command omitted a repair latch hook".into());
    }
    let accepted = &span.command.result.units.accepted;
    let refused = &span.command.result.units.refused;
    let mut subjects = BTreeSet::new();
    for unit in accepted {
        if !subjects.insert(*unit) || refused.iter().any(|(refused, _)| refused == unit) {
            return Err(format!(
                "order command has duplicate or conflicting result for unit {unit}"
            ));
        }
        if !span.subjects_with_operations.contains(unit) {
            return Err(format!(
                "accepted unit {unit} has no per-unit order operation"
            ));
        }
    }
    for (unit, _) in refused {
        if !subjects.insert(*unit) {
            return Err(format!(
                "order command has duplicate result for unit {unit}"
            ));
        }
    }
    let turts_sim::CommandKind::Order(order) = &span.command.input.kind else {
        return Err("order span has non-order input".into());
    };
    let expected_job_id = if (order.behaviour == turts_mod_api::Behaviour::Produce
        && !accepted.is_empty())
        || (order.behaviour == turts_mod_api::Behaviour::Construct
            && span.command.after.allocators.next_values().2
                > span.command.before.allocators.next_values().2)
    {
        // Each Construct member operation independently proves whether it
        // places or holds. The first placed member allocates this exact job;
        // an envelope whose members all hold has no aggregate JobId.
        Some(turts_sim::JobId(
            span.command.before.allocators.next_values().2,
        ))
    } else {
        None
    };
    let actual_job_id = span
        .command
        .result
        .outcome
        .as_ref()
        .ok()
        .and_then(|applied| applied.job_id);
    if actual_job_id != expected_job_id {
        return Err(format!(
            "order command has aggregate JobId {actual_job_id:?}, expected {expected_job_id:?}"
        ));
    }
    let requested = order.units.iter().copied().collect::<BTreeSet<_>>();
    if requested.len() != order.units.len() || requested != subjects {
        return Err("order per-unit results do not cover the unique envelope subjects".into());
    }
    let sorted_requested =
        order_subject_schedule(order, &span.command.before, span.command.input.slot.0);
    let mut next_subject_index = span.next_subject_index;
    while next_subject_index < sorted_requested.len() {
        let unit_id = sorted_requested[next_subject_index];
        if accepted.binary_search(&unit_id).is_ok() {
            return Err(format!(
                "accepted order for unit {unit_id} has no per-unit operation"
            ));
        }
        let reason = refused
            .iter()
            .find(|(subject, _)| *subject == unit_id)
            .map(|(_, reason)| *reason)
            .ok_or_else(|| format!("order subject {unit_id} has no result"))?;
        let expected =
            expected_order_refusal(order, unit_id, &operation.after, span.command.input.slot.0)?;
        if expected != Some(reason) {
            return Err(format!(
                "refusal for unit {unit_id} differs from independent validation: expected {expected:?}, got {reason:?}"
            ));
        }
        next_subject_index += 1;
    }
    Ok(())
}

fn validate_legacy_move_to_command(
    command: &CommandAudit,
    operation: &OperationAudit,
    plain_candidates: &BTreeMap<u32, PlainCandidateReplay>,
) -> Result<(), String> {
    use turts_sim::{CommandKind, RejectReason as R};
    let CommandKind::MoveTo { unit_ids, target } = &command.input.kind else {
        return Ok(());
    };
    let mut expected = operation.before.clone();
    let mut accepted = Vec::new();
    let mut refused = Vec::new();
    if unit_ids.is_empty() {
        if command.result.outcome != Err(R::EmptyCommand) {
            return Err("empty legacy MoveTo has the wrong result".into());
        }
        return if operation.before == operation.after {
            Ok(())
        } else {
            Err("empty legacy MoveTo changed state".into())
        };
    }
    if unit_ids.len() > turts_sim::command::MAX_UNITS_PER_COMMAND {
        if command.result.outcome != Err(R::TooManyUnits) {
            return Err("oversized legacy MoveTo has the wrong result".into());
        }
        return if operation.before == operation.after {
            Ok(())
        } else {
            Err("oversized legacy MoveTo changed state".into())
        };
    }
    let unique: BTreeSet<_> = unit_ids.iter().copied().collect();
    if unique.len() != unit_ids.len() {
        if command.result.outcome != Err(R::DuplicateUnit) {
            return Err("duplicate legacy MoveTo has the wrong result".into());
        }
        return if operation.before == operation.after {
            Ok(())
        } else {
            Err("duplicate legacy MoveTo changed state".into())
        };
    }
    let multi = unit_ids.len() > 1;
    if multi && !target.is_finite() {
        if command.result.outcome != Err(R::TargetNotFinite)
            || command.result.units != turts_sim::UnitOutcomes::default()
        {
            return Err(
                "nonfinite legacy multi-unit MoveTo must be a global refusal with empty unit results"
                    .into(),
            );
        }
        return if operation.before == operation.after {
            Ok(())
        } else {
            Err("nonfinite legacy multi-unit MoveTo changed state".into())
        };
    }
    if multi {
        for unit_id in unit_ids {
            let reason = match operation
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == *unit_id)
            {
                None => Some(R::UnknownUnit),
                Some(unit) if unit.owner_slot != command.input.slot.0 => Some(R::NotOwner),
                Some(unit)
                    if operation
                        .before
                        .unit_types
                        .iter()
                        .find(|kind| kind.type_id == unit.unit_type)
                        .is_none_or(|kind| kind.movement_speed.is_none()) =>
                {
                    Some(R::NotApplicable)
                }
                Some(_) if !target.is_finite() => Some(R::TargetNotFinite),
                Some(_) => None,
            };
            if let Some(reason) = reason {
                refused.push((*unit_id, reason));
            } else {
                accepted.push(*unit_id);
            }
        }
        let mut accepted_after_capacity = accepted.clone();
        let replaced: BTreeSet<_> = accepted.iter().copied().collect();
        let pending_count = expected
            .pending_movement_orders
            .pending_units
            .get(&command.input.slot.0)
            .copied()
            .unwrap_or_default();
        let canceled_count = expected
            .pending_movement_orders
            .queues
            .get(&command.input.slot.0)
            .into_iter()
            .flatten()
            .map(|request| {
                request
                    .unit_ids
                    .iter()
                    .filter(|id| replaced.contains(id))
                    .count()
            })
            .sum::<usize>();
        let reserved_count = plain_candidates
            .iter()
            .filter(|(unit_id, candidate)| {
                !replaced.contains(unit_id)
                    && operation
                        .before
                        .raw_units
                        .binary_search_by_key(unit_id, |unit| &unit.unit_id)
                        .ok()
                        .map(|index| &operation.before.raw_units[index])
                        .is_some_and(|unit| {
                            unit.owner_slot == command.input.slot.0
                                && unit.move_target.as_ref().is_some_and(|target| {
                                    target.x == candidate.point.x && target.y == candidate.point.y
                                })
                                && !expected
                                    .pending_movement_orders
                                    .pending_member_counts
                                    .contains_key(unit_id)
                        })
            })
            .count();
        if pending_count
            .saturating_sub(canceled_count)
            .saturating_add(accepted.len())
            .saturating_add(reserved_count)
            > 16_384
        {
            refused.extend(accepted.drain(..).map(|unit_id| (unit_id, R::RateLimited)));
            accepted_after_capacity.clear();
        }
        if command.result.units.accepted != accepted
            || command.result.units.refused != refused
            || command.result.outcome
                != if accepted.is_empty() {
                    Err(refused
                        .first()
                        .map_or(R::NotApplicable, |(_, reason)| *reason))
                } else {
                    Ok(turts_sim::Applied { job_id: None })
                }
        {
            return Err(
                "legacy multi-unit MoveTo result differs from independent validation and capacity"
                    .into(),
            );
        }
        if !accepted_after_capacity.is_empty() {
            let point = clamped_audit_point(
                &expected,
                *target,
                unit_ids
                    .iter()
                    .filter_map(|unit_id| {
                        expected
                            .raw_units
                            .iter()
                            .find(|unit| unit.unit_id == *unit_id)
                    })
                    .map(|unit| audit_unit_radius(&expected, unit.unit_id))
                    .fold(0.0_f32, f32::max),
            );
            expected
                .pending_movement_orders
                .cancel_units(command.input.slot.0, &accepted);
            let request = turts_sim::orders::PendingMovementOrder {
                slot: turts_sim::SlotId(command.input.slot.0),
                accepted_tick: command.before.economy.tick,
                seq: command.input.seq,
                group: 0,
                pool_id: 0,
                point: bevy::math::Vec2::new(point.x, point.y),
                unit_ids: accepted.clone(),
                order: None,
                member_orders: BTreeMap::new(),
                plain: true,
            };
            if !expected.pending_movement_orders.queue(request) {
                return Err(
                    "legacy multi-unit MoveTo unexpectedly exceeds pending capacity".into(),
                );
            }
            for unit_id in &accepted {
                if let Some(candidate) = plain_candidates.get(unit_id) {
                    restore_plain_candidate_prior_audit(&mut expected, *unit_id, candidate);
                }
                let mut orders = unit_orders_for(&expected, *unit_id);
                orders.queue.clear();
                store_audited_unit_orders(&mut expected, *unit_id, orders);
            }
        }
    } else {
        let unit_id = unit_ids[0];
        let refusal = match operation
            .before
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == unit_id)
        {
            None => Some(R::UnknownUnit),
            Some(unit) if unit.owner_slot != command.input.slot.0 => Some(R::NotOwner),
            Some(unit)
                if operation
                    .before
                    .unit_types
                    .iter()
                    .find(|kind| kind.type_id == unit.unit_type)
                    .is_none_or(|kind| kind.movement_speed.is_none()) =>
            {
                Some(R::NotMobile)
            }
            Some(_) if !target.is_finite() => Some(R::TargetNotFinite),
            Some(_) => None,
        };
        if let Some(reason) = refusal {
            if command.result.outcome != Err(reason) {
                return Err(format!(
                    "legacy MoveTo refusal is {reason:?}, not the recorded result"
                ));
            }
        } else {
            if command.result.outcome != Ok(turts_sim::Applied { job_id: None }) {
                return Err("valid singleton legacy MoveTo was not accepted".into());
            }
            let point =
                clamped_audit_point(&expected, *target, audit_unit_radius(&expected, unit_id));
            set_audit_move_target(&mut expected, unit_id, Some(point))?;
            expected
                .movement_progress
                .retain(|row| row.unit_id != unit_id);
            expected
                .plain_movement_progress
                .retain(|row| row.unit_id != unit_id);
            expected
                .pending_movement_orders
                .cancel_units(command.input.slot.0, &[unit_id]);
            store_audited_unit_orders(&mut expected, unit_id, turts_sim::UnitOrders::default());
            clear_audit_gather(&mut expected, unit_id);
        }
    }
    if expected != operation.after {
        return Err("legacy MoveTo changed state outside its validated replacement".into());
    }
    Ok(())
}

fn restore_plain_candidate_prior_audit(
    state: &mut AuditState,
    unit_id: u32,
    candidate: &PlainCandidateReplay,
) {
    let prior = &candidate.prior;
    if let Some(raw) = state
        .raw_units
        .iter_mut()
        .find(|raw| raw.unit_id == unit_id)
    {
        raw.move_target = prior.move_target;
    }
    state.movement_progress.retain(|row| row.unit_id != unit_id);
    if let Some(progress) = &prior.movement_progress {
        state.movement_progress.push(progress.clone());
        state.movement_progress.sort_by_key(|row| row.unit_id);
    }
    state
        .plain_movement_progress
        .retain(|row| row.unit_id != unit_id);
    if let Some(progress) = &prior.plain_progress {
        state.plain_movement_progress.push(progress.clone());
        state.plain_movement_progress.sort_by_key(|row| row.unit_id);
    }
    state.physical_escapes.retain(|row| row.unit_id != unit_id);
    if let Some(escape) = &prior.physical_escape {
        state.physical_escapes.push(escape.clone());
        state.physical_escapes.sort_by_key(|row| row.unit_id);
    }
    let mut orders = prior.orders.clone();
    orders.queue.clear();
    store_audited_unit_orders(state, unit_id, orders);
    if let Some(gather) = &prior.raw_gather {
        state.raw_orders.retain(|row| row.unit != unit_id);
        state.raw_orders.push(gather.clone());
        state.raw_orders.sort_by_key(|row| row.unit);
    } else {
        state.raw_orders.retain(|row| row.unit != unit_id);
    }
    if let Some(gather) = &prior.public_gather {
        state.economy.orders.retain(|row| row.unit != unit_id);
        state.economy.orders.push(gather.clone());
        state.economy.orders.sort_by_key(|row| row.unit);
    } else {
        state.economy.orders.retain(|row| row.unit != unit_id);
    }
}

fn validate_command_phase_order(
    command: &CommandAudit,
    operation: &OperationAudit,
) -> Result<(), String> {
    let turts_sim::CommandKind::Order(order) = &command.input.kind else {
        unreachable!()
    };
    if order.behaviour == turts_mod_api::Behaviour::Surrender {
        return crate::outcome::validate_surrender(command, operation);
    }
    let accepted = &command.result.units.accepted;
    let refused = &command.result.units.refused;
    if accepted.is_empty() {
        let turts_sim::CommandKind::Order(order) = &command.input.kind else {
            unreachable!()
        };
        for (unit, reason) in refused {
            let expected =
                expected_order_refusal(order, *unit, &command.before, command.input.slot.0)?;
            if expected != Some(*reason) {
                return Err(format!(
                    "all-refused order unit {unit} has reason {reason:?}, expected {expected:?}"
                ));
            }
        }
        return if operation.before == operation.after {
            Ok(())
        } else {
            Err("all-refused order command changed simulation state".into())
        };
    }
    let plain_move = order.behaviour == turts_mod_api::Behaviour::Move
        && order.queue == turts_sim::QueueMode::Replace
        && order.group == 0
        && order.units.len() == 1
        && matches!(order.target, turts_sim::OrderTargetSim::Point(_));
    let deferred_move = order.behaviour == turts_mod_api::Behaviour::Move
        && order.queue == turts_sim::QueueMode::Replace
        && ((order.group != 0 || order.units.len() > 1)
            && matches!(
                order.target,
                turts_sim::OrderTargetSim::Point(_) | turts_sim::OrderTargetSim::Unit(_)
            )
            || matches!(order.target, turts_sim::OrderTargetSim::Unit(_)));
    let plain_gather = order.behaviour == turts_mod_api::Behaviour::Gather
        && order.queue == turts_sim::QueueMode::Replace
        && order.group == 0;
    if !plain_move && !deferred_move && !plain_gather {
        return Err("accepted order used an undocumented Command-phase shortcut".into());
    }
    let requested = order.units.iter().copied().collect::<BTreeSet<_>>();
    let accepted_set = accepted.iter().copied().collect::<BTreeSet<_>>();
    let refused_set = refused
        .iter()
        .map(|(unit, _)| *unit)
        .collect::<BTreeSet<_>>();
    if requested.len() != order.units.len()
        || accepted_set.len() != accepted.len()
        || refused_set.len() != refused.len()
        || !accepted_set.is_disjoint(&refused_set)
        || accepted_set
            .union(&refused_set)
            .copied()
            .collect::<BTreeSet<_>>()
            != requested
    {
        return Err("plain order command results do not cover the unique envelope subjects".into());
    }
    let mut sorted_accepted = accepted.clone();
    sorted_accepted.sort_unstable();
    if sorted_accepted != *accepted {
        return Err("plain order command results are not in unit-id order".into());
    }
    for unit_id in accepted {
        if let Some(reason) =
            expected_order_refusal(order, *unit_id, &operation.before, command.input.slot.0)?
        {
            return Err(format!(
                "accepted plain order for unit {unit_id} should be refused as {reason:?}"
            ));
        }
        if operation
            .before
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == *unit_id)
            .zip(
                operation
                    .after
                    .raw_units
                    .iter()
                    .find(|unit| unit.unit_id == *unit_id),
            )
            .is_some_and(|(before, after)| before.pos != after.pos)
            || operation
                .before
                .units
                .iter()
                .find(|unit| unit.unit_id == *unit_id)
                != operation
                    .after
                    .units
                    .iter()
                    .find(|unit| unit.unit_id == *unit_id)
        {
            return Err(format!(
                "plain order for unit {unit_id} moved its actor before Movement"
            ));
        }
        let expected_order = order_record(order);
        if deferred_move {
            if unit_orders_for(&operation.before, *unit_id)
                != unit_orders_for(&operation.after, *unit_id)
                || raw_move_target(&operation.after, *unit_id).is_some()
                || operation
                    .after
                    .movement_progress
                    .iter()
                    .any(|row| row.unit_id == *unit_id)
            {
                return Err(format!(
                    "deferred Move for unit {unit_id} did not cancel its old active movement while preserving orders"
                ));
            }
        } else if plain_move {
            let turts_sim::OrderTargetSim::Point(point) = &order.target else {
                return Err("accepted plain Move has a non-point target".into());
            };
            let mut expected_orders = unit_orders_for(&operation.before, *unit_id);
            if crate::paid::has_repairer(&operation.before, *unit_id) {
                expected_orders.repair_stopped = false;
            }
            if expected_orders != unit_orders_for(&operation.after, *unit_id)
                || raw_move_target(&operation.after, *unit_id)
                    != Some(clamped_audit_point(
                        &operation.before,
                        *point,
                        audit_unit_radius(&operation.before, *unit_id),
                    ))
            {
                return Err(format!(
                    "plain Move for unit {unit_id} changed order state or missed its target"
                ));
            }
        } else {
            let expected = turts_sim::UnitOrders {
                current: Some(expected_order),
                ..Default::default()
            };
            if unit_orders_for(&operation.after, *unit_id) != expected {
                return Err(format!(
                    "plain Gather for unit {unit_id} did not become current"
                ));
            }
            let turts_sim::OrderTargetSim::Node(node) = order.target else {
                return Err("accepted plain Gather has a non-node target".into());
            };
            let depleted = operation
                .before
                .nodes
                .iter()
                .any(|entry| entry.id == node && entry.remaining == 0);
            let assigned = operation
                .after
                .economy
                .orders
                .iter()
                .any(|entry| entry.unit == *unit_id && entry.node == Some(node));
            if assigned == depleted {
                return Err(format!(
                    "plain Gather for unit {unit_id} did not assign its node"
                ));
            }
        }
    }
    for (unit_id, _) in refused {
        let reason = refused
            .iter()
            .find(|(unit, _)| unit == unit_id)
            .map(|(_, reason)| *reason)
            .unwrap();
        let expected =
            expected_order_refusal(order, *unit_id, &operation.before, command.input.slot.0)?;
        if expected != Some(reason) {
            return Err(format!(
                "refused plain order for unit {unit_id} has reason {reason:?}, expected {expected:?}"
            ));
        }
        if raw_move_target(&operation.before, *unit_id)
            != raw_move_target(&operation.after, *unit_id)
            || unit_orders_for(&operation.before, *unit_id)
                != unit_orders_for(&operation.after, *unit_id)
            || operation
                .before
                .economy
                .orders
                .iter()
                .find(|entry| entry.unit == *unit_id)
                != operation
                    .after
                    .economy
                    .orders
                    .iter()
                    .find(|entry| entry.unit == *unit_id)
        {
            return Err(format!("refused plain order changed unit {unit_id}"));
        }
    }
    if deferred_move {
        let point = match &order.target {
            turts_sim::OrderTargetSim::Point(point) => *point,
            turts_sim::OrderTargetSim::Unit(target_id) => operation
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == *target_id)
                .map(|unit| bevy::math::Vec2::new(unit.pos.x, unit.pos.y))
                .ok_or("accepted deferred Move has a missing unit target")?,
            _ => return Err("accepted deferred Move has an invalid target".into()),
        };
        let owner = operation
            .before
            .raw_units
            .iter()
            .find(|unit| accepted.contains(&unit.unit_id))
            .map_or(command.input.slot.0, |unit| unit.owner_slot);
        let mut expected_pending = operation.before.pending_movement_orders.clone();
        expected_pending.cancel_units(owner, accepted);
        let request = turts_sim::orders::PendingMovementOrder {
            slot: command.input.slot,
            accepted_tick: operation.before.economy.tick,
            seq: command.input.seq,
            group: order.group,
            pool_id: 0,
            point: {
                let radius = accepted
                    .iter()
                    .map(|unit_id| audit_unit_radius(&operation.before, *unit_id))
                    .fold(0.0_f32, f32::max);
                let point = clamped_audit_point(&operation.before, point, radius);
                bevy::math::Vec2::new(point.x, point.y)
            },
            unit_ids: accepted.clone(),
            order: Some(order_record(order)),
            member_orders: Default::default(),
            plain: false,
        };
        if !expected_pending.queue(request)
            || operation.after.pending_movement_orders != expected_pending
        {
            return Err(
                "deferred Move command did not preserve its exact atomic pending envelope".into(),
            );
        }
        for unit_id in accepted {
            let mut expected_orders = unit_orders_for(&operation.before, *unit_id);
            expected_orders.queue.clear();
            if unit_orders_for(&operation.after, *unit_id) != expected_orders {
                return Err(format!(
                    "deferred Replace Move did not clear only queued orders for unit {unit_id}"
                ));
            }
        }
        if operation.after.movement_pools != operation.before.movement_pools
            || operation.after.movement_dispatch != operation.before.movement_dispatch
        {
            return Err(
                "deferred Move command changed movement pools or dispatch accounting".into(),
            );
        }
    }
    Ok(())
}

fn order_record(order: &turts_sim::OrderCommand) -> turts_sim::Order {
    turts_sim::Order {
        order: order.order.clone(),
        behaviour: order.behaviour,
        target: order.target.clone(),
        group: order.group,
    }
}

pub(super) fn unit_orders_for(state: &AuditState, unit_id: u32) -> turts_sim::UnitOrders {
    state
        .unit_orders
        .iter()
        .find(|entry| entry.unit_id == unit_id)
        .map_or_else(Default::default, |entry| entry.orders.clone())
}

pub(super) fn raw_move_target(state: &AuditState, unit_id: u32) -> Option<turts_mod_api::WorldPos> {
    state
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .and_then(|unit| unit.move_target)
}

pub(super) fn audit_unit_radius(state: &AuditState, unit_id: u32) -> f32 {
    let type_id = state
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .map(|unit| unit.unit_type);
    type_id
        .and_then(|type_id| state.unit_types.iter().find(|kind| kind.type_id == type_id))
        .map_or(0.5, |kind| kind.radius)
}

fn audit_attack_goal(
    state: &AuditState,
    unit_id: u32,
    target_position: bevy::math::Vec2,
    target_id: u32,
) -> Result<Option<turts_mod_api::WorldPos>, String> {
    let actor = state
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .ok_or_else(|| format!("Attack target calculation names absent unit {unit_id}"))?;
    let unit_type = state
        .unit_types
        .iter()
        .find(|kind| kind.type_id == actor.unit_type)
        .ok_or_else(|| format!("Attack target calculation has unknown type for unit {unit_id}"))?;
    let unit_content = state
        .catalog
        .as_ref()
        .and_then(|catalog| {
            catalog
                .units
                .iter()
                .find(|unit| unit.id.is_text(&unit_type.content_id))
        })
        .ok_or_else(|| {
            format!("Attack target calculation lacks catalog unit for unit {unit_id}")
        })?;
    let range = unit_content.weapon_range.ok_or_else(|| {
        format!("Attack target calculation lacks weapon range for unit {unit_id}")
    })?;
    // API 0.2.31: the range that the owner of the unit has now (research).
    let range = crate::stats::Tables::of(state).f32(
        actor.owner_slot,
        turts_mod_api::StatKind::WeaponRange,
        &unit_type.content_id,
        range,
    );
    let range = unit_content.weapon_range_mode.centre_reach(
        range,
        audit_unit_radius(state, unit_id),
        audit_unit_radius(state, target_id),
    );
    let origin = bevy::math::Vec2::new(actor.pos.x, actor.pos.y);
    let delta = target_position - origin;
    Ok((delta.length_squared() > range * range)
        .then(|| audit_stand_off(state, unit_id, origin, target_position, range)))
}

/// The point from which a unit at `origin` is within `range` of `target_position`: the ring point on the
/// line from the target to the unit, moved toward the target while rounding keeps it outside, then clamped
/// to the map for the radius of the unit. The engine's `weapon_stand_off` (a weapon goal and a repair goal).
pub(super) fn audit_stand_off(
    state: &AuditState,
    unit_id: u32,
    origin: bevy::math::Vec2,
    target_position: bevy::math::Vec2,
    range: f32,
) -> turts_mod_api::WorldPos {
    // Reconstruct the bounded approach rule independently. Rounding can put
    // the initial ring point just outside firing reach, including on an axis.
    let mut point = target_position + (origin - target_position).normalize_or_zero() * range;
    for _ in 0..64 {
        if point.distance_squared(target_position) <= range * range {
            break;
        }
        for axis in 0..2 {
            let gap = target_position[axis] - point[axis];
            let magnitude = point[axis].abs().max(target_position[axis].abs());
            let step = magnitude.next_up() - magnitude;
            point[axis] = if gap.abs() <= step {
                target_position[axis]
            } else {
                point[axis] + step.copysign(gap)
            };
        }
    }
    if point.distance_squared(target_position) > range * range {
        point = target_position;
    }
    clamped_audit_point(state, point, audit_unit_radius(state, unit_id))
}

fn audit_attack_point_target_in_range(state: &AuditState, unit_id: u32) -> Result<bool, String> {
    let actor = state
        .raw_units
        .iter()
        .find(|unit| unit.unit_id == unit_id)
        .ok_or_else(|| format!("Attack-move target check names absent unit {unit_id}"))?;
    let unit_type = state
        .unit_types
        .iter()
        .find(|kind| kind.type_id == actor.unit_type)
        .ok_or_else(|| format!("Attack-move target check has unknown type for unit {unit_id}"))?;
    let weapon = state
        .catalog
        .as_ref()
        .and_then(|catalog| {
            catalog
                .units
                .iter()
                .find(|unit| unit.id.is_text(&unit_type.content_id))
        })
        .ok_or_else(|| format!("Attack-move target check lacks catalog unit for unit {unit_id}"))?;
    let (Some(range), Some(targets)) = (weapon.weapon_range, weapon.weapon_targets) else {
        return Ok(false);
    };
    // API 0.2.31: the range that the owner of the unit has now (research).
    let range = crate::stats::Tables::of(state).f32(
        actor.owner_slot,
        turts_mod_api::StatKind::WeaponRange,
        &unit_type.content_id,
        range,
    );
    let origin = bevy::math::Vec2::new(actor.pos.x, actor.pos.y);
    Ok(state.raw_units.iter().any(|candidate| {
        // API 0.2.26: the weapon hits only the layers that it declares.
        let candidate_air = state
            .unit_types
            .iter()
            .find(|kind| kind.type_id == candidate.unit_type)
            .and_then(|kind| {
                state
                    .catalog
                    .as_ref()?
                    .units
                    .iter()
                    .find(|unit| unit.id.is_text(&kind.content_id))
            })
            .is_some_and(|unit| unit.air);
        if !weapon.weapon_layers.hits(candidate_air) {
            return false;
        }
        let reach = weapon.weapon_range_mode.centre_reach(
            range,
            audit_unit_radius(state, unit_id),
            audit_unit_radius(state, candidate.unit_id),
        );
        let range_squared = reach * reach;
        if !state
            .raw_healths
            .iter()
            .any(|health| health.unit == candidate.unit_id && health.current > 0)
        {
            return false;
        }
        let relation_matches = turts_sim::rules_adapter::holds_own_team(
            targets,
            actor.owner_slot,
            candidate.owner_slot,
        );
        relation_matches
            && origin.distance_squared(bevy::math::Vec2::new(candidate.pos.x, candidate.pos.y))
                <= range_squared
    }))
}

fn clamped_audit_point(
    state: &AuditState,
    point: bevy::math::Vec2,
    radius: f32,
) -> turts_mod_api::WorldPos {
    let (x, y) = state.bounds.as_ref().map_or((point.x, point.y), |bounds| {
        (
            point.x.clamp(radius, (bounds.x - radius).max(radius)),
            point.y.clamp(radius, (bounds.y - radius).max(radius)),
        )
    });
    turts_mod_api::WorldPos { x, y }
}

/// Whether `current` is the model state `previous` (the usual case: no copy of the state) or that state one
/// tick on. `Err` only for a clock that overflows. The probes of the rules (`unchanged_before_movement`,
/// the command phase) ask this and throw the message away, so the message is made by
/// `validate_clock_continuity` only, and only when the check fails.
fn clock_continuous(previous: &AuditState, current: &AuditState) -> Result<bool, String> {
    // The terrain is checked by its own rules and copied from the next state (`reconcile_verified`): only a
    // map with terrain needs the copy of the state.
    let reconciled = (previous.raw_terrain.is_some() || current.raw_terrain.is_some()).then(|| {
        let mut previous = previous.clone();
        crate::terrain::reconcile_verified(&mut previous, current);
        previous
    });
    let previous = reconciled.as_ref().unwrap_or(previous);
    if previous == current {
        return Ok(true);
    }
    let Some(next_tick) = previous.economy.tick.checked_add(1) else {
        return Err("clock overflow".into());
    };
    let mut advanced = previous.clone();
    advanced.economy.tick = next_tick;
    advance_operating_snapshot(&mut advanced);
    Ok(&advanced == current)
}

fn validate_clock_continuity(
    previous: &AuditState,
    current: &AuditState,
    label: &str,
) -> Result<(), String> {
    match clock_continuous(previous, current) {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(error) => return Err(format!("{label} {error}")),
    }
    let mut previous = previous.clone();
    crate::terrain::reconcile_verified(&mut previous, current);
    let Some(next_tick) = previous.economy.tick.checked_add(1) else {
        return Err(format!("{label} clock overflow"));
    };
    let mut advanced = previous.clone();
    advanced.economy.tick = next_tick;
    advance_operating_snapshot(&mut advanced);
    {
        let differences = match (
            serde_json::to_value(&advanced),
            serde_json::to_value(current),
        ) {
            (Ok(left), Ok(right)) => format!("{:?}", audit_differences(&left, &right, "")),
            _ => String::from("the states cannot be encoded"),
        };
        Err(format!(
            "{label} before snapshot is discontinuous from the prior modeled state (tick {} then {}): {differences}",
            previous.economy.tick, current.economy.tick
        ))
    }
}

/// Derive admission contributions and income clock payloads from the immutable
/// catalog. The live totals are not trusted as a second copy of themselves.
fn remove_operating_contribution(state: &mut AuditState, unit: u32) -> Result<(), String> {
    state.raw_operating_holds.retain(|hold| hold.unit != unit);
    state.raw_income_clocks.retain(|clock| clock.unit != unit);
    if let Some(operating) = &mut state.raw_operating
        && let Some(index) = operating.active.iter().position(|row| row.unit == unit)
    {
        let removed = operating.active.remove(index);
        for (resource, provided, consumed) in removed.supply {
            let total = operating
                .live_supply
                .iter_mut()
                .find(|row| row.slot == removed.slot && row.resource == resource)
                .ok_or("operating removal has no supply account")?;
            total.provided = total
                .provided
                .checked_sub(provided)
                .ok_or("operating removal underflows provision")?;
            total.consumed = total
                .consumed
                .checked_sub(consumed)
                .ok_or("operating removal underflows consumption")?;
        }
        if let Some((resource, amount)) = removed.income {
            let total = operating
                .live_income
                .iter_mut()
                .find(|(slot, id, _)| *slot == removed.slot && *id == resource)
                .ok_or("income removal has no account")?;
            total.2 = total
                .2
                .checked_sub(amount)
                .ok_or("income removal underflows")?;
        }
    }
    if let Some(view) = &mut state.economy.operating {
        view.jobs.retain(|row| row.unit != unit);
        view.rates.retain(|row| row.unit != unit);
        view.holds.retain(|row| row.unit != unit);
    }
    Ok(())
}

/// The first phase of the new tick freezes live totals. A removal during the
/// previous tick must not change that previous tick's effects.
fn advance_operating_snapshot(state: &mut AuditState) {
    // M6 and API 0.2.25: the effective utility rows of the new tick, derived independently.
    crate::utilities::advance(state);
    {
        let body = &mut **state;
        if let Some(operating) = &mut body.raw_operating {
            operating.effects.clone_from(&operating.live_supply);
            if let Some(view) = &mut body.economy.operating {
                view.supply.clone_from(&operating.effects);
            }
        }
    }
    refresh_operating_rates(state);
}

/// The rate of a producer or a constructor follows the frozen supply of its slot (`when_short`).
/// A supply that turns short or turns whole at a tick (a unit that a bot or a person trains over
/// a limit) changes the rates of the producers of that slot at the next freeze, so the model
/// must move them together with `view.supply`. Rows that the model cannot decide stay as they are.
fn refresh_operating_rates(state: &mut AuditState) {
    let Some(catalog) = state.catalog.as_ref() else {
        return;
    };
    let Some(view) = state.economy.operating.as_ref() else {
        return;
    };
    let mut refreshed = Vec::new();
    for (index, row) in view.rates.iter().enumerate() {
        let Some(unit) = state
            .economy
            .units
            .iter()
            .find(|unit| unit.unit_id == row.unit)
        else {
            continue;
        };
        let Some(definition) = catalog
            .units
            .iter()
            .find(|definition| definition.id.is_text(&unit.content_id))
        else {
            continue;
        };
        let producer_rules = definition.producer_when_short.as_slice();
        let constructor_rules = definition
            .constructor
            .as_ref()
            .map_or(&[][..], |capability| capability.when_short.as_slice());
        // A rule on a resource that a utility carries (API 0.2.25, M6) is short for the network of
        // the unit, not for the slot: the effective rows of the new tick (`utilities::advance`, run
        // before this function) say which units are short. The rate follows them (a unit of the
        // network that died or joined at the end of the tick before changes the rate of the
        // producers of the network at the start of this tick: found on the full match of
        // `showcase_economy`, tick 9236, 2026-11-29).
        let producer =
            unit_capability_rate(state, row.unit, unit.owner_slot, definition, producer_rules);
        let constructor = unit_capability_rate(
            state,
            row.unit,
            unit.owner_slot,
            definition,
            constructor_rules,
        );
        if let (Ok(producer), Ok(constructor)) = (producer, constructor) {
            refreshed.push((index, producer, constructor));
        }
    }
    if let Some(view) = &mut state.economy.operating {
        for (index, producer, constructor) in refreshed {
            view.rates[index].producer = producer;
            view.rates[index].constructor = constructor;
        }
    }
}

fn validate_operating_state(state: &AuditState) -> Result<(), String> {
    use turts_mod_api::{ContentId, ResourceKind};
    use turts_sim::economy::views::{OperatingContributionAudit, SupplyView};
    let Some(operating) = &state.raw_operating else {
        let declared = state.catalog.as_ref().is_some_and(|catalog| {
            catalog
                .resource_kinds
                .iter()
                .any(|(_, kind)| matches!(kind, ResourceKind::Supply { .. }))
                || catalog.units.iter().any(|unit| {
                    !unit.provides.is_empty() || !unit.consumes.is_empty() || unit.income.is_some()
                })
        });
        if declared || !state.raw_income_clocks.is_empty() {
            return Err("income clocks have no operating admission state".into());
        }
        return Ok(());
    };
    let catalog = state
        .catalog
        .as_ref()
        .ok_or("operating state has no catalog")?;
    // API 0.2.18: a Network supply resource never enters the slot totals; the utility pass counts it.
    let is_network = |resource: &ContentId| {
        catalog.resource_kinds.iter().any(|(id, kind)| {
            id == resource
                && matches!(
                    kind,
                    ResourceKind::Supply {
                        scope: turts_mod_api::SupplyScope::Network,
                        ..
                    }
                )
        })
    };
    // API 0.2.31: research changes what a unit type of a slot provides.
    let tables = crate::stats::Tables::of(state);
    let mut supply = BTreeMap::<(u8, ContentId), (u64, u64)>::new();
    for slot in 0..state.claims.len() {
        for (resource, kind) in &catalog.resource_kinds {
            if matches!(kind, ResourceKind::Supply { .. }) && !is_network(resource) {
                supply.insert((slot as u8, resource.clone()), (0, 0));
            }
        }
    }
    let mut income = BTreeMap::<(u8, ContentId), u64>::new();
    let mut active = Vec::new();
    let mut income_sources = BTreeSet::new();
    let mut upkeep_groups = BTreeMap::<(u8, ContentId, u8), u32>::new();
    for unit in &state.raw_units {
        if state
            .raw_healths
            .iter()
            .any(|health| health.unit == unit.unit_id && health.current == 0)
            || state.economy.construction.sites.contains_key(&unit.unit_id)
        {
            continue;
        }
        let definition = state
            .unit_types
            .iter()
            .find(|kind| kind.type_id == unit.unit_type)
            .and_then(|kind| {
                catalog
                    .units
                    .iter()
                    .find(|definition| definition.id.is_text(&kind.content_id))
            })
            .ok_or("operating unit has no catalog definition")?;
        let mut rows = BTreeMap::<ContentId, (u64, u64)>::new();
        for (provided, source) in [(true, &definition.provides), (false, &definition.consumes)] {
            for row in source {
                let id = ContentId::parse(&row.resource)
                    .map_err(|_| "operating supply reference is invalid")?;
                if is_network(&id) {
                    continue;
                }
                let entry = rows.entry(id).or_default();
                if provided {
                    entry.0 = tables.u64(
                        unit.owner_slot,
                        turts_mod_api::StatKind::SupplyProvided,
                        &definition.id.to_string(),
                        None,
                        Some(row.resource.as_str()),
                        row.amount,
                    );
                } else {
                    entry.1 = row.amount;
                }
            }
        }
        for (id, (provided, consumed)) in &rows {
            let total = supply
                .get_mut(&(unit.owner_slot, id.clone()))
                .ok_or("operating contribution has no supply account")?;
            total.0 = total
                .0
                .checked_add(*provided)
                .ok_or("operating provided total overflows")?;
            total.1 = total
                .1
                .checked_add(*consumed)
                .ok_or("operating consumed total overflows")?;
        }
        let payload = definition
            .income
            .as_ref()
            .map(|definition| {
                ContentId::parse(&definition.resource).map(|id| (id, definition.amount))
            })
            .transpose()
            .map_err(|_| "income reference is invalid")?;
        if let Some((resource, amount)) = &payload {
            income_sources.insert(unit.unit_id);
            let total = income
                .entry((unit.owner_slot, resource.clone()))
                .or_default();
            *total = total
                .checked_add(*amount)
                .ok_or("income active total overflows")?;
            let clocks = state
                .raw_income_clocks
                .iter()
                .filter(|clock| clock.unit == unit.unit_id)
                .collect::<Vec<_>>();
            if clocks.len() != 1 {
                return Err("income source has missing or duplicate clocks".into());
            }
            let clock = clocks[0];
            let period = u64::from(definition.income.as_ref().unwrap().period_ms)
                .checked_mul(u64::from(
                    state.tick_hz.ok_or("income clock has no tick rate")?,
                ))
                .ok_or("income period overflows")?
                .div_ceil(1000)
                .max(1);
            if clock.owner_slot != unit.owner_slot
                || &clock.resource != resource
                || clock.amount != *amount
                || clock.period_ticks != period
                || clock.activation_tick > state.economy.tick
                || clock.next_due < u64::from(clock.activation_tick) + period
                || clock.next_due > u64::from(state.economy.tick) + period
            {
                return Err(
                    "income clock differs from catalog payload or activation deadline".into(),
                );
            }
        }
        // API 0.2.25 (G13): derive the upkeep groups from the units and the catalog.
        let upkeep_rows = definition
            .upkeep
            .iter()
            .enumerate()
            .map(|(index, _)| (definition.id.clone(), index as u8))
            .collect::<Vec<_>>();
        for (unit_type, index) in &upkeep_rows {
            *upkeep_groups
                .entry((unit.owner_slot, unit_type.clone(), *index))
                .or_default() += 1;
        }
        if !rows.is_empty() || payload.is_some() || !upkeep_rows.is_empty() {
            active.push(OperatingContributionAudit {
                unit: unit.unit_id,
                slot: unit.owner_slot,
                supply: rows
                    .into_iter()
                    .map(|(id, (provided, consumed))| (id, provided, consumed))
                    .collect(),
                income: payload,
                upkeep: upkeep_rows,
            });
        }
    }
    active.sort_by_key(|row| row.unit);
    let supply = supply
        .into_iter()
        .map(|((slot, resource), (provided, consumed))| SupplyView {
            slot,
            resource,
            provided,
            consumed,
        })
        .collect::<Vec<_>>();
    // Removal keeps zero account baselines. They carry no active income.
    for (slot, resource, amount) in &operating.live_income {
        if *amount == 0 {
            if usize::from(*slot) >= state.claims.len()
                || !catalog
                    .resource_kinds
                    .iter()
                    .any(|(id, kind)| id == resource && matches!(kind, ResourceKind::Balance))
            {
                return Err("income zero baseline has no declared balance account".into());
            }
            income.entry((*slot, resource.clone())).or_default();
        }
    }
    let income = income
        .into_iter()
        .map(|((slot, resource), amount)| (slot, resource, amount))
        .collect::<Vec<_>>();
    let live_groups = operating
        .live_upkeep
        .iter()
        .map(|row| ((row.slot, row.unit.clone(), row.index), row.count))
        .collect::<BTreeMap<_, _>>();
    if live_groups != upkeep_groups {
        return Err("upkeep groups differ from the units that pay upkeep".into());
    }
    if active != operating.active
        || supply != operating.live_supply
        || income != operating.live_income
    {
        return Err(
            "operating live contributions or totals differ from catalog and active units".into(),
        );
    }
    if state
        .raw_income_clocks
        .iter()
        .any(|clock| !income_sources.contains(&clock.unit))
    {
        return Err("income clock belongs to an inactive source".into());
    }
    Ok(())
}

/// True when the only change of the operation is in the upkeep groups (a clock start or a short mark).
fn upkeep_clock_only(operation: &OperationAudit) -> bool {
    let (Some(before), Some(after)) = (
        &operation.before.raw_operating,
        &operation.after.raw_operating,
    ) else {
        return false;
    };
    if before.live_upkeep == after.live_upkeep {
        return false;
    }
    let mut expected = operation.before.clone();
    if let Some(state) = &mut expected.raw_operating {
        state.live_upkeep = after.live_upkeep.clone();
    }
    expected == operation.after
}

/// API 0.2.25 (G13): one upkeep payment, derived from the audited state before it. The group must
/// be due, the event must name the whole group (`units` and `amount = units x upkeep`), the slot
/// must be able to pay, and the only changes are the event, the balance, and the clock of the group
/// (a new period from this tick, no backfill, not short).
fn validate_upkeep_operation(operation: &OperationAudit) -> Result<(), String> {
    use turts_sim::EconomyEventKind;
    let Some(event) = operation
        .events
        .iter()
        .find(|event| matches!(event.kind, EconomyEventKind::UpkeepPaid { .. }))
    else {
        return Ok(());
    };
    let EconomyEventKind::UpkeepPaid {
        unit,
        resource,
        units,
        amount,
    } = &event.kind
    else {
        unreachable!()
    };
    if operation.events.len() != 1 {
        return Err("an upkeep payment is one event".into());
    }
    let before = &operation.before;
    let now = u64::from(before.economy.tick);
    let hz = before.tick_hz.ok_or("upkeep has no tick rate")?;
    let catalog = before.catalog.as_ref().ok_or("upkeep has no catalog")?;
    let definition = catalog
        .units
        .iter()
        .find(|definition| definition.id == *unit)
        .ok_or("upkeep unit has no catalog definition")?;
    let operating = before
        .raw_operating
        .as_ref()
        .ok_or("upkeep has no operating state")?;
    let matches_row = |index: usize| {
        definition
            .upkeep
            .get(index)
            .filter(|row| row.resource == resource.to_string())
    };
    let group = operating
        .live_upkeep
        .iter()
        .find(|group| {
            group.slot == event.owner_slot
                && group.unit == *unit
                && matches_row(usize::from(group.index)).is_some()
        })
        .ok_or("upkeep payment has no group")?;
    let row = matches_row(usize::from(group.index)).ok_or("upkeep row is missing")?;
    if group.next_due.is_none_or(|due| due > now) {
        return Err("upkeep paid before the group was due".into());
    }
    let expected_units = group.count;
    let expected_amount = u64::from(expected_units)
        .checked_mul(row.amount)
        .ok_or("upkeep sum overflows")?;
    if *units != expected_units || *amount != expected_amount {
        return Err("upkeep payment differs from the units of the group times the upkeep".into());
    }
    let period = (u64::from(row.period_ms) * u64::from(hz))
        .div_ceil(1000)
        .max(1);
    let mut expected = before.clone();
    if Some(event.ordinal) != expected.next_event_ordinal
        || event.tick != before.economy.tick
        || event.ordinal.checked_add(1).is_none()
    {
        return Err("upkeep event has the wrong ordinal or tick".into());
    }
    expected.append_order_event(event.clone());
    let account = expected
        .economy
        .balances
        .iter_mut()
        .find(|account| account.slot == event.owner_slot && account.resource == *resource)
        .ok_or("upkeep balance is missing")?;
    let available = account
        .on_hand
        .checked_sub(account.reserved)
        .ok_or("upkeep balance reserve exceeds the stock")?;
    if available < *amount {
        return Err("upkeep paid from a balance that could not pay it".into());
    }
    account.on_hand -= *amount;
    let index = group.index;
    let slot = group.slot;
    let target = expected
        .raw_operating
        .as_mut()
        .and_then(|state| {
            state
                .live_upkeep
                .iter_mut()
                .find(|row| row.slot == slot && row.unit == *unit && row.index == index)
        })
        .ok_or("upkeep group vanished")?;
    target.next_due = Some(now + period);
    target.starved = false;
    if expected != operation.after {
        return Err(
            "upkeep payment changed state outside its checked debit, event and clock".into(),
        );
    }
    Ok(())
}

/// Income is independently modeled from the pre-operation clocks. Event and
/// ledger edits must be one account batch and cannot change unrelated state.
fn validate_income_operation(operation: &OperationAudit) -> Result<(), String> {
    use turts_sim::EconomyEventKind;
    let Some(first) = operation
        .events
        .iter()
        .find(|event| matches!(event.kind, EconomyEventKind::IncomeCredited { .. }))
    else {
        return validate_income_hold_operation(operation);
    };
    let EconomyEventKind::IncomeCredited { balance, .. } = &first.kind else {
        unreachable!()
    };
    if operation.phase != turts_sim::economy::transaction::AuditPhase::Other {
        return Err("income credit is outside the automatic phase".into());
    }
    let before = &operation.before;
    let now = before.economy.tick;
    let mut due = before
        .raw_income_clocks
        .iter()
        .filter(|clock| {
            clock.owner_slot == first.owner_slot
                && &clock.resource == balance
                && clock.next_due <= u64::from(now)
        })
        .collect::<Vec<_>>();
    due.sort_by(|a, b| {
        let pos = |id| {
            before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == id)
                .map(|unit| &unit.pos)
        };
        match (pos(a.unit), pos(b.unit)) {
            (Some(a), Some(b)) => a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)),
            _ => std::cmp::Ordering::Equal,
        }
    });
    if due.is_empty() || operation.events.len() != due.len() {
        return Err("income credit omits or invents an account's due source".into());
    }
    let mut expected = before.clone();
    let mut total = 0_u64;
    for (clock, event) in due.iter().zip(&operation.events) {
        if Some(event.ordinal) != expected.next_event_ordinal
            || event.ordinal.checked_add(1).is_none()
            || event.owner_slot != clock.owner_slot
            || event.tick != now
            || event.kind
                != (EconomyEventKind::IncomeCredited {
                    unit: clock.unit,
                    balance: clock.resource.clone(),
                    credited: clock.amount,
                })
        {
            return Err(
                "income credit differs from the due clock amount or coordinate order".into(),
            );
        }
        total = total
            .checked_add(clock.amount)
            .ok_or("income batch overflows")?;
        let next = expected
            .raw_income_clocks
            .iter_mut()
            .find(|row| row.unit == clock.unit)
            .ok_or("income source clock is missing")?;
        next.next_due = u64::from(now)
            .checked_add(clock.period_ticks)
            .ok_or("income deadline overflows")?;
        expected.append_order_event(event.clone());
    }
    for clock in &mut expected.raw_income_clocks {
        if clock.owner_slot == first.owner_slot && &clock.resource == balance {
            clock.held = None;
        }
    }
    let account = expected
        .economy
        .balances
        .iter_mut()
        .find(|row| row.slot == first.owner_slot && &row.resource == balance)
        .ok_or("income account is missing")?;
    account.on_hand = account
        .on_hand
        .checked_add(total)
        .ok_or("income account overflows")?;
    if expected != operation.after {
        return Err("income batch changed state outside its checked credit and clock delta".into());
    }
    Ok(())
}

fn validate_operation_continuity(
    previous: &AuditState,
    current: &AuditState,
    movement_pending: bool,
) -> Result<(), String> {
    if movement_pending {
        return validate_movement_transition(previous, current);
    }
    validate_clock_continuity(previous, current, "operation")
}

fn validate_operation_phase(
    previous: &AuditState,
    current: &AuditState,
    movement_pending: bool,
    phase: turts_sim::economy::transaction::AuditPhase,
) -> Result<(), String> {
    match phase {
        turts_sim::economy::transaction::AuditPhase::Command
        | turts_sim::economy::transaction::AuditPhase::Orders
        | turts_sim::economy::transaction::AuditPhase::Construction
        | turts_sim::economy::transaction::AuditPhase::Forfeit => {
            validate_clock_continuity(previous, current, "orders operation")
        }
        turts_sim::economy::transaction::AuditPhase::GameOps => {
            validate_clock_continuity(previous, current, "game operation")
        }
        turts_sim::economy::transaction::AuditPhase::PostMovementOrders => {
            validate_operation_continuity(previous, current, movement_pending)
        }
        turts_sim::economy::transaction::AuditPhase::Other
        | turts_sim::economy::transaction::AuditPhase::Outcome => {
            validate_operation_continuity(previous, current, movement_pending)
        }
    }
}

fn validate_plain_gather_goal_annotation(operation: &OperationAudit) -> Result<(), String> {
    if operation.phase != turts_sim::economy::transaction::AuditPhase::Other
        || operation.before.plain_movement_progress == operation.after.plain_movement_progress
    {
        return Ok(());
    }
    let changed: Vec<_> = operation
        .before
        .plain_movement_progress
        .iter()
        .filter_map(|before| {
            let after = operation
                .after
                .plain_movement_progress
                .iter()
                .find(|after| after.unit_id == before.unit_id)?;
            (before != after).then_some((before, after))
        })
        .collect();
    if changed.len() != 1
        || operation.before.plain_movement_progress.len()
            != operation.after.plain_movement_progress.len()
    {
        return Err(format!(
            "Gather operation {} changed plain movement metadata outside one goal annotation",
            operation.operation_id
        ));
    }
    let (before, after) = changed[0];
    if before.progress.gather_goal.is_some() {
        return Err(format!(
            "Gather operation {} replaced an established plain movement goal",
            operation.operation_id
        ));
    }
    let raw_order = operation
        .after
        .raw_orders
        .iter()
        .find(|order| order.unit == before.unit_id)
        .ok_or_else(|| {
            format!(
                "Gather operation {} annotated a plain move without an M2 order",
                operation.operation_id
            )
        })?;
    let expected_goal = match raw_order.stage {
        turts_sim::economy::gather::GatherStage::MovingToNode => raw_order
            .deposit
            .map(|node| turts_sim::movement::PlainGatherGoal::Node(node.0)),
        turts_sim::economy::gather::GatherStage::MovingToReceiver => raw_order
            .receiver
            .map(turts_sim::movement::PlainGatherGoal::Receiver),
        _ => None,
    };
    if expected_goal.is_none() || after.progress.gather_goal != expected_goal {
        return Err(format!(
            "Gather operation {} annotated an invalid plain movement endpoint",
            operation.operation_id
        ));
    }
    let mut expected = operation.before.clone();
    expected.economy.tick = operation.after.economy.tick;
    expected
        .pending_events
        .extend(operation.events.iter().cloned());
    expected
        .plain_movement_progress
        .iter_mut()
        .find(|row| row.unit_id == before.unit_id)
        .expect("changed plain movement row came from the before state")
        .progress
        .gather_goal = expected_goal;
    if expected != operation.after {
        return Err(format!(
            "Gather operation {} changed state beyond the independent plain goal annotation",
            operation.operation_id
        ));
    }
    Ok(())
}

fn validate_gather_reach_transition(operation: &OperationAudit) -> Result<(), String> {
    if operation.phase != turts_sim::economy::transaction::AuditPhase::Other {
        return Ok(());
    }
    for after_order in &operation.after.raw_orders {
        let reached = matches!(
            after_order.stage,
            turts_sim::economy::gather::GatherStage::Gathering
                | turts_sim::economy::gather::GatherStage::Unloading
        );
        if !reached
            || operation
                .before
                .raw_orders
                .iter()
                .find(|before| before.unit == after_order.unit)
                .is_some_and(|before| before.stage == after_order.stage)
        {
            continue;
        }
        if !audit_gather_interaction_reached(&operation.after, after_order.unit, after_order.stage)
        {
            return Err(format!(
                "Gather operation {} advanced unit {} to {:?} outside its audited interaction range",
                operation.operation_id, after_order.unit, after_order.stage
            ));
        }
    }
    Ok(())
}

fn audit_plain_gather_goal(
    state: &AuditState,
    unit_id: u32,
) -> Option<turts_sim::movement::PlainGatherGoal> {
    let order = state
        .raw_orders
        .iter()
        .find(|order| order.unit == unit_id)?;
    match order.stage {
        turts_sim::economy::gather::GatherStage::MovingToNode => order
            .deposit
            .map(|node| turts_sim::movement::PlainGatherGoal::Node(node.0)),
        turts_sim::economy::gather::GatherStage::MovingToReceiver => order
            .receiver
            .map(turts_sim::movement::PlainGatherGoal::Receiver),
        _ => None,
    }
}

fn audit_gather_interaction_reached(
    state: &AuditState,
    unit_id: u32,
    stage: turts_sim::economy::gather::GatherStage,
) -> bool {
    let Some(order) = state.raw_orders.iter().find(|order| order.unit == unit_id) else {
        return false;
    };
    let Some(actor) = state.raw_units.iter().find(|unit| unit.unit_id == unit_id) else {
        return false;
    };
    let Some(actor_type) = state
        .unit_types
        .iter()
        .find(|unit_type| unit_type.type_id == actor.unit_type)
    else {
        return false;
    };
    let Some(actor_view) = state.units.iter().find(|unit| unit.unit_id == unit_id) else {
        return false;
    };
    let Ok(actor_content_id) = turts_mod_api::ContentId::parse(&actor_view.content_id) else {
        return false;
    };
    let Some(gatherer) = state
        .catalog
        .as_ref()
        .and_then(|catalog| {
            catalog
                .units
                .iter()
                .find(|unit| unit.id == actor_content_id)
        })
        .and_then(|unit| unit.gatherer.as_ref())
    else {
        return false;
    };
    let (other_position, other_radius) = match stage {
        turts_sim::economy::gather::GatherStage::Gathering => {
            let Some(deposit) = order.deposit else {
                return false;
            };
            let Some(node) = state.nodes.iter().find(|node| node.id == deposit) else {
                return false;
            };
            let Some(definition) = state.catalog.as_ref().and_then(|catalog| {
                catalog
                    .nodes
                    .iter()
                    .find(|definition| definition.id == node.content_id)
            }) else {
                return false;
            };
            (node.pos, definition.radius)
        }
        turts_sim::economy::gather::GatherStage::Unloading => {
            let Some(receiver_id) = order.receiver else {
                return false;
            };
            let Some(receiver) = state
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == receiver_id)
            else {
                return false;
            };
            let Some(receiver_type) = state
                .unit_types
                .iter()
                .find(|unit_type| unit_type.type_id == receiver.unit_type)
            else {
                return false;
            };
            (receiver.pos, receiver_type.radius)
        }
        _ => return false,
    };
    // In f64 with a margin of 1e-3: the engine tests the range in f32, and a worker that stands at
    // the very edge of the range (distance 3.35009999 for a reach of 3.35 + 1e-4, full match of
    // Holdfast, tick 9063, 2026-11-29) must not fall on the rounding of the sum.
    let dx = f64::from(actor.pos.x) - f64::from(other_position.x);
    let dy = f64::from(actor.pos.y) - f64::from(other_position.y);
    dx.hypot(dy)
        <= f64::from(actor_type.radius)
            + f64::from(other_radius)
            + f64::from(gatherer.interaction_range)
            + 1.0e-3
}

/// API 0.2.35: the units that pass through the own gatherers in the movement of the next tick: a
/// unit whose type has `gatherer.pass_own_gatherers` and whose gather cycle is not Idle. It reads
/// the audited catalog and the audited orders only (the engine reads its own tables).
fn audit_passing_gatherers(state: &AuditState) -> std::collections::BTreeSet<u32> {
    let Some(catalog) = state.catalog.as_ref() else {
        return std::collections::BTreeSet::new();
    };
    let flagged: std::collections::BTreeSet<u32> = state
        .unit_types
        .iter()
        .filter(|kind| {
            turts_mod_api::ContentId::parse(&kind.content_id)
                .ok()
                .and_then(|id| catalog.units.iter().find(|unit| unit.id == id))
                .and_then(|unit| unit.gatherer.as_ref())
                .is_some_and(|gatherer| gatherer.pass_own_gatherers)
        })
        .map(|kind| kind.type_id)
        .collect();
    state
        .raw_orders
        .iter()
        .filter(|order| order.stage != turts_sim::economy::gather::GatherStage::Idle)
        .filter(|order| {
            state
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == order.unit)
                .is_some_and(|unit| flagged.contains(&unit.unit_type))
        })
        .map(|order| order.unit)
        .collect()
}

/// Validate exactly one fixed movement phase. Identity, ownership, economy,
/// orders, and events stay exact; positions and targets must follow prior targets,
/// catalog speed, and tick rate.
fn validate_movement_transition(previous: &AuditState, current: &AuditState) -> Result<(), String> {
    let previous_tick = previous.economy.tick;
    if current.economy.tick != previous_tick
        && previous_tick.checked_add(1) != Some(current.economy.tick)
    {
        return Err("movement transition skips or repeats a simulation tick".into());
    }
    let tick_hz = previous
        .tick_hz
        .filter(|hz| *hz > 0)
        .ok_or("movement transition has no valid tick rate")?;
    if current.tick_hz != previous.tick_hz || !same_catalog(&current.catalog, &previous.catalog) {
        return Err("movement transition changed clock or catalog".into());
    }

    let mut expected = previous.clone();
    let advancing = expected.economy.tick != current.economy.tick;
    // The new tick is set first: the utility rows of the new tick carry it as their change tick.
    expected.economy.tick = current.economy.tick;
    if advancing {
        advance_operating_snapshot(&mut expected);
    }
    let scheduler_initialized = expected.movement_dispatch.tick.is_some()
        || expected.pending_movement_orders.next_slot != 0
        || expected.pending_movement_orders.next_pool_id != 0
        || !expected.pending_movement_orders.queues.is_empty();
    if scheduler_initialized
        && (expected.movement_dispatch.tick != Some(current.economy.tick)
            || !expected.movement_dispatch.cursor_advanced)
    {
        let start_slot = dispatch_start_slot_for_tick(
            &expected.pending_movement_orders,
            &expected.movement_dispatch,
            current.economy.tick,
        );
        expected.movement_dispatch = turts_sim::orders::MovementDispatchState {
            tick: Some(current.economy.tick),
            start_slot,
            used: 0,
            cursor_advanced: true,
        };
        expected.pending_movement_orders.next_slot = (start_slot + 1) % 8;
    }
    let Some(bounds) = expected.bounds.as_ref() else {
        if expected
            .raw_units
            .iter()
            .all(|unit| unit.move_target.is_none())
            && expected.movement_progress.is_empty()
            && expected.movement_pools.is_empty()
            && expected == *current
        {
            return Ok(());
        }
        return Err("movement transition has no map bounds".into());
    };
    // API 0.2.31: the speed that the owner of a unit has now (research), from the state before.
    let tables = crate::stats::Tables::of(previous);
    let progress_by_unit: BTreeMap<_, _> = expected
        .movement_progress
        .iter()
        .map(|movement| (movement.unit_id, movement.progress.clone()))
        .collect();
    let plain_progress_by_unit: BTreeMap<_, _> = expected
        .plain_movement_progress
        .iter()
        .map(|movement| (movement.unit_id, movement.progress.clone()))
        .collect();
    let physical_escape_by_unit: BTreeMap<_, _> = expected
        .physical_escapes
        .iter()
        .map(|escape| (escape.unit_id, escape.escape.clone()))
        .collect();
    let passing = audit_passing_gatherers(&expected);
    let frame = turts_sim::movement::MovementFrame {
        recovery: expected
            .recovery_jobs
            .iter()
            .map(|row| (row.unit_id, row.job))
            .collect(),
        bounds: bevy::math::Vec2::new(bounds.x, bounds.y),
        tick_hz,
        units: expected
            .raw_units
            .iter()
            .map(|unit| {
                let kind = expected
                    .unit_types
                    .iter()
                    .find(|kind| kind.type_id == unit.unit_type);
                turts_sim::movement::MovementFrameUnit {
                    unit_id: unit.unit_id,
                    owner_slot: unit.owner_slot,
                    unit_type: unit.unit_type,
                    position: bevy::math::Vec2::new(unit.pos.x, unit.pos.y),
                    radius: kind.map_or(0.5, |kind| kind.radius),
                    speed: kind.and_then(|kind| {
                        kind.movement_speed.map(|base| {
                            tables
                                .f32(
                                    unit.owner_slot,
                                    turts_mod_api::StatKind::MoveSpeed,
                                    &kind.content_id,
                                    base,
                                )
                                .min(crate::stats::MAX_SPEED)
                        })
                    }),
                    target: unit
                        .move_target
                        .as_ref()
                        .map(|target| bevy::math::Vec2::new(target.x, target.y)),
                    progress: progress_by_unit.get(&unit.unit_id).cloned(),
                    plain_progress: plain_progress_by_unit.get(&unit.unit_id).cloned(),
                    physical_escape: physical_escape_by_unit.get(&unit.unit_id).cloned(),
                    gather_pass: passing.contains(&unit.unit_id),
                }
            })
            .collect(),
        pools: expected
            .movement_pools
            .iter()
            .cloned()
            .map(|pool| (pool.pool_id, pool))
            .collect(),
    };
    // Match Bevy Fixed::from_hz: Duration stores the reciprocal in f64, then
    // Time<Fixed>::delta_secs exposes that duration as f32.
    let delta = std::time::Duration::from_secs_f64(1.0 / f64::from(tick_hz)).as_secs_f32();
    // The flock step reads state that the log does not hold (the flow fields and the crowd
    // of each order), so the audit cannot compute the step again. It takes the logged
    // movement result and checks its physical bound: no unit goes farther in one tick than
    // its speed permits, and a body that cannot move stays in its place.
    for unit in &frame.units {
        let after = current
            .raw_units
            .iter()
            .find(|row| row.unit_id == unit.unit_id)
            .ok_or_else(|| format!("movement removed raw unit {}", unit.unit_id))?;
        let moved = f64::from(after.pos.x - unit.position.x)
            .hypot(f64::from(after.pos.y - unit.position.y));
        let limit = f64::from(unit.speed.unwrap_or(0.0)) * f64::from(delta) * 1.001 + 1.0e-6;
        if moved > limit {
            return Err(format!(
                "unit {} moved {moved} in one tick; its limit is {limit}",
                unit.unit_id
            ));
        }
    }
    for expected_unit in &mut expected.raw_units {
        let after = current
            .raw_units
            .iter()
            .find(|row| row.unit_id == expected_unit.unit_id)
            .ok_or_else(|| format!("movement removed raw unit {}", expected_unit.unit_id))?;
        expected_unit.pos = after.pos;
        expected_unit.move_target = after.move_target;
    }
    expected.movement_progress = current.movement_progress.clone();
    expected.plain_movement_progress = current.plain_movement_progress.clone();
    expected.physical_escapes = current.physical_escapes.clone();
    expected.recovery_jobs = current.recovery_jobs.clone();
    let active_pools: BTreeSet<_> = expected
        .movement_progress
        .iter()
        .map(|movement| movement.progress.pool_id)
        .collect();
    expected
        .movement_pools
        .retain(|pool| active_pools.contains(&pool.pool_id));
    {
        let body = &mut *expected;
        for expected_unit in &mut body.units {
            let raw = body
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == expected_unit.unit_id)
                .ok_or_else(|| format!("movement removed unit {}", expected_unit.unit_id))?;
            expected_unit.pos = raw.pos;
        }
        for expected_unit in &mut body.economy.units {
            let raw = body
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == expected_unit.unit_id)
                .ok_or_else(|| format!("movement removed world unit {}", expected_unit.unit_id))?;
            expected_unit.pos = bevy::math::Vec2::new(raw.pos.x, raw.pos.y);
        }
    }
    crate::terrain::reconcile_verified(&mut expected, current);
    if expected != *current {
        let left = serde_json::to_value(&expected).map_err(|error| error.to_string())?;
        let right = serde_json::to_value(current).map_err(|error| error.to_string())?;
        return Err(format!(
            "movement transition changed nonmovement state: {:?}",
            audit_differences(&left, &right, "")
        ));
    }
    Ok(())
}

fn expected_dispatch_start_slot(
    pending: &turts_sim::orders::PendingMovementOrders,
    state: &turts_sim::orders::MovementDispatchState,
    tick: u32,
) -> u8 {
    match state.tick {
        Some(previous_tick) => {
            let idle_ticks = tick.saturating_sub(previous_tick).saturating_sub(1);
            ((u32::from(pending.next_slot) + idle_ticks) % 8) as u8
        }
        None => (tick.saturating_sub(1) % 8) as u8,
    }
}

fn dispatch_start_slot_for_tick(
    pending: &turts_sim::orders::PendingMovementOrders,
    state: &turts_sim::orders::MovementDispatchState,
    tick: u32,
) -> u8 {
    if state.tick == Some(tick) {
        state.start_slot
    } else {
        expected_dispatch_start_slot(pending, state, tick)
    }
}

/// A completed tick may move units if no automatic operation captured the
/// movement phase. Economy, ownership, order, event, and id state must remain exact.
fn validate_tick_state(
    previous: &AuditState,
    state: &AuditState,
    tick: u32,
    movement_pending: bool,
) -> Result<(), String> {
    let mut expected = previous.clone();
    let advancing = expected.economy.tick != tick;
    expected.economy.tick = tick;
    if advancing {
        advance_operating_snapshot(&mut expected);
    }
    expected.economy.construction.completed.clear();
    expected.pending_events.clear();
    expected.next_event_ordinal = Some(0);
    crate::terrain::reconcile_verified(&mut expected, state);
    if movement_pending {
        validate_movement_transition(&expected, state)?;
    } else if expected != *state {
        return Err(format!(
            "tick {tick} after snapshot differs from the prior operation state"
        ));
    }
    Ok(())
}

pub(super) fn audit_differences(
    a: &serde_json::Value,
    b: &serde_json::Value,
    path: &str,
) -> Vec<String> {
    match (a, b) {
        (serde_json::Value::Object(a), serde_json::Value::Object(b)) => {
            let keys = a.keys().chain(b.keys()).collect::<BTreeSet<_>>();
            keys.into_iter()
                .flat_map(|key| {
                    audit_differences(
                        &a.get(key).cloned().unwrap_or_default(),
                        &b.get(key).cloned().unwrap_or_default(),
                        &format!("{path}/{key}"),
                    )
                })
                .collect()
        }
        (serde_json::Value::Array(a), serde_json::Value::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .enumerate()
            .flat_map(|(i, (a, b))| audit_differences(a, b, &format!("{path}/{i}")))
            .collect(),
        _ if a == b => Vec::new(),
        _ => vec![path.into()],
    }
}

fn validate_repair_player_hook(
    operation: &OperationAudit,
    order: &turts_sim::OrderCommand,
    unit: u32,
) -> Result<(), String> {
    use turts_mod_api::Behaviour;
    let mut expected = operation.before.clone();
    let mut orders = unit_orders_for(&expected, unit);
    orders.repair_stopped = order.behaviour == Behaviour::Stop;
    store_audited_unit_orders(&mut expected, unit, orders.clone());
    let replaces = matches!(
        order.behaviour,
        Behaviour::Move
            | Behaviour::Stop
            | Behaviour::Hold
            | Behaviour::Attack
            | Behaviour::Gather
            | Behaviour::Repair
    );
    let manual = expected
        .raw_repairs
        .iter()
        .find(|row| row.repairer == unit)
        .and_then(|row| row.action.as_ref())
        .is_some_and(|action| !action.automatic);
    let current_repair = orders
        .current
        .as_ref()
        .is_some_and(|current| current.behaviour == Behaviour::Repair);
    if replaces
        && !(order.queue == turts_sim::QueueMode::Append
            && order.behaviour != Behaviour::Stop
            && manual
            && current_repair)
    {
        if order.queue == turts_sim::QueueMode::Append
            && orders.current.is_none()
            && !expected
                .pending_movement_orders
                .pending_member_counts
                .contains_key(&unit)
        {
            set_audit_move_target(&mut expected, unit, None)?;
            expected.movement_progress.retain(|row| row.unit_id != unit);
            expected
                .plain_movement_progress
                .retain(|row| row.unit_id != unit);
        }
        if let Some(row) = expected
            .raw_repairs
            .iter_mut()
            .find(|row| row.repairer == unit)
        {
            row.action = None;
            row.hold = None;
        }
        // The row stays, empty or not (`repair::order_changed`).
        expected.economy.repairs.retain(|row| row.repairer != unit);
    }
    if !operation.events.is_empty() || expected != operation.after {
        return Err(format!(
            "accepted repair player hook changed state outside its exact latch/action delta (differing paths {})",
            match (
                serde_json::to_value(&expected),
                serde_json::to_value(&operation.after)
            ) {
                (Ok(left), Ok(right)) => format!("{:?}", audit_differences(&left, &right, "")),
                _ => String::from("the states cannot be encoded"),
            }
        ));
    }
    Ok(())
}

fn is_income_hold_operation(operation: &OperationAudit) -> bool {
    if !operation.events.is_empty()
        || operation.before.raw_income_clocks == operation.after.raw_income_clocks
        || operation.before.raw_income_clocks.len() != operation.after.raw_income_clocks.len()
    {
        return false;
    }
    operation
        .before
        .raw_income_clocks
        .iter()
        .zip(&operation.after.raw_income_clocks)
        .all(|(old, next)| {
            let mut expected = old.clone();
            expected.held = next.held;
            expected == *next
        })
}
fn validate_income_hold_operation(operation: &OperationAudit) -> Result<(), String> {
    if !is_income_hold_operation(operation) {
        return Ok(());
    }
    let before = &operation.before;
    let mut expected = before.clone();
    let keys = before
        .raw_income_clocks
        .iter()
        .zip(&operation.after.raw_income_clocks)
        .filter(|(old, next)| old.held != next.held)
        .map(|(old, _)| (old.owner_slot, old.resource.clone()))
        .collect::<BTreeSet<_>>();
    if keys.len() != 1 {
        return Err("income hold must concern exactly one due account".into());
    }
    let (owner, resource) = keys.into_iter().next().unwrap();
    let due = before
        .raw_income_clocks
        .iter()
        .filter(|clock| {
            clock.owner_slot == owner
                && clock.resource == resource
                && clock.next_due <= u64::from(before.economy.tick)
        })
        .collect::<Vec<_>>();
    if due.is_empty() {
        return Err("income hold has no due sources".into());
    }
    let total = due
        .iter()
        .try_fold(0_u64, |total, clock| total.checked_add(clock.amount))
        .ok_or("income hold sources exceed admission bound")?;
    let account = before
        .economy
        .balances
        .iter()
        .find(|row| row.slot == owner && row.resource == resource)
        .ok_or("income hold has no balance")?;
    let ordinal_full = before
        .next_event_ordinal
        .and_then(|ordinal| ordinal.checked_add(due.len() as u64))
        .is_none();
    if account.on_hand.checked_add(total).is_some() && !ordinal_full {
        return Err("income hold account can afford its due credit batch".into());
    }
    for clock in &mut expected.raw_income_clocks {
        if clock.owner_slot == owner && clock.resource == resource {
            clock.held = Some(turts_sim::RejectReason::ArithmeticOverflow);
        }
    }
    if expected != operation.after {
        return Err("income hold changed state outside its due-account diagnostic".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        EconomyLogRecord, audit_unit_radius, clamped_audit_point, order_record,
        queued_capacity_failure_span, read_jsonl, set_audit_move_target, start_next_audited_order,
        store_audited_unit_orders, unit_orders_for, validate_operation_continuity,
        validate_queued_movement_capacity_failure, validate_records,
    };
    use std::io::Cursor;
    use turts_mod_api::WorldPos;
    use turts_sim::economy::views::RawUnitAudit;
    use turts_sim::{AuditState, AuditTrail, headless_app};

    fn initial() -> AuditState {
        let mut app = headless_app(10);
        turts_sim::audit_state(app.world_mut())
    }

    #[test]
    fn validator_rejects_unitless_post_movement_order_phase() {
        let state = initial();
        let records = vec![
            EconomyLogRecord::Initial(state.clone()),
            EconomyLogRecord::Operation(turts_sim::OperationAudit {
                operation_id: 1,
                phase: turts_sim::economy::transaction::AuditPhase::PostMovementOrders,
                unit_id: None,
                before: state.clone(),
                after: state,
                events: vec![],
            }),
        ];

        let error = validate_records(&records).expect_err("unitless post-movement relabel");
        assert!(
            error.contains("omits its Attack point subject"),
            "unitless PostMovementOrders must be rejected at phase admission: {error}"
        );
    }

    type OrderCapabilityRow = (&'static str, bool, bool, bool, bool, bool, bool, bool);

    fn order_policy(
        id: &str,
        behaviour: turts_mod_api::Behaviour,
        target: turts_mod_api::TargetKind,
        capabilities: Vec<OrderCapabilityRow>,
    ) -> turts_sim::OrderPolicyAudit {
        turts_sim::OrderPolicyAudit {
            id: turts_mod_api::ContentId::parse(id).unwrap(),
            behaviour,
            target,
            fire: None,
            engage: None,
            units: vec![],
            queue_depth: 16,
            unit_capabilities: capabilities
                .into_iter()
                .map(
                    |(
                        unit,
                        movement,
                        weapon,
                        gatherer,
                        producer,
                        research,
                        removable,
                        toggleable,
                    )| {
                        turts_sim::OrderUnitCapabilitiesAudit {
                            terrain_worker: false,
                            cargo_unloader: false,
                            unit: unit.into(),
                            movement,
                            weapon,
                            gatherer,
                            producer,
                            research,
                            removable,
                            toggleable,
                        }
                    },
                )
                .collect(),
        }
    }

    fn single_order_records(
        mut before: AuditState,
        mut after: AuditState,
        command: turts_sim::Command,
        accepted: Vec<u32>,
        refused: Vec<(u32, turts_sim::RejectReason)>,
        phase: turts_sim::economy::transaction::AuditPhase,
    ) -> Vec<EconomyLogRecord> {
        let applied_job_id = matches!(
            &command.kind,
            turts_sim::CommandKind::Order(order) if order.behaviour == turts_mod_api::Behaviour::Produce && !accepted.is_empty()
        ).then(|| turts_sim::JobId(before.allocators.next_values().2));
        if let turts_sim::CommandKind::Order(order) = &command.kind {
            let definition = order
                .policy
                .as_ref()
                .map(|policy| turts_sim::CatalogOrderAudit {
                    id: policy.id.clone(),
                    behaviour: policy.behaviour,
                    target: policy.target,
                    fire: policy.fire,
                    engage: policy.engage,
                    units: policy.units.clone(),
                    queue_depth: policy.queue_depth,
                    unit_capabilities: policy.unit_capabilities.clone(),
                })
                .expect("test Order commands carry their catalog definition");
            let catalog = std::sync::Arc::make_mut(before.catalog.get_or_insert_with(|| {
                std::sync::Arc::new(turts_sim::economy::views::CatalogAudit {
                    terrain_materials: Vec::new(),
                    terrain_tools: Vec::new(),
                    terrain_movement_classes: Vec::new(),
                    combat: None,
                    resource_kinds: vec![],
                    nodes: vec![],
                    units: vec![],
                    recipes: vec![],
                    order_definitions: vec![],
                    technologies: vec![],
                    item_recipes: vec![],
                    utilities: vec![],
                })
            }));
            if !catalog
                .order_definitions
                .iter()
                .any(|existing| existing.id == order.order)
            {
                catalog.order_definitions.push(definition);
                catalog
                    .order_definitions
                    .sort_by(|left, right| left.id.cmp(&right.id));
            }
            after.catalog.clone_from(&before.catalog);
        }
        if phase == turts_sim::economy::transaction::AuditPhase::Orders
            && accepted.len() == 1
            && let turts_sim::CommandKind::Order(order) = &command.kind
            && order.behaviour == turts_mod_api::Behaviour::Move
            && order.queue == turts_sim::QueueMode::Replace
            && (order.group != 0 || order.units.len() > 1)
            && let turts_sim::OrderTargetSim::Point(point) = &order.target
        {
            let unit_id = accepted[0];
            let owner = before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == unit_id)
                .map_or(command.slot.0, |unit| unit.owner_slot);
            let radius = audit_unit_radius(&before, unit_id);
            let point = clamped_audit_point(&before, *point, radius);
            let request = turts_sim::orders::PendingMovementOrder {
                slot: command.slot,
                accepted_tick: before.economy.tick,
                seq: command.seq,
                group: order.group,
                pool_id: 0,
                point: bevy::math::Vec2::new(point.x, point.y),
                unit_ids: accepted.clone(),
                order: Some(order_record(order)),
                member_orders: Default::default(),
                plain: false,
            };
            after = before.clone();
            after.pending_movement_orders.cancel_units(owner, &accepted);
            assert!(after.pending_movement_orders.queue(request));
            let mut orders = unit_orders_for(&before, unit_id);
            orders.queue.clear();
            store_audited_unit_orders(&mut after, unit_id, orders);
        }
        let boundary = turts_sim::CommandAudit {
            origin: Default::default(),
            operation_id: 1,
            operation_end_id: None,
            input: command.clone(),
            result: turts_sim::CommandResult {
                slot: command.slot,
                seq: command.seq,
                outcome: if accepted.is_empty() {
                    Err(refused
                        .first()
                        .map_or(turts_sim::RejectReason::NotApplicable, |(_, reason)| {
                            *reason
                        }))
                } else {
                    Ok(turts_sim::Applied {
                        job_id: applied_job_id,
                    })
                },
                units: turts_sim::UnitOutcomes { accepted, refused },
            },
            before: before.clone(),
            after: after.clone(),
        };
        vec![
            EconomyLogRecord::Initial(before.clone()),
            EconomyLogRecord::CommandBoundary(boundary),
            EconomyLogRecord::Operation(turts_sim::OperationAudit {
                operation_id: 1,
                phase,
                unit_id: (phase == turts_sim::economy::transaction::AuditPhase::Orders)
                    .then_some(1),
                before,
                after,
                events: vec![],
            }),
        ]
    }

    fn one_moving_unit_state() -> AuditState {
        let mut state = initial();
        state.bounds = Some(WorldPos { x: 32.0, y: 32.0 });
        state.raw_units = vec![RawUnitAudit {
            unit_id: 1,
            owner_slot: 0,
            unit_type: 0,
            pos: WorldPos { x: 2.0, y: 2.0 },
            move_target: None,
        }];
        state.unit_types = vec![turts_sim::UnitTypeView {
            type_id: 0,
            content_id: "fixture:walker".into(),
            movement_speed: Some(3.0),
            radius: 0.5,
        }];
        state.units = vec![turts_sim::UnitView {
            unit_id: 1,
            content_id: "fixture:walker".into(),
            owner_slot: 0,
            pos: WorldPos { x: 2.0, y: 2.0 },
        }];
        state
    }

    fn automatic_move_log(
        orders: turts_sim::UnitOrders,
        target_units: &[(u32, bevy::math::Vec2)],
        command: Option<turts_sim::Command>,
    ) -> Vec<EconomyLogRecord> {
        automatic_move_log_with_commands(
            orders,
            target_units,
            command.into_iter().collect(),
            bevy::math::Vec2::new(2.0, 2.0),
            0,
        )
    }

    fn automatic_move_log_with_commands(
        orders: turts_sim::UnitOrders,
        target_units: &[(u32, bevy::math::Vec2)],
        commands: Vec<turts_sim::Command>,
        actor_position: bevy::math::Vec2,
        post_command_ticks: usize,
    ) -> Vec<EconomyLogRecord> {
        automatic_move_log_with_commands_on_map(
            orders,
            target_units,
            commands,
            actor_position,
            post_command_ticks,
            bevy::math::Vec2::new(64.0, 64.0),
            0.5,
            &[],
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "this test fixture exposes independent movement, world and command inputs"
    )]
    fn automatic_move_log_with_commands_on_map(
        orders: turts_sim::UnitOrders,
        target_units: &[(u32, bevy::math::Vec2)],
        commands: Vec<turts_sim::Command>,
        actor_position: bevy::math::Vec2,
        post_command_ticks: usize,
        bounds: bevy::math::Vec2,
        radius: f32,
        extra_orders: &[(u32, turts_sim::UnitOrders)],
    ) -> Vec<EconomyLogRecord> {
        automatic_move_log_with_pending_on_map(
            orders,
            target_units,
            commands,
            actor_position,
            post_command_ticks,
            bounds,
            radius,
            extra_orders,
            &[],
            &[],
            Vec::new(),
            None,
            None,
            None,
            None,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "this test fixture exposes independent movement, world and command inputs"
    )]
    fn automatic_move_log_with_pending_on_map(
        orders: turts_sim::UnitOrders,
        target_units: &[(u32, bevy::math::Vec2)],
        commands: Vec<turts_sim::Command>,
        actor_position: bevy::math::Vec2,
        post_command_ticks: usize,
        bounds: bevy::math::Vec2,
        radius: f32,
        extra_orders: &[(u32, turts_sim::UnitOrders)],
        extra_move_targets: &[(u32, bevy::math::Vec2)],
        extra_owner_slots: &[(u32, u8)],
        commands_after_first_tick: Vec<turts_sim::Command>,
        initial_pending: Option<turts_sim::orders::PendingMovementOrder>,
        initial_dispatch: Option<turts_sim::orders::MovementDispatchState>,
        initial_move_target: Option<bevy::math::Vec2>,
        initial_plain_progress: Option<turts_sim::movement::PlainMoveProgress>,
    ) -> Vec<EconomyLogRecord> {
        use std::collections::BTreeMap;
        use turts_mod_api::{
            ContentCatalog, Footprint, OrderDef, PackageId, ResolvedUnit, TargetKind, UnitDef,
            UnitRegistry,
        };
        use turts_sim::{MapBounds, Owner, Position, UnitType, UnitTypes};

        let mut app = headless_app(20);
        app.world_mut().insert_resource(MapBounds { size: bounds });
        let package = PackageId::parse("fixture").unwrap();
        let kind = app
            .world_mut()
            .resource_mut::<UnitTypes>()
            .register_unit_type(
                &package,
                UnitDef {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    vision: None,
                    id: "walker".into(),
                    name: "Walker".into(),
                    footprint: Footprint::Circle { radius },
                    movement: Some(turts_mod_api::MovementDef::ground(3.0)),
                    inventory: None,
                    gatherer: None,
                    drop_off: None,
                    producer: None,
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
        let unit_id = turts_mod_api::ContentId::new(&package, "walker");
        let move_id = turts_mod_api::ContentId::new(&package, "move");
        let mut catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_tools: Default::default(),
            terrain_movement_classes: Default::default(),
            bots: Default::default(),
            combat: None,
            resources: BTreeMap::new(),
            units: BTreeMap::new(),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::new(),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        catalog.units.insert(
            unit_id.clone(),
            ResolvedUnit {
                upkeep: Vec::new(),
                powered_by: None,
                terrain_tools: Vec::new(),
                terrain_cargo: None,
                terrain_class: None,
                terrain_foundation: None,
                vision: None,
                repairer: None,

                consumes: Vec::new(),
                income: None,
                provides: Vec::new(),

                acquire: None,
                armour: None,
                constructor: None,
                placement: None,
                build_area: None,
                id: unit_id,
                name: "Walker".into(),
                footprint: Footprint::Circle { radius },
                movement: Some(turts_mod_api::MovementDef::ground(3.0)),
                inventory: None,
                gatherer: None,
                drop_off: None,
                producer: None,
                output_inventory: None,
                extractor: None,
                conveyor: None,
                inserter: None,
                machine: None,
                research: None,
                health: None,
                weapon: None,
                removal: None,
                field: None,
            },
        );
        catalog.orders.insert(
            move_id.clone(),
            OrderDef {
                id: move_id.local.clone(),
                name: "Move".into(),
                behaviour: turts_mod_api::Behaviour::Move,
                target: TargetKind::PointOrUnit,
                fire: None,
                engage: None,
                icon: String::new(),
                hotkey: String::new(),
                cursor: None,
                card: None,
                units: vec![],
                description: String::new(),
            },
        );
        app.world_mut()
            .insert_resource(turts_sim::bootstrap::InstalledCatalog(catalog));
        app.world_mut().spawn((
            turts_sim::UnitId(1),
            UnitType(kind),
            Owner(turts_sim::SlotId(0)),
            Position(actor_position),
            orders,
        ));
        if let Some(target) = initial_move_target {
            let actor = app
                .world_mut()
                .iter_entities()
                .find(|entity| {
                    entity
                        .get::<turts_sim::UnitId>()
                        .is_some_and(|id| id.0 == 1)
                })
                .unwrap()
                .id();
            app.world_mut()
                .entity_mut(actor)
                .insert(turts_sim::world::MoveTarget(target));
        }
        if let Some(progress) = initial_plain_progress {
            let actor = app
                .world_mut()
                .iter_entities()
                .find(|entity| {
                    entity
                        .get::<turts_sim::UnitId>()
                        .is_some_and(|id| id.0 == 1)
                })
                .unwrap()
                .id();
            app.world_mut().entity_mut(actor).insert(progress);
        }
        for (unit_id, position) in target_units {
            app.world_mut().spawn((
                turts_sim::UnitId(*unit_id),
                UnitType(kind),
                Owner(turts_sim::SlotId(0)),
                Position(*position),
                turts_sim::UnitOrders::default(),
            ));
        }
        for (unit_id, orders) in extra_orders {
            let entity = app
                .world_mut()
                .iter_entities()
                .find(|entity| {
                    entity
                        .get::<turts_sim::UnitId>()
                        .is_some_and(|id| id.0 == *unit_id)
                })
                .expect("extra orders name a fixture unit")
                .id();
            app.world_mut().entity_mut(entity).insert(orders.clone());
        }
        for (unit_id, target) in extra_move_targets {
            let entity = app
                .world_mut()
                .iter_entities()
                .find(|entity| {
                    entity
                        .get::<turts_sim::UnitId>()
                        .is_some_and(|id| id.0 == *unit_id)
                })
                .expect("extra MoveTargets name a fixture unit")
                .id();
            app.world_mut()
                .entity_mut(entity)
                .insert(turts_sim::world::MoveTarget(*target));
        }
        for (unit_id, owner_slot) in extra_owner_slots {
            let entity = app
                .world_mut()
                .iter_entities()
                .find(|entity| {
                    entity
                        .get::<turts_sim::UnitId>()
                        .is_some_and(|id| id.0 == *unit_id)
                })
                .expect("extra owners name a fixture unit")
                .id();
            app.world_mut()
                .entity_mut(entity)
                .insert(turts_sim::Owner(turts_sim::SlotId(*owner_slot)));
        }
        if let Some(request) = initial_pending {
            assert!(
                app.world_mut()
                    .resource_mut::<turts_sim::orders::PendingMovementOrders>()
                    .queue(request)
            );
        }
        if let Some(dispatch) = initial_dispatch {
            *app.world_mut()
                .resource_mut::<turts_sim::orders::MovementDispatchState>() = dispatch;
        }
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
            app.world_mut(),
        ))];
        if !commands.is_empty() {
            app.update();
            let (operations, ticks) = {
                let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                (trail.drain_operations(), trail.drain_ticks())
            };
            records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            records.extend(ticks.into_iter().map(EconomyLogRecord::from_tick));
            for command in commands {
                let expected = match &command.kind {
                    turts_sim::CommandKind::Order(order) => Some(order.units.clone()),
                    turts_sim::CommandKind::MoveTo { .. } => None,
                    _ => panic!("movement audit fixture only sends point-move commands"),
                };
                let result = turts_sim::apply_command(app.world_mut(), &command);
                assert!(
                    result.outcome.is_ok(),
                    "captured Move order must be accepted: {result:?}"
                );
                if let Some(expected) = expected {
                    assert_eq!(result.units.accepted, expected);
                }
                let (boundaries, operations) = {
                    let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                    (trail.drain_commands(), trail.drain_operations())
                };
                records.extend(
                    boundaries
                        .into_iter()
                        .map(EconomyLogRecord::CommandBoundary),
                );
                records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            }
            for post_tick in 0..post_command_ticks {
                app.update();
                let (operations, ticks) = {
                    let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                    (trail.drain_operations(), trail.drain_ticks())
                };
                records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
                records.extend(ticks.into_iter().map(EconomyLogRecord::from_tick));
                if post_tick == 0 {
                    for command in commands_after_first_tick.clone() {
                        let expected = match &command.kind {
                            turts_sim::CommandKind::Order(order) => Some(order.units.clone()),
                            turts_sim::CommandKind::MoveTo { .. } => None,
                            _ => panic!("movement audit fixture only sends point-move commands"),
                        };
                        let result = turts_sim::apply_command(app.world_mut(), &command);
                        assert!(
                            result.outcome.is_ok(),
                            "captured later Move order must be accepted: {result:?}"
                        );
                        if let Some(expected) = expected {
                            assert_eq!(result.units.accepted, expected);
                        }
                        let (boundaries, operations) = {
                            let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                            (trail.drain_commands(), trail.drain_operations())
                        };
                        records.extend(
                            boundaries
                                .into_iter()
                                .map(EconomyLogRecord::CommandBoundary),
                        );
                        records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
                    }
                }
            }
            return records;
        }
        app.update();
        let (operations, ticks) = {
            let mut audit = app.world_mut().resource_mut::<AuditTrail>();
            (audit.drain_operations(), audit.drain_ticks())
        };
        records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
        records.extend(ticks.into_iter().map(EconomyLogRecord::from_tick));
        records
    }

    fn actual_pending_dead_member_prune_log(dead_ids: &[u32]) -> Vec<EconomyLogRecord> {
        use turts_mod_api::{Footprint, PackageId, UnitDef, UnitRegistry};
        use turts_sim::{MapBounds, Owner, Position, UnitType, UnitTypes};

        let mut app = headless_app(20);
        app.world_mut().insert_resource(MapBounds {
            size: bevy::math::Vec2::new(64.0, 64.0),
        });
        let kind = app
            .world_mut()
            .resource_mut::<UnitTypes>()
            .register_unit_type(
                &PackageId::parse("fixture").unwrap(),
                UnitDef {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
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
        for id in 1..=3 {
            app.world_mut().spawn((
                turts_sim::UnitId(id),
                UnitType(kind),
                Owner(turts_sim::SlotId(0)),
                Position(bevy::math::Vec2::new(8.0 + id as f32, 8.0)),
                turts_sim::UnitOrders::default(),
            ));
        }
        assert!(
            app.world_mut()
                .resource_mut::<turts_sim::orders::PendingMovementOrders>()
                .queue(turts_sim::orders::PendingMovementOrder {
                    slot: turts_sim::SlotId(0),
                    accepted_tick: 0,
                    seq: 1,
                    group: 1,
                    pool_id: 0,
                    point: bevy::math::Vec2::new(32.0, 32.0),
                    unit_ids: vec![1, 2, 3],
                    order: Some(turts_sim::Order {
                        order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
                        behaviour: turts_mod_api::Behaviour::Move,
                        target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(32.0, 32.0)),
                        group: 1,
                    }),
                    member_orders: Default::default(),
                    plain: false,
                })
        );
        for id in dead_ids {
            let entity = app
                .world_mut()
                .iter_entities()
                .find(|entity| {
                    entity
                        .get::<turts_sim::UnitId>()
                        .is_some_and(|unit| unit.0 == *id)
                })
                .unwrap()
                .id();
            assert!(app.world_mut().despawn(entity));
        }
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
            app.world_mut(),
        ))];
        app.update();
        let (operations, ticks) = {
            let mut audit = app.world_mut().resource_mut::<AuditTrail>();
            (audit.drain_operations(), audit.drain_ticks())
        };
        records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
        records.extend(ticks.into_iter().map(EconomyLogRecord::from_tick));
        records
    }

    fn actual_rotated_dead_member_prune_log() -> Vec<EconomyLogRecord> {
        use turts_mod_api::{Footprint, PackageId, UnitDef, UnitRegistry};
        use turts_sim::{MapBounds, Owner, Position, UnitType, UnitTypes};

        let mut app = headless_app(20);
        app.world_mut().insert_resource(MapBounds {
            size: bevy::math::Vec2::new(64.0, 64.0),
        });
        let kind = app
            .world_mut()
            .resource_mut::<UnitTypes>()
            .register_unit_type(
                &PackageId::parse("fixture").unwrap(),
                UnitDef {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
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
            turts_sim::UnitId(1),
            UnitType(kind),
            Owner(turts_sim::SlotId(0)),
            Position(bevy::math::Vec2::new(8.0, 8.0)),
            turts_sim::UnitOrders::default(),
        ));
        let request = |slot, id, target| turts_sim::orders::PendingMovementOrder {
            slot: turts_sim::SlotId(slot),
            accepted_tick: 0,
            seq: u32::from(slot),
            group: u32::from(slot) + 1,
            pool_id: 0,
            point: target,
            unit_ids: vec![id],
            order: Some(turts_sim::Order {
                order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
                behaviour: turts_mod_api::Behaviour::Move,
                target: turts_sim::OrderTargetSim::Point(target),
                group: u32::from(slot) + 1,
            }),
            member_orders: Default::default(),
            plain: false,
        };
        {
            let mut pending = app
                .world_mut()
                .resource_mut::<turts_sim::orders::PendingMovementOrders>();
            assert!(pending.queue(request(0, 1, bevy::math::Vec2::new(30.0, 30.0))));
            assert!(pending.queue(request(1, 2, bevy::math::Vec2::new(32.0, 32.0))));
            pending.next_slot = 1;
        }
        app.world_mut()
            .insert_resource(turts_sim::orders::MovementDispatchState {
                tick: Some(0),
                start_slot: 0,
                used: 0,
                cursor_advanced: true,
            });
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
            app.world_mut(),
        ))];
        app.update();
        let (operations, ticks) = {
            let mut audit = app.world_mut().resource_mut::<AuditTrail>();
            (audit.drain_operations(), audit.drain_ticks())
        };
        records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
        records.extend(ticks.into_iter().map(EconomyLogRecord::from_tick));
        records
    }

    fn actual_queued_gather_log() -> Vec<EconomyLogRecord> {
        use std::collections::BTreeMap;
        use turts_mod_api::{
            ContentCatalog, ContentId, Footprint, MapDef, MapSize, NodePlacement, OrderDef,
            Placement, ResolvedDropOff, ResolvedDropOffEffect, ResolvedDropOffRule,
            ResolvedGatherer, ResolvedInventory, ResolvedNode, ResolvedUnit, ResourceDef,
            ResourceKind, SourceDef, TargetKind, WorldPos,
        };

        let mut app = headless_app(20);
        let package = turts_mod_api::PackageId::parse("fixture").unwrap();
        let item = ContentId::new(&package, "iron");
        let node = ContentId::new(&package, "deposit");
        let worker = ContentId::new(&package, "worker");
        let gather = ContentId::new(&package, "gather");
        let mut catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_tools: Default::default(),
            terrain_movement_classes: Default::default(),
            bots: Default::default(),
            combat: None,
            resources: BTreeMap::from([(
                item.clone(),
                ResourceDef {
                    id: "iron".into(),
                    name: "Iron".into(),
                    unit_name: "ore".into(),
                    kind: ResourceKind::Item,
                },
            )]),
            units: BTreeMap::from([(
                worker.clone(),
                ResolvedUnit {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    vision: None,
                    repairer: None,

                    consumes: Vec::new(),
                    income: None,
                    provides: Vec::new(),

                    acquire: None,
                    armour: None,
                    constructor: None,
                    placement: None,
                    build_area: None,
                    id: worker.clone(),
                    name: "Worker".into(),
                    footprint: Footprint::Circle { radius: 0.5 },
                    movement: Some(turts_mod_api::MovementDef::ground(3.0)),
                    inventory: Some(ResolvedInventory {
                        capacity: 2,
                        accepts: vec![item.clone()],
                    }),
                    gatherer: Some(ResolvedGatherer {
                        items: vec![item.clone()],
                        gather_per_second: 20,
                        gather_per_second_milli: None,
                        pass_own_gatherers: false,
                        unload_per_second: 20,
                        interaction_range: 1.0,
                    }),
                    drop_off: None,
                    producer: None,
                    output_inventory: None,
                    extractor: None,
                    conveyor: None,
                    inserter: None,
                    machine: None,
                    research: None,
                    health: None,
                    weapon: None,
                    removal: None,
                    field: None,
                },
            )]),
            nodes: BTreeMap::from([(
                node.clone(),
                ResolvedNode {
                    id: node.clone(),
                    name: "Deposit".into(),
                    item: item.clone(),
                    radius: 0.5,
                },
            )]),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::from([(
                gather.clone(),
                OrderDef {
                    id: gather.local.clone(),
                    name: "Gather".into(),
                    behaviour: turts_mod_api::Behaviour::Gather,
                    target: TargetKind::Node,
                    fire: None,
                    engage: None,
                    icon: String::new(),
                    hotkey: String::new(),
                    cursor: None,
                    card: None,
                    units: vec![],
                    description: String::new(),
                },
            )]),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        // A Store receiver: the worker delivers its last load, then the order fails
        // with node_depleted (MC design 5.3 with M2 design 5).
        let depot = ContentId::new(&package, "depot");
        catalog.units.insert(
            depot.clone(),
            ResolvedUnit {
                upkeep: Vec::new(),
                powered_by: None,
                terrain_tools: Vec::new(),
                terrain_cargo: None,
                terrain_class: None,
                terrain_foundation: None,
                vision: None,
                repairer: None,

                consumes: Vec::new(),
                income: None,
                provides: Vec::new(),

                acquire: None,
                armour: None,
                constructor: None,
                placement: None,
                build_area: None,
                id: depot.clone(),
                name: "Depot".into(),
                footprint: Footprint::Circle { radius: 0.5 },
                movement: None,
                inventory: Some(ResolvedInventory {
                    capacity: 10,
                    accepts: vec![item.clone()],
                }),
                gatherer: None,
                drop_off: Some(ResolvedDropOff {
                    rules: vec![ResolvedDropOffRule {
                        item: item.clone(),
                        effect: ResolvedDropOffEffect::Store,
                    }],
                }),
                producer: None,
                output_inventory: None,
                extractor: None,
                conveyor: None,
                inserter: None,
                machine: None,
                research: None,
                health: None,
                weapon: None,
                removal: None,
                field: None,
            },
        );
        let map = MapDef {
            terrain: None,
            visibility: None,
            environment: None,
            ground: None,
            id: "field".into(),
            size: MapSize { x: 20.0, y: 20.0 },
            placements: vec![
                Placement {
                    unit: worker.to_string(),
                    owner_slot: 0,
                    pos: WorldPos { x: 2.0, y: 2.0 },
                    contents: vec![],
                    facing: None,
                    start_order: None,
                },
                Placement {
                    unit: depot.to_string(),
                    owner_slot: 0,
                    pos: WorldPos { x: 2.0, y: 5.0 },
                    contents: vec![],
                    facing: None,
                    start_order: None,
                },
            ],
            nodes: vec![NodePlacement {
                node: node.to_string(),
                pos: WorldPos { x: 3.1, y: 2.0 },
                remaining: 1,
            }],
            slot_economy: vec![],
            belts: vec![],
        };
        let staged = turts_sim::stage_package(
            app.world(),
            catalog,
            SourceDef {
                file: "maps/field.ron".into(),
                value: map,
            },
            20,
        )
        .unwrap();
        turts_sim::install_package(app.world_mut(), staged);
        let entity = app
            .world()
            .iter_entities()
            .find(|entity| {
                entity
                    .get::<turts_sim::UnitId>()
                    .is_some_and(|id| id.0 == 1)
            })
            .unwrap()
            .id();
        app.world_mut()
            .entity_mut(entity)
            .insert(turts_sim::UnitOrders {
                queue: std::collections::VecDeque::from([turts_sim::Order {
                    order: gather,
                    behaviour: turts_mod_api::Behaviour::Gather,
                    target: turts_sim::OrderTargetSim::Node(turts_sim::NodeId(1)),
                    group: 1,
                }]),
                ..Default::default()
            });
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
            app.world_mut(),
        ))];
        for _ in 0..40 {
            app.update();
            let (operations, ticks) = {
                let mut audit = app.world_mut().resource_mut::<AuditTrail>();
                (audit.drain_operations(), audit.drain_ticks())
            };
            records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            records.extend(ticks.into_iter().map(EconomyLogRecord::from_tick));
            let state = turts_sim::audit_state(app.world_mut());
            if state
                .nodes
                .iter()
                .any(|node| node.id == turts_sim::NodeId(1) && node.remaining == 0)
                && state.unit_orders.iter().any(|entry| {
                    entry.unit_id == 1
                        && entry.orders.last_failure.as_ref().is_some_and(|failure| {
                            failure.reason == turts_sim::RejectReason::NodeDepleted
                        })
                })
            {
                break;
            }
        }
        records
    }

    fn one_order_command(
        id: &str,
        behaviour: turts_mod_api::Behaviour,
        target_kind: turts_mod_api::TargetKind,
        target: turts_sim::OrderTargetSim,
        policy: turts_sim::OrderPolicyAudit,
    ) -> turts_sim::Command {
        turts_sim::Command {
            slot: turts_sim::SlotId(0),
            seq: 1,
            kind: turts_sim::CommandKind::Order(Box::new(turts_sim::OrderCommand {
                order: turts_mod_api::ContentId::parse(id).unwrap(),
                behaviour,
                target_kind,
                policy: Some(policy),
                units: vec![1],
                target,
                queue: turts_sim::QueueMode::Replace,
                group: 1,
                allowed_units: vec![],
                queue_depth: 16,
            })),
        }
    }

    fn producer_order_state(with_job: bool) -> (AuditState, turts_mod_api::ContentId) {
        use turts_sim::economy::views::{
            CatalogAudit, CatalogRecipeAudit, CatalogUnitAudit, DurationAudit, QueueView,
            RawJobAudit, RawQueueAudit,
        };
        let recipe_id = turts_mod_api::ContentId::parse("fixture:recipe").unwrap();
        let producer_id = turts_mod_api::ContentId::parse("fixture:producer").unwrap();
        let output_id = turts_mod_api::ContentId::parse("fixture:unit").unwrap();
        let mut state = one_moving_unit_state();
        state.unit_types[0].content_id = producer_id.to_string();
        state.units[0].content_id = producer_id.to_string();
        state.catalog = Some(std::sync::Arc::new(CatalogAudit {
            terrain_materials: Vec::new(),
            terrain_tools: Vec::new(),
            terrain_movement_classes: Vec::new(),
            combat: None,
            resource_kinds: vec![],
            nodes: vec![],
            units: vec![CatalogUnitAudit {
                directed: false,
                extractor_reach: None,
                terrain_tools: Vec::new(),
                terrain_cargo: None,
                terrain_class: None,
                terrain_foundation: None,
                health_max: None,
                repairer: None,

                provides: Vec::new(),
                consumes: Vec::new(),
                income: None,
                upkeep: Vec::new(),
                producer_when_short: Vec::new(),
                weapon_when_short: Vec::new(),
                powered_by: None,
                weapon_convert: None,
                max_health: None,
                acquire: None,
                armour: None,
                weapon_bonus: Vec::new(),
                weapon_cooldown_ms: None,
                weapon_damage_type: None,
                constructor: None,
                placement: None,
                build_area: None,
                id: producer_id,
                radius: 0.5,
                movement_speed: None,
                weapon_range: None,
                weapon_range_mode: turts_mod_api::WeaponRangeMode::Centre,
                weapon_targets: None,
                removal: None,
                machine_recipe: None,
                inventory: None,
                gatherer: None,
                drop_off: vec![],
                producer: Some((vec![recipe_id.clone()], 4, vec![])),
                research: None,
                air: false,
                weapon_layers: turts_mod_api::TargetLayers::Ground,
            }],
            recipes: vec![CatalogRecipeAudit {
                requires: Vec::new(),
                id: recipe_id.clone(),
                output_unit: output_id,
                duration_ms: 1000,
                costs: vec![],
                payment: turts_mod_api::PaymentPolicy::ChargeOnQueue,
                refunds: turts_mod_api::CancelRefunds {
                    queued: turts_mod_api::RefundRatio {
                        numerator: 1,
                        denominator: 1,
                    },
                    running: turts_mod_api::RefundRatio {
                        numerator: 1,
                        denominator: 1,
                    },
                    output_blocked: turts_mod_api::RefundRatio {
                        numerator: 1,
                        denominator: 1,
                    },
                    destroyed: turts_mod_api::RefundRatio::ZERO,
                },
            }],
            order_definitions: vec![],
            technologies: vec![],
            item_recipes: vec![],
            utilities: vec![],
        }));
        state.compiled_durations = vec![DurationAudit {
            recipe: recipe_id.clone(),
            ticks: 20,
        }];
        let job = with_job.then_some(RawJobAudit {
            funding: None,

            id: 1,
            recipe: recipe_id.clone(),
            stage: turts_sim::JobStage::Queued,
            elapsed_ticks: 0,
            duration_ticks: 20,
            charged: vec![],
            reservation: None,
        });
        state.raw_queues = vec![RawQueueAudit {
            producer: 1,
            jobs: job.clone().into_iter().collect(),
        }];
        state.economy.queues = vec![QueueView {
            producer: 1,
            owner_slot: 0,
            jobs: job
                .map(|job| {
                    vec![turts_sim::JobView {
                        id: job.id,
                        recipe: job.recipe,
                        stage: job.stage,
                        elapsed_ticks: job.elapsed_ticks,
                        duration_ticks: job.duration_ticks,
                        charged: vec![],
                        reserved: vec![],
                    }]
                })
                .unwrap_or_default(),
        }];
        (state, recipe_id)
    }

    #[test]
    fn validator_checks_full_multi_operation_order_command_span() {
        use turts_sim::economy::transaction::AuditPhase;
        use turts_sim::{
            Command, CommandKind, CommandResult, OrderCommand, OrderTargetSim, QueueMode, SlotId,
        };
        let mut before = initial();
        before.raw_units = (1..=2)
            .map(|unit_id| RawUnitAudit {
                unit_id,
                owner_slot: 0,
                unit_type: 0,
                pos: WorldPos {
                    x: 1.0 + unit_id as f32,
                    y: 1.0,
                },
                move_target: None,
            })
            .collect();
        before.unit_types = vec![turts_sim::UnitTypeView {
            type_id: 0,
            content_id: "fixture:walker".into(),
            movement_speed: Some(3.0),
            radius: 0.5,
        }];
        before.units = (1..=2)
            .map(|unit_id| turts_sim::UnitView {
                unit_id,
                content_id: "fixture:walker".into(),
                owner_slot: 0,
                pos: WorldPos {
                    x: 1.0 + unit_id as f32,
                    y: 1.0,
                },
            })
            .collect();
        let command = Command {
            slot: SlotId(0),
            seq: 1,
            kind: CommandKind::Order(Box::new(OrderCommand {
                order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
                behaviour: turts_mod_api::Behaviour::Move,
                units: vec![1, 2],
                target_kind: turts_mod_api::TargetKind::Point,
                policy: Some(turts_sim::OrderPolicyAudit {
                    id: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_mod_api::TargetKind::Point,
                    fire: None,
                    engage: None,
                    units: vec![],
                    queue_depth: 16,
                    unit_capabilities: vec![turts_sim::OrderUnitCapabilitiesAudit {
                        terrain_worker: false,
                        cargo_unloader: false,
                        unit: "fixture:walker".into(),
                        movement: true,
                        weapon: false,
                        gatherer: false,
                        producer: false,
                        research: false,
                        removable: false,
                        toggleable: false,
                    }],
                }),
                target: OrderTargetSim::Point(bevy_math::Vec2::new(8.0, 8.0)),
                queue: QueueMode::Replace,
                group: 1,
                allowed_units: vec![],
                queue_depth: 16,
            })),
        };
        let mut records = single_order_records(
            before.clone(),
            before.clone(),
            command.clone(),
            vec![1, 2],
            vec![],
            AuditPhase::Orders,
        );
        let authoritative_catalog = match &records[0] {
            EconomyLogRecord::Initial(state) => state.catalog.clone(),
            _ => unreachable!(),
        };
        let EconomyLogRecord::Initial(mut initial_state) = records[0].clone() else {
            unreachable!()
        };
        initial_state.catalog = authoritative_catalog;
        let order = match &command.kind {
            CommandKind::Order(order) => order,
            _ => unreachable!(),
        };
        let OrderTargetSim::Point(point) = &order.target else {
            unreachable!()
        };
        let point = clamped_audit_point(&initial_state, *point, 0.5);
        let request = turts_sim::orders::PendingMovementOrder {
            slot: command.slot,
            accepted_tick: initial_state.economy.tick,
            seq: command.seq,
            group: order.group,
            pool_id: 0,
            point: bevy_math::Vec2::new(point.x, point.y),
            unit_ids: vec![1, 2],
            order: Some(order_record(order)),
            member_orders: Default::default(),
            plain: false,
        };
        let mut after_first = initial_state.clone();
        after_first.pending_movement_orders.cancel_units(0, &[1, 2]);
        assert!(after_first.pending_movement_orders.queue(request));
        let mut first_orders = unit_orders_for(&after_first, 1);
        first_orders.queue.clear();
        store_audited_unit_orders(&mut after_first, 1, first_orders);
        let mut after_last = after_first.clone();
        let mut second_orders = unit_orders_for(&after_last, 2);
        second_orders.queue.clear();
        store_audited_unit_orders(&mut after_last, 2, second_orders);
        if let EconomyLogRecord::CommandBoundary(boundary) = &mut records[1] {
            boundary.before = initial_state.clone();
            boundary.after = after_last.clone();
        }
        if let EconomyLogRecord::CommandBoundary(boundary) = &mut records[1] {
            boundary.operation_end_id = Some(2);
        }
        if let EconomyLogRecord::Operation(operation) = &mut records[2] {
            operation.before = initial_state.clone();
            operation.after = after_first.clone();
        }
        records.push(EconomyLogRecord::Operation(turts_sim::OperationAudit {
            operation_id: 2,
            phase: AuditPhase::Orders,
            unit_id: Some(2),
            before: after_first.clone(),
            after: after_last.clone(),
            events: vec![],
        }));
        validate_records(&records).unwrap_or_else(|error| panic!("{error}"));

        let mut wrong_subject = records.clone();
        if let EconomyLogRecord::Operation(operation) = &mut wrong_subject[2] {
            operation.unit_id = Some(99);
        }
        assert!(
            validate_records(&wrong_subject)
                .unwrap_err()
                .contains("outside its envelope")
        );

        let mut incomplete = records.clone();
        if let EconomyLogRecord::CommandBoundary(command) = &mut incomplete[1] {
            command.operation_end_id = None;
        }
        let incomplete_error = validate_records(&incomplete).unwrap_err();
        assert!(
            incomplete_error.contains("accepted unit 2 has no per-unit order operation"),
            "incomplete order span must name the omitted accepted unit: {incomplete_error}"
        );

        let mut wrong_phase = incomplete;
        if let EconomyLogRecord::Operation(operation) = &mut wrong_phase[3] {
            operation.phase = AuditPhase::Other;
        }
        if let EconomyLogRecord::CommandBoundary(command) = &mut wrong_phase[1] {
            command.operation_end_id = Some(2);
        }
        assert!(
            validate_records(&wrong_phase)
                .unwrap_err()
                .contains("span ended unexpectedly")
        );

        let mut nested = records.clone();
        if let EconomyLogRecord::CommandBoundary(command) = &mut nested[1] {
            command.after = after_first.clone();
        }
        let EconomyLogRecord::CommandBoundary(mut nested_boundary) = records[1].clone() else {
            unreachable!()
        };
        nested_boundary.operation_id = 2;
        nested_boundary.operation_end_id = Some(2);
        nested_boundary.input.seq = 2;
        nested_boundary.result.seq = 2;
        nested_boundary.before = after_first.clone();
        nested_boundary.after = after_last.clone();
        nested.insert(2, EconomyLogRecord::CommandBoundary(nested_boundary));
        assert!(
            validate_records(&nested)
                .unwrap_err()
                .contains("overlapping order command span")
        );

        let legacy_with_span = initial();
        let command = Command {
            slot: SlotId(0),
            seq: 3,
            kind: CommandKind::MoveTo {
                unit_ids: vec![],
                target: bevy_math::Vec2::ZERO,
            },
        };
        let boundary = turts_sim::CommandAudit {
            origin: Default::default(),
            operation_id: 1,
            operation_end_id: Some(1),
            input: command.clone(),
            result: CommandResult {
                slot: command.slot,
                seq: command.seq,
                outcome: Err(turts_sim::RejectReason::EmptyCommand),
                units: Default::default(),
            },
            before: legacy_with_span.clone(),
            after: legacy_with_span.clone(),
        };
        let invalid_legacy_span = vec![
            EconomyLogRecord::Initial(legacy_with_span.clone()),
            EconomyLogRecord::CommandBoundary(boundary),
            EconomyLogRecord::Operation(turts_sim::OperationAudit {
                operation_id: 1,
                phase: AuditPhase::Command,
                unit_id: None,
                before: legacy_with_span.clone(),
                after: legacy_with_span,
                events: vec![],
            }),
        ];
        assert!(
            validate_records(&invalid_legacy_span)
                .unwrap_err()
                .contains("state mismatch")
        );
    }

    fn valid_point_move_records() -> Vec<EconomyLogRecord> {
        let mut before = one_moving_unit_state();
        before
            .raw_units
            .push(turts_sim::economy::views::RawUnitAudit {
                unit_id: 2,
                owner_slot: 0,
                unit_type: 0,
                pos: WorldPos { x: 8.0, y: 8.0 },
                move_target: None,
            });
        before.units.push(turts_sim::UnitView {
            unit_id: 2,
            content_id: "fixture:walker".into(),
            owner_slot: 0,
            pos: WorldPos { x: 8.0, y: 8.0 },
        });
        let order = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy_math::Vec2::new(8.0, 8.0)),
            group: 1,
        };
        let mut after = before.clone();
        after.unit_orders = vec![turts_sim::economy::views::RawUnitOrdersAudit {
            unit_id: 1,
            orders: turts_sim::UnitOrders {
                current: Some(order),
                ..Default::default()
            },
        }];
        after.raw_units[0].move_target = Some(WorldPos { x: 8.0, y: 8.0 });
        let command = one_order_command(
            "fixture:move",
            turts_mod_api::Behaviour::Move,
            turts_mod_api::TargetKind::Point,
            turts_sim::OrderTargetSim::Point(bevy_math::Vec2::new(8.0, 8.0)),
            order_policy(
                "fixture:move",
                turts_mod_api::Behaviour::Move,
                turts_mod_api::TargetKind::Point,
                vec![(
                    "fixture:walker",
                    true,
                    false,
                    false,
                    false,
                    false,
                    false,
                    false,
                )],
            ),
        );
        let records = single_order_records(
            before.clone(),
            after.clone(),
            command,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        before = match &records[0] {
            EconomyLogRecord::Initial(state) => state.clone(),
            _ => unreachable!(),
        };
        assert_eq!(before.raw_units[0].pos, after.raw_units[0].pos);
        records
    }

    fn actual_remove_order_records() -> Vec<EconomyLogRecord> {
        use std::collections::BTreeMap;
        use turts_mod_api::{
            BalanceAmount, ContentCatalog, ContentId, ContentsPolicy, Footprint, ItemStack, MapDef,
            MapSize, MovementDef, OrderDef, PackageId, Placement, RemovalDef, ResolvedInventory,
            ResolvedUnit, ResourceDef, ResourceKind, SlotEconomyInit, SourceDef, TargetKind,
            WorldPos,
        };
        use turts_sim::{Command, CommandKind, Order, OrderCommand, OrderTargetSim, QueueMode};

        let mut app = turts_sim::headless_app(20);
        let package = PackageId::parse("fixture").unwrap();
        let iron = ContentId::new(&package, "iron");
        let credits = ContentId::new(&package, "credits");
        let worker = ContentId::new(&package, "worker");
        let remove = ContentId::new(&package, "remove");
        let catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_tools: Default::default(),
            terrain_movement_classes: Default::default(),
            bots: Default::default(),
            combat: None,
            resources: BTreeMap::from([
                (
                    iron.clone(),
                    ResourceDef {
                        id: iron.local.clone(),
                        name: "Iron".into(),
                        unit_name: "ore".into(),
                        kind: ResourceKind::Item,
                    },
                ),
                (
                    credits.clone(),
                    ResourceDef {
                        id: credits.local.clone(),
                        name: "Credits".into(),
                        unit_name: "credits".into(),
                        kind: ResourceKind::Balance,
                    },
                ),
            ]),
            units: BTreeMap::from([(
                worker.clone(),
                ResolvedUnit {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    vision: None,
                    repairer: None,

                    consumes: Vec::new(),
                    income: None,
                    provides: Vec::new(),

                    acquire: None,
                    armour: None,
                    constructor: None,
                    placement: None,
                    build_area: None,
                    id: worker.clone(),
                    name: "Worker".into(),
                    footprint: Footprint::Circle { radius: 0.5 },
                    movement: Some(MovementDef::ground(3.0)),
                    inventory: Some(ResolvedInventory {
                        capacity: 10,
                        accepts: vec![iron.clone()],
                    }),
                    gatherer: None,
                    drop_off: None,
                    producer: None,
                    output_inventory: Some(ResolvedInventory {
                        capacity: 5,
                        accepts: vec![iron.clone()],
                    }),
                    extractor: None,
                    conveyor: None,
                    inserter: None,
                    machine: None,
                    research: None,
                    health: None,
                    weapon: None,
                    removal: Some(RemovalDef {
                        by_command: true,
                        contents: ContentsPolicy::Destroy,
                    }),
                    field: None,
                },
            )]),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::from([(
                remove.clone(),
                OrderDef {
                    id: remove.local.clone(),
                    name: "Remove".into(),
                    behaviour: turts_mod_api::Behaviour::Remove,
                    target: TargetKind::None,
                    fire: None,
                    engage: None,
                    icon: String::new(),
                    hotkey: String::new(),
                    cursor: None,
                    card: None,
                    units: vec![],
                    description: String::new(),
                },
            )]),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        let map = MapDef {
            terrain: None,
            visibility: None,
            environment: None,
            ground: None,
            id: "field".into(),
            size: MapSize { x: 20.0, y: 20.0 },
            placements: vec![Placement {
                unit: worker.to_string(),
                owner_slot: 0,
                pos: WorldPos { x: 2.0, y: 2.0 },
                contents: vec![ItemStack {
                    item: iron.to_string(),
                    amount: 4,
                }],
                facing: None,
                start_order: None,
            }],
            nodes: vec![],
            slot_economy: vec![SlotEconomyInit {
                slot: 0,
                balances: vec![BalanceAmount {
                    balance: credits.to_string(),
                    amount: 20,
                }],
            }],
            belts: vec![],
        };
        let staged = turts_sim::stage_package(
            app.world(),
            catalog,
            SourceDef {
                file: "maps/field.ron".into(),
                value: map,
            },
            20,
        )
        .unwrap();
        turts_sim::install_package(app.world_mut(), staged);
        let entity = app
            .world()
            .iter_entities()
            .find(|entity| {
                entity
                    .get::<turts_sim::UnitId>()
                    .is_some_and(|id| id.0 == 1)
            })
            .unwrap()
            .id();
        app.world_mut().entity_mut(entity).insert((
            turts_sim::world::MoveTarget(bevy::math::Vec2::new(8.0, 8.0)),
            turts_sim::UnitOrders {
                current: Some(Order {
                    order: ContentId::parse("fixture:move").unwrap(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: OrderTargetSim::Point(bevy::math::Vec2::new(8.0, 8.0)),
                    group: 1,
                }),
                queue: std::collections::VecDeque::from([Order {
                    order: ContentId::parse("fixture:hold").unwrap(),
                    behaviour: turts_mod_api::Behaviour::Hold,
                    target: OrderTargetSim::None,
                    group: 1,
                }]),
                ..Default::default()
            },
        ));
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let before = turts_sim::audit_state(app.world_mut());
        let definition = before
            .catalog
            .as_ref()
            .unwrap()
            .order_definitions
            .iter()
            .find(|definition| definition.id == remove)
            .unwrap();
        let command = Command {
            slot: turts_sim::SlotId(0),
            seq: 1,
            kind: CommandKind::Order(Box::new(OrderCommand {
                order: remove,
                behaviour: turts_mod_api::Behaviour::Remove,
                target_kind: TargetKind::None,
                policy: Some(turts_sim::OrderPolicyAudit {
                    id: definition.id.clone(),
                    behaviour: definition.behaviour,
                    target: definition.target,
                    fire: None,
                    engage: None,
                    units: definition.units.clone(),
                    queue_depth: definition.queue_depth,
                    unit_capabilities: definition.unit_capabilities.clone(),
                }),
                units: vec![1],
                target: OrderTargetSim::None,
                queue: QueueMode::Replace,
                group: 1,
                allowed_units: definition.units.clone(),
                queue_depth: definition.queue_depth,
            })),
        };
        let result = turts_sim::apply_command(app.world_mut(), &command);
        assert!(
            result.outcome.is_ok(),
            "Remove must be admitted: {result:?}"
        );
        assert_eq!(result.units.accepted, vec![1]);
        let (commands, operations) = {
            let mut trail = app.world_mut().resource_mut::<AuditTrail>();
            (trail.drain_commands(), trail.drain_operations())
        };
        assert_eq!(commands.len(), 1);
        assert_eq!(operations.len(), 1);
        vec![
            EconomyLogRecord::Initial(before),
            EconomyLogRecord::CommandBoundary(commands.into_iter().next().unwrap()),
            EconomyLogRecord::Operation(operations.into_iter().next().unwrap()),
        ]
    }

    fn actual_machine_cancel_order_records(output_blocked: bool) -> Vec<EconomyLogRecord> {
        use std::collections::BTreeMap;
        use turts_mod_api::{
            ContentCatalog, ContentId, Footprint, ItemStack, MapDef, MapSize, OrderDef, PackageId,
            Placement, ResolvedInventory, ResolvedItemStack, ResolvedMachine, ResolvedRecipe,
            ResolvedUnit, ResourceDef, ResourceKind, RunRefunds, SourceDef, TargetKind, WorldPos,
        };
        use turts_sim::{Command, CommandKind, OrderCommand, OrderTargetSim, QueueMode};

        let mut app = turts_sim::headless_app(20);
        let package = PackageId::parse("fixture").unwrap();
        let ore = ContentId::new(&package, "ore");
        let part = ContentId::new(&package, "part");
        let machine = ContentId::new(&package, "press");
        let recipe = ContentId::new(&package, "make_part");
        let cancel = ContentId::new(&package, "cancel");
        let ratio = turts_mod_api::RefundRatio {
            numerator: 1,
            denominator: 2,
        };
        let catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_tools: Default::default(),
            terrain_movement_classes: Default::default(),
            bots: Default::default(),
            combat: None,
            resources: BTreeMap::from([
                (
                    ore.clone(),
                    ResourceDef {
                        id: ore.local.clone(),
                        name: "Ore".into(),
                        unit_name: "ore".into(),
                        kind: ResourceKind::Item,
                    },
                ),
                (
                    part.clone(),
                    ResourceDef {
                        id: part.local.clone(),
                        name: "Part".into(),
                        unit_name: "part".into(),
                        kind: ResourceKind::Item,
                    },
                ),
            ]),
            units: BTreeMap::from([(
                machine.clone(),
                ResolvedUnit {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    vision: None,
                    repairer: None,

                    consumes: Vec::new(),
                    income: None,
                    provides: Vec::new(),

                    acquire: None,
                    armour: None,
                    constructor: None,
                    placement: None,
                    build_area: None,
                    id: machine.clone(),
                    name: "Press".into(),
                    footprint: Footprint::Circle { radius: 0.5 },
                    movement: None,
                    inventory: Some(ResolvedInventory {
                        capacity: 8,
                        accepts: vec![ore.clone()],
                    }),
                    gatherer: None,
                    drop_off: None,
                    producer: None,
                    output_inventory: Some(ResolvedInventory {
                        capacity: 1,
                        accepts: vec![part.clone()],
                    }),
                    extractor: None,
                    conveyor: None,
                    inserter: None,
                    machine: Some(ResolvedMachine {
                        recipe: recipe.clone(),
                    }),
                    research: None,
                    health: None,
                    weapon: None,
                    removal: None,
                    field: None,
                },
            )]),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::from([(
                recipe.clone(),
                ResolvedRecipe {
                    id: recipe.clone(),
                    name: "Make part".into(),
                    inputs: vec![ResolvedItemStack {
                        item: ore.clone(),
                        amount: 2,
                    }],
                    outputs: vec![ResolvedItemStack {
                        item: part,
                        amount: 1,
                    }],
                    duration_ms: 2_000,
                    cancel_refunds: RunRefunds {
                        running: ratio,
                        output_blocked: ratio,
                    },
                },
            )]),
            technologies: BTreeMap::new(),
            orders: BTreeMap::from([(
                cancel.clone(),
                OrderDef {
                    id: cancel.local.clone(),
                    name: "Cancel".into(),
                    behaviour: turts_mod_api::Behaviour::CancelProduction,
                    target: TargetKind::Job,
                    fire: None,
                    engage: None,
                    icon: String::new(),
                    hotkey: String::new(),
                    cursor: None,
                    card: None,
                    units: vec![],
                    description: String::new(),
                },
            )]),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        let map = MapDef {
            terrain: None,
            visibility: None,
            environment: None,
            ground: None,
            id: "field".into(),
            size: MapSize { x: 20.0, y: 20.0 },
            placements: vec![Placement {
                unit: machine.to_string(),
                owner_slot: 0,
                pos: WorldPos { x: 2.0, y: 2.0 },
                contents: vec![ItemStack {
                    item: ore.to_string(),
                    amount: 4,
                }],
                facing: None,
                start_order: None,
            }],
            nodes: vec![],
            slot_economy: vec![],
            belts: vec![],
        };
        let staged = turts_sim::stage_package(
            app.world(),
            catalog,
            SourceDef {
                file: "maps/field.ron".into(),
                value: map,
            },
            20,
        )
        .unwrap();
        turts_sim::install_package(app.world_mut(), staged);
        app.update();
        if output_blocked {
            for _ in 0..100 {
                app.update();
                let state = turts_sim::audit_state(app.world_mut());
                let current_stage = state
                    .raw_queues
                    .iter()
                    .find(|queue| queue.producer == 1)
                    .and_then(|queue| queue.jobs.first())
                    .map(|job| job.stage);
                if current_stage == Some(turts_sim::economy::production::JobStage::OutputBlocked) {
                    break;
                }
            }
        }
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let before = turts_sim::audit_state(app.world_mut());
        let job = before.raw_queues[0].jobs[0].clone();
        assert_eq!(
            job.stage,
            if output_blocked {
                turts_sim::economy::production::JobStage::OutputBlocked
            } else {
                turts_sim::economy::production::JobStage::Running
            }
        );
        let definition = before
            .catalog
            .as_ref()
            .unwrap()
            .order_definitions
            .iter()
            .find(|definition| definition.id == cancel)
            .unwrap();
        let command = Command {
            slot: turts_sim::SlotId(0),
            seq: 1,
            kind: CommandKind::Order(Box::new(OrderCommand {
                order: cancel,
                behaviour: turts_mod_api::Behaviour::CancelProduction,
                target_kind: TargetKind::Job,
                policy: Some(turts_sim::OrderPolicyAudit {
                    id: definition.id.clone(),
                    behaviour: definition.behaviour,
                    target: definition.target,
                    fire: None,
                    engage: None,
                    units: definition.units.clone(),
                    queue_depth: definition.queue_depth,
                    unit_capabilities: definition.unit_capabilities.clone(),
                }),
                units: vec![1],
                target: OrderTargetSim::Job(turts_sim::JobId(job.id)),
                queue: QueueMode::Replace,
                group: 1,
                allowed_units: definition.units.clone(),
                queue_depth: definition.queue_depth,
            })),
        };
        let result = turts_sim::apply_command(app.world_mut(), &command);
        assert!(
            result.outcome.is_ok(),
            "machine Cancel must be admitted: {result:?}"
        );
        assert_eq!(result.units.accepted, vec![1]);
        let (commands, operations) = {
            let mut trail = app.world_mut().resource_mut::<AuditTrail>();
            (trail.drain_commands(), trail.drain_operations())
        };
        assert_eq!(commands.len(), 1);
        assert_eq!(operations.len(), 1);
        let records = vec![
            EconomyLogRecord::Initial(before),
            EconomyLogRecord::CommandBoundary(commands.into_iter().next().unwrap()),
            EconomyLogRecord::Operation(operations.into_iter().next().unwrap()),
        ];
        let (EconomyLogRecord::Initial(before), EconomyLogRecord::Operation(operation)) =
            (&records[0], &records[2])
        else {
            unreachable!()
        };
        let refund_amount = operation.events.iter().find_map(|event| match &event.kind {
            turts_sim::EconomyEventKind::ProductionCancelled { refunded, .. } => {
                refunded.first().map(|line| line.amount)
            }
            _ => None,
        });
        assert_eq!(
            refund_amount,
            Some(1),
            "two input items at a half refund return one"
        );
        let before_ore = before
            .economy
            .inventories
            .iter()
            .find(|inventory| inventory.unit == 1)
            .and_then(|inventory| inventory.items.iter().find(|item| item.resource == ore))
            .map_or(0, |item| item.on_hand);
        let after_ore = operation
            .after
            .economy
            .inventories
            .iter()
            .find(|inventory| inventory.unit == 1)
            .and_then(|inventory| inventory.items.iter().find(|item| item.resource == ore))
            .map_or(0, |item| item.on_hand);
        assert_eq!(
            after_ore,
            before_ore + 1,
            "machine Cancel credits its real item refund"
        );
        records
    }

    fn actual_reserve_then_charge_order_records() -> Vec<EconomyLogRecord> {
        use std::collections::BTreeMap;
        use turts_mod_api::{
            BalanceAmount, ContentCatalog, ContentId, Footprint, MapDef, MapSize, OrderDef,
            PackageId, Placement, ResolvedCost, ResolvedProducer, ResolvedProduction, ResolvedUnit,
            ResourceDef, ResourceKind, SlotEconomyInit, SourceDef, TargetKind, WorldPos,
        };

        let mut app = turts_sim::headless_app(20);
        let package = PackageId::parse("fixture").unwrap();
        let alpha = ContentId::new(&package, "alpha");
        let zeta = ContentId::new(&package, "zeta");
        let producer = ContentId::new(&package, "producer");
        let recipe = ContentId::new(&package, "recipe");
        let produce = ContentId::new(&package, "produce");
        let cancel = ContentId::new(&package, "cancel");
        let refunds = turts_mod_api::CancelRefunds {
            queued: turts_mod_api::RefundRatio {
                numerator: 1,
                denominator: 1,
            },
            running: turts_mod_api::RefundRatio {
                numerator: 1,
                denominator: 1,
            },
            output_blocked: turts_mod_api::RefundRatio {
                numerator: 1,
                denominator: 1,
            },
            destroyed: turts_mod_api::RefundRatio::ZERO,
        };
        let catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_tools: Default::default(),
            terrain_movement_classes: Default::default(),
            bots: Default::default(),
            combat: None,
            resources: BTreeMap::from([
                (
                    alpha.clone(),
                    ResourceDef {
                        id: alpha.local.clone(),
                        name: "Alpha".into(),
                        unit_name: "alpha".into(),
                        kind: ResourceKind::Balance,
                    },
                ),
                (
                    zeta.clone(),
                    ResourceDef {
                        id: zeta.local.clone(),
                        name: "Zeta".into(),
                        unit_name: "zeta".into(),
                        kind: ResourceKind::Balance,
                    },
                ),
            ]),
            units: BTreeMap::from([(
                producer.clone(),
                ResolvedUnit {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    vision: None,
                    repairer: None,

                    consumes: Vec::new(),
                    income: None,
                    provides: Vec::new(),

                    acquire: None,
                    armour: None,
                    constructor: None,
                    placement: None,
                    build_area: None,
                    id: producer.clone(),
                    name: "Producer".into(),
                    footprint: Footprint::Circle { radius: 0.5 },
                    movement: None,
                    inventory: None,
                    gatherer: None,
                    drop_off: None,
                    producer: Some(ResolvedProducer {
                        when_short: Vec::new(),

                        recipes: vec![recipe.clone()],
                        queue_capacity: 2,
                        spawn_offsets: vec![],
                    }),
                    output_inventory: None,
                    extractor: None,
                    conveyor: None,
                    inserter: None,
                    machine: None,
                    research: None,
                    health: None,
                    weapon: None,
                    removal: None,
                    field: None,
                },
            )]),
            nodes: BTreeMap::new(),
            production: BTreeMap::from([(
                recipe.clone(),
                ResolvedProduction {
                    requires: Vec::new(),
                    id: recipe.clone(),
                    name: "Recipe".into(),
                    output_unit: producer.clone(),
                    duration_ms: 5_000,
                    costs: vec![
                        ResolvedCost {
                            resource: zeta.clone(),
                            amount: 7,
                            source: turts_mod_api::CostSource::SlotBalance,
                        },
                        ResolvedCost {
                            resource: alpha.clone(),
                            amount: 3,
                            source: turts_mod_api::CostSource::SlotBalance,
                        },
                    ],
                    payment: turts_mod_api::PaymentPolicy::ReserveThenCharge,
                    cancel_refunds: refunds,
                },
            )]),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::from([
                (
                    produce.clone(),
                    OrderDef {
                        id: produce.local.clone(),
                        name: "Produce".into(),
                        behaviour: turts_mod_api::Behaviour::Produce,
                        target: TargetKind::Content,
                        fire: None,
                        engage: None,
                        icon: String::new(),
                        hotkey: String::new(),
                        cursor: None,
                        card: None,
                        units: vec![],
                        description: String::new(),
                    },
                ),
                (
                    cancel.clone(),
                    OrderDef {
                        id: cancel.local.clone(),
                        name: "Cancel".into(),
                        behaviour: turts_mod_api::Behaviour::CancelProduction,
                        target: TargetKind::Job,
                        fire: None,
                        engage: None,
                        icon: String::new(),
                        hotkey: String::new(),
                        cursor: None,
                        card: None,
                        units: vec![],
                        description: String::new(),
                    },
                ),
            ]),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        let map = MapDef {
            terrain: None,
            visibility: None,
            environment: None,
            ground: None,
            id: "field".into(),
            size: MapSize { x: 20.0, y: 20.0 },
            placements: vec![Placement {
                unit: producer.to_string(),
                owner_slot: 0,
                pos: WorldPos { x: 2.0, y: 2.0 },
                contents: vec![],
                facing: None,
                start_order: None,
            }],
            nodes: vec![],
            slot_economy: vec![SlotEconomyInit {
                slot: 0,
                balances: vec![
                    BalanceAmount {
                        balance: alpha.to_string(),
                        amount: 100,
                    },
                    BalanceAmount {
                        balance: zeta.to_string(),
                        amount: 100,
                    },
                ],
            }],
            belts: vec![],
        };
        let staged = turts_sim::stage_package(
            app.world(),
            catalog,
            SourceDef {
                file: "maps/field.ron".into(),
                value: map,
            },
            20,
        )
        .unwrap();
        turts_sim::install_package(app.world_mut(), staged);
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let initial = turts_sim::audit_state(app.world_mut());
        let mut records = vec![EconomyLogRecord::Initial(initial.clone())];
        let produce_command = recorded_order_command(
            &initial,
            "fixture:produce",
            turts_mod_api::Behaviour::Produce,
            TargetKind::Content,
            turts_sim::OrderTargetSim::Content(recipe),
            1,
            1,
        );
        let produced = capture_order_records(&mut app, &mut records, produce_command);
        let job = produced.outcome.unwrap().job_id.unwrap();
        let after_produce = turts_sim::audit_state(app.world_mut());
        let raw_job = after_produce
            .raw_queues
            .iter()
            .find(|queue| queue.producer == 1)
            .unwrap()
            .jobs
            .first()
            .unwrap();
        assert_eq!(
            raw_job
                .reservation
                .as_ref()
                .unwrap()
                .lines
                .iter()
                .map(|line| line.resource.to_string())
                .collect::<Vec<_>>(),
            vec!["fixture:alpha", "fixture:zeta"]
        );
        assert_eq!(
            after_produce
                .ledger_claims
                .iter()
                .find_map(|claim| match claim {
                    turts_sim::ReservationClaimView::Active {
                        map_job_id, lines, ..
                    } if *map_job_id == job.0 => Some(
                        lines
                            .iter()
                            .map(|line| line.resource.to_string())
                            .collect::<Vec<_>>()
                    ),
                    _ => None,
                })
                .unwrap(),
            vec!["fixture:alpha", "fixture:zeta"]
        );
        let cancel_command = recorded_order_command(
            &after_produce,
            "fixture:cancel",
            turts_mod_api::Behaviour::CancelProduction,
            TargetKind::Job,
            turts_sim::OrderTargetSim::Job(job),
            1,
            2,
        );
        let cancelled = capture_order_records(&mut app, &mut records, cancel_command);
        assert_eq!(cancelled.units.accepted, vec![1]);
        records
    }

    fn extractor_app() -> bevy_app::App {
        use std::collections::BTreeMap;
        use turts_mod_api::{
            ContentCatalog, ContentId, ExtractorDef, Footprint, MapDef, MapSize, NodePlacement,
            OrderDef, PackageId, Placement, ResolvedInventory, ResolvedNode, ResolvedUnit,
            ResourceDef, ResourceKind, SourceDef, TargetKind, WorldPos,
        };

        let package = PackageId::parse("fixture").unwrap();
        let ore = ContentId::new(&package, "ore");
        let deposit = ContentId::new(&package, "deposit");
        let drill = ContentId::new(&package, "drill");
        let enable = ContentId::new(&package, "enable");
        let disable = ContentId::new(&package, "disable");
        let catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_tools: Default::default(),
            terrain_movement_classes: Default::default(),
            bots: Default::default(),
            combat: None,
            resources: BTreeMap::from([(
                ore.clone(),
                ResourceDef {
                    id: ore.local.clone(),
                    name: "Ore".into(),
                    unit_name: "ore".into(),
                    kind: ResourceKind::Item,
                },
            )]),
            units: BTreeMap::from([(
                drill.clone(),
                ResolvedUnit {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    vision: None,
                    repairer: None,

                    consumes: Vec::new(),
                    income: None,
                    provides: Vec::new(),

                    acquire: None,
                    armour: None,
                    constructor: None,
                    placement: None,
                    build_area: None,
                    id: drill.clone(),
                    name: "Drill".into(),
                    footprint: Footprint::Circle { radius: 0.5 },
                    movement: None,
                    inventory: Some(ResolvedInventory {
                        capacity: 10,
                        accepts: vec![ore.clone()],
                    }),
                    gatherer: None,
                    drop_off: None,
                    producer: None,
                    output_inventory: None,
                    extractor: Some(ExtractorDef {
                        per_second: 1,
                        interaction_range: 5.0,
                    }),
                    conveyor: None,
                    inserter: None,
                    machine: None,
                    research: None,
                    health: None,
                    weapon: None,
                    removal: None,
                    field: None,
                },
            )]),
            nodes: BTreeMap::from([(
                deposit.clone(),
                ResolvedNode {
                    id: deposit.clone(),
                    name: "Deposit".into(),
                    item: ore.clone(),
                    radius: 1.0,
                },
            )]),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::from([
                (
                    enable.clone(),
                    OrderDef {
                        id: enable.local.clone(),
                        name: "Enable".into(),
                        behaviour: turts_mod_api::Behaviour::SetEnabled(true),
                        target: TargetKind::None,
                        fire: None,
                        engage: None,
                        icon: String::new(),
                        hotkey: String::new(),
                        cursor: None,
                        card: None,
                        units: vec![],
                        description: String::new(),
                    },
                ),
                (
                    disable.clone(),
                    OrderDef {
                        id: disable.local.clone(),
                        name: "Disable".into(),
                        behaviour: turts_mod_api::Behaviour::SetEnabled(false),
                        target: TargetKind::None,
                        fire: None,
                        engage: None,
                        icon: String::new(),
                        hotkey: String::new(),
                        cursor: None,
                        card: None,
                        units: vec![],
                        description: String::new(),
                    },
                ),
            ]),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        let map = MapDef {
            terrain: None,
            visibility: None,
            environment: None,
            ground: None,
            id: "field".into(),
            size: MapSize { x: 20.0, y: 20.0 },
            placements: vec![Placement {
                unit: drill.to_string(),
                owner_slot: 0,
                pos: WorldPos { x: 2.0, y: 2.0 },
                contents: vec![],
                facing: None,
                start_order: None,
            }],
            nodes: vec![NodePlacement {
                node: deposit.to_string(),
                pos: WorldPos { x: 4.0, y: 2.0 },
                remaining: 10,
            }],
            slot_economy: vec![],
            belts: vec![],
        };
        let mut app = turts_sim::headless_app(20);
        let staged = turts_sim::stage_package(
            app.world(),
            catalog,
            SourceDef {
                file: "maps/field.ron".into(),
                value: map,
            },
            20,
        )
        .unwrap();
        turts_sim::install_package(app.world_mut(), staged);
        app
    }

    fn research_app(
        balance: u64,
        payment: turts_mod_api::PaymentPolicy,
        enabled: bool,
        prerequisites: Vec<turts_mod_api::ContentId>,
    ) -> bevy_app::App {
        use std::collections::BTreeMap;
        use turts_mod_api::{
            BalanceAmount, ContentCatalog, ContentId, ContentRef, Footprint, MapDef, MapSize,
            OrderDef, PackageId, Placement, RefundRatio, ResolvedCost, ResolvedResearchStation,
            ResolvedTechnology, ResolvedUnit, ResourceDef, ResourceKind, SlotEconomyInit,
            SourceDef, TargetKind, WorldPos,
        };

        let package = PackageId::parse("fixture").unwrap();
        let credits = ContentId::new(&package, "credits");
        let lab = ContentId::new(&package, "lab");
        let technology = ContentId::new(&package, "theory");
        let produce = ContentId::new(&package, "order_research");
        let cancel = ContentId::new(&package, "order_cancel");
        let enable = ContentId::new(&package, "order_enable");
        let disable = ContentId::new(&package, "order_disable");
        let enabled_technologies = enabled.then_some(technology.clone()).into_iter().collect();
        let ratio = RefundRatio {
            numerator: 1,
            denominator: 2,
        };
        let catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_tools: Default::default(),
            terrain_movement_classes: Default::default(),
            bots: Default::default(),
            combat: None,
            resources: BTreeMap::from([(
                credits.clone(),
                ResourceDef {
                    id: credits.local.clone(),
                    name: "Credits".into(),
                    unit_name: "credits".into(),
                    kind: ResourceKind::Balance,
                },
            )]),
            units: BTreeMap::from([(
                lab.clone(),
                ResolvedUnit {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    vision: None,
                    repairer: None,

                    consumes: Vec::new(),
                    income: None,
                    provides: Vec::new(),

                    acquire: None,
                    armour: None,
                    constructor: None,
                    placement: None,
                    build_area: None,
                    id: lab.clone(),
                    name: "Lab".into(),
                    footprint: Footprint::Circle { radius: 0.5 },
                    movement: None,
                    inventory: None,
                    gatherer: None,
                    drop_off: None,
                    producer: None,
                    output_inventory: None,
                    extractor: None,
                    conveyor: None,
                    inserter: None,
                    machine: None,
                    research: Some(ResolvedResearchStation {
                        technologies: enabled_technologies,
                        queue_capacity: 2,
                    }),
                    health: None,
                    weapon: None,
                    removal: None,
                    field: None,
                },
            )]),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::from([(
                technology.clone(),
                ResolvedTechnology {
                    id: technology.clone(),
                    name: "Theory".into(),
                    prerequisites,
                    duration_ms: 2_000,
                    costs: vec![ResolvedCost {
                        resource: credits.clone(),
                        amount: 5,
                        source: turts_mod_api::CostSource::SlotBalance,
                    }],
                    payment,
                    cancel_refunds: turts_mod_api::CancelRefunds {
                        queued: ratio,
                        running: ratio,
                        output_blocked: ratio,
                        destroyed: turts_mod_api::RefundRatio::ZERO,
                    },
                    effects: vec![],
                },
            )]),
            orders: BTreeMap::from([
                (
                    produce.clone(),
                    OrderDef {
                        id: produce.local.clone(),
                        name: "Research".into(),
                        behaviour: turts_mod_api::Behaviour::Produce,
                        target: TargetKind::Content,
                        fire: None,
                        engage: None,
                        icon: String::new(),
                        hotkey: String::new(),
                        cursor: None,
                        card: None,
                        units: Vec::<ContentRef>::new(),
                        description: String::new(),
                    },
                ),
                (
                    cancel.clone(),
                    OrderDef {
                        id: cancel.local.clone(),
                        name: "Cancel research".into(),
                        behaviour: turts_mod_api::Behaviour::CancelProduction,
                        target: TargetKind::Job,
                        fire: None,
                        engage: None,
                        icon: String::new(),
                        hotkey: String::new(),
                        cursor: None,
                        card: None,
                        units: Vec::<ContentRef>::new(),
                        description: String::new(),
                    },
                ),
                (
                    enable.clone(),
                    OrderDef {
                        id: enable.local.clone(),
                        name: "Enable station".into(),
                        behaviour: turts_mod_api::Behaviour::SetEnabled(true),
                        target: TargetKind::None,
                        fire: None,
                        engage: None,
                        icon: String::new(),
                        hotkey: String::new(),
                        cursor: None,
                        card: None,
                        units: vec![],
                        description: String::new(),
                    },
                ),
                (
                    disable.clone(),
                    OrderDef {
                        id: disable.local.clone(),
                        name: "Disable station".into(),
                        behaviour: turts_mod_api::Behaviour::SetEnabled(false),
                        target: TargetKind::None,
                        fire: None,
                        engage: None,
                        icon: String::new(),
                        hotkey: String::new(),
                        cursor: None,
                        card: None,
                        units: vec![],
                        description: String::new(),
                    },
                ),
            ]),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        let map = MapDef {
            terrain: None,
            visibility: None,
            environment: None,
            ground: None,
            id: "field".into(),
            size: MapSize { x: 20.0, y: 20.0 },
            placements: vec![
                Placement {
                    unit: lab.to_string(),
                    owner_slot: 0,
                    pos: WorldPos { x: 2.0, y: 2.0 },
                    contents: vec![],
                    facing: None,
                    start_order: None,
                },
                Placement {
                    unit: lab.to_string(),
                    owner_slot: 0,
                    pos: WorldPos { x: 5.0, y: 2.0 },
                    contents: vec![],
                    facing: None,
                    start_order: None,
                },
            ],
            nodes: vec![],
            slot_economy: vec![SlotEconomyInit {
                slot: 0,
                balances: vec![BalanceAmount {
                    balance: credits.to_string(),
                    amount: balance,
                }],
            }],
            belts: vec![],
        };
        let mut app = turts_sim::headless_app(20);
        let staged = turts_sim::stage_package(
            app.world(),
            catalog,
            SourceDef {
                file: "maps/field.ron".into(),
                value: map,
            },
            20,
        )
        .unwrap();
        turts_sim::install_package(app.world_mut(), staged);
        app
    }

    fn recorded_order_command(
        state: &AuditState,
        order_id: &str,
        behaviour: turts_mod_api::Behaviour,
        target_kind: turts_mod_api::TargetKind,
        target: turts_sim::OrderTargetSim,
        unit: u32,
        seq: u32,
    ) -> turts_sim::Command {
        let order_id = turts_mod_api::ContentId::parse(order_id).unwrap();
        let definition = state
            .catalog
            .as_ref()
            .unwrap()
            .order_definitions
            .iter()
            .find(|definition| definition.id == order_id)
            .unwrap();
        turts_sim::Command {
            slot: turts_sim::SlotId(0),
            seq,
            kind: turts_sim::CommandKind::Order(Box::new(turts_sim::OrderCommand {
                order: order_id,
                behaviour,
                target_kind,
                policy: Some(turts_sim::OrderPolicyAudit {
                    id: definition.id.clone(),
                    behaviour: definition.behaviour,
                    target: definition.target,
                    fire: None,
                    engage: None,
                    units: definition.units.clone(),
                    queue_depth: definition.queue_depth,
                    unit_capabilities: definition.unit_capabilities.clone(),
                }),
                units: vec![unit],
                target,
                queue: turts_sim::QueueMode::Replace,
                group: 1,
                allowed_units: definition.units.clone(),
                queue_depth: definition.queue_depth,
            })),
        }
    }

    fn capture_order_records(
        app: &mut bevy_app::App,
        records: &mut Vec<EconomyLogRecord>,
        command: turts_sim::Command,
    ) -> turts_sim::CommandResult {
        let result = turts_sim::apply_command(app.world_mut(), &command);
        let (commands, operations) = {
            let mut trail = app.world_mut().resource_mut::<AuditTrail>();
            (trail.drain_commands(), trail.drain_operations())
        };
        records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
        records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
        result
    }

    #[test]
    fn validator_rejects_a_move_order_that_teleports_its_actor() {
        let mut records = valid_point_move_records();
        assert!(
            validate_records(&records).is_ok(),
            "unmodified Move log must be a valid baseline"
        );
        if let EconomyLogRecord::Operation(operation) = &mut records[2] {
            operation.after.raw_units[0].pos = WorldPos { x: 7.0, y: 7.0 };
            operation.after.units[0].pos = WorldPos { x: 7.0, y: 7.0 };
        }
        if let EconomyLogRecord::CommandBoundary(command) = &mut records[1] {
            command.after.raw_units[0].pos = WorldPos { x: 7.0, y: 7.0 };
            command.after.units[0].pos = WorldPos { x: 7.0, y: 7.0 };
        }
        assert!(
            validate_records(&records)
                .unwrap_err()
                .contains("moved its actor before Movement"),
            "Orders phase must reject actor teleportation"
        );
    }

    #[test]
    fn validator_models_singleton_group_zero_point_replace_cleanup_exactly() {
        let mut before = one_moving_unit_state();
        before.raw_units[0].move_target = Some(WorldPos { x: 4.0, y: 2.0 });
        assert_eq!(
            unit_orders_for(&before, 1),
            turts_sim::UnitOrders::default()
        );

        let target = bevy::math::Vec2::new(8.0, 8.0);
        let mut after = before.clone();
        after.raw_units[0].move_target = Some(clamped_audit_point(
            &before,
            target,
            audit_unit_radius(&before, 1),
        ));
        let mut command = one_order_command(
            "fixture:move",
            turts_mod_api::Behaviour::Move,
            turts_mod_api::TargetKind::Point,
            turts_sim::OrderTargetSim::Point(target),
            order_policy(
                "fixture:move",
                turts_mod_api::Behaviour::Move,
                turts_mod_api::TargetKind::Point,
                vec![(
                    "fixture:walker",
                    true,
                    false,
                    false,
                    false,
                    false,
                    false,
                    false,
                )],
            ),
        );
        if let turts_sim::CommandKind::Order(order) = &mut command.kind {
            order.group = 0;
        }
        let valid = single_order_records(
            before,
            after,
            command,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        assert!(
            validate_records(&valid).is_ok(),
            "MoveTarget-only prior state with default UnitOrders accepts the exact singleton cleanup"
        );

        let mut forged_current = valid.clone();
        for record in &mut forged_current {
            match record {
                EconomyLogRecord::CommandBoundary(boundary) => {
                    boundary.after.unit_orders =
                        vec![turts_sim::economy::views::RawUnitOrdersAudit {
                            unit_id: 1,
                            orders: turts_sim::UnitOrders {
                                current: Some(turts_sim::Order {
                                    order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
                                    behaviour: turts_mod_api::Behaviour::Move,
                                    target: turts_sim::OrderTargetSim::Point(target),
                                    group: 0,
                                }),
                                ..Default::default()
                            },
                        }];
                }
                EconomyLogRecord::Operation(operation) => {
                    operation.after.unit_orders =
                        vec![turts_sim::economy::views::RawUnitOrdersAudit {
                            unit_id: 1,
                            orders: turts_sim::UnitOrders {
                                current: Some(turts_sim::Order {
                                    order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
                                    behaviour: turts_mod_api::Behaviour::Move,
                                    target: turts_sim::OrderTargetSim::Point(target),
                                    group: 0,
                                }),
                                ..Default::default()
                            },
                        }];
                }
                _ => {}
            }
        }
        assert!(
            validate_records(&forged_current)
                .unwrap_err()
                .contains("unexpected UnitOrders"),
            "a current authored-order record cannot be forged into the plain cleanup branch"
        );

        let mut forged_foreign_failure = valid;
        for record in &mut forged_foreign_failure {
            let after = match record {
                EconomyLogRecord::CommandBoundary(boundary) => Some(&mut boundary.after),
                EconomyLogRecord::Operation(operation) => Some(&mut operation.after),
                _ => None,
            };
            if let Some(after) = after {
                store_audited_unit_orders(
                    after,
                    1,
                    turts_sim::UnitOrders {
                        last_failure: Some(turts_sim::OrderFailure {
                            order: turts_mod_api::ContentId::parse("foreign:order").unwrap(),
                            reason: turts_sim::RejectReason::TargetGone,
                            tick: after.economy.tick,
                        }),
                        ..Default::default()
                    },
                );
            }
        }
        assert!(
            validate_records(&forged_foreign_failure)
                .unwrap_err()
                .contains("unexpected UnitOrders"),
            "a foreign failure identity cannot survive singleton Replace cleanup"
        );
    }

    #[test]
    fn validator_rejects_a_forged_automatic_orders_completion() {
        let order_id = turts_mod_api::ContentId::parse("fixture:move").unwrap();
        let mut before = one_moving_unit_state();
        before.catalog = Some(std::sync::Arc::new(
            turts_sim::economy::views::CatalogAudit {
                terrain_materials: Vec::new(),
                terrain_tools: Vec::new(),
                terrain_movement_classes: Vec::new(),
                combat: None,
                resource_kinds: vec![],
                nodes: vec![],
                units: vec![],
                recipes: vec![],
                order_definitions: vec![turts_sim::economy::views::CatalogOrderAudit {
                    id: order_id.clone(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_mod_api::TargetKind::Point,
                    fire: None,
                    engage: None,
                    units: vec![],
                    queue_depth: 16,
                    unit_capabilities: vec![turts_sim::OrderUnitCapabilitiesAudit {
                        terrain_worker: false,
                        cargo_unloader: false,
                        unit: "fixture:walker".into(),
                        movement: true,
                        weapon: false,
                        gatherer: false,
                        producer: false,
                        research: false,
                        removable: false,
                        toggleable: false,
                    }],
                }],
                technologies: vec![],
                item_recipes: vec![],
                utilities: vec![],
            },
        ));
        before.unit_orders = vec![turts_sim::economy::views::RawUnitOrdersAudit {
            unit_id: 1,
            orders: turts_sim::UnitOrders {
                current: Some(turts_sim::Order {
                    order: order_id,
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_sim::OrderTargetSim::Point(bevy_math::Vec2::new(8.0, 8.0)),
                    group: 1,
                }),
                ..Default::default()
            },
        }];
        let mut after = before.clone();
        after.unit_orders.clear();
        let mut records = vec![
            EconomyLogRecord::Initial(before.clone()),
            EconomyLogRecord::Operation(turts_sim::OperationAudit {
                operation_id: 1,
                phase: turts_sim::economy::transaction::AuditPhase::Orders,
                unit_id: Some(1),
                before,
                after,
                events: vec![],
            }),
        ];
        assert!(
            validate_records(&records).is_ok(),
            "a Move completing after Movement is a valid automatic Orders transition"
        );
        let mut wrong_actor = records.clone();
        if let EconomyLogRecord::Operation(operation) = &mut wrong_actor[1] {
            operation.unit_id = Some(99);
        }
        assert!(
            validate_records(&wrong_actor)
                .unwrap_err()
                .contains("automatic Orders operation names absent unit 99"),
            "an automatic order operation must identify the unit it changes"
        );
        if let EconomyLogRecord::Operation(operation) = &mut records[1] {
            let forged_position = WorldPos { x: 7.0, y: 7.0 };
            operation.after.raw_units[0].pos = forged_position;
            operation.after.units[0].pos = forged_position;
        }
        assert!(
            validate_records(&records)
                .unwrap_err()
                .contains("automatic Orders operation for unit 1 differs from its independently modeled transition"),
            "automatic Orders records cannot teleport an actor"
        );
    }

    #[test]
    fn validator_replays_automatic_queued_gather_activation() {
        use turts_sim::economy::views::{
            CatalogAudit, CatalogGathererAudit, CatalogNodeAudit, CatalogUnitAudit, InventoryView,
            ItemView, NodeView, OrderView, RawOrderAudit,
        };

        let order_id = turts_mod_api::ContentId::parse("fixture:gather").unwrap();
        let node_id = turts_sim::NodeId(7);
        let node_content = turts_mod_api::ContentId::parse("fixture:node").unwrap();
        let item = turts_mod_api::ContentId::parse("fixture:item").unwrap();
        let mut before = one_moving_unit_state();
        before.catalog = Some(std::sync::Arc::new(CatalogAudit {
            terrain_materials: Vec::new(),
            terrain_tools: Vec::new(),
            terrain_movement_classes: Vec::new(),
            combat: None,
            resource_kinds: vec![],
            nodes: vec![CatalogNodeAudit {
                id: node_content.clone(),
                item: item.clone(),
                radius: 2.0,
            }],
            units: vec![CatalogUnitAudit {
                directed: false,
                extractor_reach: None,
                terrain_tools: Vec::new(),
                terrain_cargo: None,
                terrain_class: None,
                terrain_foundation: None,
                health_max: None,
                repairer: None,

                provides: Vec::new(),
                consumes: Vec::new(),
                income: None,
                upkeep: Vec::new(),
                producer_when_short: Vec::new(),
                weapon_when_short: Vec::new(),
                powered_by: None,
                weapon_convert: None,
                max_health: None,
                acquire: None,
                armour: None,
                weapon_bonus: Vec::new(),
                weapon_cooldown_ms: None,
                weapon_damage_type: None,
                constructor: None,
                placement: None,
                build_area: None,
                id: turts_mod_api::ContentId::parse("fixture:walker").unwrap(),
                radius: 0.5,
                movement_speed: Some(3.0),
                weapon_range: None,
                weapon_range_mode: turts_mod_api::WeaponRangeMode::Centre,
                weapon_targets: None,
                removal: None,
                machine_recipe: None,
                inventory: None,
                gatherer: Some(CatalogGathererAudit {
                    items: vec![item.clone()],
                    gather_per_second: 1,
                    gather_per_second_milli: None,
                    pass_own_gatherers: false,
                    unload_per_second: 1,
                    interaction_range: 1.0,
                }),
                drop_off: vec![],
                producer: None,
                research: None,
                air: false,
                weapon_layers: turts_mod_api::TargetLayers::Ground,
            }],
            recipes: vec![],
            order_definitions: vec![turts_sim::economy::views::CatalogOrderAudit {
                id: order_id.clone(),
                behaviour: turts_mod_api::Behaviour::Gather,
                target: turts_mod_api::TargetKind::Node,
                fire: None,
                engage: None,
                units: vec![],
                queue_depth: 16,
                unit_capabilities: vec![turts_sim::OrderUnitCapabilitiesAudit {
                    terrain_worker: false,
                    cargo_unloader: false,
                    unit: "fixture:walker".into(),
                    movement: true,
                    weapon: false,
                    gatherer: true,
                    producer: false,
                    research: false,
                    removable: false,
                    toggleable: false,
                }],
            }],
            technologies: vec![],
            item_recipes: vec![],
            utilities: vec![],
        }));
        before.nodes = vec![NodeView {
            id: node_id,
            content_id: node_content,
            pos: WorldPos { x: 5.0, y: 5.0 },
            remaining: 10,
        }];
        before.economy.inventories = vec![InventoryView {
            unit: 1,
            owner_slot: 0,
            capacity: 100,
            items: vec![ItemView {
                resource: item,
                on_hand: 0,
                reserved: 0,
            }],
        }];
        before.raw_orders = vec![RawOrderAudit {
            unit: 1,
            node: None,
            deposit: None,
            receiver: None,
            stage: turts_sim::economy::gather::GatherStage::Idle,
            rate_carry: 0,
        }];
        before.economy.orders = vec![OrderView {
            unit: 1,
            owner_slot: 0,
            node: None,
            receiver: None,
            stage: turts_sim::economy::gather::GatherStage::Idle,
        }];
        before.unit_orders = vec![turts_sim::economy::views::RawUnitOrdersAudit {
            unit_id: 1,
            orders: turts_sim::UnitOrders {
                queue: std::collections::VecDeque::from([turts_sim::Order {
                    order: order_id.clone(),
                    behaviour: turts_mod_api::Behaviour::Gather,
                    target: turts_sim::OrderTargetSim::Node(node_id),
                    group: 1,
                }]),
                ..Default::default()
            },
        }];
        let mut after = before.clone();
        after.unit_orders[0].orders = turts_sim::UnitOrders {
            current: Some(turts_sim::Order {
                order: order_id,
                behaviour: turts_mod_api::Behaviour::Gather,
                target: turts_sim::OrderTargetSim::Node(node_id),
                group: 1,
            }),
            ..Default::default()
        };
        after.raw_orders[0].node = Some(node_id);
        after.raw_orders[0].deposit = Some(node_id);
        after.raw_orders[0].stage = turts_sim::economy::gather::GatherStage::MovingToNode;
        after.economy.orders[0].node = Some(node_id);
        after.economy.orders[0].stage = turts_sim::economy::gather::GatherStage::MovingToNode;
        let records = vec![
            EconomyLogRecord::Initial(before.clone()),
            EconomyLogRecord::Operation(turts_sim::OperationAudit {
                operation_id: 1,
                phase: turts_sim::economy::transaction::AuditPhase::Orders,
                unit_id: Some(1),
                before,
                after,
                events: vec![],
            }),
        ];
        assert!(
            validate_records(&records).is_ok(),
            "starting an accepted queued Gather must set both UnitOrders and M2 gather state"
        );
        let mut missing_gather_assignment = records.clone();
        if let EconomyLogRecord::Operation(operation) = &mut missing_gather_assignment[1] {
            operation.after.economy.orders[0].node = None;
            operation.after.economy.orders[0].stage = turts_sim::economy::gather::GatherStage::Idle;
        }
        assert!(
            validate_records(&missing_gather_assignment)
                .unwrap_err()
                .contains("independently modeled transition"),
            "automatic Gather activation must retain the matching M2 economy assignment"
        );
    }

    #[test]
    fn validator_accepts_real_follow_refresh_and_target_gone_queue_continuation() {
        let move_order = turts_mod_api::ContentId::parse("fixture:move").unwrap();
        let follow_records = automatic_move_log(
            turts_sim::UnitOrders {
                current: Some(turts_sim::Order {
                    order: move_order.clone(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_sim::OrderTargetSim::Unit(2),
                    group: 1,
                }),
                ..Default::default()
            },
            &[(2, bevy::math::Vec2::new(5.0, 2.0))],
            None,
        );
        assert_eq!(
            follow_records
                .iter()
                .filter(|record| matches!(record, EconomyLogRecord::Operation(_)))
                .count(),
            1,
            "the real run_orders system captures a follow-target refresh"
        );
        let follow_validation = validate_records(&follow_records);
        assert!(
            follow_validation.is_ok(),
            "the actual follow-target operation and movement tick validate: {follow_validation:?}"
        );

        let queued_records = automatic_move_log(
            turts_sim::UnitOrders {
                current: Some(turts_sim::Order {
                    order: move_order.clone(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_sim::OrderTargetSim::Unit(99),
                    group: 1,
                }),
                queue: std::collections::VecDeque::from([turts_sim::Order {
                    order: move_order,
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(8.0, 2.0)),
                    group: 1,
                }]),
                ..Default::default()
            },
            &[],
            None,
        );
        assert_eq!(
            queued_records
                .iter()
                .filter(|record| matches!(record, EconomyLogRecord::Operation(_)))
                .count(),
            3,
            "the real run_orders system captures target-gone failure, queued spread admission and dispatch"
        );
        let queued_validation = validate_records(&queued_records);
        assert!(
            queued_validation.is_ok(),
            "the actual TargetGone failure, queue continuation and movement tick validate: {queued_validation:?}"
        );
    }

    #[test]
    fn target_gone_prunes_only_its_member_before_atomic_spread() {
        use turts_sim::orders::PendingMovementOrder;
        use turts_sim::{Order, OrderTargetSim, SlotId};

        let missing_target = Order {
            order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: OrderTargetSim::Unit(99),
            group: 7,
        };
        let surviving_order = Order {
            order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: OrderTargetSim::Point(bevy::math::Vec2::new(14.0, 14.0)),
            group: 7,
        };
        let records = automatic_move_log_with_pending_on_map(
            turts_sim::UnitOrders::default(),
            &[(2, bevy::math::Vec2::new(8.0, 12.0))],
            vec![],
            bevy::math::Vec2::new(8.0, 8.0),
            0,
            bevy::math::Vec2::new(64.0, 64.0),
            0.5,
            &[],
            &[],
            &[],
            Vec::new(),
            Some(PendingMovementOrder {
                slot: SlotId(0),
                accepted_tick: 0,
                seq: 4,
                group: 7,
                pool_id: 9,
                point: bevy::math::Vec2::new(14.0, 14.0),
                unit_ids: vec![1, 2],
                order: Some(missing_target.clone()),
                member_orders: std::collections::BTreeMap::from([
                    (1, missing_target),
                    (2, surviving_order.clone()),
                ]),
                plain: false,
            }),
            None,
            None,
            None,
        );

        let target_gone = records
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.unit_id == Some(1)
                        && operation.after.unit_orders.iter().any(|row| {
                            row.unit_id == 1
                                && row.orders.last_failure.as_ref().is_some_and(|failure| {
                                    failure.reason == turts_sim::RejectReason::TargetGone
                                        && failure.order == surviving_order.order
                                })
                        }) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .expect("the missing target actor receives its own captured failure");
        let remaining = target_gone
            .after
            .pending_movement_orders
            .queues
            .get(&0)
            .and_then(|queue| queue.front())
            .expect("the surviving actor keeps the original envelope");
        assert_eq!(remaining.pool_id, 1);
        assert_eq!(remaining.accepted_tick, 0);
        assert_eq!(remaining.unit_ids, vec![2]);
        assert_eq!(remaining.member_orders.get(&2), Some(&surviving_order));
        assert_eq!(remaining.point, bevy::math::Vec2::new(14.0, 14.0));
        assert!(
            records.iter().any(|record| matches!(record,
                EconomyLogRecord::Operation(operation)
                    if operation.unit_id == Some(2)
                        && operation.after.pending_movement_orders.queues.get(&0).is_none_or(std::collections::VecDeque::is_empty)
                        && operation.after.movement_progress.iter().any(|progress| progress.unit_id == 2)
            )),
            "the survivor receives an atomic spread assignment after the failed member is pruned"
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "per-member TargetGone pruning and survivor dispatch replay: {validation:?}"
        );

        let mut forged = records.clone();
        let record = forged
            .iter_mut()
            .find(|record| matches!(record,
                EconomyLogRecord::Operation(operation) if operation.operation_id == target_gone.operation_id
            ))
            .unwrap();
        let EconomyLogRecord::Operation(operation) = record else {
            unreachable!()
        };
        operation.after.pending_movement_orders.queues.clear();
        operation
            .after
            .pending_movement_orders
            .pending_units
            .clear();
        operation
            .after
            .pending_movement_orders
            .pending_member_counts
            .clear();
        assert!(
            validate_records(&forged)
                .unwrap_err()
                .contains("TargetGone pending transition"),
            "the replay rejects dropping a live member while recording another actor's TargetGone"
        );
    }

    #[test]
    fn validator_keeps_append_gated_when_prior_move_completes_during_pending_replace() {
        let move_id = turts_mod_api::ContentId::parse("fixture:move").unwrap();
        let hold_id = turts_mod_api::ContentId::parse("fixture:hold").unwrap();
        let pending_move = turts_sim::Order {
            order: move_id.clone(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(24.0, 24.0)),
            group: 1,
        };
        let append_hold = turts_sim::Order {
            order: hold_id,
            behaviour: turts_mod_api::Behaviour::Hold,
            target: turts_sim::OrderTargetSim::None,
            group: 0,
        };
        let records = automatic_move_log_with_pending_on_map(
            turts_sim::UnitOrders {
                current: Some(turts_sim::Order {
                    order: move_id,
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(8.1, 8.0)),
                    group: 0,
                }),
                queue: std::collections::VecDeque::from([append_hold.clone()]),
                ..Default::default()
            },
            &[],
            vec![],
            bevy::math::Vec2::new(8.0, 8.0),
            0,
            bevy::math::Vec2::new(64.0, 64.0),
            0.5,
            &[],
            &[],
            &[],
            Vec::new(),
            Some(turts_sim::orders::PendingMovementOrder {
                slot: turts_sim::SlotId(0),
                accepted_tick: 0,
                seq: 2,
                group: 1,
                pool_id: 0,
                point: bevy::math::Vec2::new(24.0, 24.0),
                unit_ids: vec![1],
                order: Some(pending_move.clone()),
                member_orders: std::collections::BTreeMap::from([(1, pending_move)]),
                plain: false,
            }),
            Some(turts_sim::orders::MovementDispatchState {
                tick: Some(1),
                start_slot: 0,
                used: 2048,
                cursor_advanced: true,
            }),
            None,
            None,
        );
        let completion = records
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation.unit_id == Some(1)
                        && operation.before.unit_orders.iter().any(|row| {
                            row.unit_id == 1
                                && row.orders.current.is_some()
                                && row.orders.queue.len() == 1
                        })
                        && operation.after.unit_orders.iter().any(|row| {
                            row.unit_id == 1
                                && row.orders.current.is_none()
                                && row.orders.queue.len() == 1
                                && row.orders.queue.front() == Some(&append_hold)
                        }) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .expect("prior Move completes while its replacement remains pending");
        assert!(
            completion
                .after
                .pending_movement_orders
                .pending_member_counts
                .contains_key(&1),
            "the accepted replacement is still waiting after prior completion"
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "replay retains the Append suffix and gates it behind the pending Move: {validation:?}"
        );

        let mut forged = records.clone();
        let operation = forged
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.operation_id == completion.operation_id =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        operation.after.unit_orders[0].orders.current = Some(append_hold);
        assert!(
            validate_records(&forged)
                .unwrap_err()
                .contains("automatic Orders operation"),
            "replay rejects advancing Append before the pending replacement activates"
        );
    }

    #[test]
    fn validator_replays_prior_unit_follow_refresh_while_replacement_waits() {
        let move_id = turts_mod_api::ContentId::parse("fixture:move").unwrap();
        let hold_id = turts_mod_api::ContentId::parse("fixture:hold").unwrap();
        let pending_move = turts_sim::Order {
            order: move_id.clone(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(24.0, 24.0)),
            group: 1,
        };
        let append_hold = turts_sim::Order {
            order: hold_id,
            behaviour: turts_mod_api::Behaviour::Hold,
            target: turts_sim::OrderTargetSim::None,
            group: 0,
        };
        let prior_follow = turts_sim::Order {
            order: move_id.clone(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Unit(2),
            group: 0,
        };
        let records = automatic_move_log_with_pending_on_map(
            turts_sim::UnitOrders {
                current: Some(prior_follow.clone()),
                queue: std::collections::VecDeque::from([append_hold.clone()]),
                ..Default::default()
            },
            &[(2, bevy::math::Vec2::new(20.0, 8.0))],
            vec![],
            bevy::math::Vec2::new(8.0, 8.0),
            0,
            bevy::math::Vec2::new(64.0, 64.0),
            0.5,
            &[],
            &[],
            &[],
            Vec::new(),
            Some(turts_sim::orders::PendingMovementOrder {
                slot: turts_sim::SlotId(0),
                accepted_tick: 0,
                seq: 2,
                group: 1,
                pool_id: 0,
                point: bevy::math::Vec2::new(24.0, 24.0),
                unit_ids: vec![1],
                order: Some(pending_move.clone()),
                member_orders: std::collections::BTreeMap::from([(1, pending_move)]),
                plain: false,
            }),
            Some(turts_sim::orders::MovementDispatchState {
                tick: Some(1),
                start_slot: 0,
                used: 2048,
                cursor_advanced: true,
            }),
            Some(bevy::math::Vec2::new(16.0, 8.0)),
            None,
        );
        let refresh = records
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation.unit_id == Some(1)
                        && operation.before.unit_orders.iter().any(|row| {
                            row.unit_id == 1 && row.orders.current.as_ref() == Some(&prior_follow)
                        })
                        && operation.after.raw_units.iter().any(|unit| {
                            unit.unit_id == 1
                                && unit
                                    .move_target
                                    .as_ref()
                                    .is_some_and(|target| target.x == 20.0 && target.y == 8.0)
                        }) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .expect("the previous Unit-follow refresh executes while B remains pending");
        assert!(
            refresh
                .after
                .pending_movement_orders
                .pending_member_counts
                .contains_key(&1)
        );
        assert_eq!(
            unit_orders_for(&refresh.after, 1).current.as_ref(),
            Some(&prior_follow)
        );
        assert_eq!(
            unit_orders_for(&refresh.after, 1).queue.front(),
            Some(&append_hold)
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "replay models the old follow operation separately from B's pending suffix: {validation:?}"
        );
    }

    #[test]
    fn validator_completes_unchanged_unit_follow_at_legal_fallback_slot() {
        let move_id = turts_mod_api::ContentId::parse("fixture:move").unwrap();
        let hold_id = turts_mod_api::ContentId::parse("fixture:hold").unwrap();
        let append_hold = turts_sim::Order {
            order: hold_id,
            behaviour: turts_mod_api::Behaviour::Hold,
            target: turts_sim::OrderTargetSim::None,
            group: 0,
        };
        let actor_position = bevy::math::Vec2::new(7.0, 8.0);
        let target_position = bevy::math::Vec2::new(8.0, 8.0);
        let progress = turts_sim::movement::PlainMoveProgress {
            arrival_yield: false,
            original_point: target_position,
            slot: actor_position,
            pool_slots: vec![actor_position],
            gather_goal: None,
            activity: turts_sim::movement::MovementActivity::Resting,
            stalled_ticks: 0,
            best_distance: 0.0,
            claim_count: 1,
            failure_recorded: false,
        };
        let records = automatic_move_log_with_pending_on_map(
            turts_sim::UnitOrders {
                current: Some(turts_sim::Order {
                    order: move_id,
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_sim::OrderTargetSim::Unit(2),
                    group: 0,
                }),
                queue: std::collections::VecDeque::from([append_hold.clone()]),
                ..Default::default()
            },
            &[(2, target_position)],
            vec![],
            actor_position,
            0,
            bevy::math::Vec2::new(64.0, 64.0),
            0.5,
            &[],
            &[],
            &[],
            Vec::new(),
            None,
            None,
            None,
            Some(progress),
        );
        let completion = records
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation.unit_id == Some(1)
                        && operation.before.unit_orders.iter().any(|row| {
                            row.unit_id == 1
                                && row.orders.current.as_ref().is_some_and(|order| {
                                    order.target == turts_sim::OrderTargetSim::Unit(2)
                                })
                        })
                        && operation.after.unit_orders.iter().any(|row| {
                            row.unit_id == 1
                                && row.orders.current.as_ref().is_some_and(|order| {
                                    order.behaviour == turts_mod_api::Behaviour::Hold
                                })
                        }) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .expect("the live Unit follow completes at its unchanged legal fallback slot");
        assert_eq!(
            completion
                .after
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == 1)
                .unwrap()
                .pos,
            turts_mod_api::WorldPos {
                x: actor_position.x,
                y: actor_position.y,
            }
        );
        assert!(
            completion
                .before
                .plain_movement_progress
                .iter()
                .any(|row| row.unit_id == 1
                    && row.progress.activity == turts_sim::movement::MovementActivity::Resting
                    && row.progress.slot == actor_position
                    && row.progress.original_point == target_position)
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "replay accepts a reached legal fallback for the unchanged Unit target: {validation:?}"
        );
    }

    fn audited_move_command(
        units: Vec<u32>,
        target: bevy::math::Vec2,
        group: u32,
        seq: u32,
    ) -> turts_sim::Command {
        audited_move_command_with_queue(units, target, group, seq, turts_sim::QueueMode::Replace)
    }

    fn audited_move_command_with_queue(
        units: Vec<u32>,
        target: bevy::math::Vec2,
        group: u32,
        seq: u32,
        queue: turts_sim::QueueMode,
    ) -> turts_sim::Command {
        use turts_sim::{CommandKind, OrderCommand, OrderTargetSim, SlotId};

        let order = turts_mod_api::ContentId::parse("fixture:move").unwrap();
        turts_sim::Command {
            slot: SlotId(0),
            seq,
            kind: CommandKind::Order(Box::new(OrderCommand {
                order: order.clone(),
                behaviour: turts_mod_api::Behaviour::Move,
                target_kind: turts_mod_api::TargetKind::PointOrUnit,
                policy: Some(order_policy(
                    "fixture:move",
                    turts_mod_api::Behaviour::Move,
                    turts_mod_api::TargetKind::PointOrUnit,
                    vec![(
                        "fixture:walker",
                        true,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                    )],
                )),
                units,
                target: OrderTargetSim::Point(target),
                queue,
                group,
                allowed_units: vec![],
                queue_depth: 16,
            })),
        }
    }

    fn actual_legacy_multi_move_to_log(refuse_for_capacity: bool) -> Vec<EconomyLogRecord> {
        actual_legacy_multi_move_to_log_with_target(
            refuse_for_capacity,
            bevy::math::Vec2::new(40.0, 40.0),
        )
    }

    fn actual_legacy_multi_move_to_log_with_target(
        refuse_for_capacity: bool,
        target: bevy::math::Vec2,
    ) -> Vec<EconomyLogRecord> {
        actual_legacy_multi_move_to_log_with_candidates(refuse_for_capacity, target, None, 0)
    }

    fn actual_legacy_multi_move_to_log_with_candidates(
        refuse_for_capacity: bool,
        target: bevy::math::Vec2,
        pending_unit_count: Option<usize>,
        transient_reservation_count: u32,
    ) -> Vec<EconomyLogRecord> {
        use std::collections::BTreeMap;
        use turts_mod_api::{
            ContentCatalog, Footprint, OrderDef, PackageId, ResolvedUnit, TargetKind, UnitDef,
            UnitRegistry,
        };
        use turts_sim::{MapBounds, Owner, Position, UnitType, UnitTypes};

        let mut app = headless_app(20);
        app.world_mut().insert_resource(MapBounds {
            size: bevy::math::Vec2::new(64.0, 64.0),
        });
        let package = PackageId::parse("fixture").unwrap();
        let kind = app
            .world_mut()
            .resource_mut::<UnitTypes>()
            .register_unit_type(
                &package,
                UnitDef {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    vision: None,
                    id: "walker".into(),
                    name: "Walker".into(),
                    footprint: Footprint::Circle { radius: 0.5 },
                    movement: Some(turts_mod_api::MovementDef::ground(3.0)),
                    inventory: None,
                    gatherer: None,
                    drop_off: None,
                    producer: None,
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
        let unit_content = turts_mod_api::ContentId::new(&package, "walker");
        let move_content = turts_mod_api::ContentId::new(&package, "move");
        let hold_content = turts_mod_api::ContentId::new(&package, "hold");
        let mut catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_tools: Default::default(),
            terrain_movement_classes: Default::default(),
            bots: Default::default(),
            combat: None,
            resources: BTreeMap::new(),
            units: BTreeMap::new(),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::new(),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        catalog.units.insert(
            unit_content.clone(),
            ResolvedUnit {
                upkeep: Vec::new(),
                powered_by: None,
                terrain_tools: Vec::new(),
                terrain_cargo: None,
                terrain_class: None,
                terrain_foundation: None,
                vision: None,
                repairer: None,

                consumes: Vec::new(),
                income: None,
                provides: Vec::new(),

                acquire: None,
                armour: None,
                constructor: None,
                placement: None,
                build_area: None,
                id: unit_content,
                name: "Walker".into(),
                footprint: Footprint::Circle { radius: 0.5 },
                movement: Some(turts_mod_api::MovementDef::ground(3.0)),
                inventory: None,
                gatherer: None,
                drop_off: None,
                producer: None,
                output_inventory: None,
                extractor: None,
                conveyor: None,
                inserter: None,
                machine: None,
                research: None,
                health: None,
                weapon: None,
                removal: None,
                field: None,
            },
        );
        for (id, behaviour, target) in [
            (
                move_content,
                turts_mod_api::Behaviour::Move,
                TargetKind::PointOrUnit,
            ),
            (
                hold_content,
                turts_mod_api::Behaviour::Hold,
                TargetKind::None,
            ),
        ] {
            catalog.orders.insert(
                id.clone(),
                OrderDef {
                    id: id.local.clone(),
                    name: id.local.clone(),
                    behaviour,
                    target,
                    fire: None,
                    engage: None,
                    icon: String::new(),
                    hotkey: String::new(),
                    cursor: None,
                    card: None,
                    units: vec![],
                    description: String::new(),
                },
            );
        }
        app.world_mut()
            .insert_resource(turts_sim::bootstrap::InstalledCatalog(catalog));
        let mut entities = BTreeMap::new();
        for (unit_id, x) in [(1, 8.0), (2, 12.0), (3, 16.0)] {
            let entity = app
                .world_mut()
                .spawn((
                    turts_sim::UnitId(unit_id),
                    UnitType(kind),
                    Owner(turts_sim::SlotId(0)),
                    Position(bevy::math::Vec2::new(x, 8.0)),
                    turts_sim::UnitOrders::default(),
                ))
                .id();
            entities.insert(unit_id, entity);
        }
        for unit_id in 4..4 + transient_reservation_count {
            let offset = unit_id - 4;
            let entity = app
                .world_mut()
                .spawn((
                    turts_sim::UnitId(unit_id),
                    UnitType(kind),
                    Owner(turts_sim::SlotId(0)),
                    Position(bevy::math::Vec2::new(
                        24.0 + (offset % 8) as f32 * 2.0,
                        8.0 + (offset / 8) as f32 * 2.0,
                    )),
                    turts_sim::UnitOrders::default(),
                ))
                .id();
            entities.insert(unit_id, entity);
        }
        let prior = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:prior").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(24.0, 24.0)),
            group: 4,
        };
        for unit_id in [1, 2] {
            app.world_mut().entity_mut(entities[&unit_id]).insert((
                turts_sim::UnitOrders {
                    repair_stopped: false,

                    acquired: None,
                    rally: None,
                    rally_node: None,
                    current: Some(prior.clone()),
                    queue: std::collections::VecDeque::from([turts_sim::Order {
                        order: turts_mod_api::ContentId::parse("fixture:old-future").unwrap(),
                        behaviour: turts_mod_api::Behaviour::Hold,
                        target: turts_sim::OrderTargetSim::None,
                        group: 0,
                    }]),
                    last_failure: None,
                },
                turts_sim::MoveTarget(bevy::math::Vec2::new(24.0, 24.0)),
            ));
        }
        let tick = app.world().resource::<turts_sim::world::Tick>().0;
        let head_order = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:head").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(52.0, 52.0)),
            group: 9,
        };
        let mut pending = turts_sim::orders::PendingMovementOrders::default();
        if let Some(pending_unit_count) = pending_unit_count {
            if pending_unit_count > 0 {
                assert!(pending.queue(turts_sim::orders::PendingMovementOrder {
                    slot: turts_sim::SlotId(0),
                    accepted_tick: tick,
                    seq: 1,
                    group: 0,
                    pool_id: 0,
                    point: bevy::math::Vec2::new(52.0, 52.0),
                    unit_ids: (10_000..10_000 + pending_unit_count as u32).collect(),
                    order: None,
                    member_orders: BTreeMap::new(),
                    plain: true,
                }));
            }
        } else if refuse_for_capacity {
            assert!(pending.queue(turts_sim::orders::PendingMovementOrder {
                slot: turts_sim::SlotId(0),
                accepted_tick: tick,
                seq: 1,
                group: 0,
                pool_id: 0,
                point: bevy::math::Vec2::new(52.0, 52.0),
                unit_ids: (10_000..26_384).collect(),
                order: None,
                member_orders: BTreeMap::new(),
                plain: true,
            }));
        } else {
            assert!(pending.queue(turts_sim::orders::PendingMovementOrder {
                slot: turts_sim::SlotId(0),
                accepted_tick: tick,
                seq: 1,
                group: 9,
                pool_id: 0,
                point: bevy::math::Vec2::new(52.0, 52.0),
                unit_ids: vec![3],
                order: Some(head_order.clone()),
                member_orders: BTreeMap::from([(3, head_order)]),
                plain: false,
            }));
            app.world_mut()
                .insert_resource(turts_sim::orders::MovementDispatchState {
                    tick: Some(tick),
                    start_slot: 0,
                    used: 2047,
                    cursor_advanced: true,
                });
        }
        app.world_mut().insert_resource(pending);
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
            app.world_mut(),
        ))];

        for unit_id in 4..4 + transient_reservation_count {
            let command = audited_move_command(
                vec![unit_id],
                bevy::math::Vec2::new(30.0 + (unit_id % 7) as f32, 36.0),
                0,
                unit_id,
            );
            let result = turts_sim::apply_command(app.world_mut(), &command);
            assert_eq!(result.units.accepted, vec![unit_id]);
            let (commands, operations) = {
                let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                (trail.drain_commands(), trail.drain_operations())
            };
            records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
            records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
        }

        let replace = turts_sim::Command {
            slot: turts_sim::SlotId(0),
            seq: 2,
            kind: turts_sim::CommandKind::MoveTo {
                unit_ids: vec![1, 2],
                target,
            },
        };
        let result = turts_sim::apply_command(app.world_mut(), &replace);
        if !target.is_finite() {
            assert_eq!(
                result.outcome,
                Err(turts_sim::RejectReason::TargetNotFinite)
            );
            assert_eq!(result.units, turts_sim::UnitOutcomes::default());
            assert_eq!(result.units.accepted, Vec::<u32>::new());
            let (commands, operations) = {
                let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                (trail.drain_commands(), trail.drain_operations())
            };
            records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
            records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            return records;
        }
        if refuse_for_capacity {
            assert!(result.units.accepted.is_empty());
            assert_eq!(
                result.units.refused,
                vec![
                    (1, turts_sim::RejectReason::RateLimited),
                    (2, turts_sim::RejectReason::RateLimited)
                ]
            );
        } else {
            assert_eq!(result.units.accepted, vec![1, 2]);
        }
        let (commands, operations) = {
            let mut trail = app.world_mut().resource_mut::<AuditTrail>();
            (trail.drain_commands(), trail.drain_operations())
        };
        records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
        records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
        if refuse_for_capacity {
            return records;
        }

        let append = turts_sim::Command {
            slot: turts_sim::SlotId(0),
            seq: 3,
            kind: turts_sim::CommandKind::Order(Box::new(turts_sim::OrderCommand {
                order: turts_mod_api::ContentId::parse("fixture:hold").unwrap(),
                behaviour: turts_mod_api::Behaviour::Hold,
                target_kind: turts_mod_api::TargetKind::None,
                policy: Some(order_policy(
                    "fixture:hold",
                    turts_mod_api::Behaviour::Hold,
                    turts_mod_api::TargetKind::None,
                    vec![(
                        "fixture:walker",
                        true,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                    )],
                )),
                units: vec![1, 2],
                target: turts_sim::OrderTargetSim::None,
                queue: turts_sim::QueueMode::Append,
                group: 0,
                allowed_units: vec![],
                queue_depth: 16,
            })),
        };
        let result = turts_sim::apply_command(app.world_mut(), &append);
        assert_eq!(result.units.accepted, vec![1, 2]);
        let (commands, operations) = {
            let mut trail = app.world_mut().resource_mut::<AuditTrail>();
            (trail.drain_commands(), trail.drain_operations())
        };
        records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
        records.extend(operations.into_iter().map(EconomyLogRecord::Operation));

        for _ in 0..2 {
            app.update();
            let (operations, ticks) = {
                let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                (trail.drain_operations(), trail.drain_ticks())
            };
            records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            records.extend(ticks.into_iter().map(EconomyLogRecord::from_tick));
        }
        records
    }

    fn actual_legacy_impossible_move_log() -> Vec<EconomyLogRecord> {
        use turts_mod_api::{Footprint, PackageId, UnitDef, UnitRegistry};
        use turts_sim::{MapBounds, Owner, Position, UnitType, UnitTypes};

        let mut app = headless_app(20);
        app.world_mut().insert_resource(MapBounds {
            size: bevy::math::Vec2::new(2.0, 2.0),
        });
        let kind = app
            .world_mut()
            .resource_mut::<UnitTypes>()
            .register_unit_type(
                &PackageId::parse("fixture").unwrap(),
                UnitDef {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    vision: None,
                    id: "walker".into(),
                    name: "Walker".into(),
                    footprint: Footprint::Circle { radius: 0.5 },
                    movement: Some(turts_mod_api::MovementDef::ground(3.0)),
                    inventory: None,
                    gatherer: None,
                    drop_off: None,
                    producer: None,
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
        for (unit_id, position) in [
            (1, bevy::math::Vec2::new(0.5, 0.5)),
            (2, bevy::math::Vec2::new(1.5, 0.5)),
            (3, bevy::math::Vec2::new(0.5, 1.5)),
        ] {
            app.world_mut().spawn((
                turts_sim::UnitId(unit_id),
                UnitType(kind),
                Owner(turts_sim::SlotId(0)),
                Position(position),
                turts_sim::UnitOrders::default(),
            ));
        }
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
            app.world_mut(),
        ))];
        let command = turts_sim::Command {
            slot: turts_sim::SlotId(0),
            seq: 1,
            kind: turts_sim::CommandKind::MoveTo {
                unit_ids: vec![1, 2, 3],
                target: bevy::math::Vec2::new(1.5, 1.5),
            },
        };
        let result = turts_sim::apply_command(app.world_mut(), &command);
        assert_eq!(result.units.accepted, vec![1, 2, 3]);
        let (commands, operations) = {
            let mut trail = app.world_mut().resource_mut::<AuditTrail>();
            (trail.drain_commands(), trail.drain_operations())
        };
        records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
        records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
        app.update();
        let (operations, ticks) = {
            let mut trail = app.world_mut().resource_mut::<AuditTrail>();
            (trail.drain_operations(), trail.drain_ticks())
        };
        records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
        records.extend(ticks.into_iter().map(EconomyLogRecord::from_tick));
        records
    }

    fn actual_plain_candidate_cap_log(action: u8) -> Vec<EconomyLogRecord> {
        use std::collections::BTreeMap;
        use turts_mod_api::{
            ContentCatalog, Footprint, OrderDef, PackageId, ResolvedUnit, TargetKind, UnitDef,
            UnitRegistry,
        };
        use turts_sim::{
            MapBounds, Owner, Position, UnitType, UnitTypes,
            orders::{MovementDispatchState, PendingMovementOrder, PendingMovementOrders},
        };

        let mut app = headless_app(20);
        app.world_mut().insert_resource(MapBounds {
            size: bevy::math::Vec2::new(64.0, 64.0),
        });
        let package = PackageId::parse("fixture").unwrap();
        let kind = app
            .world_mut()
            .resource_mut::<UnitTypes>()
            .register_unit_type(
                &package,
                UnitDef {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    vision: None,
                    id: "walker".into(),
                    name: "Walker".into(),
                    footprint: Footprint::Circle { radius: 0.5 },
                    movement: Some(turts_mod_api::MovementDef::ground(3.0)),
                    inventory: None,
                    gatherer: None,
                    drop_off: None,
                    producer: None,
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
        let unit_id = turts_mod_api::ContentId::new(&package, "walker");
        let move_order = turts_mod_api::ContentId::new(&package, "move");
        let hold_order = turts_mod_api::ContentId::new(&package, "hold");
        let mut catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_tools: Default::default(),
            terrain_movement_classes: Default::default(),
            bots: Default::default(),
            combat: None,
            resources: BTreeMap::new(),
            units: BTreeMap::new(),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::new(),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        catalog.units.insert(
            unit_id.clone(),
            ResolvedUnit {
                upkeep: Vec::new(),
                powered_by: None,
                terrain_tools: Vec::new(),
                terrain_cargo: None,
                terrain_class: None,
                terrain_foundation: None,
                vision: None,
                repairer: None,

                consumes: Vec::new(),
                income: None,
                provides: Vec::new(),

                acquire: None,
                armour: None,
                constructor: None,
                placement: None,
                build_area: None,
                id: unit_id,
                name: "Walker".into(),
                footprint: Footprint::Circle { radius: 0.5 },
                movement: Some(turts_mod_api::MovementDef::ground(3.0)),
                inventory: None,
                gatherer: None,
                drop_off: None,
                producer: None,
                output_inventory: None,
                extractor: None,
                conveyor: None,
                inserter: None,
                machine: None,
                research: None,
                health: None,
                weapon: None,
                removal: None,
                field: None,
            },
        );
        catalog.orders.insert(
            move_order.clone(),
            OrderDef {
                id: move_order.local.clone(),
                name: "Move".into(),
                behaviour: turts_mod_api::Behaviour::Move,
                target: TargetKind::PointOrUnit,
                fire: None,
                engage: None,
                icon: String::new(),
                hotkey: String::new(),
                cursor: None,
                card: None,
                units: vec![],
                description: String::new(),
            },
        );
        catalog.orders.insert(
            hold_order.clone(),
            OrderDef {
                id: hold_order.local.clone(),
                name: "Hold".into(),
                behaviour: turts_mod_api::Behaviour::Hold,
                target: TargetKind::None,
                fire: None,
                engage: None,
                icon: String::new(),
                hotkey: String::new(),
                cursor: None,
                card: None,
                units: vec![],
                description: String::new(),
            },
        );
        app.world_mut()
            .insert_resource(turts_sim::bootstrap::InstalledCatalog(catalog));
        for (id, x) in [(1, 8.0), (2, 12.0)] {
            app.world_mut().spawn((
                turts_sim::UnitId(id),
                UnitType(kind),
                Owner(turts_sim::SlotId(0)),
                Position(bevy::math::Vec2::new(x, 8.0)),
                turts_sim::UnitOrders::default(),
            ));
        }
        let prior_move_target = bevy::math::Vec2::new(18.0, 8.0);
        let candidate_entity = app
            .world_mut()
            .iter_entities()
            .find(|entity| {
                entity
                    .get::<turts_sim::UnitId>()
                    .is_some_and(|id| id.0 == 2)
            })
            .unwrap()
            .id();
        app.world_mut().entity_mut(candidate_entity).insert((
            turts_sim::MoveTarget(prior_move_target),
            turts_sim::UnitOrders {
                current: Some(turts_sim::Order {
                    order: move_order.clone(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_sim::OrderTargetSim::Point(prior_move_target),
                    group: 0,
                }),
                ..Default::default()
            },
        ));
        let head_order = turts_sim::Order {
            order: move_order.clone(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(20.0, 20.0)),
            group: 1,
        };
        if action != 11 {
            assert!(
                app.world_mut()
                    .resource_mut::<PendingMovementOrders>()
                    .queue(PendingMovementOrder {
                        slot: turts_sim::SlotId(0),
                        accepted_tick: 0,
                        seq: 1,
                        group: 1,
                        pool_id: 0,
                        point: bevy::math::Vec2::new(20.0, 20.0),
                        unit_ids: vec![1],
                        order: Some(head_order.clone()),
                        member_orders: BTreeMap::from([(1, head_order)]),
                        plain: false,
                    })
            );
        } else {
            // The modern-command phase-guard fixture begins with an initialized
            // scheduler but no pending head, so candidate 2 is genuinely first
            // and fits the one remaining slot before command 1.
            app.world_mut()
                .resource_mut::<PendingMovementOrders>()
                .next_pool_id = 1;
        }
        *app.world_mut().resource_mut::<MovementDispatchState>() = MovementDispatchState {
            tick: Some(if action == 11 { 0 } else { 1 }),
            start_slot: 0,
            used: if action == 9 || action == 10 {
                2046
            } else {
                2047
            },
            cursor_advanced: action != 11,
        };
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
            app.world_mut(),
        ))];

        let mut command = audited_move_command(vec![2], bevy::math::Vec2::new(24.0, 24.0), 0, 2);
        if action == 3
            && let turts_sim::CommandKind::Order(order) = &mut command.kind
        {
            order.target = turts_sim::OrderTargetSim::Unit(1);
            order.group = 0;
        }
        let result = turts_sim::apply_command(app.world_mut(), &command);
        assert!(
            result.outcome.is_ok(),
            "candidate Move is accepted: {result:?}"
        );
        assert_eq!(result.units.accepted, vec![2]);
        let (commands, operations) = {
            let mut trail = app.world_mut().resource_mut::<AuditTrail>();
            (trail.drain_commands(), trail.drain_operations())
        };
        records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
        records.extend(operations.into_iter().map(EconomyLogRecord::Operation));

        if action != 3 {
            let mut replacement =
                audited_move_command(vec![2], bevy::math::Vec2::new(26.0, 24.0), 0, 3);
            if action == 12
                && let turts_sim::CommandKind::Order(order) = &mut replacement.kind
            {
                order.target = turts_sim::OrderTargetSim::Unit(1);
                order.group = 1;
            } else if action == 7
                && let turts_sim::CommandKind::Order(order) = &mut replacement.kind
            {
                order.group = 1;
            }
            let result = turts_sim::apply_command(app.world_mut(), &replacement);
            assert!(
                result.outcome.is_ok(),
                "repeated candidate Replace is accepted: {result:?}"
            );
            assert_eq!(result.units.accepted, vec![2]);
            let (commands, operations) = {
                let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                (trail.drain_commands(), trail.drain_operations())
            };
            records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
            records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
        }

        match action {
            0 => {
                let append = turts_sim::Command {
                    slot: turts_sim::SlotId(0),
                    seq: 4,
                    kind: turts_sim::CommandKind::Order(Box::new(turts_sim::OrderCommand {
                        order: hold_order,
                        behaviour: turts_mod_api::Behaviour::Hold,
                        target_kind: turts_mod_api::TargetKind::None,
                        policy: Some(order_policy(
                            "fixture:hold",
                            turts_mod_api::Behaviour::Hold,
                            turts_mod_api::TargetKind::None,
                            vec![(
                                "fixture:walker",
                                true,
                                false,
                                false,
                                false,
                                false,
                                false,
                                false,
                            )],
                        )),
                        units: vec![2],
                        target: turts_sim::OrderTargetSim::None,
                        queue: turts_sim::QueueMode::Append,
                        group: 0,
                        allowed_units: vec![],
                        queue_depth: 16,
                    })),
                };
                let result = turts_sim::apply_command(app.world_mut(), &append);
                assert!(
                    result.outcome.is_ok(),
                    "candidate Append is accepted: {result:?}"
                );
                assert_eq!(result.units.accepted, vec![2]);
                let (commands, operations) = {
                    let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                    (trail.drain_commands(), trail.drain_operations())
                };
                records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
                records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            }
            1 => {
                let replace = turts_sim::Command {
                    slot: turts_sim::SlotId(0),
                    seq: 4,
                    kind: turts_sim::CommandKind::Order(Box::new(turts_sim::OrderCommand {
                        order: hold_order,
                        behaviour: turts_mod_api::Behaviour::Hold,
                        target_kind: turts_mod_api::TargetKind::None,
                        policy: Some(order_policy(
                            "fixture:hold",
                            turts_mod_api::Behaviour::Hold,
                            turts_mod_api::TargetKind::None,
                            vec![(
                                "fixture:walker",
                                true,
                                false,
                                false,
                                false,
                                false,
                                action == 4,
                                false,
                            )],
                        )),
                        units: vec![2],
                        target: turts_sim::OrderTargetSim::None,
                        queue: turts_sim::QueueMode::Replace,
                        group: 0,
                        allowed_units: vec![],
                        queue_depth: 16,
                    })),
                };
                let result = turts_sim::apply_command(app.world_mut(), &replace);
                assert!(
                    result.outcome.is_ok(),
                    "candidate Hold replacement is accepted: {result:?}"
                );
                assert_eq!(result.units.accepted, vec![2]);
                let (commands, operations) = {
                    let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                    (trail.drain_commands(), trail.drain_operations())
                };
                records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
                records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            }
            2 => {
                let refused = turts_sim::Command {
                    slot: turts_sim::SlotId(1),
                    seq: 4,
                    kind: turts_sim::CommandKind::MoveTo {
                        unit_ids: vec![2],
                        target: bevy::math::Vec2::new(26.0, 24.0),
                    },
                };
                let result = turts_sim::apply_command(app.world_mut(), &refused);
                assert!(result.outcome.is_err(), "foreign legacy MoveTo is refused");
                assert!(result.units.accepted.is_empty());
                let (commands, operations) = {
                    let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                    (trail.drain_commands(), trail.drain_operations())
                };
                records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
                records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            }
            5 | 6 => {
                if action == 6 {
                    let append = turts_sim::Command {
                        slot: turts_sim::SlotId(0),
                        seq: 4,
                        kind: turts_sim::CommandKind::Order(Box::new(turts_sim::OrderCommand {
                            order: hold_order.clone(),
                            behaviour: turts_mod_api::Behaviour::Hold,
                            target_kind: turts_mod_api::TargetKind::None,
                            policy: Some(order_policy(
                                "fixture:hold",
                                turts_mod_api::Behaviour::Hold,
                                turts_mod_api::TargetKind::None,
                                vec![(
                                    "fixture:walker",
                                    true,
                                    false,
                                    false,
                                    false,
                                    false,
                                    false,
                                    false,
                                )],
                            )),
                            units: vec![2],
                            target: turts_sim::OrderTargetSim::None,
                            queue: turts_sim::QueueMode::Append,
                            group: 0,
                            allowed_units: vec![],
                            queue_depth: 16,
                        })),
                    };
                    let append_result = turts_sim::apply_command(app.world_mut(), &append);
                    assert!(append_result.outcome.is_ok());
                    let (commands, operations) = {
                        let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                        (trail.drain_commands(), trail.drain_operations())
                    };
                    records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
                    records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
                }
                let replace = turts_sim::Command {
                    slot: turts_sim::SlotId(0),
                    seq: 5,
                    kind: turts_sim::CommandKind::MoveTo {
                        unit_ids: vec![2],
                        target: bevy::math::Vec2::new(28.0, 24.0),
                    },
                };
                let result = turts_sim::apply_command(app.world_mut(), &replace);
                assert_eq!(result.outcome, Ok(turts_sim::Applied { job_id: None }));
                assert_eq!(
                    app.world()
                        .entity(candidate_entity)
                        .get::<turts_sim::UnitOrders>()
                        .unwrap(),
                    &turts_sim::UnitOrders::default(),
                    "legacy singleton Replace clears the old current and future queue"
                );
                let (commands, operations) = {
                    let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                    (trail.drain_commands(), trail.drain_operations())
                };
                records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
                records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            }
            9 | 11 => {
                let append = turts_sim::Command {
                    slot: turts_sim::SlotId(0),
                    seq: 4,
                    kind: turts_sim::CommandKind::Order(Box::new(turts_sim::OrderCommand {
                        order: hold_order,
                        behaviour: turts_mod_api::Behaviour::Hold,
                        target_kind: turts_mod_api::TargetKind::None,
                        policy: Some(order_policy(
                            "fixture:hold",
                            turts_mod_api::Behaviour::Hold,
                            turts_mod_api::TargetKind::None,
                            vec![(
                                "fixture:walker",
                                true,
                                false,
                                false,
                                false,
                                false,
                                false,
                                false,
                            )],
                        )),
                        units: vec![1],
                        target: turts_sim::OrderTargetSim::None,
                        queue: turts_sim::QueueMode::Append,
                        group: 0,
                        allowed_units: vec![],
                        queue_depth: 16,
                    })),
                };
                let result = turts_sim::apply_command(app.world_mut(), &append);
                assert_eq!(result.units.accepted, vec![1]);
                let (commands, operations) = {
                    let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                    (trail.drain_commands(), trail.drain_operations())
                };
                records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
                records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            }
            10 => {
                let replacement = turts_sim::Command {
                    slot: turts_sim::SlotId(0),
                    seq: 4,
                    kind: turts_sim::CommandKind::MoveTo {
                        unit_ids: vec![1],
                        target: bevy::math::Vec2::new(28.0, 24.0),
                    },
                };
                let result = turts_sim::apply_command(app.world_mut(), &replacement);
                assert!(result.outcome.is_ok());
                let (commands, operations) = {
                    let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                    (trail.drain_commands(), trail.drain_operations())
                };
                records.extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
                records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            }
            12 => {}
            3 => {}
            7 => {}
            _ => panic!("unsupported candidate fixture action {action}"),
        }

        for _ in 0..if action == 3 { 2 } else { 1 } {
            app.update();
            let (operations, ticks) = {
                let mut trail = app.world_mut().resource_mut::<AuditTrail>();
                (trail.drain_operations(), trail.drain_ticks())
            };
            records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
            records.extend(ticks.into_iter().map(EconomyLogRecord::from_tick));
        }
        records
    }

    #[test]
    fn validator_replays_capped_plain_candidate_promotion() {
        use std::collections::BTreeMap;

        let records = actual_plain_candidate_cap_log(0);
        assert!(
            records.iter().any(|record| matches!(record,
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation.unit_id == Some(2)
                        && operation.after.pending_movement_orders.pending_member_counts.contains_key(&2)
            )),
            "the actual over-cap singleton is promoted through a captured Pending transition"
        );
        assert!(
            records.iter().any(|record| matches!(record,
                EconomyLogRecord::Operation(operation)
                    if operation.unit_id == Some(2)
                        && operation.after.unit_orders.iter().any(|row| row.unit_id == 2 && row.orders.queue.len() == 1)
            )),
            "the accepted Append suffix is present in a captured actor state"
        );
        assert!(
            records.iter().any(|record| matches!(record,
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation.unit_id == Some(2)
                        && operation.after.pending_movement_orders.pending_member_counts.contains_key(&2)
                        && operation.after.unit_orders.iter().any(|row| row.unit_id == 2
                            && row.orders.queue.len() == 1
                            && row.orders.current.as_ref().is_some_and(|order| {
                                order.behaviour == turts_mod_api::Behaviour::Move
                                    && order.target == turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(18.0, 8.0))
                            }))
            )),
            "promotion restores prior Move and retains the accepted Append suffix while replacement waits"
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "the independent replay accepts candidate promotion and restores the prior actor state: {validation:?}"
        );

        let promotion_index = records
            .iter()
            .position(|record| matches!(record,
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation.unit_id == Some(2)
                        && operation.after.pending_movement_orders.pending_member_counts.contains_key(&2)
            ))
            .unwrap();
        let mut candidate_ordinal = 0;
        let accepted_candidate = records
            .iter()
            .filter_map(|record| match record {
                EconomyLogRecord::CommandBoundary(command)
                    if matches!(&command.input.kind,
                        turts_sim::CommandKind::Order(order)
                            if order.units == [2]
                                && order.queue == turts_sim::QueueMode::Replace
                                && order.group == 0) =>
                {
                    super::plain_candidate_from_command(
                        command,
                        &std::collections::BTreeMap::new(),
                        &mut candidate_ordinal,
                    )
                    .map(|(_, candidate)| candidate)
                }
                _ => None,
            })
            .last()
            .expect("the accepted singleton command has an independent replay candidate");
        let candidate_history = BTreeMap::from([(2, accepted_candidate.clone())]);
        let EconomyLogRecord::Operation(actual_promotion) = &records[promotion_index] else {
            unreachable!()
        };
        assert!(super::plain_candidate_lost_to_tick_budget(
            actual_promotion,
            2,
            &accepted_candidate,
            &candidate_history,
        ));
        let mut unnecessary_promotion = actual_promotion.clone();
        unnecessary_promotion.before.movement_dispatch.used = 2046;
        assert_eq!(
            unnecessary_promotion
                .before
                .pending_movement_orders
                .pending_units
                .get(&0),
            Some(&1),
            "the nontrivial control keeps the existing head and one unit of cap room"
        );
        assert!(
            !super::plain_candidate_lost_to_tick_budget(
                &unnecessary_promotion,
                2,
                &accepted_candidate,
                &candidate_history,
            ),
            "an otherwise valid candidate cannot be promoted when it was directly dispatchable"
        );

        for (label, mutate) in [
            (
                "prior target",
                Box::new(|operation: &mut turts_sim::OperationAudit| {
                    set_audit_move_target(
                        &mut operation.after,
                        2,
                        Some(turts_mod_api::WorldPos { x: 23.0, y: 24.0 }),
                    )
                    .unwrap();
                }) as Box<dyn Fn(&mut turts_sim::OperationAudit)>,
            ),
            (
                "queue suffix",
                Box::new(|operation: &mut turts_sim::OperationAudit| {
                    let unit = operation
                        .after
                        .unit_orders
                        .iter_mut()
                        .find(|row| row.unit_id == 2)
                        .unwrap();
                    unit.orders.queue.clear();
                }),
            ),
            (
                "accepted identity",
                Box::new(|operation: &mut turts_sim::OperationAudit| {
                    let request = operation
                        .after
                        .pending_movement_orders
                        .queues
                        .values_mut()
                        .flatten()
                        .find(|request| request.unit_ids.contains(&2))
                        .unwrap();
                    request.order.as_mut().unwrap().order =
                        turts_mod_api::ContentId::parse("fixture:forged").unwrap();
                    request.member_orders.get_mut(&2).unwrap().order =
                        turts_mod_api::ContentId::parse("fixture:forged").unwrap();
                }),
            ),
            (
                "pending capacity",
                Box::new(|operation: &mut turts_sim::OperationAudit| {
                    *operation
                        .after
                        .pending_movement_orders
                        .pending_units
                        .get_mut(&0)
                        .unwrap() += 1;
                }),
            ),
        ] {
            let mut forged = records.clone();
            let EconomyLogRecord::Operation(operation) = &mut forged[promotion_index] else {
                unreachable!()
            };
            mutate(operation);
            let error = validate_records(&forged).expect_err(label);
            assert!(
                error.contains("plain Move candidate promotion"),
                "{label} forgery is rejected by candidate replay, got: {error}"
            );
        }
    }

    #[test]
    fn validator_tracks_candidate_replacement_and_refusal_lifecycle() {
        let replaced = actual_plain_candidate_cap_log(1);
        let replaced_validation = validate_records(&replaced);
        assert!(
            replaced_validation.is_ok(),
            "accepted Hold Replace cancels the candidate before arbitration: {replaced_validation:?}"
        );
        let replaced_final = replaced
            .iter()
            .rev()
            .find_map(|record| match record {
                EconomyLogRecord::Tick { state, .. } => Some(state),
                _ => None,
            })
            .unwrap();
        assert!(
            !replaced_final
                .pending_movement_orders
                .pending_member_counts
                .contains_key(&2)
        );
        assert!(
            unit_orders_for(replaced_final, 2)
                .current
                .as_ref()
                .is_some_and(|order| order.behaviour == turts_mod_api::Behaviour::Hold)
        );

        let refused = actual_plain_candidate_cap_log(2);
        let refused_validation = validate_records(&refused);
        assert!(
            refused_validation.is_ok(),
            "refused legacy MoveTo leaves the candidate available for promotion: {refused_validation:?}"
        );
        assert!(refused.iter().any(|record| matches!(record,
            EconomyLogRecord::Operation(operation)
                if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                    && operation.unit_id == Some(2)
                    && operation.after.pending_movement_orders.pending_member_counts.contains_key(&2)
                    && operation.after.unit_orders.iter().any(|row| row.unit_id == 2
                        && row.orders.current.as_ref().is_some_and(|order| {
                            order.behaviour == turts_mod_api::Behaviour::Move
                                && order.target == turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(18.0, 8.0))
                        }))
        )), "refusal preserves the previous current order while candidate B waits");

        for action in [5, 6] {
            let replaced = actual_plain_candidate_cap_log(action);
            let validation = validate_records(&replaced);
            assert!(
                validation.is_ok(),
                "accepted legacy singleton MoveTo Replace {action} clears stale order state: {validation:?}"
            );
        }
    }

    #[test]
    fn validator_replays_legacy_multi_move_wait_replacement_and_append_suffix() {
        let records = actual_legacy_multi_move_to_log(false);
        assert!(records.iter().any(|record| matches!(record,
            EconomyLogRecord::Operation(operation)
                if operation.phase == turts_sim::economy::transaction::AuditPhase::Command
                    && operation.after.pending_movement_orders.pending_member_counts.contains_key(&1)
                    && operation.after.pending_movement_orders.pending_member_counts.contains_key(&2)
                    && operation.after.unit_orders.iter().any(|row| row.unit_id == 1
                        && row.orders.current.as_ref().is_some_and(|order| order.order == turts_mod_api::ContentId::parse("fixture:prior").unwrap())
                        && row.orders.queue.is_empty())
        )), "accepted legacy envelope waits while retaining the prior current order");
        assert!(records.iter().any(|record| matches!(record,
            EconomyLogRecord::Operation(operation)
                if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                    && operation.before.pending_movement_orders.pending_member_counts.contains_key(&1)
                    && operation.after.movement_progress.iter().any(|row| row.unit_id == 1)
                    && operation.after.unit_orders.iter().any(|row| row.unit_id == 1
                        && row.orders.current.is_none()
                        && row.orders.queue.len() == 1)
        )), "activation replaces current while retaining only the later Append suffix");
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "strict replay accepts legacy waiting, appended suffix, and activation: {validation:?}"
        );

        let legacy_command = records
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::CommandBoundary(command)
                    if matches!(command.input.kind, turts_sim::CommandKind::MoveTo { .. }) =>
                {
                    Some(command)
                }
                _ => None,
            })
            .expect("the fixture records the accepted legacy replacement");
        let prior = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:prior-authored-move").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(24.0, 24.0)),
            group: 0,
        };
        let mut identities =
            std::collections::BTreeMap::from([(1, prior.clone()), (2, prior.clone())]);
        super::update_plain_move_identities(legacy_command, &mut identities);
        assert_eq!(
            identities,
            std::collections::BTreeMap::from([(1, prior.clone()), (2, prior)]),
            "a deferred legacy replacement retains each prior execution identity until activation"
        );
    }

    #[test]
    fn validator_restores_original_candidate_prior_on_deferred_group_replace() {
        let records = actual_plain_candidate_cap_log(7);
        let deferred = records.iter().find_map(|record| match record {
            EconomyLogRecord::Operation(operation)
                if operation
                    .after
                    .pending_movement_orders
                    .pending_member_counts
                    .contains_key(&2)
                    && operation.after.unit_orders.iter().any(|row| {
                        row.unit_id == 2
                            && row.orders.current.as_ref().is_some_and(|order| {
                                order.target
                                    == turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(
                                        18.0, 8.0,
                                    ))
                            })
                    }) =>
            {
                Some(operation)
            }
            _ => None,
        });
        assert!(
            deferred.is_some(),
            "the deferred Group Replace restores candidate A's original execution while C waits; trace={:?}",
            records
                .iter()
                .filter_map(|record| match record {
                    EconomyLogRecord::Operation(operation) => Some((
                        operation.operation_id,
                        operation.phase,
                        operation
                            .after
                            .pending_movement_orders
                            .pending_member_counts
                            .clone(),
                        unit_orders_for(&operation.after, 2),
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "strict replay restores original candidate prior on deferred Group Replace: {validation:?}"
        );

        let mut forged = records.clone();
        let operation = forged
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation
                        .after
                        .pending_movement_orders
                        .pending_member_counts
                        .contains_key(&2)
                        && operation
                            .after
                            .unit_orders
                            .iter()
                            .any(|row| row.unit_id == 2) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        set_audit_move_target(
            &mut operation.after,
            2,
            Some(turts_mod_api::WorldPos { x: 25.0, y: 24.0 }),
        )
        .unwrap();
        let error = validate_records(&forged).expect_err("wrong restored candidate prior");
        assert!(
            error.contains("deferred Replace Move admission"),
            "wrong prior must be rejected by strict deferred replay, got: {error}"
        );
    }

    #[test]
    fn validator_restores_original_candidate_prior_on_deferred_unit_replace() {
        let records = actual_plain_candidate_cap_log(12);
        let deferred = records.iter().find_map(|record| match record {
            EconomyLogRecord::Operation(operation)
                if operation
                    .after
                    .pending_movement_orders
                    .pending_member_counts
                    .contains_key(&2)
                    && operation.after.unit_orders.iter().any(|row| {
                        row.unit_id == 2
                            && row.orders.current.as_ref().is_some_and(|order| {
                                order.target
                                    == turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(
                                        18.0, 8.0,
                                    ))
                            })
                    }) =>
            {
                Some(operation)
            }
            _ => None,
        });
        assert!(
            deferred.is_some(),
            "deferred Unit Replace restores prior A while C waits"
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "strict replay restores original candidate prior on deferred Unit Replace: {validation:?}"
        );

        let mut forged = records.clone();
        let operation = forged
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation
                        .after
                        .pending_movement_orders
                        .pending_member_counts
                        .contains_key(&2)
                        && operation
                            .after
                            .unit_orders
                            .iter()
                            .any(|row| row.unit_id == 2) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        set_audit_move_target(
            &mut operation.after,
            2,
            Some(turts_mod_api::WorldPos { x: 25.0, y: 24.0 }),
        )
        .unwrap();
        let error = validate_records(&forged).expect_err("wrong restored Unit candidate prior");
        assert!(
            error.contains("deferred Replace Move admission"),
            "wrong prior must be rejected by strict deferred Unit replay, got: {error}"
        );
    }

    #[test]
    fn validator_rejects_no_mutation_on_refused_legacy_multi_move_to() {
        let records = actual_legacy_multi_move_to_log(true);
        assert!(
            records.iter().any(|record| matches!(record,
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Command
                        && operation.before == operation.after
            )),
            "capacity refusal contributes a no-change command operation"
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "strict replay accepts a capacity refusal preserving current and queue: {validation:?}"
        );
    }

    #[test]
    fn validator_counts_other_transient_candidates_in_legacy_multi_capacity() {
        let records = actual_legacy_multi_move_to_log_with_candidates(
            true,
            bevy::math::Vec2::new(40.0, 40.0),
            Some(16_320),
            63,
        );
        let boundary = records
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::CommandBoundary(command)
                    if matches!(command.input.kind, turts_sim::CommandKind::MoveTo { .. }) =>
                {
                    Some(command)
                }
                _ => None,
            })
            .expect("the legacy MoveTo boundary is retained");
        assert_eq!(boundary.result.units.accepted, Vec::<u32>::new());
        assert_eq!(
            boundary.result.units.refused,
            vec![
                (1, turts_sim::RejectReason::RateLimited),
                (2, turts_sim::RejectReason::RateLimited),
            ]
        );
        assert_eq!(
            boundary
                .before
                .pending_movement_orders
                .pending_units
                .get(&0),
            Some(&16_320)
        );
        assert_eq!(
            records
                .iter()
                .filter(|record| matches!(record,
                    EconomyLogRecord::CommandBoundary(command)
                        if matches!(&command.input.kind, turts_sim::CommandKind::Order(order)
                            if order.group == 0 && order.queue == turts_sim::QueueMode::Replace)))
                .count(),
            63,
            "the combined-capacity predecessor consists of 63 actual accepted transient reservations"
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "16320 pending plus 63 reserved plus two incoming actors is rejected atomically and replays: {validation:?}"
        );
        let mut forged_acceptance = records.clone();
        let boundary = forged_acceptance
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::CommandBoundary(command)
                    if matches!(command.input.kind, turts_sim::CommandKind::MoveTo { .. }) =>
                {
                    Some(command)
                }
                _ => None,
            })
            .unwrap();
        boundary.result.units.accepted = vec![1, 2];
        boundary.result.units.refused.clear();
        boundary.result.outcome = Ok(turts_sim::Applied { job_id: None });
        let error = validate_records(&forged_acceptance).expect_err("over-cap legacy acceptance");
        assert!(
            error.contains("legacy multi-unit MoveTo result differs"),
            "the exact combined-capacity rule rejects forged acceptance: {error}"
        );
    }

    #[test]
    fn validator_replays_global_nonfinite_legacy_multi_move_to_refusals() {
        for target in [
            bevy::math::Vec2::new(f32::NAN, 40.0),
            bevy::math::Vec2::new(40.0, f32::INFINITY),
        ] {
            let records = actual_legacy_multi_move_to_log_with_target(false, target);
            let boundary = records
                .iter()
                .find_map(|record| match record {
                    EconomyLogRecord::CommandBoundary(command)
                        if matches!(command.input.kind, turts_sim::CommandKind::MoveTo { .. }) =>
                    {
                        Some(command)
                    }
                    _ => None,
                })
                .expect("the rejected legacy envelope is retained");
            assert_eq!(
                boundary.result.outcome,
                Err(turts_sim::RejectReason::TargetNotFinite)
            );
            assert_eq!(boundary.result.units, turts_sim::UnitOutcomes::default());
            assert!(
                records
                    .iter()
                    .filter_map(|record| match record {
                        EconomyLogRecord::Operation(operation)
                            if operation.phase
                                == turts_sim::economy::transaction::AuditPhase::Command =>
                        {
                            Some(operation)
                        }
                        _ => None,
                    })
                    .all(|operation| operation.before == operation.after)
            );
            let validation = validate_records(&records);
            assert!(
                validation.is_ok(),
                "global nonfinite multi-unit refusal with empty actor outcomes replays unchanged: {validation:?}"
            );
        }
    }

    #[test]
    fn validator_replays_idless_legacy_atomic_no_primary_failure() {
        let records = actual_legacy_impossible_move_log();
        let final_state = records
            .iter()
            .rev()
            .find_map(|record| match record {
                EconomyLogRecord::Tick { state, .. } => Some(state),
                _ => None,
            })
            .unwrap();
        assert_eq!(final_state.raw_units.len(), 3);
        assert!(
            final_state
                .raw_units
                .iter()
                .all(|unit| unit.move_target.is_none())
        );
        assert_eq!(final_state.plain_movement_progress.len(), 3);
        assert!(
            final_state
                .plain_movement_progress
                .iter()
                .all(
                    |row| row.progress.activity == turts_sim::movement::MovementActivity::Blocked
                        && row.progress.failure_recorded
                )
        );
        assert!(
            final_state
                .unit_orders
                .iter()
                .all(|row| row.orders.last_failure.is_none()),
            "idless legacy movement records Blocked without inventing an authored order ID"
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "idless atomic failure replays exactly: {validation:?}"
        );
    }

    #[test]
    fn validator_routes_initial_unit_follow_through_cap_and_samples_live_anchor() {
        let records = actual_plain_candidate_cap_log(3);
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "initial Move(Unit) waits for capacity then dispatches by live target identity: {validation:?}"
        );
        let dispatch = records
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.unit_id == Some(2)
                        && operation
                            .after
                            .movement_progress
                            .iter()
                            .any(|row| row.unit_id == 2)
                        && !operation
                            .before
                            .movement_progress
                            .iter()
                            .any(|row| row.unit_id == 2) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .expect("the pending Unit-target order eventually receives a spread pool");
        assert_eq!(dispatch.before.economy.tick, 2);
        let target_position = dispatch
            .before
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == 1)
            .map(|unit| bevy::math::Vec2::new(unit.pos.x, unit.pos.y))
            .unwrap();
        assert!(target_position.distance(bevy::math::Vec2::new(8.0, 8.0)) > 0.1);
        let progress = dispatch
            .after
            .movement_progress
            .iter()
            .find(|row| row.unit_id == 2)
            .unwrap();
        let pool = dispatch
            .after
            .movement_pools
            .iter()
            .find(|pool| pool.pool_id == progress.progress.pool_id)
            .unwrap();
        assert!(
            pool.point.distance(target_position) < 1.0e-5,
            "allocation samples Unit 1's live position at dispatch"
        );
        assert_eq!(
            unit_orders_for(&dispatch.after, 2)
                .current
                .as_ref()
                .map(|order| &order.target),
            Some(&turts_sim::OrderTargetSim::Unit(1)),
            "the activated current order retains its Unit reference"
        );
    }

    #[test]
    fn plain_candidate_promotion_counts_all_same_tick_candidates() {
        use std::collections::BTreeMap;

        let records = actual_plain_candidate_cap_log(0);
        let promotion = records
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation.unit_id == Some(2)
                        && operation
                            .after
                            .pending_movement_orders
                            .pending_member_counts
                            .contains_key(&2) =>
                {
                    Some(operation.clone())
                }
                _ => None,
            })
            .expect("the fixture contains a real promoted singleton");
        let mut candidate_ordinal = 0;
        let candidate = records
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::CommandBoundary(command)
                    if matches!(&command.input.kind,
                        turts_sim::CommandKind::Order(order)
                            if order.units == [2]
                                && order.queue == turts_sim::QueueMode::Replace
                                && order.group == 0) =>
                {
                    super::plain_candidate_from_command(
                        command,
                        &BTreeMap::new(),
                        &mut candidate_ordinal,
                    )
                    .map(|(_, candidate)| candidate)
                }
                _ => None,
            })
            .expect("the fixture candidate is reconstructed from accepted input");

        let mut synthetic = promotion.clone();
        let actor = synthetic
            .before
            .raw_units
            .iter()
            .find(|unit| unit.unit_id == 2)
            .cloned()
            .expect("the candidate actor remains live in the fixture");
        let pending_members: Vec<_> = (10_000..12_040).collect();
        for unit_id in &pending_members {
            let mut member = actor.clone();
            member.unit_id = *unit_id;
            member.owner_slot = 0;
            synthetic.before.raw_units.push(member);
        }
        let mut pending = turts_sim::orders::PendingMovementOrders::default();
        assert!(pending.queue(turts_sim::orders::PendingMovementOrder {
            slot: turts_sim::SlotId(0),
            accepted_tick: synthetic.before.economy.tick,
            seq: 1,
            group: 55,
            pool_id: 1,
            point: bevy::math::Vec2::new(20.0, 20.0),
            unit_ids: pending_members,
            order: None,
            member_orders: std::collections::BTreeMap::new(),
            plain: false,
        }));
        pending.next_slot = 0;
        synthetic.before.pending_movement_orders = pending;
        synthetic.before.movement_dispatch = turts_sim::orders::MovementDispatchState {
            tick: Some(synthetic.before.economy.tick),
            start_slot: 0,
            used: 0,
            cursor_advanced: true,
        };
        let mut history = BTreeMap::new();
        let mut last = None;
        for ordinal in 1..=10_u64 {
            let unit_id = 3000 + ordinal as u32;
            let mut candidate = candidate.clone();
            candidate.arrival_ordinal = ordinal;
            candidate.accepted_tick = synthetic.before.economy.tick;
            candidate.preceding_pool_id = 0;
            let mut member = actor.clone();
            member.unit_id = unit_id;
            member.owner_slot = 1;
            member.move_target = Some(turts_mod_api::WorldPos {
                x: candidate.point.x,
                y: candidate.point.y,
            });
            synthetic.before.raw_units.push(member);
            history.insert(unit_id, candidate.clone());
            if ordinal == 10 {
                last = Some(candidate);
            }
        }
        synthetic.before.raw_units.sort_by_key(|unit| unit.unit_id);
        let last = last.expect("the tenth candidate is the over-cap member");
        assert_eq!(
            synthetic.before.pending_movement_orders.queues[&0][0]
                .unit_ids
                .len(),
            2040
        );
        assert_eq!(
            synthetic
                .before
                .pending_movement_orders
                .pending_units
                .get(&0),
            Some(&2040)
        );
        assert_eq!(synthetic.before.movement_dispatch.used, 0);
        assert_eq!(
            synthetic
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == 3001)
                .unwrap()
                .owner_slot,
            1
        );
        assert_eq!(
            super::independent_plain_candidate_winners(&synthetic.before, &history, true),
            (3001..3009).collect::<Vec<_>>(),
            "the 2040-member head leaves room for exactly eight of ten candidates"
        );
        assert!(
            super::plain_candidate_lost_to_tick_budget(&synthetic, 3010, &last, &history),
            "the tenth candidate loses despite whole history: ordinal {}, target {:?}, pending {}, winners {:?}",
            last.arrival_ordinal,
            synthetic
                .before
                .raw_units
                .iter()
                .find(|unit| unit.unit_id == 3010)
                .and_then(|unit| unit.move_target.as_ref()),
            synthetic
                .before
                .pending_movement_orders
                .pending_member_counts
                .contains_key(&3010),
            super::independent_plain_candidate_winners(&synthetic.before, &history, true),
        );
        assert!(
            !super::plain_candidate_lost_to_tick_budget(
                &synthetic,
                3010,
                &last,
                &BTreeMap::from([(3010, last.clone())]),
            ),
            "ignoring the other nine accepted candidates would incorrectly promote this actor"
        );
    }

    #[test]
    fn validator_counts_direct_plain_winners_before_cohort_dispatch() {
        let records = automatic_move_log_with_commands(
            turts_sim::UnitOrders::default(),
            &[
                (2, bevy::math::Vec2::new(8.0, 12.0)),
                (3, bevy::math::Vec2::new(12.0, 8.0)),
            ],
            vec![
                audited_move_command(vec![1], bevy::math::Vec2::new(20.0, 20.0), 0, 1),
                audited_move_command(vec![2, 3], bevy::math::Vec2::new(30.0, 30.0), 77, 2),
            ],
            bevy::math::Vec2::new(8.0, 8.0),
            1,
        );
        let dispatch = records.iter().find_map(|record| match record {
            EconomyLogRecord::Operation(operation)
                if operation.unit_id == Some(2)
                    && operation
                        .after
                        .movement_progress
                        .iter()
                        .any(|row| row.unit_id == 2)
                    && operation.after.movement_dispatch.used > 0 =>
            {
                Some(operation)
            }
            _ => None,
        });
        let dispatch = dispatch.expect("the actual mixed command batch dispatches its cohort");
        assert_eq!(dispatch.after.movement_dispatch.used, 3);
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "replay accounts for the prior direct winner in the shared movement cap: {validation:?}"
        );

        let mut forged = records.clone();
        let operation = forged
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.operation_id == dispatch.operation_id =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        operation.after.movement_dispatch.used = 2;
        assert!(
            validate_records(&forged)
                .unwrap_err()
                .contains("movement dispatch"),
            "the replay rejects a forged shared-cap count that omits the direct winner"
        );
    }

    #[test]
    fn validator_reconciles_direct_winners_between_or_after_cohort_dispatches() {
        let interleaved = automatic_move_log_with_commands(
            turts_sim::UnitOrders::default(),
            &[
                (2, bevy::math::Vec2::new(8.0, 12.0)),
                (3, bevy::math::Vec2::new(12.0, 8.0)),
                (4, bevy::math::Vec2::new(12.0, 12.0)),
                (5, bevy::math::Vec2::new(16.0, 8.0)),
            ],
            vec![
                audited_move_command(vec![1, 2], bevy::math::Vec2::new(24.0, 24.0), 77, 1),
                audited_move_command(vec![3], bevy::math::Vec2::new(28.0, 24.0), 0, 2),
                audited_move_command(vec![4, 5], bevy::math::Vec2::new(32.0, 24.0), 88, 3),
            ],
            bevy::math::Vec2::new(8.0, 8.0),
            1,
        );
        let second_group = interleaved
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.unit_id == Some(4)
                        && operation
                            .after
                            .movement_progress
                            .iter()
                            .any(|row| row.unit_id == 4)
                        && operation.before.movement_dispatch.used == 3 =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .expect("the second cohort starts after the intervening direct winner");
        assert_eq!(second_group.after.movement_dispatch.used, 5);
        let validation = validate_records(&interleaved);
        assert!(
            validation.is_ok(),
            "replay accounts for an unrecorded direct winner between captured cohorts: {validation:?}"
        );
        let mut forged_interleaved = interleaved.clone();
        let operation = forged_interleaved
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.operation_id == second_group.operation_id =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        operation.before.movement_dispatch.used = 2;
        let forged_interleaved_error = validate_records(&forged_interleaved).unwrap_err();
        assert!(
            forged_interleaved_error.contains("direct-winner accounting mismatch"),
            "the replay rejects an inter-cohort before-state that omits the direct winner: {forged_interleaved_error}"
        );

        let ordinary_order = turts_sim::UnitOrders {
            current: Some(turts_sim::Order {
                order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
                behaviour: turts_mod_api::Behaviour::Move,
                target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(12.1, 8.0)),
                group: 31,
            }),
            ..Default::default()
        };
        let bridged_ordinary = automatic_move_log_with_pending_on_map(
            turts_sim::UnitOrders::default(),
            &[
                (2, bevy::math::Vec2::new(8.0, 12.0)),
                (3, bevy::math::Vec2::new(12.0, 8.0)),
                (4, bevy::math::Vec2::new(12.0, 12.0)),
                (5, bevy::math::Vec2::new(16.0, 8.0)),
                (6, bevy::math::Vec2::new(16.0, 12.0)),
                (9, bevy::math::Vec2::new(20.0, 8.0)),
            ],
            vec![
                audited_move_command(vec![1, 2], bevy::math::Vec2::new(24.0, 24.0), 77, 1),
                audited_move_command(vec![6], bevy::math::Vec2::new(28.0, 24.0), 0, 2),
                audited_move_command(vec![4, 5], bevy::math::Vec2::new(32.0, 24.0), 88, 3),
            ],
            bevy::math::Vec2::new(8.0, 8.0),
            1,
            bevy::math::Vec2::new(64.0, 64.0),
            0.5,
            &[(3, ordinary_order)],
            &[(3, bevy::math::Vec2::new(12.1, 8.0))],
            &[],
            Vec::new(),
            None,
            None,
            None,
            None,
        );
        let ordinary_operation = bridged_ordinary
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.unit_id == Some(3)
                        && unit_orders_for(&operation.before, 3)
                            .current
                            .as_ref()
                            .is_some_and(|order| {
                                order.target
                                    == turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(
                                        12.1, 8.0,
                                    ))
                            })
                        && unit_orders_for(&operation.after, 3).current.is_none() =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .expect("the completed prior Move records its ordinary completion");
        assert!(ordinary_operation.before.movement_dispatch.used >= 3);
        assert_eq!(
            ordinary_operation.before.movement_dispatch.used,
            ordinary_operation.after.movement_dispatch.used
        );
        let ordinary_validation = validate_records(&bridged_ordinary);
        assert!(
            ordinary_validation.is_ok(),
            "the direct winner is reconciled before the ordinary follow-refresh operation: {ordinary_validation:?}"
        );
        let mut forged_ordinary = bridged_ordinary.clone();
        let ordinary = forged_ordinary
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.operation_id == ordinary_operation.operation_id =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        ordinary.before.movement_dispatch.used = 2;
        let forged_ordinary_error = validate_records(&forged_ordinary).unwrap_err();
        assert!(
            forged_ordinary_error.contains("discontinuous"),
            "the ordinary-operation bridge remains tied to the preceding exact snapshot: {forged_ordinary_error}"
        );

        let prior_cohort = audited_move_command(vec![1], bevy::math::Vec2::new(24.0, 24.0), 77, 1);
        let later_candidate =
            audited_move_command(vec![2], bevy::math::Vec2::new(28.0, 24.0), 0, 2);
        let later_tick_plain = automatic_move_log_with_pending_on_map(
            turts_sim::UnitOrders::default(),
            &[(2, bevy::math::Vec2::new(12.0, 8.0))],
            vec![prior_cohort],
            bevy::math::Vec2::new(8.0, 8.0),
            2,
            bevy::math::Vec2::new(64.0, 64.0),
            0.5,
            &[],
            &[],
            &[],
            vec![later_candidate],
            None,
            None,
            None,
            None,
        );
        let later_tick_state = later_tick_plain
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Tick { tick: 3, state, .. } => Some(state),
                _ => None,
            })
            .expect("the later direct singleton has a Tick 3 result");
        assert_eq!(later_tick_state.movement_dispatch.tick, Some(3));
        assert_eq!(later_tick_state.movement_dispatch.used, 1);
        let later_tick_validation = validate_records(&later_tick_plain);
        assert!(
            later_tick_validation.is_ok(),
            "a direct singleton after a prior cohort is accounted on the next tick: {later_tick_validation:?}"
        );
        let mut forged_later_tick = later_tick_plain.clone();
        let tick = forged_later_tick
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Tick { tick: 3, state, .. } => Some(state),
                _ => None,
            })
            .unwrap();
        tick.movement_dispatch.used = 0;
        let forged_later_tick_error = validate_records(&forged_later_tick).unwrap_err();
        assert!(
            forged_later_tick_error.contains("direct-winner accounting mismatch"),
            "the later-tick bridge rejects a candidate omitted from the shared budget: {forged_later_tick_error}"
        );

        let mut slot_one_first =
            audited_move_command(vec![1], bevy::math::Vec2::new(24.0, 24.0), 77, 1);
        slot_one_first.slot = turts_sim::SlotId(1);
        let mut slot_one_second =
            audited_move_command(vec![2], bevy::math::Vec2::new(28.0, 24.0), 88, 2);
        slot_one_second.slot = turts_sim::SlotId(1);
        let mut slot_two_candidate =
            audited_move_command(vec![3], bevy::math::Vec2::new(32.0, 24.0), 0, 3);
        slot_two_candidate.slot = turts_sim::SlotId(2);
        let cross_slot = automatic_move_log_with_pending_on_map(
            turts_sim::UnitOrders::default(),
            &[
                (2, bevy::math::Vec2::new(12.0, 8.0)),
                (3, bevy::math::Vec2::new(12.0, 12.0)),
            ],
            vec![slot_one_first, slot_one_second, slot_two_candidate],
            bevy::math::Vec2::new(8.0, 8.0),
            1,
            bevy::math::Vec2::new(64.0, 64.0),
            0.5,
            &[],
            &[],
            &[(1, 1), (2, 1), (3, 2)],
            Vec::new(),
            None,
            None,
            None,
            None,
        );
        let slot_one_second_dispatch = cross_slot
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.unit_id == Some(2)
                        && operation
                            .after
                            .movement_progress
                            .iter()
                            .any(|row| row.unit_id == 2) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .expect("the second slot-one cohort dispatch is captured");
        assert_eq!(
            slot_one_second_dispatch.before.movement_dispatch.start_slot,
            1
        );
        assert_eq!(slot_one_second_dispatch.before.movement_dispatch.used, 1);
        assert_eq!(slot_one_second_dispatch.after.movement_dispatch.used, 2);
        let cross_slot_final = cross_slot
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Tick { tick: 2, state, .. } => Some(state),
                _ => None,
            })
            .unwrap();
        assert_eq!(cross_slot_final.movement_dispatch.used, 3);
        let cross_slot_validation = validate_records(&cross_slot);
        assert!(
            cross_slot_validation.is_ok(),
            "an active tick reuses its true start slot while processing another slot's candidate: {cross_slot_validation:?}"
        );

        let trailing = automatic_move_log_with_commands(
            turts_sim::UnitOrders::default(),
            &[
                (2, bevy::math::Vec2::new(8.0, 12.0)),
                (3, bevy::math::Vec2::new(12.0, 8.0)),
            ],
            vec![
                audited_move_command(vec![1, 2], bevy::math::Vec2::new(24.0, 24.0), 77, 1),
                audited_move_command(vec![3], bevy::math::Vec2::new(28.0, 24.0), 0, 2),
            ],
            bevy::math::Vec2::new(8.0, 8.0),
            1,
        );
        let terminal_state = trailing
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Tick { state, .. } if state.movement_dispatch.used == 3 => {
                    Some(state)
                }
                _ => None,
            })
            .expect("the Tick record includes the trailing direct winner");
        let validation = validate_records(&trailing);
        assert!(
            validation.is_ok(),
            "replay accounts for an unrecorded direct winner after the final cohort: {validation:?}"
        );
        let mut forged_trailing = trailing.clone();
        let state = forged_trailing
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Tick { state, .. }
                    if state.movement_dispatch.tick == terminal_state.movement_dispatch.tick =>
                {
                    Some(state)
                }
                _ => None,
            })
            .unwrap();
        state.movement_dispatch.used = 2;
        assert!(
            validate_records(&forged_trailing)
                .unwrap_err()
                .contains("direct-winner accounting mismatch"),
            "the Tick bridge rejects a trailing direct winner omitted from the cap count"
        );
    }

    #[test]
    fn validator_rejects_premature_direct_grants_inside_legacy_and_modern_command_spans() {
        for (label, mut records, is_legacy) in [
            (
                "legacy MoveTo boundary",
                actual_plain_candidate_cap_log(2),
                true,
            ),
            (
                "modern Order span",
                actual_plain_candidate_cap_log(0),
                false,
            ),
        ] {
            let command_id = records
                .iter()
                .find_map(|record| match record {
                    EconomyLogRecord::CommandBoundary(command)
                        if if is_legacy {
                            matches!(command.input.kind, turts_sim::CommandKind::MoveTo { .. })
                        } else {
                            matches!(command.input.kind, turts_sim::CommandKind::Order(_))
                        } =>
                    {
                        Some(command.operation_id)
                    }
                    _ => None,
                })
                .expect("the command boundary is recorded");
            let operation = records
                .iter_mut()
                .find_map(|record| match record {
                    EconomyLogRecord::Operation(operation)
                        if operation.operation_id == command_id =>
                    {
                        Some(operation)
                    }
                    _ => None,
                })
                .expect("the command has its captured operation start");
            assert_eq!(operation.before.movement_dispatch.used, 2047);
            operation.after.movement_dispatch.used += 1;
            let error = validate_records(&records).expect_err(label);
            let rejected_at_boundary = if is_legacy {
                error.contains("command/operation state mismatch")
            } else {
                error.contains("changed scheduler or movement pool state")
            };
            assert!(
                rejected_at_boundary,
                "a direct winner cannot be granted inside the {label}: {error}"
            );
        }
    }

    #[test]
    fn validator_does_not_reconcile_winners_before_later_legacy_or_modern_commands() {
        for (action, is_legacy) in [(9, false), (10, true)] {
            let records = actual_plain_candidate_cap_log(action);
            let validation = validate_records(&records);
            assert!(
                validation.is_ok(),
                "accepted candidate remains ungranted until Orders dispatch during command span {action}: {validation:?}"
            );
            let command = records
                .iter()
                .find_map(|record| match record {
                    EconomyLogRecord::CommandBoundary(command)
                        if if is_legacy {
                            matches!(command.input.kind, turts_sim::CommandKind::MoveTo { .. })
                        } else {
                            matches!(&command.input.kind,
                                turts_sim::CommandKind::Order(order)
                                    if order.units == [1] && order.queue == turts_sim::QueueMode::Append)
                        } =>
                    {
                        Some(command)
                    }
                    _ => None,
                })
                .expect("the later command boundary is present");
            let operation = records
                .iter()
                .find_map(|record| match record {
                    EconomyLogRecord::Operation(operation)
                        if operation.operation_id == command.operation_id =>
                    {
                        Some(operation)
                    }
                    _ => None,
                })
                .expect("the later command has an operation start");
            if !is_legacy {
                assert_eq!(
                    operation.phase,
                    turts_sim::economy::transaction::AuditPhase::Orders,
                    "the modern command has a captured Orders operation"
                );
            }
            assert!(
                operation
                    .before
                    .pending_movement_orders
                    .pending_member_counts
                    .contains_key(&1)
            );
            assert_eq!(operation.before.movement_dispatch.used, 2046);
            assert_eq!(
                operation.after.movement_dispatch.used, operation.before.movement_dispatch.used,
                "command operations do not grant an earlier candidate"
            );
        }
    }

    #[test]
    fn validator_rejects_premature_grant_in_modern_command_before_state() {
        let mut records = actual_plain_candidate_cap_log(11);
        assert!(validate_records(&records).is_ok());
        let command_index = records
            .iter()
            .position(|record| {
                matches!(record,
                EconomyLogRecord::CommandBoundary(command)
                    if matches!(&command.input.kind,
                        turts_sim::CommandKind::Order(order)
                            if order.units == [1] && order.queue == turts_sim::QueueMode::Append))
            })
            .expect("the later modern command is present");
        let command_id = match &records[command_index] {
            EconomyLogRecord::CommandBoundary(command) => command.operation_id,
            _ => unreachable!(),
        };
        let operation_index = records
            .iter()
            .position(|record| {
                matches!(record,
                EconomyLogRecord::Operation(operation)
                    if operation.operation_id == command_id)
            })
            .expect("the modern command operation is present");
        let operation = match &records[operation_index] {
            EconomyLogRecord::Operation(operation) => operation,
            _ => unreachable!(),
        };
        assert_eq!(
            operation.phase,
            turts_sim::economy::transaction::AuditPhase::Orders
        );
        assert_eq!(operation.before.movement_dispatch.used, 2047);
        assert!(operation.before.pending_movement_orders.queues.is_empty());

        let grant = |state: &mut AuditState| {
            state.movement_dispatch.used = 2048;
            state.movement_dispatch.cursor_advanced = true;
            state.pending_movement_orders.next_slot = 1;
        };
        match &mut records[command_index] {
            EconomyLogRecord::CommandBoundary(command) => {
                grant(&mut command.before);
                grant(&mut command.after);
            }
            _ => unreachable!(),
        }
        match &mut records[operation_index] {
            EconomyLogRecord::Operation(operation) => {
                grant(&mut operation.before);
                grant(&mut operation.after);
            }
            _ => unreachable!(),
        }
        records.truncate(operation_index + 1);
        let error = validate_records(&records).expect_err("grant before accepted command");
        assert!(
            error.contains("orders operation before snapshot is discontinuous"),
            "the command boundary must reject a scheduler grant before its operation: {error}"
        );
    }

    #[test]
    fn validator_replays_replace_admission_and_appends_behind_pending_move() {
        use std::collections::VecDeque;

        let gather = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
            behaviour: turts_mod_api::Behaviour::Gather,
            target: turts_sim::OrderTargetSim::Node(turts_sim::NodeId(1)),
            group: 2,
        };
        let old_future = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(20.0, 20.0)),
            group: 3,
        };
        let prior_orders = turts_sim::UnitOrders {
            current: Some(gather.clone()),
            queue: VecDeque::from([old_future.clone()]),
            ..Default::default()
        };
        let extra_orders = [(2, prior_orders.clone())];
        let mut append = audited_move_command_with_queue(
            (1..=40).collect(),
            bevy::math::Vec2::new(45.0, 30.0),
            40,
            2,
            turts_sim::QueueMode::Append,
        );
        if let turts_sim::CommandKind::Order(order) = &mut append.kind {
            order.target = turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(52.0, 30.0));
        }
        let records = automatic_move_log_with_commands_on_map(
            prior_orders.clone(),
            &(2..=40)
                .map(|id| {
                    (
                        id,
                        bevy::math::Vec2::new(
                            10.0 + 1.2 * (id % 8) as f32,
                            10.0 + 1.2 * (id / 8) as f32,
                        ),
                    )
                })
                .collect::<Vec<_>>(),
            vec![
                audited_move_command((1..=40).collect(), bevy::math::Vec2::new(40.0, 30.0), 40, 1),
                append,
                audited_move_command((1..=40).collect(), bevy::math::Vec2::new(46.0, 30.0), 40, 3),
                audited_move_command_with_queue(
                    (1..=40).collect(),
                    bevy::math::Vec2::new(55.0, 30.0),
                    40,
                    4,
                    turts_sim::QueueMode::Append,
                ),
            ],
            bevy::math::Vec2::new(10.0, 10.0),
            5,
            bevy::math::Vec2::new(64.0, 64.0),
            0.5,
            &extra_orders,
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "replacement admission, pending Append, replacement supersession, and dispatch validate: {validation:?}"
        );

        let command_afters: Vec<_> = records
            .iter()
            .filter_map(|record| match record {
                EconomyLogRecord::CommandBoundary(command) => Some(&command.after),
                _ => None,
            })
            .collect();
        assert_eq!(command_afters.len(), 4);
        for unit_id in [1, 2] {
            let first = super::unit_orders_for(command_afters[0], unit_id);
            assert_eq!(first.current, Some(gather.clone()));
            assert!(
                first.queue.is_empty(),
                "old queued order is canceled at admission"
            );
            let appended = super::unit_orders_for(command_afters[1], unit_id);
            assert_eq!(appended.current, Some(gather.clone()));
            assert_eq!(appended.queue.len(), 1);
            assert_eq!(
                appended.queue[0].target,
                turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(52.0, 30.0))
            );
            assert!(
                super::unit_orders_for(command_afters[2], unit_id)
                    .queue
                    .is_empty()
            );
            assert_eq!(
                super::unit_orders_for(command_afters[3], unit_id)
                    .queue
                    .len(),
                1
            );
        }
        let dispatched = records
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation
                            .after
                            .movement_progress
                            .iter()
                            .any(|row| row.unit_id == 1)
                        && super::unit_orders_for(&operation.after, 1)
                            .current
                            .as_ref()
                            .is_some_and(|order| {
                                order.target
                                    == turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(
                                        46.0, 30.0,
                                    ))
                            }) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .expect("latest replacement order dispatch is captured");
        assert_eq!(super::unit_orders_for(&dispatched.after, 1).queue.len(), 1);
        let admission_id = records
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::CommandBoundary(command) if command.input.seq == 1 => {
                    Some(command.operation_id)
                }
                _ => None,
            })
            .unwrap();
        let mut forged_old_queue = records.clone();
        let admission = forged_old_queue
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.operation_id == admission_id =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        admission
            .after
            .unit_orders
            .iter_mut()
            .find(|entry| entry.unit_id == 1)
            .unwrap()
            .orders
            .queue
            .push_back(old_future);
        assert!(
            validate_records(&forged_old_queue)
                .unwrap_err()
                .contains("deferred Replace Move admission for unit 1"),
            "replay names a replacement admission that retains canceled future orders"
        );
        let mut lost_append = records.clone();
        let forged = lost_append
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.operation_id == dispatched.operation_id =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        forged
            .after
            .unit_orders
            .iter_mut()
            .find(|entry| entry.unit_id == 1)
            .unwrap()
            .orders
            .queue
            .clear();
        assert!(
            validate_records(&lost_append)
                .unwrap_err()
                .contains("movement dispatch for unit 1 differs"),
            "replay names a dispatch that loses a preserved pending Append"
        );
    }

    #[test]
    fn validator_models_group_zero_unit_move_as_tracked_replacement() {
        use turts_sim::{CommandKind, OrderCommand, OrderTargetSim, QueueMode};

        let move_id = turts_mod_api::ContentId::parse("fixture:move").unwrap();
        let command = turts_sim::Command {
            slot: turts_sim::SlotId(0),
            seq: 1,
            kind: CommandKind::Order(Box::new(OrderCommand {
                order: move_id.clone(),
                behaviour: turts_mod_api::Behaviour::Move,
                units: vec![1],
                target_kind: turts_mod_api::TargetKind::PointOrUnit,
                policy: Some(turts_sim::OrderPolicyAudit {
                    id: move_id,
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_mod_api::TargetKind::PointOrUnit,
                    fire: None,
                    engage: None,
                    units: vec![],
                    queue_depth: 16,
                    unit_capabilities: vec![turts_sim::OrderUnitCapabilitiesAudit {
                        terrain_worker: false,
                        cargo_unloader: false,
                        unit: "fixture:walker".into(),
                        movement: true,
                        weapon: false,
                        gatherer: false,
                        producer: false,
                        research: false,
                        removable: false,
                        toggleable: false,
                    }],
                }),
                target: OrderTargetSim::Unit(2),
                queue: QueueMode::Replace,
                group: 0,
                allowed_units: vec![],
                queue_depth: 16,
            })),
        };
        let records = automatic_move_log(
            turts_sim::UnitOrders {
                current: Some(turts_sim::Order {
                    order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: OrderTargetSim::Point(bevy::math::Vec2::new(7.0, 2.0)),
                    group: 1,
                }),
                queue: std::collections::VecDeque::from([turts_sim::Order {
                    order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: OrderTargetSim::Point(bevy::math::Vec2::new(8.0, 2.0)),
                    group: 1,
                }]),
                ..Default::default()
            },
            &[(2, bevy::math::Vec2::new(10.0, 2.0))],
            Some(command),
        );
        assert!(
            validate_records(&records).is_ok(),
            "group-zero Move(Unit) must replace prior state with tracked follow behavior: {:?}",
            validate_records(&records).err()
        );

        let mut forged = records;
        let forged_after = {
            let order_operation = forged
                .iter_mut()
                .find_map(|record| match record {
                    EconomyLogRecord::Operation(operation)
                        if operation.phase
                            == turts_sim::economy::transaction::AuditPhase::Orders
                            && operation.unit_id == Some(1) =>
                    {
                        Some(operation)
                    }
                    _ => None,
                })
                .unwrap();
            order_operation
                .after
                .unit_orders
                .iter_mut()
                .find(|orders| orders.unit_id == 1)
                .unwrap()
                .orders = Default::default();
            order_operation.after.clone()
        };
        if let Some(boundary) = forged.iter_mut().find_map(|record| match record {
            EconomyLogRecord::CommandBoundary(boundary) => Some(boundary),
            _ => None,
        }) {
            boundary.after = forged_after;
        }
        assert!(
            validate_records(&forged).is_err(),
            "group-zero Move(Unit) cannot discard its tracked follow state"
        );
    }

    #[test]
    fn validator_replays_atomic_no_primary_slot_failure_for_every_member() {
        let members = vec![
            (2, bevy::math::Vec2::new(0.5, 1.5)),
            (3, bevy::math::Vec2::new(1.5, 0.5)),
        ];
        let command = audited_move_command(vec![1, 2, 3], bevy::math::Vec2::new(1.5, 1.5), 1, 1);
        let records = automatic_move_log_with_commands_on_map(
            turts_sim::UnitOrders::default(),
            &members,
            vec![command],
            bevy::math::Vec2::new(0.5, 0.5),
            1,
            bevy::math::Vec2::new(2.0, 2.0),
            0.5,
            &[],
        );
        let failures: Vec<_> = records
            .iter()
            .filter_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders =>
                {
                    operation.after.unit_orders.iter().find_map(|entry| {
                        (Some(entry.unit_id) == operation.unit_id
                            && entry.orders.last_failure.as_ref().is_some_and(|failure| {
                                failure.reason == turts_sim::RejectReason::Blocked
                            }))
                        .then_some((entry.unit_id, operation))
                    })
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            failures
                .iter()
                .map(|(unit_id, _)| *unit_id)
                .collect::<Vec<_>>(),
            vec![1, 2, 3],
            "each member receives the blocked failure"
        );
        assert!(
            validate_records(&records).is_ok(),
            "the independent validator replays atomic pool failure: {:?}",
            validate_records(&records).err()
        );

        let mut missing_member_failure = records.clone();
        let failure = missing_member_failure
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.unit_id == Some(2)
                        && operation.after.unit_orders.iter().any(|entry| {
                            entry.unit_id == 2
                                && entry.orders.last_failure.as_ref().is_some_and(|failure| {
                                    failure.reason == turts_sim::RejectReason::Blocked
                                })
                        }) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        failure.after.unit_orders.retain(|entry| entry.unit_id != 2);
        assert!(
            validate_records(&missing_member_failure).is_err(),
            "a member without the accepted failure is rejected"
        );

        let mut partial_move = records;
        let failure = partial_move
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.unit_id == Some(1)
                        && operation.after.unit_orders.iter().any(|entry| {
                            entry.unit_id == 1
                                && entry.orders.last_failure.as_ref().is_some_and(|failure| {
                                    failure.reason == turts_sim::RejectReason::Blocked
                                })
                        }) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        failure
            .after
            .raw_units
            .iter_mut()
            .find(|unit| unit.unit_id == 1)
            .unwrap()
            .pos
            .x += 0.25;
        assert!(
            validate_records(&partial_move).is_err(),
            "a partial member move during atomic allocation failure is rejected"
        );
    }

    #[test]
    fn validator_replays_rate_limited_queued_move_failure_and_continuation() {
        use turts_sim::orders::PendingMovementOrder;

        let mut before = one_moving_unit_state();
        before.raw_units[0].move_target = Some(WorldPos { x: 30.0, y: 30.0 });
        let move_order = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(30.0, 30.0)),
            group: 77,
        };
        let mut orders = turts_sim::UnitOrders {
            repair_stopped: false,

            acquired: None,
            rally: None,
            rally_node: None,
            current: Some(move_order.clone()),
            queue: std::collections::VecDeque::from([turts_sim::Order {
                order: turts_mod_api::ContentId::parse("fixture:hold").unwrap(),
                behaviour: turts_mod_api::Behaviour::Hold,
                target: turts_sim::OrderTargetSim::None,
                group: 0,
            }]),
            last_failure: None,
        };
        store_audited_unit_orders(&mut before, 1, orders.clone());
        let ids: Vec<_> = (1000..17_384).collect();
        let mut pending = turts_sim::orders::PendingMovementOrders::default();
        assert!(pending.queue(PendingMovementOrder {
            slot: turts_sim::SlotId(0),
            accepted_tick: 0,
            seq: 1000,
            group: 3,
            pool_id: 0,
            point: bevy::math::Vec2::new(40.0, 40.0),
            unit_ids: ids,
            order: None,
            member_orders: Default::default(),
            plain: false,
        }));
        before.pending_movement_orders = pending;

        let mut after = before.clone();
        set_audit_move_target(&mut after, 1, None).unwrap();
        let failure = turts_sim::OrderFailure {
            order: move_order.order.clone(),
            reason: turts_sim::RejectReason::RateLimited,
            tick: before.economy.tick,
        };
        orders.current = None;
        orders.last_failure = Some(failure);
        start_next_audited_order(&mut after, 1, &mut orders).unwrap();
        store_audited_unit_orders(&mut after, 1, orders);
        let operation = turts_sim::OperationAudit {
            operation_id: 1,
            phase: turts_sim::economy::transaction::AuditPhase::Orders,
            unit_id: Some(1),
            before: before.clone(),
            after: after.clone(),
            events: vec![],
        };
        let span = queued_capacity_failure_span(&operation)
            .unwrap()
            .expect("the original full-cap request forms a one-unit refusal span");
        assert!(
            validate_queued_movement_capacity_failure(
                &operation,
                1,
                &move_order,
                span.slot,
                span.group,
                span.pending_units,
                span.unit_ids.len(),
            )
            .is_ok(),
            "valid cap refusal must retain the pending queue and start the next order"
        );

        let mut partial = operation;
        partial.after.raw_units[0].move_target = Some(WorldPos { x: 30.0, y: 30.0 });
        let error = validate_queued_movement_capacity_failure(
            &partial,
            1,
            &move_order,
            span.slot,
            span.group,
            span.pending_units,
            span.unit_ids.len(),
        )
        .unwrap_err();
        assert!(
            error.contains("independent atomic failure and queue-continuation transition"),
            "replay must reject a partially cleared failure: {error}"
        );
    }

    #[test]
    fn validator_replays_rate_limited_attack_move_with_mixed_group_members() {
        use turts_sim::orders::PendingMovementOrder;

        let mut before = one_moving_unit_state();
        before.raw_units[0].move_target = Some(WorldPos { x: 30.0, y: 30.0 });
        let attack = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:rush").unwrap(),
            behaviour: turts_mod_api::Behaviour::Attack,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(30.0, 30.0)),
            group: 77,
        };
        let move_order = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(30.0, 30.0)),
            group: 77,
        };
        before.raw_units.push(RawUnitAudit {
            unit_id: 2,
            owner_slot: 0,
            unit_type: 0,
            pos: WorldPos { x: 4.0, y: 2.0 },
            move_target: Some(WorldPos { x: 30.0, y: 30.0 }),
        });
        before.units.push(turts_sim::UnitView {
            unit_id: 2,
            content_id: "fixture:walker".into(),
            owner_slot: 0,
            pos: WorldPos { x: 4.0, y: 2.0 },
        });
        before.raw_units.sort_by_key(|unit| unit.unit_id);
        before.units.sort_by_key(|unit| unit.unit_id);
        store_audited_unit_orders(
            &mut before,
            1,
            turts_sim::UnitOrders {
                current: Some(attack.clone()),
                ..Default::default()
            },
        );
        store_audited_unit_orders(
            &mut before,
            2,
            turts_sim::UnitOrders {
                current: Some(move_order),
                ..Default::default()
            },
        );
        let mut pending = turts_sim::orders::PendingMovementOrders::default();
        assert!(pending.queue(PendingMovementOrder {
            slot: turts_sim::SlotId(0),
            accepted_tick: 0,
            seq: 1000,
            group: 3,
            pool_id: 0,
            point: bevy::math::Vec2::new(40.0, 40.0),
            unit_ids: (1000..17_384).collect(),
            order: None,
            member_orders: Default::default(),
            plain: false,
        }));
        before.pending_movement_orders = pending;

        let mut after = before.clone();
        set_audit_move_target(&mut after, 1, None).unwrap();
        let mut failed_orders = unit_orders_for(&after, 1);
        failed_orders.current = None;
        failed_orders.last_failure = Some(turts_sim::OrderFailure {
            order: attack.order.clone(),
            reason: turts_sim::RejectReason::RateLimited,
            tick: before.economy.tick,
        });
        store_audited_unit_orders(&mut after, 1, failed_orders);
        let operation = turts_sim::OperationAudit {
            operation_id: 1,
            phase: turts_sim::economy::transaction::AuditPhase::Orders,
            unit_id: Some(1),
            before,
            after,
            events: vec![],
        };
        let span = queued_capacity_failure_span(&operation)
            .unwrap()
            .expect("Attack Point group has a complete atomic capacity-failure span");
        assert_eq!(span.unit_ids, vec![1, 2]);
        assert_eq!(
            span.member_orders[&1].behaviour,
            turts_mod_api::Behaviour::Attack
        );
        assert_eq!(
            span.member_orders[&2].behaviour,
            turts_mod_api::Behaviour::Move
        );
        assert!(
            validate_queued_movement_capacity_failure(
                &operation,
                1,
                &attack,
                span.slot,
                span.group,
                span.pending_units,
                span.unit_ids.len(),
            )
            .is_ok()
        );
    }

    #[test]
    fn validator_keeps_original_group_size_for_vacancy_one_refusal_span() {
        use turts_sim::orders::PendingMovementOrder;

        let mut before = one_moving_unit_state();
        before.raw_units[0].move_target = Some(WorldPos { x: 30.0, y: 30.0 });
        let order_a = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:move-a").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(30.0, 30.0)),
            group: 77,
        };
        let order_b = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:move-b").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(31.0, 30.0)),
            group: 77,
        };
        before.raw_units.push(RawUnitAudit {
            unit_id: 2,
            owner_slot: 0,
            unit_type: 0,
            pos: WorldPos { x: 4.0, y: 2.0 },
            move_target: Some(WorldPos { x: 31.0, y: 30.0 }),
        });
        before.raw_units.push(RawUnitAudit {
            unit_id: 3,
            owner_slot: 0,
            unit_type: 0,
            pos: WorldPos { x: 6.0, y: 2.0 },
            move_target: Some(WorldPos { x: 32.0, y: 30.0 }),
        });
        before.units.push(turts_sim::UnitView {
            unit_id: 2,
            content_id: "fixture:walker".into(),
            owner_slot: 0,
            pos: WorldPos { x: 4.0, y: 2.0 },
        });
        before.units.push(turts_sim::UnitView {
            unit_id: 3,
            content_id: "fixture:walker".into(),
            owner_slot: 0,
            pos: WorldPos { x: 6.0, y: 2.0 },
        });
        store_audited_unit_orders(
            &mut before,
            1,
            turts_sim::UnitOrders {
                current: Some(order_a.clone()),
                ..Default::default()
            },
        );
        store_audited_unit_orders(
            &mut before,
            2,
            turts_sim::UnitOrders {
                current: Some(order_b.clone()),
                ..Default::default()
            },
        );
        let order_pending = turts_sim::Order {
            order: turts_mod_api::ContentId::parse("fixture:move-pending").unwrap(),
            behaviour: turts_mod_api::Behaviour::Move,
            target: turts_sim::OrderTargetSim::Point(bevy::math::Vec2::new(32.0, 30.0)),
            group: 77,
        };
        store_audited_unit_orders(
            &mut before,
            3,
            turts_sim::UnitOrders {
                current: Some(order_pending.clone()),
                ..Default::default()
            },
        );
        let mut pending = turts_sim::orders::PendingMovementOrders::default();
        assert!(pending.queue(PendingMovementOrder {
            slot: turts_sim::SlotId(0),
            accepted_tick: 0,
            seq: 1000,
            group: 3,
            pool_id: 0,
            point: bevy::math::Vec2::new(40.0, 40.0),
            unit_ids: (1000..17_382).collect(),
            order: None,
            member_orders: Default::default(),
            plain: false,
        }));
        assert_eq!(pending.pending_units.get(&0), Some(&16_382));
        assert!(pending.queue(PendingMovementOrder {
            slot: turts_sim::SlotId(0),
            accepted_tick: 0,
            seq: 2000,
            group: 88,
            pool_id: 2,
            point: bevy::math::Vec2::new(32.0, 30.0),
            unit_ids: vec![3],
            order: Some(order_pending.clone()),
            member_orders: [(3, order_pending)].into_iter().collect(),
            plain: false,
        }));
        assert_eq!(pending.pending_units.get(&0), Some(&16_383));
        before.pending_movement_orders = pending;

        let blocked_after = |state: &AuditState, unit_id: u32, order: &turts_sim::Order| {
            let mut after = state.clone();
            set_audit_move_target(&mut after, unit_id, None).unwrap();
            let mut orders = unit_orders_for(&after, unit_id);
            orders.current = None;
            orders.last_failure = Some(turts_sim::OrderFailure {
                order: order.order.clone(),
                reason: turts_sim::RejectReason::RateLimited,
                tick: state.economy.tick,
            });
            store_audited_unit_orders(&mut after, unit_id, orders);
            after
        };
        let after_first = blocked_after(&before, 1, &order_a);
        let after_second = blocked_after(&after_first, 2, &order_b);
        let record = |operation_id, unit_id, before, after| {
            EconomyLogRecord::Operation(turts_sim::OperationAudit {
                operation_id,
                phase: turts_sim::economy::transaction::AuditPhase::Orders,
                unit_id: Some(unit_id),
                before,
                after,
                events: vec![],
            })
        };
        let records = vec![
            EconomyLogRecord::Initial(before.clone()),
            record(1, 1, before.clone(), after_first.clone()),
            record(2, 2, after_first.clone(), after_second),
        ];
        assert!(
            validate_records(&records).is_ok(),
            "pending=16383 plus the original two-member group must replay as a complete atomic refusal"
        );

        let incomplete = records[..2].to_vec();
        let error = validate_records(&incomplete).unwrap_err();
        assert!(
            error.contains("queued capacity-failure span omitted group members"),
            "a missing second member operation must fail the span: {error}"
        );
        let mut reordered = records;
        if let EconomyLogRecord::Operation(operation) = &mut reordered[2] {
            operation.unit_id = Some(1);
        }
        let error = validate_records(&reordered).unwrap_err();
        assert!(
            error.contains("expected unit 2"),
            "a repeated or reordered member must fail the span: {error}"
        );
    }

    #[test]
    fn validator_replays_all_and_partial_dead_member_prunes_before_spreading() {
        let all_dead = actual_pending_dead_member_prune_log(&[1, 2, 3]);
        assert_eq!(
            all_dead
                .iter()
                .filter(
                    |record| matches!(record, EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation.unit_id.is_none())
                )
                .count(),
            1,
            "all-dead head removal is captured as one subjectless Orders operation"
        );
        assert!(
            validate_records(&all_dead).is_ok(),
            "all-dead pending head is independently removed: {:?}",
            validate_records(&all_dead).err()
        );
        let all_dead_end = all_dead.iter().rev().find_map(|record| match record {
            EconomyLogRecord::Tick { state, .. } => Some(state),
            _ => None,
        });
        assert!(all_dead_end.is_some_and(|state| {
            state.pending_movement_orders.queues.is_empty()
                && state
                    .pending_movement_orders
                    .pending_units
                    .values()
                    .all(|count| *count == 0)
                && state
                    .pending_movement_orders
                    .pending_member_counts
                    .is_empty()
        }));

        let partial = actual_pending_dead_member_prune_log(&[2]);
        assert!(
            validate_records(&partial).is_ok(),
            "partial-death head is pruned, then surviving units spread: {:?}",
            validate_records(&partial).err()
        );
        let partial_end = partial.iter().rev().find_map(|record| match record {
            EconomyLogRecord::Tick { state, .. } => Some(state),
            _ => None,
        });
        let partial_end = partial_end.unwrap();
        assert_eq!(
            partial_end
                .raw_units
                .iter()
                .map(|unit| unit.unit_id)
                .collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert_eq!(partial_end.movement_progress.len(), 2);
        assert!(partial_end.pending_movement_orders.queues.is_empty());
        assert!(
            partial_end
                .pending_movement_orders
                .pending_member_counts
                .is_empty()
        );

        let mut forged_live_prune = partial;
        let prune = forged_live_prune
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation.unit_id.is_none() =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        let pending = &mut prune.after.pending_movement_orders;
        pending
            .queues
            .get_mut(&0)
            .unwrap()
            .front_mut()
            .unwrap()
            .unit_ids = vec![3];
        pending.pending_units.insert(0, 1);
        pending.pending_member_counts.remove(&1);
        assert!(
            validate_records(&forged_live_prune)
                .unwrap_err()
                .contains("pending-member prune changed unrelated state"),
            "a live ID cannot be removed by a dead-member prune"
        );

        let rotated = actual_rotated_dead_member_prune_log();
        let rotated_validation = validate_records(&rotated);
        assert!(
            rotated_validation.is_ok(),
            "rotated slot-one dead head prunes before the later live slot-zero head: {rotated_validation:?}"
        );
        let subjectless = rotated
            .iter()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation.unit_id.is_none() =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .expect("rotated dead head removal is captured");
        assert_eq!(
            subjectless.after.pending_movement_orders.queues[&0]
                .front()
                .unwrap()
                .unit_ids,
            vec![1],
            "the live slot-zero head remains unchanged by slot-one pruning"
        );
    }

    #[test]
    fn validator_accepts_real_queued_gather_activation_and_depletion() {
        let records = actual_queued_gather_log();
        let order_operations = records
            .iter()
            .filter_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let final_tick = records.iter().rev().find_map(|record| match record {
            EconomyLogRecord::Tick { state, .. } => Some(state),
            _ => None,
        });
        let final_status = final_tick.map(|state| {
            (
                state.economy.tick,
                state
                    .raw_units
                    .first()
                    .map(|unit| (unit.pos, unit.move_target)),
                state
                    .raw_orders
                    .first()
                    .map(|order| (order.stage, order.node)),
                state.nodes.first().map(|node| node.remaining),
            )
        });
        assert!(
            order_operations.len() >= 2,
            "real scheduler capture includes queued Gather activation and depletion: {final_status:?}"
        );
        assert!(
            order_operations.iter().any(|operation| {
                operation.after.unit_orders.iter().any(|entry| {
                    entry.unit_id == 1
                        && entry.orders.last_failure.as_ref().is_some_and(|failure| {
                            failure.reason == turts_sim::RejectReason::NodeDepleted
                        })
                })
            }),
            "the real depletion operation records the expected failure"
        );
        assert!(
            validate_records(&records).is_ok(),
            "actual queued Gather, M2 harvest, depletion and economy records validate"
        );
        let mut forged_gather = records.clone();
        let activation = forged_gather
            .iter_mut()
            .find_map(|record| match record {
                EconomyLogRecord::Operation(operation)
                    if operation.phase == turts_sim::economy::transaction::AuditPhase::Orders
                        && operation.after.unit_orders.iter().any(|entry| {
                            entry.unit_id == 1
                                && entry.orders.current.as_ref().is_some_and(|order| {
                                    order.behaviour == turts_mod_api::Behaviour::Gather
                                })
                        }) =>
                {
                    Some(operation)
                }
                _ => None,
            })
            .unwrap();
        activation.after.raw_orders[0].node = None;
        activation.after.raw_orders[0].deposit = None;
        activation.after.raw_orders[0].stage = turts_sim::economy::gather::GatherStage::Idle;
        activation.after.economy.orders[0].node = None;
        activation.after.economy.orders[0].stage = turts_sim::economy::gather::GatherStage::Idle;
        assert!(
            validate_records(&forged_gather)
                .unwrap_err()
                .contains("independently modeled transition"),
            "real Gather activation cannot omit its M2 gather assignment"
        );
    }

    #[test]
    fn validator_rejects_plain_move_actor_teleport() {
        let before = one_moving_unit_state();
        let point = bevy_math::Vec2::new(8.0, 8.0);
        let mut after = before.clone();
        after.raw_units[0].move_target = Some(WorldPos { x: 8.0, y: 8.0 });
        let mut command = one_order_command(
            "fixture:move",
            turts_mod_api::Behaviour::Move,
            turts_mod_api::TargetKind::Point,
            turts_sim::OrderTargetSim::Point(point),
            order_policy(
                "fixture:move",
                turts_mod_api::Behaviour::Move,
                turts_mod_api::TargetKind::Point,
                vec![(
                    "fixture:walker",
                    true,
                    false,
                    false,
                    false,
                    false,
                    false,
                    false,
                )],
            ),
        );
        if let turts_sim::CommandKind::Order(order) = &mut command.kind {
            order.group = 0;
        }
        let valid = single_order_records(
            before.clone(),
            after.clone(),
            command,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Command,
        );
        assert!(
            validate_records(&valid).is_ok(),
            "plain Move command-phase baseline must validate"
        );
        let mut forged = valid;
        let position = WorldPos { x: 7.0, y: 7.0 };
        if let EconomyLogRecord::CommandBoundary(boundary) = &mut forged[1] {
            boundary.after.raw_units[0].pos = position;
            boundary.after.units[0].pos = position;
        }
        if let EconomyLogRecord::Operation(operation) = &mut forged[2] {
            operation.after.raw_units[0].pos = position;
            operation.after.units[0].pos = position;
        }
        assert!(
            validate_records(&forged)
                .unwrap_err()
                .contains("plain order for unit 1 moved its actor")
        );
    }

    #[test]
    fn validator_rejects_all_refused_order_results_with_the_wrong_reason() {
        let before = one_moving_unit_state();
        let command = one_order_command(
            "fixture:move",
            turts_mod_api::Behaviour::Move,
            turts_mod_api::TargetKind::Point,
            turts_sim::OrderTargetSim::Point(bevy_math::Vec2::new(8.0, 8.0)),
            order_policy(
                "fixture:move",
                turts_mod_api::Behaviour::Move,
                turts_mod_api::TargetKind::Point,
                vec![(
                    "fixture:walker",
                    true,
                    false,
                    false,
                    false,
                    false,
                    false,
                    false,
                )],
            ),
        );
        let records = single_order_records(
            before.clone(),
            before,
            command,
            vec![],
            vec![(1, turts_sim::RejectReason::NotOwner)],
            turts_sim::economy::transaction::AuditPhase::Command,
        );
        assert!(
            validate_records(&records)
                .unwrap_err()
                .contains("all-refused order unit 1 has reason NotOwner"),
            "eligible own Move cannot be refused as NotOwner"
        );
    }

    #[test]
    fn validator_rejects_wrong_refused_subject_reason_in_mixed_envelope() {
        let mut before = one_moving_unit_state();
        before
            .raw_units
            .push(turts_sim::economy::views::RawUnitAudit {
                unit_id: 2,
                owner_slot: 1,
                unit_type: 0,
                pos: WorldPos { x: 6.0, y: 6.0 },
                move_target: None,
            });
        before.units.push(turts_sim::UnitView {
            unit_id: 2,
            content_id: "fixture:walker".into(),
            owner_slot: 1,
            pos: WorldPos { x: 6.0, y: 6.0 },
        });
        let mut after = before.clone();
        after.raw_units[0].move_target = Some(WorldPos { x: 8.0, y: 8.0 });
        after.unit_orders = vec![turts_sim::economy::views::RawUnitOrdersAudit {
            unit_id: 1,
            orders: turts_sim::UnitOrders {
                current: Some(turts_sim::Order {
                    order: turts_mod_api::ContentId::parse("fixture:move").unwrap(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_sim::OrderTargetSim::Point(bevy_math::Vec2::new(8.0, 8.0)),
                    group: 1,
                }),
                ..Default::default()
            },
        }];
        let command = one_order_command(
            "fixture:move",
            turts_mod_api::Behaviour::Move,
            turts_mod_api::TargetKind::Point,
            turts_sim::OrderTargetSim::Point(bevy_math::Vec2::new(8.0, 8.0)),
            order_policy(
                "fixture:move",
                turts_mod_api::Behaviour::Move,
                turts_mod_api::TargetKind::Point,
                vec![(
                    "fixture:walker",
                    true,
                    false,
                    false,
                    false,
                    false,
                    false,
                    false,
                )],
            ),
        );
        let mut records = single_order_records(
            before,
            after,
            command,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::CommandBoundary(boundary) = &mut records[1]
            && let turts_sim::CommandKind::Order(order) = &mut boundary.input.kind
        {
            order.units.push(2);
            boundary
                .result
                .units
                .refused
                .push((2, turts_sim::RejectReason::NotOwner));
        }
        validate_records(&records).unwrap_or_else(|error| panic!("{error}"));
        if let EconomyLogRecord::CommandBoundary(boundary) = &mut records[1] {
            boundary.result.units.refused[0].1 = turts_sim::RejectReason::MissingCapability;
        }
        let error = validate_records(&records).unwrap_err();
        assert!(
            error.contains("refusal for unit 2 differs from independent validation"),
            "{error}"
        );
    }

    #[test]
    fn validator_rejects_forged_order_target_policy() {
        let mut records = valid_point_move_records();
        assert!(
            validate_records(&records).is_ok(),
            "unmodified catalog-backed order must validate"
        );
        if let EconomyLogRecord::CommandBoundary(command) = &mut records[1]
            && let turts_sim::CommandKind::Order(order) = &mut command.input.kind
        {
            order.target_kind = turts_mod_api::TargetKind::Unit;
        }
        assert!(
            validate_records(&records)
                .unwrap_err()
                .contains("differs from its immutable catalog definition"),
            "command target kind must match captured catalog policy"
        );
    }

    #[test]
    fn validator_rejects_forged_fire_or_engage_policy_snapshot() {
        let mut records = valid_point_move_records();
        assert!(
            validate_records(&records).is_ok(),
            "baseline order replay validates"
        );
        if let EconomyLogRecord::CommandBoundary(command) = &mut records[1]
            && let turts_sim::CommandKind::Order(order) = &mut command.input.kind
        {
            order.policy.as_mut().unwrap().fire = Some(turts_mod_api::FirePolicy::Never);
        }
        let error = validate_records(&records).unwrap_err();
        assert!(
            error.contains("differs from its immutable catalog definition"),
            "a replay must reject a changed fire policy: {error}"
        );
    }

    #[test]
    fn validator_accepts_repeated_catalog_order_filter_entries() {
        let mut records = valid_point_move_records();
        assert!(
            validate_records(&records).is_ok(),
            "ordinary catalog-backed order must validate"
        );
        let duplicate_unit = "fixture:walker".to_owned();
        for record in &mut records {
            match record {
                EconomyLogRecord::Initial(state) => {
                    let definition = &mut state.catalog_mut().unwrap().order_definitions[0];
                    definition
                        .units
                        .extend([duplicate_unit.clone(), duplicate_unit.clone()]);
                }
                EconomyLogRecord::CommandBoundary(command) => {
                    for state in [&mut command.before, &mut command.after] {
                        let definition = &mut state.catalog_mut().unwrap().order_definitions[0];
                        definition
                            .units
                            .extend([duplicate_unit.clone(), duplicate_unit.clone()]);
                    }
                    let turts_sim::CommandKind::Order(order) = &mut command.input.kind else {
                        unreachable!();
                    };
                    order.allowed_units = vec![duplicate_unit.clone(), duplicate_unit.clone()];
                    let policy = order.policy.as_mut().unwrap();
                    policy.units = order.allowed_units.clone();
                }
                EconomyLogRecord::Operation(operation) => {
                    for state in [&mut operation.before, &mut operation.after] {
                        let definition = &mut state.catalog_mut().unwrap().order_definitions[0];
                        definition
                            .units
                            .extend([duplicate_unit.clone(), duplicate_unit.clone()]);
                    }
                }
                _ => {}
            }
        }
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "repeated unit filter entries are valid and have membership semantics: {:?}",
            validation.err()
        );

        if let EconomyLogRecord::CommandBoundary(command) = &mut records[1]
            && let turts_sim::CommandKind::Order(order) = &mut command.input.kind
        {
            order.units.push(order.units[0]);
        }
        assert!(
            validate_records(&records)
                .unwrap_err()
                .contains("duplicate order envelope has nonempty results or wrong outcome"),
            "duplicate command subjects remain invalid even with a repeated catalog filter"
        );
    }

    #[test]
    fn validator_models_material_bearing_remove_and_rejects_state_event_corruption() {
        let records = actual_remove_order_records();
        let EconomyLogRecord::Initial(initial) = &records[0] else {
            unreachable!();
        };
        assert_eq!(
            initial
                .unit_orders
                .iter()
                .find(|orders| orders.unit_id == 1)
                .unwrap()
                .orders
                .queue
                .len(),
            1,
            "captured Remove starts with a current and queued order"
        );
        assert!(
            initial
                .economy
                .inventories
                .iter()
                .find(|inventory| inventory.unit == 1)
                .unwrap()
                .items
                .iter()
                .any(|item| item.on_hand == 4),
            "captured Remove starts with destroyable inventory contents"
        );
        let validation = validate_records(&records);
        assert!(
            validation.is_ok(),
            "genuine captured Remove with current/queue and materials must validate: {:?}",
            validation.err()
        );

        let mut forged_capability = actual_remove_order_records();
        for record in &mut forged_capability {
            match record {
                EconomyLogRecord::Initial(state) => {
                    state.catalog_mut().unwrap().order_definitions[0].unit_capabilities[0]
                        .removable = false;
                }
                EconomyLogRecord::CommandBoundary(command) => {
                    for state in [&mut command.before, &mut command.after] {
                        state.catalog_mut().unwrap().order_definitions[0].unit_capabilities[0]
                            .removable = false;
                    }
                    if let turts_sim::CommandKind::Order(order) = &mut command.input.kind {
                        order.policy.as_mut().unwrap().unit_capabilities[0].removable = false;
                    }
                }
                EconomyLogRecord::Operation(operation) => {
                    for state in [&mut operation.before, &mut operation.after] {
                        state.catalog_mut().unwrap().order_definitions[0].unit_capabilities[0]
                            .removable = false;
                    }
                }
                _ => {}
            }
        }
        assert!(
            validate_records(&forged_capability)
                .unwrap_err()
                .contains("Remove capability inconsistent with loaded unit policy"),
            "joint catalog/policy edits cannot contradict the captured RemovalDef"
        );

        let mut forged_balance = records.clone();
        for record in &mut forged_balance {
            match record {
                EconomyLogRecord::CommandBoundary(command) => {
                    command.after.economy.balances[0].on_hand += 1;
                }
                EconomyLogRecord::Operation(operation) => {
                    operation.after.economy.balances[0].on_hand += 1;
                }
                _ => {}
            }
        }
        assert!(
            validate_records(&forged_balance)
                .unwrap_err()
                .contains("Remove changed state outside its catalog-derived destruction delta"),
            "Remove cannot forge an unrelated balance change"
        );

        let mut forged_inventory = records.clone();
        for record in &mut forged_inventory {
            let state = match record {
                EconomyLogRecord::CommandBoundary(command) => Some(&mut command.after),
                EconomyLogRecord::Operation(operation) => Some(&mut operation.after),
                _ => None,
            };
            if let Some(state) = state {
                state
                    .raw_inventories
                    .push(turts_sim::economy::views::RawInventoryAudit {
                        unit: 99,
                        capacity: 1,
                        accepted_items: vec![],
                    });
            }
        }
        assert!(
            validate_records(&forged_inventory)
                .unwrap_err()
                .contains("Remove changed state outside its catalog-derived destruction delta"),
            "Remove cannot forge an unrelated inventory row"
        );

        let mut forged_event = records;
        if let EconomyLogRecord::Operation(operation) = &mut forged_event[2]
            && let turts_sim::EconomyEventKind::Destroyed { items, .. } =
                &mut operation.events[0].kind
        {
            items[0].amount += 1;
        }
        let event_error = validate_records(&forged_event).unwrap_err();
        assert!(
            event_error.contains("operation 1 event contribution differs from its after state"),
            "Remove must report exactly the destroyed materials: {event_error}"
        );
    }

    #[test]
    fn validator_models_remove_clearing_cross_unit_references() {
        use turts_sim::economy::gather::GatherStage;
        use turts_sim::economy::views::{RawOrderAudit, UnitView};
        use turts_sim::economy::views_m3::{RawWeaponAudit, RawWeaponStatusAudit};

        fn add_dependent_unit(state: &mut AuditState, active_links: bool) {
            state.raw_units.push(RawUnitAudit {
                unit_id: 2,
                owner_slot: 0,
                unit_type: 1,
                pos: WorldPos { x: 6.0, y: 2.0 },
                move_target: None,
            });
            state.raw_units.sort_by_key(|unit| unit.unit_id);
            state.unit_types.push(turts_sim::UnitTypeView {
                type_id: 1,
                content_id: "fixture:weapon".into(),
                movement_speed: None,
                radius: 0.5,
            });
            let catalog_unit = turts_sim::economy::views::CatalogUnitAudit {
                directed: false,
                extractor_reach: None,
                terrain_tools: Vec::new(),
                terrain_cargo: None,
                terrain_class: None,
                terrain_foundation: None,
                health_max: None,
                repairer: None,

                provides: Vec::new(),
                consumes: Vec::new(),
                income: None,
                upkeep: Vec::new(),
                producer_when_short: Vec::new(),
                weapon_when_short: Vec::new(),
                powered_by: None,
                weapon_convert: None,
                max_health: None,
                acquire: None,
                armour: None,
                weapon_bonus: Vec::new(),
                weapon_cooldown_ms: None,
                weapon_damage_type: None,
                constructor: None,
                placement: None,
                build_area: None,
                id: turts_mod_api::ContentId::parse("fixture:weapon").unwrap(),
                radius: 0.5,
                movement_speed: None,
                weapon_range: Some(10.0),
                weapon_range_mode: turts_mod_api::WeaponRangeMode::Centre,
                weapon_targets: Some(turts_mod_api::SlotRelation::Other),
                removal: None,
                machine_recipe: None,
                inventory: None,
                gatherer: None,
                drop_off: vec![],
                producer: None,
                research: None,
                air: false,
                weapon_layers: turts_mod_api::TargetLayers::Ground,
            };
            let catalog = state.catalog_mut().unwrap();
            catalog.units.push(catalog_unit);
            catalog.units.sort_by(|left, right| left.id.cmp(&right.id));
            state.units.push(UnitView {
                unit_id: 2,
                content_id: "fixture:weapon".into(),
                owner_slot: 0,
                pos: WorldPos { x: 6.0, y: 2.0 },
            });
            state.units.sort_by_key(|unit| unit.unit_id);
            state.economy.units.push(turts_sim::world::UnitState {
                unit_id: 2,
                content_id: "fixture:weapon".into(),
                owner_slot: 0,
                facing: None,
                pos: bevy::math::Vec2::new(6.0, 2.0),
            });
            state.economy.units.sort_by_key(|unit| unit.unit_id);
            let receiver = active_links.then_some(1);
            state.raw_orders.push(RawOrderAudit {
                unit: 2,
                node: None,
                deposit: None,
                receiver,
                stage: GatherStage::Idle,
                rate_carry: 0,
            });
            state.economy.orders.push(turts_sim::OrderView {
                unit: 2,
                owner_slot: 0,
                node: None,
                receiver,
                stage: GatherStage::Idle,
            });
            state.economy.orders.sort_by_key(|order| order.unit);
            state.raw_weapons.push(RawWeaponAudit {
                unit: 2,
                enabled: true,
                cooldown: 0,
                effective_damage: Ok(5),
                status: RawWeaponStatusAudit::Ready,
                last_target: active_links.then_some(1),
                ordered_target_fired: None,
            });
            state.raw_weapons.sort_by_key(|weapon| weapon.unit);
            state.economy.m3.raw_weapons = state.raw_weapons.clone();
        }

        fn set_dependent_links(state: &mut AuditState, active_links: bool) {
            let link = active_links.then_some(1);
            let order = state
                .raw_orders
                .iter_mut()
                .find(|order| order.unit == 2)
                .unwrap();
            order.receiver = link;
            let order = state
                .economy
                .orders
                .iter_mut()
                .find(|order| order.unit == 2)
                .unwrap();
            order.receiver = link;
            let weapon = state
                .raw_weapons
                .iter_mut()
                .find(|weapon| weapon.unit == 2)
                .unwrap();
            weapon.last_target = link;
            state.economy.m3.raw_weapons = state.raw_weapons.clone();
        }

        let mut records = actual_remove_order_records();
        for record in &mut records {
            match record {
                EconomyLogRecord::Initial(state) => add_dependent_unit(state, true),
                EconomyLogRecord::CommandBoundary(command) => {
                    add_dependent_unit(&mut command.before, true);
                    add_dependent_unit(&mut command.after, false);
                }
                EconomyLogRecord::Operation(operation) => {
                    add_dependent_unit(&mut operation.before, true);
                    add_dependent_unit(&mut operation.after, false);
                }
                _ => {}
            }
        }
        assert!(
            validate_records(&records).is_ok(),
            "Remove must clear a gather receiver and weapon target that point at the removed unit: {:?}",
            validate_records(&records).err()
        );

        let mut retained_links = records.clone();
        for record in &mut retained_links {
            match record {
                EconomyLogRecord::CommandBoundary(command) => {
                    set_dependent_links(&mut command.after, true)
                }
                EconomyLogRecord::Operation(operation) => {
                    set_dependent_links(&mut operation.after, true)
                }
                _ => {}
            }
        }
        assert!(
            validate_records(&retained_links)
                .unwrap_err()
                .contains("Remove changed state outside its catalog-derived destruction delta"),
            "accepted Remove cannot retain cross-unit receiver/target references"
        );
    }

    #[test]
    fn validator_replays_machine_cancel_in_running_and_output_blocked_stages() {
        for output_blocked in [false, true] {
            let records = actual_machine_cancel_order_records(output_blocked);
            assert!(
                validate_records(&records).is_ok(),
                "machine Cancel at {:?} must match item-recipe refund policy: {:?}",
                if output_blocked {
                    "output-blocked"
                } else {
                    "running"
                },
                validate_records(&records).err()
            );
            if !output_blocked {
                let mut missing_refund = records.clone();
                let before_ore = match &missing_refund[2] {
                    EconomyLogRecord::Operation(operation) => operation
                        .before
                        .economy
                        .inventories
                        .iter()
                        .find(|inventory| inventory.unit == 1)
                        .and_then(|inventory| {
                            inventory.items.iter().find(|item| {
                                item.resource
                                    == turts_mod_api::ContentId::parse("fixture:ore").unwrap()
                            })
                        })
                        .map_or(0, |item| item.on_hand),
                    _ => unreachable!(),
                };
                for record in &mut missing_refund {
                    match record {
                        EconomyLogRecord::CommandBoundary(boundary) => {
                            if let Some(inventory) = boundary
                                .after
                                .economy
                                .inventories
                                .iter_mut()
                                .find(|inventory| inventory.unit == 1)
                                && let Some(item) = inventory.items.iter_mut().find(|item| {
                                    item.resource
                                        == turts_mod_api::ContentId::parse("fixture:ore").unwrap()
                                })
                            {
                                item.on_hand = before_ore;
                            }
                        }
                        EconomyLogRecord::Operation(operation) => {
                            if let Some(inventory) = operation
                                .after
                                .economy
                                .inventories
                                .iter_mut()
                                .find(|inventory| inventory.unit == 1)
                                && let Some(item) = inventory.items.iter_mut().find(|item| {
                                    item.resource
                                        == turts_mod_api::ContentId::parse("fixture:ore").unwrap()
                                })
                            {
                                item.on_hand = before_ore;
                            }
                        }
                        _ => {}
                    }
                }
                assert!(
                    validate_records(&missing_refund).is_err(),
                    "machine Cancel cannot report a nonzero refund without crediting ore"
                );
            }
        }
    }

    #[test]
    fn validator_replays_research_produce_cancel_for_both_payment_policies() {
        for payment in [
            turts_mod_api::PaymentPolicy::ChargeOnQueue,
            turts_mod_api::PaymentPolicy::ReserveThenCharge,
        ] {
            let mut app = research_app(100, payment, true, vec![]);
            app.world_mut().resource_mut::<AuditTrail>().enable();
            let initial = turts_sim::audit_state(app.world_mut());
            let mut records = vec![EconomyLogRecord::Initial(initial.clone())];

            let produce = recorded_order_command(
                &initial,
                "fixture:order_research",
                turts_mod_api::Behaviour::Produce,
                turts_mod_api::TargetKind::Content,
                turts_sim::OrderTargetSim::Content(
                    turts_mod_api::ContentId::parse("fixture:theory").unwrap(),
                ),
                1,
                1,
            );
            let produced = capture_order_records(&mut app, &mut records, produce);
            let job = produced
                .outcome
                .expect("accepted research Produce outcome")
                .job_id
                .expect("accepted research Produce returns its job ID");
            assert_eq!(produced.units.accepted, vec![1]);

            let current = turts_sim::audit_state(app.world_mut());
            let cancel = recorded_order_command(
                &current,
                "fixture:order_cancel",
                turts_mod_api::Behaviour::CancelProduction,
                turts_mod_api::TargetKind::Job,
                turts_sim::OrderTargetSim::Job(job),
                1,
                2,
            );
            let canceled = capture_order_records(&mut app, &mut records, cancel);
            assert_eq!(canceled.units.accepted, vec![1]);
            assert!(
                validate_records(&records).is_ok(),
                "captured research Produce->Cancel must replay for {payment:?}: {:?}",
                validate_records(&records).err()
            );
        }
    }

    #[test]
    fn validator_replays_research_refusal_priority_across_stations() {
        let payment = turts_mod_api::PaymentPolicy::ChargeOnQueue;
        let mut app = research_app(100, payment, false, vec![]);
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let initial = turts_sim::audit_state(app.world_mut());
        let mut records = vec![EconomyLogRecord::Initial(initial.clone())];
        let not_enabled = recorded_order_command(
            &initial,
            "fixture:order_research",
            turts_mod_api::Behaviour::Produce,
            turts_mod_api::TargetKind::Content,
            turts_sim::OrderTargetSim::Content(
                turts_mod_api::ContentId::parse("fixture:ghost").unwrap(),
            ),
            1,
            1,
        );
        let refused = capture_order_records(&mut app, &mut records, not_enabled);
        assert_eq!(
            refused.units.refused[0].1,
            turts_sim::RejectReason::RecipeNotEnabled
        );
        assert!(validate_records(&records).is_ok());
        let mut wrong_reason = records.clone();
        let EconomyLogRecord::CommandBoundary(boundary) = &mut wrong_reason[1] else {
            panic!("expected first refusal boundary")
        };
        boundary.result.units.refused[0].1 = turts_sim::RejectReason::UnknownRecipe;
        assert!(
            validate_records(&wrong_reason).is_err(),
            "a research station's disabled technology must not be logged as unknown"
        );

        let mut app = research_app(
            100,
            turts_mod_api::PaymentPolicy::ChargeOnQueue,
            true,
            vec![],
        );
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let initial = turts_sim::audit_state(app.world_mut());
        let mut records = vec![EconomyLogRecord::Initial(initial.clone())];
        let enqueue_on_second_lab = recorded_order_command(
            &initial,
            "fixture:order_research",
            turts_mod_api::Behaviour::Produce,
            turts_mod_api::TargetKind::Content,
            turts_sim::OrderTargetSim::Content(
                turts_mod_api::ContentId::parse("fixture:theory").unwrap(),
            ),
            2,
            1,
        );
        let accepted = capture_order_records(&mut app, &mut records, enqueue_on_second_lab);
        assert_eq!(accepted.units.accepted, vec![2]);
        let after_enqueue = turts_sim::audit_state(app.world_mut());
        let duplicate_research = recorded_order_command(
            &after_enqueue,
            "fixture:order_research",
            turts_mod_api::Behaviour::Produce,
            turts_mod_api::TargetKind::Content,
            turts_sim::OrderTargetSim::Content(
                turts_mod_api::ContentId::parse("fixture:theory").unwrap(),
            ),
            1,
            2,
        );
        let refused = capture_order_records(&mut app, &mut records, duplicate_research);
        assert_eq!(
            refused.units.refused[0].1,
            turts_sim::RejectReason::ResearchInProgress
        );
        assert!(
            validate_records(&records).is_ok(),
            "ResearchInProgress must inspect all same-slot stations: {:?}",
            validate_records(&records).err()
        );
    }

    #[test]
    fn validator_replays_research_job_id_exhaustion_before_cost() {
        let mut app = research_app(0, turts_mod_api::PaymentPolicy::ChargeOnQueue, true, vec![]);
        app.world_mut()
            .resource_mut::<turts_sim::IdAllocators>()
            .set_next_values(3, 1, u64::MAX);
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let initial = turts_sim::audit_state(app.world_mut());
        let mut records = vec![EconomyLogRecord::Initial(initial.clone())];
        let command = recorded_order_command(
            &initial,
            "fixture:order_research",
            turts_mod_api::Behaviour::Produce,
            turts_mod_api::TargetKind::Content,
            turts_sim::OrderTargetSim::Content(
                turts_mod_api::ContentId::parse("fixture:theory").unwrap(),
            ),
            1,
            1,
        );
        let refused = capture_order_records(&mut app, &mut records, command);
        assert_eq!(
            refused.units.refused[0].1,
            turts_sim::RejectReason::IdExhausted
        );
        assert!(
            validate_records(&records).is_ok(),
            "job ID allocation precedes payment checks: {:?}",
            validate_records(&records).err()
        );
        let mut wrong_priority = records;
        let EconomyLogRecord::CommandBoundary(boundary) = &mut wrong_priority[1] else {
            panic!("expected id exhaustion boundary")
        };
        boundary.result.units.refused[0].1 = turts_sim::RejectReason::InsufficientBalance;
        assert!(validate_records(&wrong_priority).is_err());
    }

    #[test]
    fn validator_replays_idempotent_toggle_and_event_ordinal_failure() {
        let mut app = research_app(
            100,
            turts_mod_api::PaymentPolicy::ChargeOnQueue,
            true,
            vec![],
        );
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let initial = turts_sim::audit_state(app.world_mut());
        let mut records = vec![EconomyLogRecord::Initial(initial.clone())];
        let already_enabled = recorded_order_command(
            &initial,
            "fixture:order_enable",
            turts_mod_api::Behaviour::SetEnabled(true),
            turts_mod_api::TargetKind::None,
            turts_sim::OrderTargetSim::None,
            1,
            1,
        );
        let result = capture_order_records(&mut app, &mut records, already_enabled);
        assert_eq!(result.units.accepted, vec![1]);
        assert!(
            validate_records(&records).is_ok(),
            "idempotent SetEnabled succeeds without allocating an event: {:?}",
            validate_records(&records).err()
        );

        let mut app = research_app(
            100,
            turts_mod_api::PaymentPolicy::ChargeOnQueue,
            true,
            vec![],
        );
        app.world_mut()
            .resource_mut::<turts_sim::NextEventOrdinal>()
            .0 = Some(u64::MAX);
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let initial = turts_sim::audit_state(app.world_mut());
        let mut records = vec![EconomyLogRecord::Initial(initial.clone())];
        let disable = recorded_order_command(
            &initial,
            "fixture:order_disable",
            turts_mod_api::Behaviour::SetEnabled(false),
            turts_mod_api::TargetKind::None,
            turts_sim::OrderTargetSim::None,
            1,
            1,
        );
        let refused = capture_order_records(&mut app, &mut records, disable);
        assert_eq!(
            refused.units.refused[0].1,
            turts_sim::RejectReason::ArithmeticOverflow
        );
        assert!(
            validate_records(&records).is_ok(),
            "changed toggle requires an event ordinal: {:?}",
            validate_records(&records).err()
        );
    }

    #[test]
    fn validator_preserves_extractor_rate_carry_on_idempotent_toggle() {
        let mut app = extractor_app();
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let initial = turts_sim::audit_state(app.world_mut());
        let mut records = vec![EconomyLogRecord::Initial(initial)];
        app.update();
        let (operations, ticks) = {
            let mut trail = app.world_mut().resource_mut::<AuditTrail>();
            (trail.drain_operations(), trail.drain_ticks())
        };
        records.extend(operations.into_iter().map(EconomyLogRecord::Operation));
        records.extend(ticks.into_iter().map(EconomyLogRecord::from_tick));
        let before_toggle = turts_sim::audit_state(app.world_mut());
        let carry = before_toggle.raw_extractors[0].rate_carry;
        assert!(
            carry > 0,
            "one extraction tick should retain a fractional rate carry"
        );
        let enable = recorded_order_command(
            &before_toggle,
            "fixture:enable",
            turts_mod_api::Behaviour::SetEnabled(true),
            turts_mod_api::TargetKind::None,
            turts_sim::OrderTargetSim::None,
            1,
            1,
        );
        let result = capture_order_records(&mut app, &mut records, enable);
        assert_eq!(result.units.accepted, vec![1]);
        let after_toggle = turts_sim::audit_state(app.world_mut());
        assert_eq!(after_toggle.raw_extractors[0].rate_carry, carry);
        assert!(
            validate_records(&records).is_ok(),
            "idempotent extractor toggle must preserve carry: {:?}",
            validate_records(&records).err()
        );
    }

    #[test]
    fn validator_preserves_carry_for_already_disabled_extractor() {
        let mut app = extractor_app();
        let enabled = turts_sim::audit_state(app.world_mut());
        let disable = recorded_order_command(
            &enabled,
            "fixture:disable",
            turts_mod_api::Behaviour::SetEnabled(false),
            turts_mod_api::TargetKind::None,
            turts_sim::OrderTargetSim::None,
            1,
            1,
        );
        let disabled = turts_sim::apply_command(app.world_mut(), &disable);
        assert_eq!(disabled.units.accepted, vec![1]);
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let initial = turts_sim::audit_state(app.world_mut());
        assert!(initial.disabled.contains(&1));
        let mut records = vec![EconomyLogRecord::Initial(initial.clone())];
        let disable_again = recorded_order_command(
            &initial,
            "fixture:disable",
            turts_mod_api::Behaviour::SetEnabled(false),
            turts_mod_api::TargetKind::None,
            turts_sim::OrderTargetSim::None,
            1,
            1,
        );
        let result = capture_order_records(&mut app, &mut records, disable_again);
        assert_eq!(result.units.accepted, vec![1]);
        fn set_carry(state: &mut AuditState, carry: u32) {
            state
                .raw_extractors
                .iter_mut()
                .find(|extractor| extractor.unit == 1)
                .unwrap()
                .rate_carry = carry;
            state
                .economy
                .m3
                .raw_extractors
                .iter_mut()
                .find(|extractor| extractor.unit == 1)
                .unwrap()
                .rate_carry = carry;
        }
        for record in &mut records {
            match record {
                EconomyLogRecord::Initial(state) => set_carry(state, 7),
                EconomyLogRecord::CommandBoundary(command) => {
                    set_carry(&mut command.before, 7);
                    set_carry(&mut command.after, 7);
                }
                EconomyLogRecord::Operation(operation) => {
                    set_carry(&mut operation.before, 7);
                    set_carry(&mut operation.after, 7);
                }
                _ => {}
            }
        }
        assert!(
            validate_records(&records).is_ok(),
            "already-disabled no-op must retain extractor carry: {:?}",
            validate_records(&records).err()
        );
    }

    #[test]
    fn validator_replays_canonical_reserve_then_charge_tokens() {
        let records = actual_reserve_then_charge_order_records();
        assert!(
            validate_records(&records).is_ok(),
            "real reversed authored costs must replay in canonical reservation order: {:?}",
            validate_records(&records).err()
        );
    }

    #[test]
    fn validator_models_late_cancel_refund_overflow_and_full_refusals() {
        use turts_sim::economy::views::{ItemView, RawInventoryAudit, ReservationLineView};
        use turts_sim::{RejectReason, ReservationEndpointView};

        for inventory_full in [false, true] {
            let (mut before, _recipe) = producer_order_state(true);
            let other_balance = turts_mod_api::ContentId::parse("fixture:other_credit").unwrap();
            before
                .catalog_mut()
                .unwrap()
                .resource_kinds
                .push((other_balance.clone(), turts_mod_api::ResourceKind::Balance));
            before
                .catalog_mut()
                .unwrap()
                .resource_kinds
                .sort_by(|left, right| left.0.cmp(&right.0));
            before.economy.balances.push(turts_sim::BalanceView {
                slot: 0,
                resource: other_balance.clone(),
                on_hand: 10,
                reserved: 0,
            });
            before.economy.balances.sort_by(|left, right| {
                (left.slot, &left.resource).cmp(&(right.slot, &right.resource))
            });
            let resource = turts_mod_api::ContentId::parse(if inventory_full {
                "fixture:item"
            } else {
                "fixture:credit"
            })
            .unwrap();
            let (source, endpoint, reason) = if inventory_full {
                before
                    .catalog_mut()
                    .unwrap()
                    .resource_kinds
                    .push((resource.clone(), turts_mod_api::ResourceKind::Item));
                before.catalog_mut().unwrap().units[0].inventory =
                    Some((4, vec![resource.clone()]));
                before.raw_inventories.push(RawInventoryAudit {
                    unit: 1,
                    capacity: 4,
                    accepted_items: vec![resource.clone()],
                });
                before.economy.inventories.push(turts_sim::InventoryView {
                    unit: 1,
                    owner_slot: 0,
                    capacity: 4,
                    items: vec![ItemView {
                        resource: resource.clone(),
                        on_hand: 4,
                        reserved: 0,
                    }],
                });
                (
                    turts_mod_api::CostSource::ProducerInventory,
                    ReservationEndpointView::Inventory(1),
                    RejectReason::RefundDestinationFull,
                )
            } else {
                before
                    .catalog_mut()
                    .unwrap()
                    .resource_kinds
                    .push((resource.clone(), turts_mod_api::ResourceKind::Balance));
                before.economy.balances.push(turts_sim::BalanceView {
                    slot: 0,
                    resource: resource.clone(),
                    on_hand: u64::MAX,
                    reserved: 0,
                });
                (
                    turts_mod_api::CostSource::SlotBalance,
                    ReservationEndpointView::Slot(0),
                    RejectReason::RefundDestinationOverflow,
                )
            };
            let line = ReservationLineView {
                endpoint,
                resource: resource.clone(),
                amount: 1,
            };
            let catalog = before.catalog_mut().unwrap();
            catalog.recipes[0].costs = vec![turts_sim::CostView {
                source,
                resource: resource.clone(),
                amount: 1,
            }];
            catalog.recipes[0].payment = turts_mod_api::PaymentPolicy::ChargeOnQueue;
            let job = &mut before.raw_queues[0].jobs[0];
            job.stage = turts_sim::JobStage::Running;
            job.charged = vec![line.clone()];
            job.reservation = None;
            let public_job = &mut before.economy.queues[0].jobs[0];
            public_job.stage = turts_sim::JobStage::Running;
            public_job.charged = vec![turts_sim::CostView {
                source,
                resource: resource.clone(),
                amount: 1,
            }];
            public_job.reserved.clear();

            let cancel = one_order_command(
                "fixture:cancel",
                turts_mod_api::Behaviour::CancelProduction,
                turts_mod_api::TargetKind::Job,
                turts_sim::OrderTargetSim::Job(turts_sim::JobId(1)),
                order_policy(
                    "fixture:cancel",
                    turts_mod_api::Behaviour::CancelProduction,
                    turts_mod_api::TargetKind::Job,
                    vec![(
                        "fixture:producer",
                        false,
                        false,
                        false,
                        true,
                        false,
                        false,
                        true,
                    )],
                ),
            );
            let records = single_order_records(
                before.clone(),
                before,
                cancel,
                vec![],
                vec![(1, reason)],
                turts_sim::economy::transaction::AuditPhase::Orders,
            );
            assert!(
                validate_records(&records).is_ok(),
                "late Cancel refusal {reason:?} must remain an exact no-write result: {:?}",
                validate_records(&records).err()
            );

            let mut wrong_reason = records.clone();
            let EconomyLogRecord::CommandBoundary(boundary) = &mut wrong_reason[1] else {
                panic!("expected late Cancel refusal boundary")
            };
            let forged_reason = RejectReason::UnknownJob;
            boundary.result.units.refused[0].1 = forged_reason;
            boundary.result.outcome = Err(forged_reason);
            assert!(
                validate_records(&wrong_reason).is_err(),
                "the validator must independently derive the late Cancel refusal reason"
            );

            let mut forged_write = records;
            if let EconomyLogRecord::CommandBoundary(boundary) = &mut forged_write[1] {
                boundary
                    .after
                    .economy
                    .balances
                    .iter_mut()
                    .find(|balance| balance.resource == other_balance)
                    .unwrap()
                    .on_hand += 1;
            }
            if let EconomyLogRecord::Operation(operation) = &mut forged_write[2] {
                operation
                    .after
                    .economy
                    .balances
                    .iter_mut()
                    .find(|balance| balance.resource == other_balance)
                    .unwrap()
                    .on_hand += 1;
            }
            assert!(
                validate_records(&forged_write).is_err(),
                "refused late Cancel cannot credit an unrelated balance"
            );
        }
    }

    #[test]
    fn validator_rejects_missing_or_duplicate_catalog_order_definitions() {
        fn alter_catalog(state: &mut AuditState, duplicate: bool) {
            let definitions = &mut state.catalog_mut().unwrap().order_definitions;
            if duplicate {
                definitions.push(definitions[0].clone());
            } else {
                definitions.clear();
            }
        }

        let mut missing = valid_point_move_records();
        assert!(
            validate_records(&missing).is_ok(),
            "baseline order audit must validate"
        );
        for record in &mut missing {
            match record {
                EconomyLogRecord::Initial(state) => alter_catalog(state, false),
                EconomyLogRecord::CommandBoundary(command) => {
                    alter_catalog(&mut command.before, false);
                    alter_catalog(&mut command.after, false);
                }
                EconomyLogRecord::Operation(operation) => {
                    alter_catalog(&mut operation.before, false);
                    alter_catalog(&mut operation.after, false);
                }
                _ => {}
            }
        }
        assert!(
            validate_records(&missing)
                .unwrap_err()
                .contains("missing or duplicate catalog definition"),
            "Order commands require their catalog definition"
        );

        let mut duplicate = valid_point_move_records();
        for record in &mut duplicate {
            match record {
                EconomyLogRecord::Initial(state) => alter_catalog(state, true),
                EconomyLogRecord::CommandBoundary(command) => {
                    alter_catalog(&mut command.before, true);
                    alter_catalog(&mut command.after, true);
                }
                EconomyLogRecord::Operation(operation) => {
                    alter_catalog(&mut operation.before, true);
                    alter_catalog(&mut operation.after, true);
                }
                _ => {}
            }
        }
        assert!(
            validate_records(&duplicate)
                .unwrap_err()
                .contains("missing or duplicate catalog definition"),
            "duplicate Order definitions must not create ambiguous authority"
        );
    }

    #[test]
    fn validator_rejects_jointly_forged_order_and_embedded_policy() {
        let mut records = valid_point_move_records();
        assert!(
            validate_records(&records).is_ok(),
            "unmodified catalog-backed order must validate"
        );
        if let EconomyLogRecord::CommandBoundary(command) = &mut records[1]
            && let turts_sim::CommandKind::Order(order) = &mut command.input.kind
        {
            order.target_kind = turts_mod_api::TargetKind::Unit;
            order.policy.as_mut().unwrap().target = turts_mod_api::TargetKind::Unit;
            order.target = turts_sim::OrderTargetSim::Unit(2);
        }
        let error = validate_records(&records).unwrap_err();
        assert!(
            error.contains("differs from its immutable catalog definition"),
            "{error}"
        );
    }

    #[test]
    fn validator_rejects_catalog_mutation_during_order_operation() {
        let mut records = valid_point_move_records();
        assert!(
            validate_records(&records).is_ok(),
            "unmodified catalog-backed order must validate"
        );
        if let EconomyLogRecord::Operation(operation) = &mut records[2] {
            operation.after.catalog_mut().unwrap().order_definitions[0].queue_depth = 17;
        }
        if let EconomyLogRecord::CommandBoundary(command) = &mut records[1] {
            command.after.catalog_mut().unwrap().order_definitions[0].queue_depth = 17;
        }
        let error = validate_records(&records).unwrap_err();
        assert!(
            error.contains("changed the immutable catalog snapshot"),
            "{error}"
        );
    }

    #[test]
    fn audit_catalog_captures_loaded_order_policy_and_package_queue_depth() {
        use std::collections::BTreeMap;
        use turts_mod_api::{
            ContentCatalog, ContentId, FirePolicy, Footprint, MovementDef, OrderDef, PackageId,
            TargetKind,
        };
        let mut app = headless_app(20);
        let order_id = ContentId::parse("fixture:move").unwrap();
        let unit_id = ContentId::parse("fixture:walker").unwrap();
        let mut catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_tools: Default::default(),
            terrain_movement_classes: Default::default(),
            bots: Default::default(),
            combat: None,
            resources: BTreeMap::new(),
            units: BTreeMap::new(),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::new(),
            order_queue_depths: BTreeMap::from([(PackageId::parse("fixture").unwrap(), 3)]),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        catalog.units.insert(
            unit_id.clone(),
            turts_mod_api::ResolvedUnit {
                upkeep: Vec::new(),
                powered_by: None,
                terrain_tools: Vec::new(),
                terrain_cargo: None,
                terrain_class: None,
                terrain_foundation: None,
                vision: None,
                repairer: None,

                consumes: Vec::new(),
                income: None,
                provides: Vec::new(),

                acquire: None,
                armour: None,
                constructor: None,
                placement: None,
                build_area: None,
                id: unit_id.clone(),
                name: "Walker".into(),
                footprint: Footprint::Circle { radius: 0.5 },
                movement: Some(MovementDef::ground(3.0)),
                inventory: None,
                gatherer: None,
                drop_off: None,
                producer: None,
                output_inventory: None,
                extractor: None,
                conveyor: None,
                inserter: None,
                machine: None,
                research: None,
                health: None,
                weapon: None,
                removal: None,
                field: None,
            },
        );
        catalog.orders.insert(
            order_id.clone(),
            OrderDef {
                id: order_id.local.clone(),
                name: "Move".into(),
                behaviour: turts_mod_api::Behaviour::Move,
                target: TargetKind::Point,
                fire: Some(FirePolicy::Never),
                engage: None,
                icon: String::new(),
                hotkey: String::new(),
                cursor: None,
                card: None,
                units: vec![unit_id.to_string()],
                description: String::new(),
            },
        );
        app.world_mut()
            .insert_resource(turts_sim::bootstrap::InstalledCatalog(catalog));
        let audit = turts_sim::audit_state(app.world_mut());
        let captured = audit.catalog.clone().unwrap().order_definitions.clone();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].id, order_id);
        assert_eq!(captured[0].behaviour, turts_mod_api::Behaviour::Move);
        assert_eq!(captured[0].target, TargetKind::Point);
        assert_eq!(captured[0].fire, Some(FirePolicy::Never));
        assert_eq!(captured[0].units, vec!["fixture:walker"]);
        assert_eq!(captured[0].queue_depth, 3);
        assert_eq!(captured[0].unit_capabilities[0].unit, "fixture:walker");
        assert!(captured[0].unit_capabilities[0].movement);
    }

    #[test]
    fn validator_rejects_stop_and_gather_with_incorrect_legacy_gather_state() {
        use turts_sim::economy::{gather::GatherStage, views::RawOrderAudit};
        let mut before = one_moving_unit_state();
        before.raw_orders = vec![RawOrderAudit {
            unit: 1,
            node: Some(turts_sim::NodeId(7)),
            deposit: Some(turts_sim::NodeId(7)),
            receiver: None,
            stage: GatherStage::MovingToNode,
            rate_carry: 0,
        }];
        before.economy.orders = vec![turts_sim::economy::views::OrderView {
            unit: 1,
            owner_slot: 0,
            node: Some(turts_sim::NodeId(7)),
            receiver: None,
            stage: GatherStage::MovingToNode,
        }];
        let mut stopped = before.clone();
        stopped.unit_orders.clear();
        stopped.raw_units[0].move_target = None;
        let stop = one_order_command(
            "fixture:stop",
            turts_mod_api::Behaviour::Stop,
            turts_mod_api::TargetKind::None,
            turts_sim::OrderTargetSim::None,
            order_policy(
                "fixture:stop",
                turts_mod_api::Behaviour::Stop,
                turts_mod_api::TargetKind::None,
                vec![(
                    "fixture:walker",
                    true,
                    false,
                    false,
                    false,
                    false,
                    false,
                    false,
                )],
            ),
        );
        let stop_records = single_order_records(
            before.clone(),
            stopped,
            stop,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );

        let mut gather_before = one_moving_unit_state();
        let node_content = turts_mod_api::ContentId::parse("fixture:node").unwrap();
        let item = turts_mod_api::ContentId::parse("fixture:item").unwrap();
        gather_before.catalog = Some(std::sync::Arc::new(
            turts_sim::economy::views::CatalogAudit {
                terrain_materials: Vec::new(),
                terrain_tools: Vec::new(),
                terrain_movement_classes: Vec::new(),
                combat: None,
                resource_kinds: vec![],
                nodes: vec![turts_sim::economy::views::CatalogNodeAudit {
                    id: node_content.clone(),
                    item: item.clone(),
                    radius: 2.0,
                }],
                units: vec![turts_sim::economy::views::CatalogUnitAudit {
                    directed: false,
                    extractor_reach: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
                    health_max: None,
                    repairer: None,

                    provides: Vec::new(),
                    consumes: Vec::new(),
                    income: None,
                    upkeep: Vec::new(),
                    producer_when_short: Vec::new(),
                    weapon_when_short: Vec::new(),
                    powered_by: None,
                    weapon_convert: None,
                    max_health: None,
                    acquire: None,
                    armour: None,
                    weapon_bonus: Vec::new(),
                    weapon_cooldown_ms: None,
                    weapon_damage_type: None,
                    constructor: None,
                    placement: None,
                    build_area: None,
                    id: turts_mod_api::ContentId::parse("fixture:walker").unwrap(),
                    radius: 0.5,
                    movement_speed: Some(3.0),
                    weapon_range: None,
                    weapon_range_mode: turts_mod_api::WeaponRangeMode::Centre,
                    weapon_targets: None,
                    removal: None,
                    machine_recipe: None,
                    inventory: None,
                    gatherer: Some(turts_sim::economy::views::CatalogGathererAudit {
                        items: vec![item],
                        gather_per_second: 1,
                        gather_per_second_milli: None,
                        pass_own_gatherers: false,
                        unload_per_second: 1,
                        interaction_range: 1.0,
                    }),
                    drop_off: vec![],
                    producer: None,
                    research: None,
                    air: false,
                    weapon_layers: turts_mod_api::TargetLayers::Ground,
                }],
                recipes: vec![],
                order_definitions: vec![],
                technologies: vec![],
                item_recipes: vec![],
                utilities: vec![],
            },
        ));
        gather_before
            .nodes
            .push(turts_sim::economy::views::NodeView {
                id: turts_sim::NodeId(7),
                content_id: node_content,
                pos: WorldPos { x: 20.0, y: 20.0 },
                remaining: 3,
            });
        gather_before.raw_orders = vec![RawOrderAudit {
            unit: 1,
            node: None,
            deposit: None,
            receiver: None,
            stage: GatherStage::Idle,
            rate_carry: 0,
        }];
        let mut gather_after = gather_before.clone();
        gather_after.unit_orders = vec![turts_sim::economy::views::RawUnitOrdersAudit {
            unit_id: 1,
            orders: turts_sim::UnitOrders {
                current: Some(turts_sim::Order {
                    order: turts_mod_api::ContentId::parse("fixture:gather").unwrap(),
                    behaviour: turts_mod_api::Behaviour::Gather,
                    target: turts_sim::OrderTargetSim::Node(turts_sim::NodeId(7)),
                    group: 1,
                }),
                ..Default::default()
            },
        }];
        let gather = one_order_command(
            "fixture:gather",
            turts_mod_api::Behaviour::Gather,
            turts_mod_api::TargetKind::Node,
            turts_sim::OrderTargetSim::Node(turts_sim::NodeId(7)),
            order_policy(
                "fixture:gather",
                turts_mod_api::Behaviour::Gather,
                turts_mod_api::TargetKind::Node,
                vec![(
                    "fixture:walker",
                    true,
                    false,
                    true,
                    false,
                    false,
                    false,
                    false,
                )],
            ),
        );
        let gather_records = single_order_records(
            gather_before,
            gather_after,
            gather,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        assert!(
            validate_records(&stop_records)
                .unwrap_err()
                .contains("did not clear the M2 gather cycle"),
            "Stop must clear M2 EconomyOrders"
        );
        let gather_error = validate_records(&gather_records).unwrap_err();
        assert!(
            gather_error.contains("did not assign the M2 gather cycle"),
            "Gather must assign M2 EconomyOrders, got: {gather_error}"
        );
    }

    #[test]
    fn validator_rejects_fabricated_produce_cancel_and_set_enabled_operations() {
        let (before, recipe) = producer_order_state(false);
        let mut produced = before.clone();
        let queued_event = super::event_for_order(
            &before,
            1,
            turts_sim::EconomyEventKind::ProductionQueued {
                producer: 1,
                job: before.allocators.next_values().2,
                recipe: recipe.clone(),
            },
        )
        .unwrap();
        produced.pending_events.push(queued_event.clone());
        produced.next_event_ordinal = queued_event.ordinal.checked_add(1);
        let job_id = before.allocators.next_values().2;
        produced.raw_queues[0]
            .jobs
            .push(turts_sim::economy::views::RawJobAudit {
                funding: None,

                id: job_id,
                recipe: recipe.clone(),
                stage: turts_sim::JobStage::Queued,
                elapsed_ticks: 0,
                duration_ticks: 20,
                charged: vec![],
                reservation: None,
            });
        produced.economy.queues[0].jobs.push(turts_sim::JobView {
            id: job_id,
            recipe: recipe.clone(),
            stage: turts_sim::JobStage::Queued,
            elapsed_ticks: 0,
            duration_ticks: 20,
            charged: vec![],
            reserved: vec![],
        });
        let (next_unit, next_node, _) = before.allocators.next_values();
        produced
            .allocators
            .set_next_values(next_unit, next_node, job_id + 1);
        let produce = one_order_command(
            "fixture:produce",
            turts_mod_api::Behaviour::Produce,
            turts_mod_api::TargetKind::Content,
            turts_sim::OrderTargetSim::Content(recipe.clone()),
            order_policy(
                "fixture:produce",
                turts_mod_api::Behaviour::Produce,
                turts_mod_api::TargetKind::Content,
                vec![(
                    "fixture:producer",
                    false,
                    false,
                    false,
                    true,
                    false,
                    false,
                    true,
                )],
            ),
        );
        let mut valid_produce_records = single_order_records(
            before.clone(),
            produced.clone(),
            produce.clone(),
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::Operation(operation) = &mut valid_produce_records[2] {
            operation.events = vec![queued_event.clone()];
        }
        assert!(
            validate_records(&valid_produce_records).is_ok(),
            "catalog-derived zero-cost Produce baseline must validate"
        );
        let mut wrong_job_id = valid_produce_records.clone();
        if let EconomyLogRecord::CommandBoundary(command) = &mut wrong_job_id[1]
            && let Ok(applied) = &mut command.result.outcome
        {
            applied.job_id = Some(turts_sim::JobId(job_id + 1));
        }
        assert!(
            validate_records(&wrong_job_id)
                .unwrap_err()
                .contains("aggregate JobId"),
            "accepted Produce must report the first catalog-derived JobId"
        );

        let (mut costed_before, recipe) = producer_order_state(false);
        let resource = turts_mod_api::ContentId::parse("fixture:coin").unwrap();
        let cost = turts_sim::CostView {
            source: turts_mod_api::CostSource::SlotBalance,
            resource: resource.clone(),
            amount: 5,
        };
        costed_before
            .catalog_mut()
            .unwrap()
            .resource_kinds
            .push((resource.clone(), turts_mod_api::ResourceKind::Balance));
        costed_before.catalog_mut().unwrap().recipes[0].costs = vec![cost.clone()];
        costed_before.economy.balances.push(turts_sim::BalanceView {
            slot: 0,
            resource: resource.clone(),
            on_hand: 100,
            reserved: 0,
        });
        let costed_job_id = costed_before.allocators.next_values().2;
        let costed_event = super::event_for_order(
            &costed_before,
            1,
            turts_sim::EconomyEventKind::ProductionQueued {
                producer: 1,
                job: costed_job_id,
                recipe: recipe.clone(),
            },
        )
        .unwrap();
        let charged_line = turts_sim::ReservationLineView {
            endpoint: turts_sim::ReservationEndpointView::Slot(0),
            resource: resource.clone(),
            amount: 5,
        };
        let mut costed_after = costed_before.clone();
        costed_after.pending_events.push(costed_event.clone());
        costed_after.next_event_ordinal = costed_event.ordinal.checked_add(1);
        costed_after.economy.balances[0].on_hand = 95;
        costed_after.raw_queues[0]
            .jobs
            .push(turts_sim::economy::views::RawJobAudit {
                funding: None,

                id: costed_job_id,
                recipe: recipe.clone(),
                stage: turts_sim::JobStage::Queued,
                elapsed_ticks: 0,
                duration_ticks: 20,
                charged: vec![charged_line],
                reservation: None,
            });
        costed_after.economy.queues[0]
            .jobs
            .push(turts_sim::JobView {
                id: costed_job_id,
                recipe: recipe.clone(),
                stage: turts_sim::JobStage::Queued,
                elapsed_ticks: 0,
                duration_ticks: 20,
                charged: vec![cost],
                reserved: vec![],
            });
        let (next_unit, next_node, _) = costed_before.allocators.next_values();
        costed_after
            .allocators
            .set_next_values(next_unit, next_node, costed_job_id + 1);
        let costed_command = one_order_command(
            "fixture:produce",
            turts_mod_api::Behaviour::Produce,
            turts_mod_api::TargetKind::Content,
            turts_sim::OrderTargetSim::Content(recipe.clone()),
            order_policy(
                "fixture:produce",
                turts_mod_api::Behaviour::Produce,
                turts_mod_api::TargetKind::Content,
                vec![(
                    "fixture:producer",
                    false,
                    false,
                    false,
                    true,
                    false,
                    false,
                    true,
                )],
            ),
        );
        let mut valid_costed = single_order_records(
            costed_before.clone(),
            costed_after.clone(),
            costed_command.clone(),
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::Operation(operation) = &mut valid_costed[2] {
            operation.events = vec![costed_event.clone()];
        }
        assert!(
            validate_records(&valid_costed).is_ok(),
            "ChargeOnQueue baseline must debit exactly the declared cost"
        );
        let mut wrong_payment = costed_after;
        wrong_payment.economy.balances[0].on_hand = 100;
        wrong_payment.raw_queues[0].jobs[0].charged.clear();
        wrong_payment.economy.queues[0].jobs[0].charged.clear();
        let mut wrong_payment_records = single_order_records(
            costed_before,
            wrong_payment,
            costed_command,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::Operation(operation) = &mut wrong_payment_records[2] {
            operation.events = vec![costed_event];
        }
        let error = validate_records(&wrong_payment_records).unwrap_err();
        assert!(
            error.contains("Produce changed state outside the catalog-derived job"),
            "{error}"
        );

        let mut missing_job = produced;
        missing_job.raw_queues[0].jobs.clear();
        missing_job.economy.queues[0].jobs.clear();
        missing_job
            .allocators
            .set_next_values(next_unit, next_node, job_id);
        let mut produce_records = single_order_records(
            before.clone(),
            missing_job,
            produce,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::Operation(operation) = &mut produce_records[2] {
            operation.events = vec![queued_event];
        }
        let produce_error = validate_records(&produce_records).unwrap_err();
        assert!(
            produce_error.contains("Produce changed state outside the catalog-derived job"),
            "{produce_error}"
        );

        let (before, _recipe) = producer_order_state(true);
        let job = &before.raw_queues[0].jobs[0];
        let canceled_event = super::event_for_order(
            &before,
            1,
            turts_sim::EconomyEventKind::ProductionCancelled {
                producer: 1,
                job: 1,
                released: vec![],
                refunded: vec![],
            },
        )
        .unwrap();
        let mut canceled = before.clone();
        canceled.pending_events.push(canceled_event.clone());
        canceled.next_event_ordinal = canceled_event.ordinal.checked_add(1);
        canceled.raw_queues[0].jobs.clear();
        canceled.economy.queues[0].jobs.clear();
        let cancel = one_order_command(
            "fixture:cancel",
            turts_mod_api::Behaviour::CancelProduction,
            turts_mod_api::TargetKind::Job,
            turts_sim::OrderTargetSim::Job(turts_sim::JobId(job.id)),
            order_policy(
                "fixture:cancel",
                turts_mod_api::Behaviour::CancelProduction,
                turts_mod_api::TargetKind::Job,
                vec![(
                    "fixture:producer",
                    false,
                    false,
                    false,
                    true,
                    false,
                    false,
                    true,
                )],
            ),
        );
        let mut valid_cancel_records = single_order_records(
            before.clone(),
            canceled.clone(),
            cancel.clone(),
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::Operation(operation) = &mut valid_cancel_records[2] {
            operation.events = vec![canceled_event.clone()];
        }
        assert!(
            validate_records(&valid_cancel_records).is_ok(),
            "catalog-derived zero-cost Cancel baseline must validate"
        );

        let (mut costed_cancel_before, _recipe) = producer_order_state(true);
        let resource = turts_mod_api::ContentId::parse("fixture:coin").unwrap();
        let cost = turts_sim::CostView {
            source: turts_mod_api::CostSource::SlotBalance,
            resource: resource.clone(),
            amount: 5,
        };
        let charged = turts_sim::ReservationLineView {
            endpoint: turts_sim::ReservationEndpointView::Slot(0),
            resource: resource.clone(),
            amount: 5,
        };
        costed_cancel_before
            .catalog_mut()
            .unwrap()
            .resource_kinds
            .push((resource.clone(), turts_mod_api::ResourceKind::Balance));
        costed_cancel_before.catalog_mut().unwrap().recipes[0].costs = vec![cost.clone()];
        costed_cancel_before
            .economy
            .balances
            .push(turts_sim::BalanceView {
                slot: 0,
                resource: resource.clone(),
                on_hand: 95,
                reserved: 0,
            });
        costed_cancel_before.raw_queues[0].jobs[0].charged = vec![charged.clone()];
        costed_cancel_before.economy.queues[0].jobs[0].charged = vec![cost];
        let refunded_event = super::event_for_order(
            &costed_cancel_before,
            1,
            turts_sim::EconomyEventKind::ProductionCancelled {
                producer: 1,
                job: 1,
                released: vec![],
                refunded: vec![turts_sim::CostLine {
                    source: turts_sim::EventSource::Slot(0),
                    resource: resource.clone(),
                    amount: 5,
                }],
            },
        )
        .unwrap();
        let mut costed_canceled = costed_cancel_before.clone();
        costed_canceled.raw_queues[0].jobs.clear();
        costed_canceled.economy.queues[0].jobs.clear();
        costed_canceled.economy.balances[0].on_hand = 100;
        costed_canceled.pending_events.push(refunded_event.clone());
        costed_canceled.next_event_ordinal = refunded_event.ordinal.checked_add(1);
        let costed_cancel = one_order_command(
            "fixture:cancel",
            turts_mod_api::Behaviour::CancelProduction,
            turts_mod_api::TargetKind::Job,
            turts_sim::OrderTargetSim::Job(turts_sim::JobId(1)),
            order_policy(
                "fixture:cancel",
                turts_mod_api::Behaviour::CancelProduction,
                turts_mod_api::TargetKind::Job,
                vec![(
                    "fixture:producer",
                    false,
                    false,
                    false,
                    true,
                    false,
                    false,
                    true,
                )],
            ),
        );
        let mut costed_cancel_records = single_order_records(
            costed_cancel_before.clone(),
            costed_canceled.clone(),
            costed_cancel.clone(),
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::Operation(operation) = &mut costed_cancel_records[2] {
            operation.events = vec![refunded_event.clone()];
        }
        assert!(
            validate_records(&costed_cancel_records).is_ok(),
            "catalog-derived queued Cancel must refund charged cost"
        );
        let mut missing_refund = costed_canceled;
        missing_refund.economy.balances[0].on_hand = 95;
        let mut missing_refund_records = single_order_records(
            costed_cancel_before,
            missing_refund,
            costed_cancel,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::Operation(operation) = &mut missing_refund_records[2] {
            operation.events = vec![refunded_event];
        }
        let refund_error = validate_records(&missing_refund_records).unwrap_err();
        assert!(
            refund_error.contains("Cancel changed state outside requested job removal, refund")
                || refund_error.contains("paid-work ledger differs from cumulative progress debit"),
            "Cancel must credit catalog-derived refunds: {refund_error}"
        );

        let mut cancel_records = single_order_records(
            before.clone(),
            {
                let mut missing_cancel = before.clone();
                missing_cancel.pending_events.push(canceled_event.clone());
                missing_cancel.next_event_ordinal = canceled_event.ordinal.checked_add(1);
                missing_cancel
            },
            cancel,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::Operation(operation) = &mut cancel_records[2] {
            operation.events = vec![canceled_event];
        }
        let cancel_error = validate_records(&cancel_records).unwrap_err();
        assert!(
            cancel_error.contains("Cancel changed state outside requested job removal"),
            "{cancel_error}"
        );

        let mut before = one_moving_unit_state();
        before.unit_types[0].content_id = "fixture:machine".to_owned();
        let disable = one_order_command(
            "fixture:disable",
            turts_mod_api::Behaviour::SetEnabled(false),
            turts_mod_api::TargetKind::None,
            turts_sim::OrderTargetSim::None,
            order_policy(
                "fixture:disable",
                turts_mod_api::Behaviour::SetEnabled(false),
                turts_mod_api::TargetKind::None,
                vec![(
                    "fixture:machine",
                    false,
                    false,
                    false,
                    false,
                    false,
                    false,
                    true,
                )],
            ),
        );
        let records = single_order_records(
            before.clone(),
            before.clone(),
            disable,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        let error = validate_records(&records).unwrap_err();
        assert!(
            error.contains("SetEnabled for unit 1 has the wrong state-change event"),
            "{error}"
        );

        let idempotent = one_order_command(
            "fixture:enable",
            turts_mod_api::Behaviour::SetEnabled(true),
            turts_mod_api::TargetKind::None,
            turts_sim::OrderTargetSim::None,
            order_policy(
                "fixture:enable",
                turts_mod_api::Behaviour::SetEnabled(true),
                turts_mod_api::TargetKind::None,
                vec![(
                    "fixture:machine",
                    false,
                    false,
                    false,
                    false,
                    false,
                    false,
                    true,
                )],
            ),
        );
        let records = single_order_records(
            before.clone(),
            before,
            idempotent,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        assert!(
            validate_records(&records).is_ok(),
            "already-enabled idempotent SetEnabled must validate without an event"
        );
    }

    #[test]
    fn validator_accepts_zero_cost_reserve_then_charge_produce_and_cancel() {
        let (mut before, recipe) = producer_order_state(false);
        before.catalog_mut().unwrap().recipes[0].payment =
            turts_mod_api::PaymentPolicy::ReserveThenCharge;
        let job_id = before.allocators.next_values().2;
        let queued_event = super::event_for_order(
            &before,
            1,
            turts_sim::EconomyEventKind::ProductionQueued {
                producer: 1,
                job: job_id,
                recipe: recipe.clone(),
            },
        )
        .unwrap();
        let mut produced = before.clone();
        produced.pending_events.push(queued_event.clone());
        produced.next_event_ordinal = queued_event.ordinal.checked_add(1);
        produced.raw_queues[0]
            .jobs
            .push(turts_sim::economy::views::RawJobAudit {
                funding: None,

                id: job_id,
                recipe: recipe.clone(),
                stage: turts_sim::JobStage::Queued,
                elapsed_ticks: 0,
                duration_ticks: 20,
                charged: vec![],
                reservation: Some(turts_sim::economy::views::RawReservationAudit {
                    job_id,
                    lines: vec![],
                }),
            });
        produced.economy.queues[0].jobs.push(turts_sim::JobView {
            id: job_id,
            recipe: recipe.clone(),
            stage: turts_sim::JobStage::Queued,
            elapsed_ticks: 0,
            duration_ticks: 20,
            charged: vec![],
            reserved: vec![],
        });
        produced
            .ledger_claims
            .push(turts_sim::ReservationClaimView::Active {
                map_job_id: job_id,
                token_job_id: job_id,
                lines: vec![],
            });
        let (next_unit, next_node, _) = before.allocators.next_values();
        produced
            .allocators
            .set_next_values(next_unit, next_node, job_id + 1);
        let produce = one_order_command(
            "fixture:produce",
            turts_mod_api::Behaviour::Produce,
            turts_mod_api::TargetKind::Content,
            turts_sim::OrderTargetSim::Content(recipe.clone()),
            order_policy(
                "fixture:produce",
                turts_mod_api::Behaviour::Produce,
                turts_mod_api::TargetKind::Content,
                vec![(
                    "fixture:producer",
                    false,
                    false,
                    false,
                    true,
                    false,
                    false,
                    true,
                )],
            ),
        );
        let mut produce_records = single_order_records(
            before.clone(),
            produced.clone(),
            produce,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::Operation(operation) = &mut produce_records[2] {
            operation.events = vec![queued_event];
        }
        assert!(
            validate_records(&produce_records).is_ok(),
            "ReserveThenCharge with no cost lines still captures Some(empty) reservation"
        );

        let canceled_event = super::event_for_order(
            &produced,
            1,
            turts_sim::EconomyEventKind::ProductionCancelled {
                producer: 1,
                job: job_id,
                released: vec![],
                refunded: vec![],
            },
        )
        .unwrap();
        let mut canceled = produced.clone();
        canceled.raw_queues[0].jobs.clear();
        canceled.economy.queues[0].jobs.clear();
        canceled.ledger_claims[0] = turts_sim::ReservationClaimView::Closed { map_job_id: job_id };
        canceled.pending_events.push(canceled_event.clone());
        canceled.next_event_ordinal = canceled_event.ordinal.checked_add(1);
        let cancel = one_order_command(
            "fixture:cancel",
            turts_mod_api::Behaviour::CancelProduction,
            turts_mod_api::TargetKind::Job,
            turts_sim::OrderTargetSim::Job(turts_sim::JobId(job_id)),
            order_policy(
                "fixture:cancel",
                turts_mod_api::Behaviour::CancelProduction,
                turts_mod_api::TargetKind::Job,
                vec![(
                    "fixture:producer",
                    false,
                    false,
                    false,
                    true,
                    false,
                    false,
                    true,
                )],
            ),
        );
        let mut cancel_records = single_order_records(
            produced.clone(),
            canceled.clone(),
            cancel.clone(),
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::Operation(operation) = &mut cancel_records[2] {
            operation.events = vec![canceled_event.clone()];
        }
        assert!(
            validate_records(&cancel_records).is_ok(),
            "Cancel closes an empty reservation claim even though it releases no account lines"
        );

        let mut leaked_claim = canceled;
        leaked_claim.ledger_claims[0] = produced.ledger_claims[0].clone();
        let mut leaked_claim_records = single_order_records(
            produced,
            leaked_claim,
            cancel,
            vec![1],
            vec![],
            turts_sim::economy::transaction::AuditPhase::Orders,
        );
        if let EconomyLogRecord::Operation(operation) = &mut leaked_claim_records[2] {
            operation.events = vec![canceled_event];
        }
        assert!(
            validate_records(&leaked_claim_records)
                .unwrap_err()
                .contains("reservation claims"),
            "leaving the empty claim active after Cancel is rejected"
        );
    }

    #[test]
    fn validator_replays_a_real_order_move_operation_by_subject() {
        use turts_mod_api::{Footprint, PackageId, UnitDef, UnitRegistry};
        use turts_sim::{
            Command, CommandKind, CommandQueue, OrderCommand, OrderTargetSim, QueueMode,
            UnitOrders, UnitTypes,
        };
        let mut app = headless_app(20);
        let kind = app
            .world_mut()
            .resource_mut::<UnitTypes>()
            .register_unit_type(
                &PackageId("test".into()),
                UnitDef {
                    upkeep: Vec::new(),
                    powered_by: None,
                    terrain_tools: Vec::new(),
                    terrain_cargo: None,
                    terrain_class: None,
                    terrain_foundation: None,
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
        let unit_id = turts_mod_api::ContentId::parse("test:walker").unwrap();
        let order_id = turts_mod_api::ContentId::parse("test:move").unwrap();
        let mut catalog = turts_mod_api::ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_tools: Default::default(),
            terrain_movement_classes: Default::default(),
            bots: Default::default(),
            combat: None,
            resources: std::collections::BTreeMap::new(),
            units: std::collections::BTreeMap::new(),
            nodes: std::collections::BTreeMap::new(),
            production: std::collections::BTreeMap::new(),
            recipes: std::collections::BTreeMap::new(),
            technologies: std::collections::BTreeMap::new(),
            orders: std::collections::BTreeMap::new(),
            order_queue_depths: std::collections::BTreeMap::new(),
            smart_orders: std::collections::BTreeMap::new(),
            source_files: std::collections::BTreeMap::new(),
        };
        catalog.units.insert(
            unit_id.clone(),
            turts_mod_api::ResolvedUnit {
                upkeep: Vec::new(),
                powered_by: None,
                terrain_tools: Vec::new(),
                terrain_cargo: None,
                terrain_class: None,
                terrain_foundation: None,
                vision: None,
                repairer: None,

                consumes: Vec::new(),
                income: None,
                provides: Vec::new(),

                acquire: None,
                armour: None,
                constructor: None,
                placement: None,
                build_area: None,
                id: unit_id,
                name: "Walker".into(),
                footprint: Footprint::Circle { radius: 0.5 },
                movement: Some(turts_mod_api::MovementDef::ground(3.0)),
                inventory: None,
                gatherer: None,
                drop_off: None,
                producer: None,
                output_inventory: None,
                extractor: None,
                conveyor: None,
                inserter: None,
                machine: None,
                research: None,
                health: None,
                weapon: None,
                removal: None,
                field: None,
            },
        );
        catalog.orders.insert(
            order_id.clone(),
            turts_mod_api::OrderDef {
                id: order_id.local.clone(),
                name: "Move".into(),
                behaviour: turts_mod_api::Behaviour::Move,
                target: turts_mod_api::TargetKind::Point,
                fire: None,
                engage: None,
                icon: String::new(),
                hotkey: String::new(),
                cursor: None,
                card: None,
                units: vec![],
                description: String::new(),
            },
        );
        app.world_mut()
            .insert_resource(turts_sim::bootstrap::InstalledCatalog(catalog));
        app.world_mut().spawn((
            turts_sim::UnitId(1),
            turts_sim::UnitType(kind),
            turts_sim::Owner(turts_sim::SlotId(0)),
            turts_sim::Position(bevy_math::Vec2::new(2.0, 2.0)),
            UnitOrders {
                current: Some(turts_sim::Order {
                    order: turts_mod_api::ContentId::parse("test:old_move").unwrap(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: OrderTargetSim::Point(bevy_math::Vec2::new(4.0, 4.0)),
                    group: 0,
                }),
                ..Default::default()
            },
        ));
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let initial_state = turts_sim::audit_state(app.world_mut());
        let command = Command {
            slot: turts_sim::SlotId(0),
            seq: 1,
            kind: CommandKind::Order(Box::new(OrderCommand {
                order: turts_mod_api::ContentId::parse("test:move").unwrap(),
                behaviour: turts_mod_api::Behaviour::Move,
                units: vec![1],
                target_kind: turts_mod_api::TargetKind::Point,
                policy: Some(turts_sim::OrderPolicyAudit {
                    id: turts_mod_api::ContentId::parse("test:move").unwrap(),
                    behaviour: turts_mod_api::Behaviour::Move,
                    target: turts_mod_api::TargetKind::Point,
                    fire: None,
                    engage: None,
                    units: vec![],
                    queue_depth: 16,
                    unit_capabilities: vec![turts_sim::OrderUnitCapabilitiesAudit {
                        terrain_worker: false,
                        cargo_unloader: false,
                        unit: "test:walker".into(),
                        movement: true,
                        weapon: false,
                        gatherer: false,
                        producer: false,
                        research: false,
                        removable: false,
                        toggleable: false,
                    }],
                }),
                target: OrderTargetSim::Point(bevy_math::Vec2::new(12.0, 12.0)),
                queue: QueueMode::Replace,
                group: 0,
                allowed_units: vec![],
                queue_depth: 16,
            })),
        };
        app.world_mut()
            .resource_mut::<CommandQueue>()
            .0
            .push_back(command);
        turts_sim::drain_commands(app.world_mut());
        let mut trail = app.world_mut().resource_mut::<AuditTrail>();
        let commands = trail.drain_commands();
        let operations = trail.drain_operations();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].operation_end_id, None);
        assert_eq!(operations.len(), 1);
        assert_eq!(operations[0].unit_id, Some(1));
        let mut records = vec![
            EconomyLogRecord::Initial(initial_state),
            EconomyLogRecord::CommandBoundary(commands[0].clone()),
            EconomyLogRecord::Operation(operations[0].clone()),
        ];
        assert!(validate_records(&records).is_ok());
        if let EconomyLogRecord::Operation(operation) = &mut records[2] {
            operation.unit_id = Some(99);
        }
        assert!(
            validate_records(&records)
                .unwrap_err()
                .contains("outside its envelope")
        );
    }

    #[test]
    fn audit_rejects_state_change_between_operations_for_new_tables() {
        use turts_sim::economy::views_m3::RawBeltAudit;
        let previous_operation_after = initial();
        let mut next_operation_before = previous_operation_after.clone();
        next_operation_before.raw_belts.push(RawBeltAudit {
            first_piece: 91,
            definition: turts_mod_api::ContentId::parse("fixture:belt").unwrap(),
            owner_slot: 0,
            slots_per_piece: 1,
            slots_per_second: 1,
            rate_carry: 0,
            raw_slots: Vec::new(),
            pieces: Vec::new(),
        });
        let error =
            validate_operation_continuity(&previous_operation_after, &next_operation_before, false)
                .unwrap_err();
        assert!(error.contains("discontinuous"));
    }

    #[test]
    fn reader_rejects_malformed_and_empty_lines() {
        assert!(
            read_jsonl(Cursor::new(b"{bad}\n".as_slice()))
                .unwrap_err()
                .contains("line 1")
        );
        assert!(
            read_jsonl(Cursor::new(b"\n".as_slice()))
                .unwrap_err()
                .contains("empty")
        );
    }

    #[test]
    fn replay_validation_requires_initial_and_matching_operation() {
        assert!(validate_records(&[]).unwrap_err().contains("Initial"));
        let state = initial();
        let records = vec![EconomyLogRecord::Initial(state)];
        validate_records(&records).unwrap();
    }
    #[test]
    fn actor_command_witness_preserves_ordinary_operation_checks() {
        use crate::{ActorLogIdentity, ActorLogRecord, ActorPhase, ActorTask};
        use turts_net_protocol::{
            OrderEnvelope, OrderResult, OrderTarget, PlayerCommand, Pos, QueueMode, UnitId,
        };
        let mut records = valid_point_move_records();
        for record in &mut records {
            match record {
                EconomyLogRecord::Initial(state) => state.claims[0] = Some(u64::MAX),
                EconomyLogRecord::CommandBoundary(command) => {
                    command.before.claims[0] = Some(u64::MAX);
                    command.after.claims[0] = Some(u64::MAX);
                }
                EconomyLogRecord::Operation(operation) => {
                    operation.before.claims[0] = Some(u64::MAX);
                    operation.after.claims[0] = Some(u64::MAX);
                }
                _ => {}
            }
        }
        validate_records(&records).expect("ordinary foundation fixture");
        let EconomyLogRecord::CommandBoundary(boundary) = &records[1] else {
            unreachable!()
        };
        let tick = boundary.before.economy.tick;
        let actor = ActorLogIdentity::Bot {
            profile: turts_mod_api::ContentId::parse("fixture:policy").unwrap(),
            slot: 0,
        };
        let submission = EconomyLogRecord::Actor(ActorLogRecord::Submission {
            tick,
            ordinal: 1,
            actor: actor.clone(),
            sequence: 1,
            task: Some(ActorTask {
                controller: "squad".into(),
                goal: "advance".into(),
                instance: "main".into(),
            }),
            envelope: PlayerCommand {
                seq: 1,
                order: OrderEnvelope {
                    order: "fixture:move".into(),
                    units: vec![UnitId(1)],
                    target: OrderTarget::Point(Pos { x: 8.0, y: 8.0 }),
                    queue: QueueMode::Replace,
                    group: 1,
                },
            },
        });
        let result = EconomyLogRecord::Actor(ActorLogRecord::Result {
            tick,
            ordinal: 1,
            actor,
            sequence: 1,
            result: OrderResult {
                seq: 1,
                tick,
                accepted: vec![UnitId(1)],
                refused: vec![],
                envelope: None,
                job_id: None,
            },
        });
        records.insert(
            1,
            EconomyLogRecord::Actor(ActorLogRecord::Lifecycle {
                tick,
                humans_present: false,
                phase: ActorPhase::Running,
            }),
        );
        records.insert(2, submission);
        records.insert(3, result);
        records.insert(
            1,
            EconomyLogRecord::Actor(ActorLogRecord::Installation(crate::ActorInstallation {
                locked_package_hash: format!("sha256:{}", "ab".repeat(32)),
                engine_api: turts_mod_api::ENGINE_API_VERSION.into(),
                protocol: turts_net_protocol::NET_PROTOCOL_VERSION,
                bots: vec![crate::ActorBotInstallation {
                    slot: 0,
                    profile: turts_mod_api::ContentId::parse("fixture:policy").unwrap(),
                    seed: 17,
                    profile_hash: "cd".repeat(32),
                }],
                limits: crate::ActorOperatorLimits {
                    queries: 32,
                    candidates: 4096,
                    rows: 1024,
                    proposals: 32,
                    commands: 8,
                    affected_units: 256,
                    pending_requests: 64,
                    pending_accounts: 512,
                    projection_rows: 65536,
                    lease_steps: 8,
                    page_rows: 64,
                    cursor_records: 1024,
                },
            })),
        );
        validate_records(&records).expect("actor records supplement a valid ordinary operation");
        let mut missing_operation = records.clone();
        missing_operation.retain(|record| !matches!(record, EconomyLogRecord::Operation(_)));
        assert!(
            validate_records(&missing_operation)
                .unwrap_err()
                .contains("matching operation")
        );
        let mut changed_result = records.clone();
        if let EconomyLogRecord::Actor(ActorLogRecord::Result { result, .. }) =
            &mut changed_result[4]
        {
            result.accepted[0] = UnitId(2);
        }
        assert!(
            validate_records(&changed_result)
                .unwrap_err()
                .contains("ordinary witness")
        );
        let mut changed_target = records;
        if let EconomyLogRecord::Actor(ActorLogRecord::Submission { envelope, .. }) =
            &mut changed_target[3]
        {
            envelope.order.target = OrderTarget::Point(Pos { x: 9.0, y: 8.0 });
        }
        assert!(
            validate_records(&changed_target)
                .unwrap_err()
                .contains("ordinary witness")
        );
    }

    /// The sink leaves the catalog out of a state when it is the very `Arc` of the first record, and only
    /// then: a catalog that is equal but another `Arc`, or different, stays in the record, so the rule "an
    /// operation changed the immutable catalog snapshot" still compares it. The reader puts the catalog back
    /// (`restore_catalogs`, `StreamValidator::push_owned`). Red when `elide_catalog` drops a catalog that
    /// is not the first one (a changed catalog then passes as unchanged), or when the reader does not put
    /// the catalog back (a replay of the file then differs from the live match).
    #[test]
    fn an_elided_catalog_comes_back_and_a_different_one_stays() {
        let (mut initial, _) = producer_order_state(false);
        initial.resources.catalog = true;
        let first = initial.catalog.clone();
        let shared = initial.clone();
        let mut equal = initial.clone();
        equal.catalog = Some(std::sync::Arc::new((**first.as_ref().unwrap()).clone()));
        let mut other = initial.clone();
        other.catalog_mut().unwrap().resource_kinds.push((
            turts_mod_api::ContentId::parse("fixture:extra").unwrap(),
            turts_mod_api::ResourceKind::Balance,
        ));
        let tick = |tick: u32, before: &AuditState, state: &AuditState| EconomyLogRecord::Tick {
            tick,
            before: before.clone(),
            state: state.clone(),
            events: Vec::new(),
        };
        let whole = vec![
            EconomyLogRecord::Initial(initial.clone()),
            tick(1, &shared, &equal),
            tick(2, &other, &shared),
        ];
        let mut written = whole.clone();
        for record in written.iter_mut() {
            crate::replay::elide_catalog(record, &first);
        }
        let EconomyLogRecord::Tick { before, state, .. } = &written[1] else {
            panic!("tick")
        };
        // The sink says what to leave out in the handle and changes no body.
        assert!(
            before.wire().catalog_elided && before.catalog.is_some(),
            "the very Arc is left out"
        );
        assert!(
            !state.wire().catalog_elided,
            "an equal catalog of another Arc stays"
        );
        let EconomyLogRecord::Tick { before, state, .. } = &written[2] else {
            panic!("tick")
        };
        assert!(!before.wire().catalog_elided, "a different catalog stays");
        assert!(state.wire().catalog_elided);
        let text = serde_json::to_string(&written[1]).unwrap();
        assert!(
            text.contains("\"catalog\":null"),
            "the text of an elided catalog is null"
        );
        let mut read: Vec<EconomyLogRecord> = written
            .iter()
            .map(|record| serde_json::from_str(&serde_json::to_string(record).unwrap()).unwrap())
            .collect();
        crate::replay::restore_catalogs(&mut read).unwrap();
        assert_eq!(read, whole, "the reader gives back the whole states");
        let EconomyLogRecord::Tick { before, .. } = &read[2] else {
            panic!("tick")
        };
        assert!(!crate::replay::same_catalog(&before.catalog, &first));
    }
}
