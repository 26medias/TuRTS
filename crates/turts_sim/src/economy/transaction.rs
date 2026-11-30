use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use super::world_mark::{WorldMark, ignored_resources};

use bevy_ecs::{entity::Entity, prelude::Resource, world::World};
use turts_mod_api::ContentId;

#[path = "transaction_m3.rs"]
mod transaction_m3;
#[allow(unused_imports)] // Later M3 tasks use these stable internal entry points.
pub(crate) use transaction_m3::{extract_from_node, remove_unit, split_line};

use crate::{
    Owner, RejectReason, SlotId, UnitId,
    economy::views::AuditState,
    economy::{
        EconomyOrders, NodeRecord,
        combat::WeaponState,
        conveyor::BeltLine,
        events::{
            EconomyEvent, EconomyEventKind, NextEventOrdinal, PendingEconomyEvents, RemovedThisTick,
        },
        extractor::ExtractorState,
        inserter::InserterState,
        ledger::{
            Account, EconomyLedger, Endpoint, Inventory, Reservation, ReservationClaim,
            ReservationLine,
        },
        production::ProductionQueues,
    },
    ids::{IdAllocators, JobId},
    slots::Slots,
};

#[derive(Resource, Debug, Default)]
pub struct AuditTrail {
    pub enabled: bool,
    pub valid: bool,
    /// Who makes the commands that the audit records now. A game operation sets it to Script
    /// while it applies an order (`with_command_origin`).
    pub(crate) origin: crate::gameops::CommandOrigin,
    pub commands: Vec<CommandAudit>,
    pub operations: Vec<OperationAudit>,
    pub ticks: Vec<TickAudit>,
    next_operation_id: u64,
    capture_depth: u32,
    tick_before: Option<AuditState>,
    /// The catalog snapshot of the last `audit_state` and the change tick of its resource.
    catalog_cache: Option<(u32, std::sync::Arc<crate::economy::views::CatalogAudit>)>,
    /// The columns of the terrain of the last `audit_state` and the edit count of the terrain at that time.
    terrain_cache: Option<(u64, crate::terrain::TerrainColumns)>,
    /// Set at the start and at the end of a tick: the next `audit_state` compares the cached columns
    /// with the live ones before it uses them (`terrain::columns_match`).
    verify_terrain: bool,
    /// The state of the last build and the mark of the world right after it. The next capture uses it when the
    /// world was not written since (`current_state`).
    last_state: Option<(WorldMark, AuditState)>,
    /// `TURTS_AUDIT_VERIFY_REUSE`: each reuse of `last_state` builds a new state too and stops the process
    /// when they differ. The proof that the reuse changes no state; slow.
    verify_reuse: bool,
    /// The resources whose type path starts with one of these are not state of the match: a write of one is not a
    /// reason to build a new audit state (see `WorldMark`). The host adds its own.
    ignored_prefixes: Vec<&'static str>,
    /// Rows of a state that follow a resource that does not change in a match (`views::cached_rows`).
    pub(crate) rows: StaticRows,
}

/// The rows that `audit_state` builds once and hands on while their resources keep the same change tick: the unit
/// types, the compiled durations and the sight rows of the unit types (about a seventh of the time of a build).
#[derive(Debug, Default)]
pub(crate) struct StaticRows {
    pub(crate) unit_types: Option<(u64, Vec<crate::economy::views::UnitTypeView>)>,
    pub(crate) durations: Option<(u64, Vec<crate::economy::views::DurationAudit>)>,
    pub(crate) sight_types: Option<(u64, Vec<crate::visibility::SightTypeAudit>)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandAudit {
    /// Who made the command. A command that a script made is applied in `SimSet::GameOps`; its
    /// result is not a player result (design 14.5). A log from before this field is Player.
    #[serde(
        default,
        skip_serializing_if = "crate::gameops::CommandOrigin::is_player"
    )]
    pub origin: crate::gameops::CommandOrigin,
    pub operation_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_end_id: Option<u64>,
    pub input: crate::command::Command,
    pub result: crate::command::CommandResult,
    pub before: AuditState,
    pub after: AuditState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OperationAudit {
    pub operation_id: u64,
    #[serde(default)]
    pub phase: AuditPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_id: Option<u32>,
    pub before: AuditState,
    pub after: AuditState,
    pub events: Vec<EconomyEvent>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditPhase {
    Command,
    Orders,
    PostMovementOrders,
    /// A game operation of `SimSet::GameOps` (not an order).
    GameOps,
    /// The placement of a held construction request (`construction::run_construction`, `SimSet::Construction`).
    /// It runs before the commands and before the movement of its tick, so it does not use up the
    /// movement of the tick as an `Other` operation does. A new site appears; nothing else is promised.
    Construction,
    /// A forfeit of the host (a human who did not come back): one write of the outcome table
    /// before the commands and before the movement of its tick. Unlike `Outcome`, it does not
    /// use up the movement of the tick. The audit checks the same shape of change.
    Forfeit,
    /// A change of the match outcome that is not a command: a forfeit of the host (a human who
    /// did not come back) or the victory rule at the end of the tick. The audit checks that only
    /// the outcome table changed, and that no result was changed or removed.
    Outcome,
    #[default]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TickAudit {
    pub tick: u32,
    pub before: AuditState,
    pub after: AuditState,
    pub events: Vec<EconomyEvent>,
}

impl AuditTrail {
    pub(crate) fn cached_catalog(
        &self,
        tick: u32,
    ) -> Option<std::sync::Arc<crate::economy::views::CatalogAudit>> {
        self.catalog_cache
            .as_ref()
            .filter(|(cached, _)| *cached == tick)
            .map(|(_, catalog)| std::sync::Arc::clone(catalog))
    }

    /// The cached columns for this edit count of the terrain. When the flag `verify_terrain` is set, the
    /// caller must compare them with the live terrain.
    pub(crate) fn cached_terrain(&self, revision: u64) -> Option<crate::terrain::TerrainColumns> {
        self.terrain_cache
            .as_ref()
            .filter(|(cached, _)| *cached == revision)
            .map(|(_, columns)| columns.clone())
    }

    pub(crate) fn cache_terrain(&mut self, revision: u64, columns: crate::terrain::TerrainColumns) {
        self.terrain_cache = Some((revision, columns));
    }

    pub(crate) fn take_verify_terrain(&mut self) -> bool {
        std::mem::take(&mut self.verify_terrain)
    }

    pub(crate) fn verify_terrain_next(&mut self) {
        self.verify_terrain = true;
    }

    pub(crate) fn cache_catalog(
        &mut self,
        tick: u32,
        catalog: std::sync::Arc<crate::economy::views::CatalogAudit>,
    ) {
        self.catalog_cache = Some((tick, catalog));
    }

    pub fn enable(&mut self) {
        self.enabled = true;
        self.valid = true;
        self.verify_reuse = std::env::var_os("TURTS_AUDIT_VERIFY_REUSE").is_some();
        if !self.ignored_prefixes.contains(&"bevy_") {
            self.ignored_prefixes.push("bevy_");
        }
    }

    /// A resource whose type path starts with `prefix` is host plumbing, not state of the match
    /// (`turts_server::`). A write of it is not a reason to build a new audit state.
    pub fn ignore_resources_named(&mut self, prefix: &'static str) {
        if !self.ignored_prefixes.contains(&prefix) {
            self.ignored_prefixes.push(prefix);
        }
    }
    pub fn disable(&mut self) {
        self.enabled = false;
    }
    pub fn drain_commands(&mut self) -> Vec<CommandAudit> {
        std::mem::take(&mut self.commands)
    }
    pub fn drain_operations(&mut self) -> Vec<OperationAudit> {
        std::mem::take(&mut self.operations)
    }
    pub fn drain_ticks(&mut self) -> Vec<TickAudit> {
        std::mem::take(&mut self.ticks)
    }
}

/// The places where two JSON values differ (at most 8; objects by key, lists by index), for the message of
/// `TURTS_AUDIT_VERIFY_REUSE`.
fn differing_paths(
    left: &serde_json::Value,
    right: &serde_json::Value,
    path: String,
    found: &mut Vec<String>,
) {
    use serde_json::Value;
    if found.len() >= 8 || left == right {
        return;
    }
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            for key in left
                .keys()
                .chain(right.keys().filter(|key| !left.contains_key(*key)))
            {
                differing_paths(
                    left.get(key).unwrap_or(&Value::Null),
                    right.get(key).unwrap_or(&Value::Null),
                    format!("{path}/{key}"),
                    found,
                );
            }
        }
        (Value::Array(left), Value::Array(right)) if left.len() == right.len() => {
            for (index, (left, right)) in left.iter().zip(right).enumerate() {
                differing_paths(left, right, format!("{path}/{index}"), found);
            }
        }
        _ => found.push(path),
    }
}

/// The state of the world now, for the start or the end of a capture. When the world was not written since the
/// last build (`WorldMark`) the state of that build is the state now: this returns that state (a handle, no rows
/// are built) and the log writes it once (`turts_audit::StateRing`). Otherwise it builds a new state. With
/// `TURTS_AUDIT_VERIFY_REUSE` a reuse builds a new state as well and the process stops when the two differ.
fn current_state(world: &mut World) -> AuditState {
    let Some(trail) = world.get_resource::<AuditTrail>() else {
        return crate::economy::views::audit_state(world);
    };
    let verify = trail.verify_reuse;
    let reused = trail
        .last_state
        .as_ref()
        .filter(|(mark, _)| mark.unchanged(world))
        .map(|(_, state)| state.clone());
    if let Some(state) = reused {
        if verify {
            let fresh = crate::economy::views::audit_state(world);
            if fresh != state {
                let (left, right) = (
                    serde_json::to_value(&state).unwrap_or_default(),
                    serde_json::to_value(&fresh).unwrap_or_default(),
                );
                let mut fields = Vec::new();
                differing_paths(&left, &right, String::new(), &mut fields);
                panic!(
                    "the reused audit state differs from a new one in tick {}: fields {fields:?}",
                    fresh.economy.tick
                );
            }
        }
        return state;
    }
    let state = crate::economy::views::audit_state(world);
    let prefixes: Vec<&'static str> = world
        .get_resource::<AuditTrail>()
        .map_or_else(Vec::new, |trail| trail.ignored_prefixes.clone());
    let mark = WorldMark::of(world, ignored_resources::<AuditTrail>(world, &prefixes));
    world.resource_mut::<AuditTrail>().last_state = Some((mark, state.clone()));
    state
}

pub(crate) fn capture_operation<R>(world: &mut World, run: impl FnOnce(&mut World) -> R) -> R {
    capture_operation_phase(world, AuditPhase::Other, None, run)
}

pub(crate) fn capture_unit_order_operation<R>(
    world: &mut World,
    unit_id: u32,
    run: impl FnOnce(&mut World) -> R,
) -> R {
    capture_operation_phase(world, AuditPhase::Orders, Some(unit_id), run)
}

pub(crate) fn capture_post_movement_order_operation<R>(
    world: &mut World,
    unit_id: u32,
    run: impl FnOnce(&mut World) -> R,
) -> R {
    capture_operation_phase(world, AuditPhase::PostMovementOrders, Some(unit_id), run)
}

pub(crate) fn capture_orders_operation<R>(
    world: &mut World,
    run: impl FnOnce(&mut World) -> R,
) -> R {
    capture_operation_phase(world, AuditPhase::Orders, None, run)
}

/// One game operation (`gameops`) is one captured operation of the phase `GameOps`. The audit
/// checks its state change against its `Script*` events.
pub(crate) fn capture_game_op<R>(world: &mut World, run: impl FnOnce(&mut World) -> R) -> R {
    capture_operation_phase(world, AuditPhase::GameOps, None, run)
}

/// One placement of a held construction request is one captured operation of the phase
/// `Construction` (before the movement of the tick).
pub(crate) fn capture_construction_operation<R>(
    world: &mut World,
    run: impl FnOnce(&mut World) -> R,
) -> R {
    capture_operation_phase(world, AuditPhase::Construction, None, run)
}

/// The forfeit of the host (`crate::outcome::forfeit`) is one captured operation of the phase
/// `Forfeit` (before the movement of the tick).
pub(crate) fn capture_forfeit_operation<R>(
    world: &mut World,
    run: impl FnOnce(&mut World) -> R,
) -> R {
    capture_operation_phase(world, AuditPhase::Forfeit, None, run)
}

/// One change of the match outcome (`crate::outcome`) is one captured operation of the phase
/// `Outcome`.
pub(crate) fn capture_outcome_operation<R>(
    world: &mut World,
    run: impl FnOnce(&mut World) -> R,
) -> R {
    capture_operation_phase(world, AuditPhase::Outcome, None, run)
}

/// Run `run` with the origin `origin` for the commands that the audit records.
pub(crate) fn with_command_origin<R>(
    world: &mut World,
    origin: crate::gameops::CommandOrigin,
    run: impl FnOnce(&mut World) -> R,
) -> R {
    let previous = std::mem::replace(&mut world.resource_mut::<AuditTrail>().origin, origin);
    let result = run(world);
    world.resource_mut::<AuditTrail>().origin = previous;
    result
}

fn capture_operation_phase<R>(
    world: &mut World,
    phase: AuditPhase,
    unit_id: Option<u32>,
    run: impl FnOnce(&mut World) -> R,
) -> R {
    let enabled = world
        .get_resource::<AuditTrail>()
        .is_some_and(|trail| trail.enabled);
    if !enabled || world.resource::<AuditTrail>().capture_depth != 0 {
        return run(world);
    }
    let Some(id) = world
        .resource::<AuditTrail>()
        .next_operation_id
        .checked_add(1)
    else {
        world.resource_mut::<AuditTrail>().valid = false;
        return run(world);
    };
    let before = current_state(world);
    let event_start = world
        .get_resource::<PendingEconomyEvents>()
        .map_or(0, |events| events.0.len());
    {
        let mut trail = world.resource_mut::<AuditTrail>();
        trail.next_operation_id = id;
        trail.capture_depth = 1;
    }
    let result = run(world);
    let after = current_state(world);
    let events = world
        .get_resource::<PendingEconomyEvents>()
        .map_or_else(Vec::new, |events| {
            events.0.iter().skip(event_start).cloned().collect()
        });
    let mut trail = world.resource_mut::<AuditTrail>();
    trail.capture_depth = 0;
    trail.operations.push(OperationAudit {
        operation_id: id,
        phase,
        unit_id,
        before,
        after,
        events,
    });
    // The engine fault `UnstampedWrite` (test-probes): a write after the capture that leaves no change tick.
    super::faults::stray_write(world);
    result
}

pub(crate) fn capture_command(
    world: &mut World,
    input: &crate::command::Command,
    run: impl FnOnce(&mut World) -> crate::command::CommandResult,
) -> crate::command::CommandResult {
    let enabled = world
        .get_resource::<AuditTrail>()
        .is_some_and(|trail| trail.enabled);
    let origin = world.resource::<AuditTrail>().origin;
    if !enabled || world.resource::<AuditTrail>().capture_depth != 0 {
        return run(world);
    }
    let Some(id) = world
        .resource::<AuditTrail>()
        .next_operation_id
        .checked_add(1)
    else {
        world.resource_mut::<AuditTrail>().valid = false;
        return run(world);
    };
    let before = current_state(world);
    let event_start = world
        .get_resource::<PendingEconomyEvents>()
        .map_or(0, |events| events.0.len());
    {
        let mut trail = world.resource_mut::<AuditTrail>();
        trail.next_operation_id = id;
        trail.capture_depth = 1;
    }
    let result = run(world);
    let after = current_state(world);
    let events = world
        .get_resource::<PendingEconomyEvents>()
        .map_or_else(Vec::new, |events| {
            events.0.iter().skip(event_start).cloned().collect()
        });
    let mut trail = world.resource_mut::<AuditTrail>();
    trail.capture_depth = 0;
    trail.commands.push(CommandAudit {
        origin,
        operation_id: id,
        operation_end_id: None,
        input: input.clone(),
        result: result.clone(),
        before: before.clone(),
        after: after.clone(),
    });
    trail.operations.push(OperationAudit {
        operation_id: id,
        phase: AuditPhase::Command,
        unit_id: None,
        before,
        after,
        events,
    });
    result
}

pub(crate) fn capture_order_command(
    world: &mut World,
    input: &crate::command::Command,
    run: impl FnOnce(&mut World) -> crate::command::CommandResult,
) -> crate::command::CommandResult {
    let enabled = world
        .get_resource::<AuditTrail>()
        .is_some_and(|trail| trail.enabled);
    let origin = world.resource::<AuditTrail>().origin;
    if !enabled || world.resource::<AuditTrail>().capture_depth != 0 {
        return run(world);
    }
    let before = current_state(world);
    let operation_start = world.resource::<AuditTrail>().operations.len();
    let result = run(world);
    let after = current_state(world);
    let first_operation = world
        .resource::<AuditTrail>()
        .operations
        .get(operation_start)
        .cloned();
    if let Some(operation) = first_operation {
        let last_operation = world
            .resource::<AuditTrail>()
            .operations
            .last()
            .unwrap()
            .operation_id;
        world
            .resource_mut::<AuditTrail>()
            .commands
            .push(CommandAudit {
                origin,
                operation_id: operation.operation_id,
                operation_end_id: (last_operation != operation.operation_id)
                    .then_some(last_operation),
                input: input.clone(),
                result: result.clone(),
                before,
                after,
            });
    } else {
        let id = world
            .resource::<AuditTrail>()
            .next_operation_id
            .checked_add(1);
        let Some(id) = id else {
            world.resource_mut::<AuditTrail>().valid = false;
            return result;
        };
        let mut trail = world.resource_mut::<AuditTrail>();
        trail.next_operation_id = id;
        trail.commands.push(CommandAudit {
            origin,
            operation_id: id,
            operation_end_id: None,
            input: input.clone(),
            result: result.clone(),
            before: before.clone(),
            after: after.clone(),
        });
        trail.operations.push(OperationAudit {
            operation_id: id,
            phase: AuditPhase::Command,
            unit_id: None,
            before,
            after,
            events: Vec::new(),
        });
    }
    result
}

pub(crate) fn begin_tick_audit(world: &mut World) {
    if world
        .get_resource::<AuditTrail>()
        .is_some_and(|trail| trail.enabled)
    {
        world.resource_mut::<AuditTrail>().verify_terrain_next();
        let before = current_state(world);
        world.resource_mut::<AuditTrail>().tick_before = Some(before);
    }
}

pub(crate) fn finish_tick_audit(world: &mut World) {
    if !world
        .get_resource::<AuditTrail>()
        .is_some_and(|trail| trail.enabled)
    {
        return;
    }
    let Some(before) = world.resource_mut::<AuditTrail>().tick_before.take() else {
        return;
    };
    world.resource_mut::<AuditTrail>().verify_terrain_next();
    let after = current_state(world);
    let tick = after.economy.tick;
    let events = world
        .get_resource::<crate::economy::events::CommittedTick>()
        .map_or_else(Vec::new, |batch| batch.events.clone());
    world.resource_mut::<AuditTrail>().ticks.push(TickAudit {
        tick,
        before,
        after,
        events,
    });
}

#[derive(Default)]
struct WriteSet {
    terrain_step: Option<crate::terrain::PreparedCellEdit>,
    /// M6: one prepared utility route, applied with the debit in one audited operation.
    utility: Option<crate::utilities::UtilityWrite>,
    terrain_witnesses: Vec<(u8, crate::terrain::TerrainSurfaceWitness)>,
    terrain_work: Option<(u32, crate::terrain::work::WorkState)>,
    terminal_work: Vec<crate::receipts::TerminalWork>,
    operating_activations: Vec<OperatingActivationWrite>,
    repairs: BTreeMap<u32, super::repair::RepairUnitState>,
    construction: Option<super::construction::ConstructionState>,
    completed_buildings: Vec<(u32, crate::boot_m3::PreparedCapabilityRows)>,
    accounts: BTreeMap<(Endpoint, ContentId), Account>,
    claims: BTreeMap<JobId, ReservationClaim>,
    queues: Option<ProductionQueues>,
    nodes: BTreeMap<crate::ids::NodeId, Option<NodeRecord>>,
    conveyor_lines: BTreeMap<u32, Option<BeltLine>>,
    piece_line: BTreeMap<u32, Option<(u32, u16)>>,
    inserters: BTreeMap<u32, Option<InserterState>>,
    extractors: BTreeMap<u32, Option<ExtractorState>>,
    weapons: BTreeMap<u32, Option<WeaponState>>,
    healths: BTreeMap<u32, Option<u64>>,
    /// API 0.2.26: the status effects of units that a hit changed.
    statuses: BTreeMap<u32, super::status::StatusSet>,
    orders: BTreeMap<u32, Option<crate::economy::GatherOrder>>,
    research: BTreeMap<(u8, ContentId), Option<()>>,
    disabled: BTreeMap<u32, Option<()>>,
    next_job_id: Option<u64>,
    next_unit_id: Option<u32>,
    spawned: Vec<SpawnWrite>,
    removed: Vec<RemoveWrite>,
    events: Vec<(u8, EconomyEventKind)>,
    /// Facts for the script events (`gameops::events`). The commit appends them.
    facts: Vec<crate::gameops::events::GameFact>,
    next_event_ordinal: Option<u64>,
    strict_m3: bool,
}

struct OperatingActivationWrite {
    unit: u32,
    supply: super::power::Activation,
    income: Option<super::income::IncomeActivation>,
}

struct RemoveWrite {
    unit: u32,
    entity: Entity,
}

pub(crate) struct SpawnWrite {
    pub id: u32,
    pub unit_type: turts_mod_api::UnitTypeId,
    pub owner_slot: u8,
    pub position: bevy_math::Vec2,
    pub state: crate::world::UnitState,
    pub inventory: Option<Inventory>,
    pub gatherer: bool,
    pub producer: bool,
    pub capability_rows: crate::boot_m3::PreparedCapabilityRows,
}

pub(crate) struct Transaction<'w> {
    world: &'w mut World,
    writes: WriteSet,
}

pub(crate) fn transact<R>(
    world: &mut World,
    run: impl FnOnce(&mut Transaction<'_>) -> Result<R, RejectReason>,
) -> Result<R, RejectReason> {
    capture_operation(world, |world| transact_inner(world, run))
}

/// Check the same staged account invariants without applying the WriteSet.
pub(crate) fn validate_only<R>(
    world: &mut World,
    run: impl FnOnce(&mut Transaction<'_>) -> Result<R, RejectReason>,
) -> Result<R, RejectReason> {
    let mut tx = Transaction {
        world,
        writes: WriteSet::default(),
    };
    let result = run(&mut tx)?;
    tx.preflight()?;
    Ok(result)
}

fn transact_inner<R>(
    world: &mut World,
    run: impl FnOnce(&mut Transaction<'_>) -> Result<R, RejectReason>,
) -> Result<R, RejectReason> {
    let mut tx = Transaction {
        world,
        writes: WriteSet::default(),
    };
    let result = run(&mut tx)?;
    tx.commit()?;
    Ok(result)
}

impl Transaction<'_> {
    fn tracks_work(&self, job: u64) -> bool {
        self.world
            .get_resource::<crate::receipts::CommandWorkReceipts>()
            .is_some_and(|receipts| receipts.tracks(job))
    }
    pub(crate) fn stage_job_terminal(
        &mut self,
        unit: u32,
        job: &super::production::ProductionJob,
        state: crate::receipts::TerminalWorkState,
    ) {
        if !self.tracks_work(job.id.0) {
            return;
        }
        let payment = self
            .world
            .get_resource::<crate::bootstrap::InstalledCatalog>()
            .and_then(|catalog| {
                catalog
                    .0
                    .production
                    .get(&job.recipe)
                    .map(|recipe| recipe.payment)
                    .or_else(|| {
                        catalog
                            .0
                            .technologies
                            .get(&job.recipe)
                            .map(|recipe| recipe.payment)
                    })
            });
        self.writes
            .terminal_work
            .push(crate::receipts::TerminalWork {
                unit,
                job: job.id.0,
                recipe: job.recipe.clone(),
                construction: false,
                done: job.elapsed_ticks,
                total: job.total,
                payment,
                paid: job
                    .charged
                    .iter()
                    .cloned()
                    .map(super::views::reservation_line_view)
                    .collect(),
                reserved: vec![],
                state,
            });
    }
    pub(crate) fn stage_site_terminal(
        &mut self,
        unit: u32,
        site: &super::construction::Site,
        state: crate::receipts::TerminalWorkState,
    ) {
        if !self.tracks_work(site.job.0) {
            return;
        }
        let payment = self
            .world
            .get_resource::<crate::bootstrap::InstalledCatalog>()
            .and_then(|catalog| catalog.0.production.get(&site.recipe))
            .map(|recipe| recipe.payment);
        self.writes
            .terminal_work
            .push(crate::receipts::TerminalWork {
                unit,
                job: site.job.0,
                recipe: site.recipe.clone(),
                construction: true,
                done: site.done,
                total: site.total,
                payment,
                paid: site.charged_rows(),
                reserved: vec![],
                state,
            });
    }

    /// Clone only this source row, including any staged update in the same transaction.
    pub(crate) fn repair_state(&self, source: u32) -> super::repair::RepairUnitState {
        self.writes
            .repairs
            .get(&source)
            .cloned()
            .or_else(|| {
                self.world
                    .get_resource::<super::repair::RepairRuntime>()
                    .and_then(|state| state.units.get(&source).cloned())
            })
            .unwrap_or_default()
    }

    pub(crate) fn stage_repair_state(
        &mut self,
        source: u32,
        state: super::repair::RepairUnitState,
    ) {
        self.writes.repairs.insert(source, state);
    }

    /// Stage a grant from the common physical-order admission pass. No world state changes here.
    pub(crate) fn stage_operating_activation(
        &mut self,
        unit: u32,
        supply: super::power::Activation,
        income: Option<super::income::IncomeActivation>,
    ) -> Result<(), RejectReason> {
        if supply.is_empty() && income.is_none() {
            return Ok(());
        }
        if self
            .writes
            .operating_activations
            .iter()
            .any(|write| write.unit == unit)
        {
            return Err(RejectReason::IntegrityViolation);
        }
        self.writes
            .operating_activations
            .push(OperatingActivationWrite {
                unit,
                supply,
                income,
            });
        Ok(())
    }

    fn operating_target(
        &self,
        unit: u32,
    ) -> Result<(u8, &turts_mod_api::ResolvedUnit), RejectReason> {
        let (slot, kind) =
            if let Some(spawn) = self.writes.spawned.iter().find(|spawn| spawn.id == unit) {
                (spawn.owner_slot, spawn.unit_type)
            } else {
                let entity = crate::unit_index::unit_entity(self.world, unit)
                    .ok_or(RejectReason::UnknownUnit)?;
                let slot = self
                    .world
                    .get::<Owner>(entity)
                    .ok_or(RejectReason::IntegrityViolation)?
                    .0
                    .0;
                let kind = self
                    .world
                    .get::<crate::world::UnitType>(entity)
                    .ok_or(RejectReason::IntegrityViolation)?
                    .0;
                (slot, kind)
            };
        let registry = self
            .world
            .get_resource::<crate::registry::UnitTypes>()
            .ok_or(RejectReason::IntegrityViolation)?;
        let id = registry
            .get(kind)
            .ok_or(RejectReason::IntegrityViolation)?
            .content_id
            .as_str();
        let id = ContentId::parse(id).map_err(|_| RejectReason::IntegrityViolation)?;
        let definition = self
            .catalog()?
            .0
            .units
            .get(&id)
            .ok_or(RejectReason::IntegrityViolation)?;
        Ok((slot, definition))
    }

    fn operating_deactivations(&self) -> BTreeSet<u32> {
        if !self
            .world
            .contains_resource::<super::power::OperatingResources>()
            && self.writes.operating_activations.is_empty()
            && !self
                .world
                .contains_resource::<super::operating::OperatingHolds>()
        {
            return BTreeSet::new();
        }
        self.writes
            .removed
            .iter()
            .map(|write| write.unit)
            .chain(
                self.writes
                    .healths
                    .iter()
                    .filter_map(|(&unit, health)| matches!(health, None | Some(0)).then_some(unit)),
            )
            .collect()
    }

    fn preflight_operating(&self) -> Result<(), RejectReason> {
        use super::{income, power};
        let operating = self.world.get_resource::<power::OperatingResources>();
        if operating.is_none() && self.writes.operating_activations.is_empty() {
            return Ok(());
        }
        // An operating creation cannot silently bypass the caller's common admission pass.
        let sites = self.writes.construction.as_ref().or_else(|| {
            self.world
                .get_resource::<super::construction::ConstructionState>()
        });
        for unit in self.writes.spawned.iter().map(|spawn| spawn.id).chain(
            self.writes
                .completed_buildings
                .iter()
                .map(|(unit, _)| *unit),
        ) {
            // A placed site contributes only after its completion transaction removes this row.
            if sites.is_some_and(|state| state.sites.contains_key(&unit)) {
                continue;
            }
            let (_, definition) = self.operating_target(unit)?;
            if (!definition.provides.is_empty()
                || !definition.consumes.is_empty()
                || definition.income.is_some())
                && !self
                    .writes
                    .operating_activations
                    .iter()
                    .any(|write| write.unit == unit)
            {
                return Err(RejectReason::IntegrityViolation);
            }
        }
        // A health write cannot bypass admission by reviving an operating unit directly.
        for (&unit, health) in &self.writes.healths {
            if health.is_some_and(|health| health > 0)
                && self
                    .world
                    .get_resource::<super::combat::Healths>()
                    .and_then(|healths| healths.0.get(&unit))
                    == Some(&0)
            {
                let (_, definition) = self.operating_target(unit)?;
                if (!definition.provides.is_empty()
                    || !definition.consumes.is_empty()
                    || definition.income.is_some())
                    && !self
                        .writes
                        .operating_activations
                        .iter()
                        .any(|write| write.unit == unit)
                {
                    return Err(RejectReason::IntegrityViolation);
                }
            }
        }
        if self.writes.operating_activations.is_empty() {
            return Ok(());
        }
        let empty = power::OperatingResources::default();
        let mut tentative = std::borrow::Cow::Borrowed(operating.unwrap_or(&empty));
        for unit in self.operating_deactivations() {
            tentative.to_mut().remove(unit);
        }
        let now = self
            .world
            .get_resource::<crate::world::Tick>()
            .ok_or(RejectReason::IntegrityViolation)?
            .0;
        for activation in &self.writes.operating_activations {
            let unit = activation.unit;
            if self.writes.removed.iter().any(|write| write.unit == unit) {
                return Err(RejectReason::IntegrityViolation);
            }
            let spawns = self
                .writes
                .spawned
                .iter()
                .filter(|spawn| spawn.id == unit)
                .count();
            if spawns > 1
                || (spawns == 1 && crate::unit_index::unit_entity(self.world, unit).is_some())
            {
                return Err(RejectReason::IntegrityViolation);
            }
            let sites = self.writes.construction.as_ref().or_else(|| {
                self.world
                    .get_resource::<super::construction::ConstructionState>()
            });
            if sites.is_some_and(|state| state.sites.contains_key(&unit)) {
                return Err(RejectReason::IntegrityViolation);
            }
            let health = if let Some(health) = self.writes.healths.get(&unit) {
                *health
            } else if let Some(spawn) = self.writes.spawned.iter().find(|spawn| spawn.id == unit) {
                spawn.capability_rows.health
            } else {
                self.writes
                    .completed_buildings
                    .iter()
                    .find(|(id, _)| *id == unit)
                    .and_then(|(_, rows)| rows.health)
                    .or_else(|| {
                        self.world
                            .get_resource::<super::combat::Healths>()
                            .and_then(|healths| healths.0.get(&unit))
                            .copied()
                    })
            };
            if health == Some(0) {
                return Err(RejectReason::IntegrityViolation);
            }
            let (slot, definition) = self.operating_target(unit)?;
            if definition.health.is_some() && !health.is_some_and(|health| health > 0) {
                return Err(RejectReason::IntegrityViolation);
            }
            let expected = tentative.prepare_activation(definition, slot)?;
            if expected != activation.supply {
                return Err(RejectReason::IntegrityViolation);
            }
            let expected_income = definition
                .income
                .as_ref()
                .map(|definition_income| {
                    let period = self
                        .world
                        .get_resource::<crate::bootstrap::IncomePeriods>()
                        .and_then(|periods| periods.0.get(&definition.id))
                        .copied()
                        .ok_or(RejectReason::IntegrityViolation)?;
                    income::prepare_activation(slot, definition_income, period, now)
                })
                .transpose()?;
            if expected_income != activation.income {
                return Err(RejectReason::IntegrityViolation);
            }
            tentative.validate_activation(unit, &activation.supply)?;
            if self.writes.operating_activations.len() > 1 {
                tentative
                    .to_mut()
                    .apply_activation(unit, activation.supply.clone());
            }
        }
        Ok(())
    }

    pub(crate) fn construction(&self) -> super::construction::ConstructionState {
        self.writes.construction.clone().unwrap_or_else(|| {
            self.world
                .get_resource::<super::construction::ConstructionState>()
                .cloned()
                .unwrap_or_default()
        })
    }

    pub(crate) fn stage_construction(&mut self, state: super::construction::ConstructionState) {
        self.writes.construction = Some(state);
    }

    pub(crate) fn stage_completed_building(
        &mut self,
        unit: u32,
        rows: crate::boot_m3::PreparedCapabilityRows,
    ) -> Result<(), RejectReason> {
        if crate::unit_index::unit_entity(self.world, unit).is_none() {
            return Err(RejectReason::UnknownUnit);
        }
        self.writes.completed_buildings.push((unit, rows));
        Ok(())
    }
    pub(crate) fn allocate_unit_id(&mut self) -> Result<u32, RejectReason> {
        let id = self.writes.next_unit_id.unwrap_or_else(|| {
            self.world
                .get_resource::<IdAllocators>()
                .map_or(1, |ids| ids.next_unit)
        });
        self.writes.next_unit_id = Some(id.checked_add(1).ok_or(RejectReason::IdExhausted)?);
        Ok(id)
    }
    pub(crate) fn stage_spawn(&mut self, spawn: SpawnWrite) {
        self.writes.spawned.push(spawn);
    }
    pub(crate) fn catalog(&self) -> Result<&crate::bootstrap::InstalledCatalog, RejectReason> {
        self.world
            .get_resource::<crate::bootstrap::InstalledCatalog>()
            .ok_or(RejectReason::UnknownRecipe)
    }

    pub(crate) fn queues(&self) -> ProductionQueues {
        self.writes.queues.clone().unwrap_or_else(|| {
            self.world
                .get_resource::<ProductionQueues>()
                .cloned()
                .unwrap_or_default()
        })
    }

    pub(crate) fn stage_queues(&mut self, queues: ProductionQueues) {
        self.writes.queues = Some(queues);
    }

    pub(crate) fn allocate_job_id(&mut self) -> Result<JobId, RejectReason> {
        let next = self.writes.next_job_id.unwrap_or_else(|| {
            self.world
                .get_resource::<IdAllocators>()
                .map_or(1, |ids| ids.next_job)
        });
        self.writes.next_job_id = Some(next.checked_add(1).ok_or(RejectReason::IdExhausted)?);
        Ok(JobId(next))
    }

    pub(crate) fn stage_fact(&mut self, fact: crate::gameops::events::GameFact) {
        self.writes.facts.push(fact);
    }

    pub(crate) fn stage_event(
        &mut self,
        owner_slot: u8,
        kind: EconomyEventKind,
    ) -> Result<(), RejectReason> {
        let ordinal = match self.writes.next_event_ordinal {
            Some(value) => value,
            None => self
                .world
                .get_resource::<NextEventOrdinal>()
                .and_then(|next| next.0)
                .ok_or(RejectReason::ArithmeticOverflow)?,
        };
        self.writes.next_event_ordinal = Some(
            ordinal
                .checked_add(1)
                .ok_or(RejectReason::ArithmeticOverflow)?,
        );
        self.writes.events.push((owner_slot, kind));
        Ok(())
    }
    pub(crate) fn account(&self, endpoint: Endpoint, resource: &ContentId) -> Account {
        if let Some(account) = self.writes.accounts.get(&(endpoint, resource.clone())) {
            return *account;
        }
        let Some(ledger) = self.world.get_resource::<EconomyLedger>() else {
            return Account::default();
        };
        match endpoint {
            Endpoint::Slot(slot) => ledger
                .balances
                .get(&(slot, resource.clone()))
                .copied()
                .unwrap_or_default(),
            Endpoint::Inventory(unit) => ledger
                .inventories
                .get(&unit)
                .and_then(|i| i.items.get(resource))
                .copied()
                .unwrap_or_default(),
            Endpoint::Output(unit) => ledger
                .output_inventories
                .get(&unit)
                .and_then(|i| i.items.get(resource))
                .copied()
                .unwrap_or_default(),
        }
    }

    pub(crate) fn inventory(&self, endpoint: Endpoint) -> Result<&Inventory, RejectReason> {
        let ledger = self
            .world
            .get_resource::<EconomyLedger>()
            .ok_or(RejectReason::IntegrityViolation)?;
        match endpoint {
            Endpoint::Slot(_) => Err(RejectReason::UnknownInventory),
            Endpoint::Inventory(unit) => ledger
                .inventories
                .get(&unit)
                .ok_or(RejectReason::IntegrityViolation),
            Endpoint::Output(unit) => ledger
                .output_inventories
                .get(&unit)
                .ok_or(RejectReason::IntegrityViolation),
        }
    }

    pub(crate) fn inventory_legacy(&self, unit: u32) -> Result<&Inventory, RejectReason> {
        self.inventory_endpoint_legacy(Endpoint::Inventory(unit))
    }

    fn inventory_endpoint_legacy(&self, endpoint: Endpoint) -> Result<&Inventory, RejectReason> {
        let ledger = self
            .world
            .get_resource::<EconomyLedger>()
            .ok_or(match endpoint {
                Endpoint::Output(_) => RejectReason::IntegrityViolation,
                _ => RejectReason::UnknownInventory,
            })?;
        match endpoint {
            Endpoint::Slot(_) => Err(RejectReason::UnknownInventory),
            Endpoint::Inventory(unit) => ledger
                .inventories
                .get(&unit)
                .ok_or(RejectReason::UnknownInventory),
            Endpoint::Output(unit) => ledger
                .output_inventories
                .get(&unit)
                .ok_or(RejectReason::IntegrityViolation),
        }
    }

    pub(crate) fn inventory_used(&self, endpoint: Endpoint) -> Result<u128, RejectReason> {
        self.inventory_used_with(endpoint, false)
    }

    pub(crate) fn inventory_used_legacy(&self, unit: u32) -> Result<u128, RejectReason> {
        self.inventory_used_endpoint_legacy(Endpoint::Inventory(unit))
    }

    fn inventory_used_endpoint_legacy(&self, endpoint: Endpoint) -> Result<u128, RejectReason> {
        self.inventory_used_with(endpoint, true)
    }

    fn inventory_used_with(&self, endpoint: Endpoint, legacy: bool) -> Result<u128, RejectReason> {
        let inventory = if legacy {
            self.inventory_endpoint_legacy(endpoint)?
        } else {
            self.inventory(endpoint)?
        };
        let resources = inventory
            .items
            .keys()
            .cloned()
            .chain(
                self.writes
                    .accounts
                    .keys()
                    .filter(|(candidate, _)| *candidate == endpoint)
                    .map(|(_, resource)| resource.clone()),
            )
            .collect::<BTreeSet<_>>();
        resources.into_iter().try_fold(0_u128, |total, resource| {
            total
                .checked_add(u128::from(self.account(endpoint, &resource).on_hand))
                .ok_or(RejectReason::ArithmeticOverflow)
        })
    }

    pub(crate) fn validate_endpoint(
        &self,
        endpoint: Endpoint,
        resource: &ContentId,
    ) -> Result<(), RejectReason> {
        self.validate_endpoint_with(endpoint, resource, false)
    }

    pub(crate) fn validate_endpoint_legacy(
        &self,
        endpoint: Endpoint,
        resource: &ContentId,
    ) -> Result<(), RejectReason> {
        self.validate_endpoint_with(endpoint, resource, true)
    }

    fn validate_endpoint_with(
        &self,
        endpoint: Endpoint,
        resource: &ContentId,
        legacy: bool,
    ) -> Result<(), RejectReason> {
        match endpoint {
            Endpoint::Slot(slot) => {
                if !self
                    .world
                    .get_resource::<Slots>()
                    .is_some_and(|slots| slots.contains(SlotId(slot)))
                {
                    return Err(RejectReason::UnknownBalance);
                }
                let exists = self
                    .world
                    .get_resource::<EconomyLedger>()
                    .is_some_and(|ledger| ledger.balances.contains_key(&(slot, resource.clone())));
                if !exists {
                    return Err(RejectReason::UnknownBalance);
                }
            }
            Endpoint::Inventory(unit) => {
                let inventory = if legacy {
                    self.inventory_endpoint_legacy(Endpoint::Inventory(unit))?
                } else {
                    self.inventory(Endpoint::Inventory(unit))?
                };
                if !inventory.accepted_items.contains(resource) {
                    return Err(RejectReason::IncompatibleItem);
                }
            }
            Endpoint::Output(unit) => {
                let inventory = if legacy {
                    self.inventory_endpoint_legacy(Endpoint::Output(unit))?
                } else {
                    self.inventory(Endpoint::Output(unit))?
                };
                if !inventory.accepted_items.contains(resource) {
                    return Err(RejectReason::IncompatibleItem);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn world(&self) -> &World {
        self.world
    }

    /// M6: stage one prepared utility route. It commits with the staged accounts.
    pub(crate) fn stage_utility(
        &mut self,
        write: crate::utilities::UtilityWrite,
    ) -> Result<(), RejectReason> {
        if self.writes.utility.is_some() || !crate::utilities::validates(self.world, &write) {
            return Err(RejectReason::IntegrityViolation);
        }
        self.writes.utility = Some(write);
        Ok(())
    }
    /// A terrain prism and its accounts share one WriteSet. Preallocate its column/chunk
    /// overlay before this call; final commit does not allocate terrain storage.
    pub(crate) fn stage_terrain_work(&mut self, unit: u32, state: crate::terrain::work::WorkState) {
        self.writes.terrain_work = Some((unit, state));
    }
    pub(crate) fn stage_terrain_cell(
        &mut self,
        edit: crate::terrain::PreparedCellEdit,
    ) -> Result<(), RejectReason> {
        if self.writes.terrain_step.is_some()
            || !self
                .world
                .get_resource::<crate::terrain::TerrainState>()
                .is_some_and(|terrain| terrain.validates(&edit))
        {
            return Err(RejectReason::IntegrityViolation);
        }
        let terrain = self.world.resource::<crate::terrain::TerrainState>();
        let material = edit
            .column
            .exposed()
            .and_then(|exposed| terrain.material(exposed.material))
            .cloned();
        let tick = self.world.resource::<crate::Tick>().0;
        for viewer in 0..crate::slots::SLOT_COUNT {
            if crate::terrain::step::observed(
                self.world,
                viewer,
                terrain,
                edit.cell,
                turts_mod_api::ObservationPhase::Tactical,
            ) {
                self.writes.terrain_witnesses.push((
                    viewer,
                    crate::terrain::TerrainSurfaceWitness {
                        surface: crate::terrain::TerrainObservedCell {
                            cell: crate::terrain::step::api_cell(edit.cell),
                            elevation: edit.column.surface(),
                            material: material.clone(),
                            provenance: edit.column.exposed().map(|exposed| {
                                match exposed.provenance {
                                    turts_rules::terrain::material::Provenance::Natural => {
                                        turts_mod_api::TerrainProvenance::Natural
                                    }
                                    turts_rules::terrain::material::Provenance::NoYield => {
                                        turts_mod_api::TerrainProvenance::Placed
                                    }
                                }
                            }),
                        },
                        observed_tick: tick,
                    },
                ));
            }
        }
        self.writes.strict_m3 = true;
        self.writes.terrain_step = Some(edit);
        Ok(())
    }

    pub(crate) fn stage_account(
        &mut self,
        endpoint: Endpoint,
        resource: ContentId,
        account: Account,
    ) {
        self.writes.accounts.insert((endpoint, resource), account);
    }

    fn commit(self) -> Result<(), RejectReason> {
        self.preflight()?;
        if let Some(edit) = &self.writes.terrain_step
            && !self
                .world
                .get_resource::<crate::terrain::TerrainState>()
                .is_some_and(|terrain| terrain.validates(edit))
        {
            return Err(RejectReason::IntegrityViolation);
        }
        if let Some(write) = &self.writes.utility
            && !crate::utilities::validates(self.world, write)
        {
            return Err(RejectReason::IntegrityViolation);
        }
        for (&source, state) in &self.writes.repairs {
            if crate::unit_index::unit_entity(self.world, source).is_none()
                || self.writes.removed.iter().any(|row| row.unit == source)
            {
                return Err(RejectReason::IntegrityViolation);
            }
            if let Some(action) = &state.action
                && (crate::unit_index::unit_entity(self.world, action.target).is_none()
                    || self
                        .writes
                        .removed
                        .iter()
                        .any(|row| row.unit == action.target))
            {
                return Err(RejectReason::TargetGone);
            }
        }
        if !self.writes.spawned.is_empty()
            && let Some(terrain) = self.world.get_resource::<crate::terrain::TerrainState>()
        {
            let catalog = &self
                .world
                .get_resource::<crate::bootstrap::InstalledCatalog>()
                .ok_or(RejectReason::IntegrityViolation)?
                .0;
            let types = self
                .world
                .get_resource::<crate::UnitTypes>()
                .ok_or(RejectReason::IntegrityViolation)?;
            for spawn in &self.writes.spawned {
                crate::terrain::support_elevation(
                    terrain,
                    catalog,
                    types,
                    spawn.unit_type,
                    spawn.position,
                )
                .map_err(|_| RejectReason::Blocked)?;
            }
        }
        // Prepare witnesses only after every fallible preflight. Publish them only
        // after the transaction commits, so rejected work reveals no event facts.
        let mut event_subjects: BTreeMap<u32, bool> = self
            .writes
            .removed
            .iter()
            .map(|row| (row.unit, true))
            .collect();
        for (_, event) in &self.writes.events {
            if let EconomyEventKind::Fired { weapon, target, .. } = event {
                event_subjects.entry(*weapon).or_insert(false);
                event_subjects.entry(*target).or_insert(false);
            }
        }
        let witnesses: Vec<_> = event_subjects
            .into_iter()
            .filter_map(|(unit, removed)| {
                crate::visibility::prepare_event_unit(self.world, unit).map(|fact| (fact, removed))
            })
            .collect();
        let deactivate = self.operating_deactivations();
        let Transaction { world, mut writes } = self;
        if world.get_resource::<EconomyLedger>().is_none() {
            world.insert_resource(EconomyLedger::default());
        }
        for unit in deactivate {
            super::operating::clear_hold(world, unit);
            super::power::remove_active(world, unit);
            super::income::on_remove(world, unit);
        }
        if let Some(edit) = writes.terrain_step.take() {
            world
                .resource_mut::<crate::terrain::TerrainState>()
                .apply_prevalidated(edit);
        }
        if let Some(write) = writes.utility.take() {
            crate::utilities::apply_write(world, write);
        }
        if !writes.terrain_witnesses.is_empty() {
            let mut terrain = world.resource_mut::<crate::terrain::TerrainState>();
            for (viewer, witness) in writes.terrain_witnesses.drain(..) {
                let cell = turts_rules::terrain::geometry::Cell {
                    x: witness.surface.cell.x,
                    y: witness.surface.cell.y,
                };
                terrain.step_observations.insert((viewer, cell), witness);
            }
        }
        if let Some((unit, state)) = writes.terrain_work.take() {
            world.init_resource::<crate::terrain::work::TerrainWorkRuntime>();
            world
                .resource_mut::<crate::terrain::work::TerrainWorkRuntime>()
                .units
                .insert(unit, state);
        }
        // Zero health cancels terrain work at this same captured transaction boundary.
        // A later revival cannot recover an old designation or suspended utility queue.
        let terrain_deactivated = if world.contains_resource::<crate::terrain::TerrainState>() {
            writes
                .healths
                .iter()
                .filter_map(|(&unit, health)| {
                    if !matches!(health, None | Some(0)) {
                        return None;
                    }
                    let entity = crate::unit_entity(world, unit)?;
                    let orders = world.get::<crate::orders::UnitOrders>(entity)?;
                    (orders.current.as_ref().is_some_and(|order| {
                        matches!(
                            order.behaviour,
                            turts_mod_api::Behaviour::TerrainWork
                                | turts_mod_api::Behaviour::UnloadCargo
                        )
                    }) || crate::terrain::pause::has_record(world, unit))
                    .then_some((unit, entity, world.get::<crate::Owner>(entity)?.0))
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        transaction_m3::apply_overlays(world, &mut writes);
        for (unit, entity, owner) in terrain_deactivated {
            crate::orders::clear_replaced_movement(world, owner, entity, unit);
            crate::orders::writer::edit_unit_orders(world, entity, |orders| {
                orders.current = None;
                orders.queue.clear();
            });
        }
        if !writes.repairs.is_empty() {
            world.init_resource::<super::repair::RepairRuntime>();
            world
                .resource_mut::<super::repair::RepairRuntime>()
                .units
                .extend(std::mem::take(&mut writes.repairs));
        }
        if let Some(state) = writes.construction.take() {
            world.insert_resource(state);
        }
        for (unit, rows) in writes.completed_buildings.drain(..) {
            crate::boot_m3::apply_capability_rows(world, unit, rows);
        }
        // The ledger is written only when an account, a claim or a removal changes it: an operation that stages
        // nothing new (a weapon that waits) leaves the change tick of the resource alone (see `WorldMark`).
        let ledger_changes = {
            let ledger = world.resource::<EconomyLedger>();
            !writes.claims.is_empty()
                || !writes.removed.is_empty()
                || writes
                    .accounts
                    .iter()
                    .any(|((endpoint, resource), account)| match endpoint {
                        Endpoint::Slot(slot) => {
                            ledger.balances.get(&(*slot, resource.clone())) != Some(account)
                        }
                        Endpoint::Inventory(unit) => {
                            ledger
                                .inventories
                                .get(unit)
                                .and_then(|inventory| inventory.items.get(resource))
                                != Some(account)
                        }
                        Endpoint::Output(unit) => {
                            ledger
                                .output_inventories
                                .get(unit)
                                .and_then(|inventory| inventory.items.get(resource))
                                != Some(account)
                        }
                    })
        };
        if ledger_changes {
            let mut ledger = world.resource_mut::<EconomyLedger>();
            for ((endpoint, resource), account) in writes.accounts {
                match endpoint {
                    Endpoint::Slot(slot) => {
                        ledger.balances.insert((slot, resource), account);
                    }
                    Endpoint::Inventory(unit) => {
                        if let Some(inventory) = ledger.inventories.get_mut(&unit) {
                            inventory.items.insert(resource, account);
                        }
                    }
                    Endpoint::Output(unit) => {
                        ledger
                            .output_inventories
                            .get_mut(&unit)
                            .expect("preflighted output inventory")
                            .items
                            .insert(resource, account);
                    }
                }
            }
            ledger.reservation_claims.extend(writes.claims);
            for removal in &writes.removed {
                ledger.inventories.remove(&removal.unit);
                ledger.output_inventories.remove(&removal.unit);
            }
        }
        if let Some(queues) = writes.queues {
            world.insert_resource(queues);
        }
        if let Some(next_job_id) = writes.next_job_id {
            world.resource_mut::<IdAllocators>().next_job = next_job_id;
        }
        if let Some(next_unit_id) = writes.next_unit_id {
            world.resource_mut::<IdAllocators>().next_unit = next_unit_id;
        }
        for spawn in writes.spawned {
            let order_capable = crate::orders::unit_order_capable(world, spawn.unit_type);
            let mut entity = world.spawn((
                UnitId(spawn.id),
                crate::world::UnitType(spawn.unit_type),
                Owner(SlotId(spawn.owner_slot)),
                crate::world::Position(spawn.position),
            ));
            if order_capable {
                crate::orders::writer::insert_default_unit_orders(&mut entity);
            }
            // API 0.2.28 (G7): a site that a player turned keeps its side (belt piece, arm).
            if let Some(facing) = spawn.state.facing {
                entity.insert(crate::world::UnitFacing(facing));
            }
            if let Some(inventory) = spawn.inventory {
                world
                    .resource_mut::<EconomyLedger>()
                    .inventories
                    .insert(spawn.id, inventory);
            }
            if spawn.gatherer {
                world.resource_mut::<EconomyOrders>().0.insert(
                    spawn.id,
                    crate::economy::GatherOrder {
                        node: None,
                        deposit: None,
                        receiver: None,
                        stage: crate::economy::gather::GatherStage::Idle,
                        carry: crate::economy::gather::RateCarry::default(),
                    },
                );
            }
            if spawn.producer {
                world
                    .resource_mut::<ProductionQueues>()
                    .0
                    .insert(spawn.id, Vec::new());
            }
            crate::boot_m3::apply_capability_rows(world, spawn.id, spawn.capability_rows);
            world
                .resource_mut::<crate::economy::events::SpawnedThisTick>()
                .0
                .push(spawn.state);
        }
        for activation in writes.operating_activations {
            super::operating::clear_hold(world, activation.unit);
            super::power::commit_activate(world, activation.unit, activation.supply);
            super::income::on_activate(world, activation.unit, activation.income);
        }
        for removal in writes.removed {
            super::repair::remove_unit(world, removal.unit);
            super::status::remove_unit(world, removal.unit);
            super::convert::forget_channel(world, removal.unit);
            crate::terrain::work::order_changed(world, removal.unit);
            crate::terrain::cargo::order_changed(world, removal.unit);
            if let Some(mut identities) =
                world.get_resource_mut::<crate::orders::PlainMoveOrderIdentities>()
            {
                identities.0.remove(&removal.unit);
            }
            if let Some(mut queues) = world.get_resource_mut::<ProductionQueues>() {
                queues.0.remove(&removal.unit);
            }
            if let Some(mut orders) = world.get_resource_mut::<EconomyOrders>() {
                orders.0.remove(&removal.unit);
            }
            assert!(
                world.despawn(removal.entity),
                "unit entity was preflighted before commit"
            );
            world.resource_mut::<RemovedThisTick>().0.push(removal.unit);
            world.init_resource::<super::views_m3::RemovedHistory>();
            world
                .resource_mut::<super::views_m3::RemovedHistory>()
                .0
                .insert(removal.unit);
        }
        if let Some(next_event_ordinal) = writes.next_event_ordinal {
            let tick = world.resource::<crate::world::Tick>().0;
            let first = world
                .resource::<NextEventOrdinal>()
                .0
                .expect("event ordinal was preflighted before transaction commit");
            {
                let mut pending = world.resource_mut::<PendingEconomyEvents>();
                for (offset, (owner_slot, kind)) in writes.events.into_iter().enumerate() {
                    pending.0.push(EconomyEvent {
                        tick,
                        ordinal: first + offset as u64,
                        owner_slot,
                        kind,
                    });
                }
            }
            world.resource_mut::<NextEventOrdinal>().0 = Some(next_event_ordinal);
        }
        if let Some(mut receipts) = world.get_resource_mut::<crate::receipts::CommandWorkReceipts>()
        {
            for work in writes.terminal_work {
                receipts.finish(work);
            }
        }
        if !writes.facts.is_empty() {
            world.init_resource::<crate::gameops::events::PendingGameFacts>();
            world
                .resource_mut::<crate::gameops::events::PendingGameFacts>()
                .0
                .extend(writes.facts);
        }
        for (fact, removed) in witnesses {
            crate::visibility::commit_event_unit(world, fact, removed);
        }
        Ok(())
    }
}

/// Transfer items between inventories owned by the caller after checking filters and capacity.
pub fn inventory_transfer(
    world: &mut World,
    slot: SlotId,
    from: u32,
    to: u32,
    item: ContentId,
    amount: u64,
) -> Result<(), RejectReason> {
    capture_operation(world, |world| {
        inventory_transfer_inner(world, slot, from, to, item, amount)
    })
}

fn inventory_transfer_inner(
    world: &mut World,
    slot: SlotId,
    from: u32,
    to: u32,
    item: ContentId,
    amount: u64,
) -> Result<(), RejectReason> {
    if amount == 0 {
        return Err(RejectReason::InvalidAmount);
    }
    let from_owner = inventory_owner(world, from)?;
    if from_owner != slot {
        return Err(RejectReason::NotOwner);
    }
    let to_owner = inventory_owner(world, to)?;
    if to_owner != slot {
        return Err(RejectReason::NotOwner);
    }
    if from == to {
        return Err(RejectReason::InvalidAmount);
    }
    transact(world, |tx| {
        tx.validate_endpoint_legacy(Endpoint::Inventory(from), &item)?;
        tx.validate_endpoint_legacy(Endpoint::Inventory(to), &item)?;
        let source = tx.account(Endpoint::Inventory(from), &item);
        let available = source
            .on_hand
            .checked_sub(source.reserved)
            .ok_or(RejectReason::ArithmeticOverflow)?;
        if available < amount {
            return Err(RejectReason::InsufficientItems);
        }
        let destination = tx.account(Endpoint::Inventory(to), &item);
        let used = tx.inventory_used_legacy(to)?;
        let new_used = used
            .checked_add(u128::from(amount))
            .ok_or(RejectReason::ArithmeticOverflow)?;
        if new_used > u128::from(tx.inventory_legacy(to)?.capacity) {
            return Err(RejectReason::RefundDestinationFull);
        }
        let new_source = source
            .on_hand
            .checked_sub(amount)
            .ok_or(RejectReason::ArithmeticOverflow)?;
        let new_destination = destination
            .on_hand
            .checked_add(amount)
            .ok_or(RejectReason::ArithmeticOverflow)?;
        tx.stage_account(
            Endpoint::Inventory(from),
            item.clone(),
            Account {
                on_hand: new_source,
                ..source
            },
        );
        tx.stage_account(
            Endpoint::Inventory(to),
            item,
            Account {
                on_hand: new_destination,
                ..destination
            },
        );
        Ok(())
    })
}

fn inventory_owner(world: &World, id: u32) -> Result<SlotId, RejectReason> {
    let owner = crate::unit_index::unit_entity(world, id)
        .and_then(|entity| world.get::<Owner>(entity))
        .map(|owner| owner.0)
        .ok_or(RejectReason::UnknownInventory)?;
    Ok(owner)
}

// Used by later transaction callers; these remain internal to the simulation crate.
#[allow(dead_code)]
pub(crate) fn reserve_costs(
    tx: &mut Transaction<'_>,
    job_id: JobId,
    lines: &[ReservationLine],
) -> Result<Reservation, RejectReason> {
    let canonical = validate_lines(lines)?;
    if tx
        .world
        .get_resource::<EconomyLedger>()
        .is_some_and(|ledger| ledger.reservation_claims.contains_key(&job_id))
        || tx.writes.claims.contains_key(&job_id)
    {
        return Err(RejectReason::UnknownJob);
    }
    let mut updates = BTreeMap::new();
    for line in &canonical {
        tx.validate_endpoint_legacy(line.endpoint, &line.resource)?;
        let key = (line.endpoint, line.resource.clone());
        let old = tx.account(line.endpoint, &line.resource);
        if old
            .on_hand
            .checked_sub(old.reserved)
            .ok_or(RejectReason::ArithmeticOverflow)?
            < line.amount
        {
            return Err(match line.endpoint {
                Endpoint::Slot(_) => RejectReason::InsufficientBalance,
                Endpoint::Inventory(_) => RejectReason::InsufficientItems,
                Endpoint::Output(_) => RejectReason::InsufficientItems,
            });
        }
        let reserved = old
            .reserved
            .checked_add(line.amount)
            .ok_or(RejectReason::ArithmeticOverflow)?;
        if reserved > old.on_hand {
            return Err(RejectReason::InsufficientItems);
        }
        updates.insert(key, Account { reserved, ..old });
    }
    for ((endpoint, resource), account) in updates {
        tx.stage_account(endpoint, resource, account);
    }
    let reservation = Reservation {
        job_id,
        lines: canonical,
    };
    tx.writes
        .claims
        .insert(job_id, ReservationClaim::Active(reservation.clone()));
    Ok(reservation)
}

// Used by later transaction callers; these remain internal to the simulation crate.
#[allow(dead_code)]
pub(crate) fn charge_costs(
    tx: &mut Transaction<'_>,
    lines: &[ReservationLine],
) -> Result<(), RejectReason> {
    let canonical = validate_lines(lines)?;
    let mut updates = BTreeMap::new();
    for line in canonical {
        tx.validate_endpoint_legacy(line.endpoint, &line.resource)?;
        let old = tx.account(line.endpoint, &line.resource);
        if old
            .on_hand
            .checked_sub(old.reserved)
            .ok_or(RejectReason::ArithmeticOverflow)?
            < line.amount
        {
            return Err(match line.endpoint {
                Endpoint::Slot(_) => RejectReason::InsufficientBalance,
                Endpoint::Inventory(_) => RejectReason::InsufficientItems,
                Endpoint::Output(_) => RejectReason::InsufficientItems,
            });
        }
        updates.insert(
            (line.endpoint, line.resource),
            Account {
                on_hand: old
                    .on_hand
                    .checked_sub(line.amount)
                    .ok_or(RejectReason::ArithmeticOverflow)?,
                ..old
            },
        );
    }
    for ((endpoint, resource), account) in updates {
        tx.stage_account(endpoint, resource, account);
    }
    Ok(())
}

// Used by later transaction callers; these remain internal to the simulation crate.
#[allow(dead_code)]
pub(crate) fn consume_reservation(
    tx: &mut Transaction<'_>,
    reservation: &Reservation,
) -> Result<(), RejectReason> {
    close_reservation(tx, reservation, true)
}
// Used by later transaction callers; these remain internal to the simulation crate.
#[allow(dead_code)]
pub(crate) fn release_reservation(
    tx: &mut Transaction<'_>,
    reservation: &Reservation,
) -> Result<(), RejectReason> {
    close_reservation(tx, reservation, false)
}
fn close_reservation(
    tx: &mut Transaction<'_>,
    reservation: &Reservation,
    consume: bool,
) -> Result<(), RejectReason> {
    let canonical = validate_lines(&reservation.lines)?;
    let claim = tx
        .writes
        .claims
        .get(&reservation.job_id)
        .or_else(|| {
            tx.world
                .get_resource::<EconomyLedger>()
                .and_then(|ledger| ledger.reservation_claims.get(&reservation.job_id))
        })
        .ok_or(RejectReason::UnknownJob)?;
    if claim
        != &ReservationClaim::Active(Reservation {
            job_id: reservation.job_id,
            lines: canonical.clone(),
        })
    {
        return Err(RejectReason::UnknownJob);
    }
    let mut updates = BTreeMap::new();
    for line in canonical {
        let old = tx.account(line.endpoint, &line.resource);
        let reserved = old
            .reserved
            .checked_sub(line.amount)
            .ok_or(RejectReason::ArithmeticOverflow)?;
        let on_hand = if consume {
            old.on_hand
                .checked_sub(line.amount)
                .ok_or(RejectReason::ArithmeticOverflow)?
        } else {
            old.on_hand
        };
        updates.insert(
            (line.endpoint, line.resource),
            Account { on_hand, reserved },
        );
    }
    for ((endpoint, resource), account) in updates {
        tx.stage_account(endpoint, resource, account);
    }
    tx.writes
        .claims
        .insert(reservation.job_id, ReservationClaim::Closed);
    Ok(())
}

// Used by later transaction callers; these remain internal to the simulation crate.
#[allow(dead_code)]
pub(crate) fn refund_charged(
    tx: &mut Transaction<'_>,
    lines: &[ReservationLine],
    numerator: u64,
    denominator: u64,
) -> Result<(), RejectReason> {
    if denominator == 0 || numerator > denominator {
        return Err(RejectReason::InvalidAmount);
    }
    let canonical = validate_lines(lines)?;
    let mut updates = BTreeMap::new();
    let mut inventory_credits = BTreeMap::<Endpoint, u128>::new();
    for line in canonical {
        tx.validate_endpoint_legacy(line.endpoint, &line.resource)?;
        let refund = u64::try_from(
            u128::from(line.amount)
                .checked_mul(u128::from(numerator))
                .ok_or(RejectReason::ArithmeticOverflow)?
                / u128::from(denominator),
        )
        .map_err(|_| RejectReason::ArithmeticOverflow)?;
        let old = tx.account(line.endpoint, &line.resource);
        let on_hand = old
            .on_hand
            .checked_add(refund)
            .ok_or(RejectReason::RefundDestinationOverflow)?;
        if matches!(line.endpoint, Endpoint::Inventory(_) | Endpoint::Output(_)) {
            let total = inventory_credits.entry(line.endpoint).or_default();
            *total = total
                .checked_add(u128::from(refund))
                .ok_or(RejectReason::ArithmeticOverflow)?;
        }
        updates.insert((line.endpoint, line.resource), Account { on_hand, ..old });
    }
    for (endpoint, credit) in inventory_credits {
        let used = tx.inventory_used_endpoint_legacy(endpoint)?;
        if used
            .checked_add(credit)
            .ok_or(RejectReason::ArithmeticOverflow)?
            > u128::from(tx.inventory_endpoint_legacy(endpoint)?.capacity)
        {
            return Err(RejectReason::RefundDestinationFull);
        }
    }
    for ((endpoint, resource), account) in updates {
        tx.stage_account(endpoint, resource, account);
    }
    Ok(())
}

fn validate_lines(lines: &[ReservationLine]) -> Result<Vec<ReservationLine>, RejectReason> {
    let mut sorted = lines.to_vec();
    if sorted.iter().any(|line| line.amount == 0) {
        return Err(RejectReason::InvalidAmount);
    }
    sorted.sort_by(|a, b| (a.endpoint, &a.resource).cmp(&(b.endpoint, &b.resource)));
    if sorted
        .windows(2)
        .any(|pair| pair[0].endpoint == pair[1].endpoint && pair[0].resource == pair[1].resource)
    {
        return Err(RejectReason::InvalidAmount);
    }
    Ok(sorted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slots::Slots;

    pub(super) fn seeded_world() -> World {
        let mut world = World::new();
        world.insert_resource(Slots::new(1));
        world.insert_resource(crate::registry::UnitTypes::default());
        let mut ledger = EconomyLedger::default();
        ledger.balances.insert(
            (0, ContentId::parse("probe:ore").unwrap()),
            Account {
                on_hand: 10,
                reserved: 0,
            },
        );
        ledger.balances.insert(
            (0, ContentId::parse("probe:wood").unwrap()),
            Account {
                on_hand: 1,
                reserved: 0,
            },
        );
        world.insert_resource(ledger);
        world
    }

    pub(super) fn line(resource: &str, amount: u64) -> ReservationLine {
        ReservationLine {
            endpoint: Endpoint::Slot(0),
            resource: ContentId::parse(resource).unwrap(),
            amount,
        }
    }

    #[test]
    fn mixed_cost_reservation_rolls_back_all_lines() {
        let mut world = seeded_world();
        let before = world.resource::<EconomyLedger>().clone();
        let result = transact(&mut world, |tx| {
            reserve_costs(tx, JobId(1), &[line("probe:ore", 5), line("probe:wood", 2)])
        });
        assert_eq!(result, Err(RejectReason::InsufficientBalance));
        assert_eq!(*world.resource::<EconomyLedger>(), before);
    }

    #[test]
    fn mixed_resources_on_one_endpoint_are_valid() {
        let mut world = seeded_world();
        let reservation = transact(&mut world, |tx| {
            reserve_costs(tx, JobId(1), &[line("probe:wood", 1), line("probe:ore", 4)])
        })
        .unwrap();
        assert_eq!(reservation.lines.len(), 2);
        assert_eq!(
            world.resource::<EconomyLedger>().balances
                [&(0, ContentId::parse("probe:ore").unwrap())]
                .reserved,
            4
        );
        assert_eq!(
            world.resource::<EconomyLedger>().balances
                [&(0, ContentId::parse("probe:wood").unwrap())]
                .reserved,
            1
        );
    }

    #[test]
    fn reservation_contention_and_stale_replay_are_rejected() {
        let mut world = seeded_world();
        let first = transact(&mut world, |tx| {
            reserve_costs(tx, JobId(1), &[line("probe:ore", 8)])
        })
        .unwrap();
        let before_contender = world.resource::<EconomyLedger>().clone();
        assert_eq!(
            transact(&mut world, |tx| reserve_costs(
                tx,
                JobId(2),
                &[line("probe:ore", 8)]
            )),
            Err(RejectReason::InsufficientBalance)
        );
        assert_eq!(*world.resource::<EconomyLedger>(), before_contender);
        transact(&mut world, |tx| release_reservation(tx, &first)).unwrap();
        let before_replay = world.resource::<EconomyLedger>().clone();
        let cross_job = Reservation {
            job_id: JobId(2),
            lines: first.lines.clone(),
        };
        assert_eq!(
            transact(&mut world, |tx| consume_reservation(tx, &cross_job)),
            Err(RejectReason::UnknownJob)
        );
        assert_eq!(*world.resource::<EconomyLedger>(), before_replay);
        assert_eq!(
            transact(&mut world, |tx| release_reservation(tx, &first)),
            Err(RejectReason::UnknownJob)
        );
        assert_eq!(*world.resource::<EconomyLedger>(), before_replay);
        assert_eq!(
            transact(&mut world, |tx| reserve_costs(
                tx,
                JobId(1),
                &[line("probe:ore", 1)]
            )),
            Err(RejectReason::UnknownJob)
        );
        assert_eq!(*world.resource::<EconomyLedger>(), before_replay);
    }

    #[test]
    fn checked_max_math_and_duplicate_lines_never_commit() {
        let mut world = seeded_world();
        let before = world.resource::<EconomyLedger>().clone();
        assert_eq!(
            transact(&mut world, |tx| reserve_costs(
                tx,
                JobId(1),
                &[line("probe:ore", 1), line("probe:ore", 1)]
            )),
            Err(RejectReason::InvalidAmount)
        );
        assert_eq!(*world.resource::<EconomyLedger>(), before);
        assert_eq!(
            transact(&mut world, |tx| charge_costs(
                tx,
                &[line("probe:ore", u64::MAX)]
            )),
            Err(RejectReason::InsufficientBalance)
        );
        assert_eq!(*world.resource::<EconomyLedger>(), before);
    }

    #[test]
    fn charge_costs_preflights_all_resources_before_debiting() {
        let mut world = seeded_world();
        transact(&mut world, |tx| {
            charge_costs(tx, &[line("probe:ore", 3), line("probe:wood", 1)])
        })
        .unwrap();
        assert_eq!(
            world.resource::<EconomyLedger>().balances
                [&(0, ContentId::parse("probe:ore").unwrap())]
                .on_hand,
            7
        );
        assert_eq!(
            world.resource::<EconomyLedger>().balances
                [&(0, ContentId::parse("probe:wood").unwrap())]
                .on_hand,
            0
        );
    }

    #[test]
    fn reservation_consumption_is_atomic_and_closes_claim() {
        let mut world = seeded_world();
        let token = transact(&mut world, |tx| {
            reserve_costs(tx, JobId(44), &[line("probe:ore", 6)])
        })
        .unwrap();
        transact(&mut world, |tx| consume_reservation(tx, &token)).unwrap();
        let account = world.resource::<EconomyLedger>().balances
            [&(0, ContentId::parse("probe:ore").unwrap())];
        assert_eq!(
            account,
            Account {
                on_hand: 4,
                reserved: 0
            }
        );
        assert_eq!(
            world.resource::<EconomyLedger>().reservation_claims[&JobId(44)],
            ReservationClaim::Closed
        );
        assert_eq!(
            transact(&mut world, |tx| consume_reservation(tx, &token)),
            Err(RejectReason::UnknownJob)
        );
    }

    #[test]
    fn audit_distinguishes_reservation_claim_payloads() {
        let mut world = seeded_world();
        let token = transact(&mut world, |tx| {
            reserve_costs(tx, JobId(7), &[line("probe:ore", 3)])
        })
        .unwrap();
        let before = crate::economy::views::audit_state(&mut world);
        assert_eq!(
            before.ledger_claims,
            vec![crate::economy::views::ReservationClaimView::Active {
                map_job_id: 7,
                token_job_id: 7,
                lines: vec![crate::economy::views::ReservationLineView {
                    endpoint: crate::economy::views::ReservationEndpointView::Slot(0),
                    resource: ContentId::parse("probe:ore").unwrap(),
                    amount: 3,
                }],
            }],
        );
        let mut changed = token;
        changed.lines[0].amount = 2;
        world
            .resource_mut::<EconomyLedger>()
            .reservation_claims
            .insert(JobId(7), ReservationClaim::Active(changed));
        let after = crate::economy::views::audit_state(&mut world);
        assert_ne!(
            after, before,
            "audit must include authoritative reservation lines"
        );
    }

    #[test]
    fn failed_outer_transaction_preserves_complete_claim_audit() {
        let mut world = seeded_world();
        transact(&mut world, |tx| {
            reserve_costs(tx, JobId(7), &[line("probe:ore", 3)])
        })
        .unwrap();
        let before = crate::economy::views::audit_state(&mut world);
        let result: Result<(), RejectReason> = transact(&mut world, |tx| {
            reserve_costs(tx, JobId(8), &[line("probe:wood", 1)])?;
            Err(RejectReason::UnknownJob)
        });
        assert_eq!(result, Err(RejectReason::UnknownJob));
        assert_eq!(crate::economy::views::audit_state(&mut world), before);
    }

    #[test]
    fn refund_uses_checked_u128_and_leaves_overflow_unchanged() {
        let mut world = seeded_world();
        world.resource_mut::<EconomyLedger>().balances.insert(
            (0, ContentId::parse("probe:ore").unwrap()),
            Account {
                on_hand: u64::MAX,
                reserved: 0,
            },
        );
        let before = world.resource::<EconomyLedger>().clone();
        let result = transact(&mut world, |tx| {
            refund_charged(tx, &[line("probe:ore", u64::MAX)], 2, 1)
        });
        assert_eq!(result, Err(RejectReason::InvalidAmount));
        assert_eq!(*world.resource::<EconomyLedger>(), before);
        let result = transact(&mut world, |tx| {
            refund_charged(tx, &[line("probe:ore", u64::MAX)], 1, 1)
        });
        assert_eq!(result, Err(RejectReason::RefundDestinationOverflow));
        assert_eq!(*world.resource::<EconomyLedger>(), before);
    }
}

#[cfg(test)]
mod inventory_tests {
    use super::tests::{line, seeded_world};
    use super::*;
    use crate::{Owner, UnitId, economy::ledger::Inventory, slots::Slots};
    use std::collections::BTreeMap;

    pub(super) fn inventory_world() -> World {
        let timber = ContentId::parse("probe:timber").unwrap();
        let mut world = World::new();
        world.insert_resource(Slots::new(1));
        world.spawn((UnitId(1), Owner(SlotId(0))));
        world.spawn((UnitId(2), Owner(SlotId(0))));
        let mut ledger = EconomyLedger::default();
        let mut source = Inventory {
            capacity: 20,
            accepted_items: BTreeSet::from([timber.clone()]),
            items: BTreeMap::new(),
        };
        source.items.insert(
            timber.clone(),
            Account {
                on_hand: 10,
                reserved: 4,
            },
        );
        let destination = Inventory {
            capacity: 20,
            accepted_items: BTreeSet::from([timber.clone()]),
            items: BTreeMap::new(),
        };
        ledger.inventories.insert(1, source);
        ledger.inventories.insert(2, destination);
        world.insert_resource(ledger);
        world
    }

    #[test]
    fn transfer_cannot_spend_reserved_inventory_stock() {
        let mut world = inventory_world();
        let same_endpoint = inventory_transfer(
            &mut world,
            SlotId(0),
            1,
            1,
            ContentId::parse("probe:timber").unwrap(),
            1,
        );
        assert_eq!(same_endpoint, Err(RejectReason::InvalidAmount));
        let before = world.resource::<EconomyLedger>().clone();
        assert_eq!(
            inventory_transfer(
                &mut world,
                SlotId(0),
                1,
                2,
                ContentId::parse("probe:timber").unwrap(),
                7
            ),
            Err(RejectReason::InsufficientItems)
        );
        assert_eq!(*world.resource::<EconomyLedger>(), before);
        inventory_transfer(
            &mut world,
            SlotId(0),
            1,
            2,
            ContentId::parse("probe:timber").unwrap(),
            6,
        )
        .unwrap();
        assert_eq!(
            world.resource::<EconomyLedger>().inventories[&1].items
                [&ContentId::parse("probe:timber").unwrap()],
            Account {
                on_hand: 4,
                reserved: 4
            }
        );
    }

    #[test]
    fn destination_capacity_counts_all_resources_and_rejects_overflowing_u64_sum() {
        let mut world = inventory_world();
        let timber = ContentId::parse("probe:timber").unwrap();
        let wood = ContentId::parse("probe:wood").unwrap();
        {
            let mut ledger = world.resource_mut::<EconomyLedger>();
            let destination = ledger.inventories.get_mut(&2).unwrap();
            destination.capacity = u64::MAX;
            destination.accepted_items.insert(wood.clone());
            destination.items.insert(
                wood,
                Account {
                    on_hand: u64::MAX,
                    reserved: 0,
                },
            );
        }
        let before = world.resource::<EconomyLedger>().clone();
        assert_eq!(
            inventory_transfer(&mut world, SlotId(0), 1, 2, timber, 1),
            Err(RejectReason::RefundDestinationFull)
        );
        assert_eq!(*world.resource::<EconomyLedger>(), before);
    }

    #[test]
    fn refund_can_credit_u64_max_after_checked_u128_multiplication() {
        let mut world = seeded_world();
        world.resource_mut::<EconomyLedger>().balances.insert(
            (0, ContentId::parse("probe:ore").unwrap()),
            Account::default(),
        );
        transact(&mut world, |tx| {
            refund_charged(tx, &[line("probe:ore", u64::MAX)], u64::MAX, u64::MAX)
        })
        .unwrap();
        assert_eq!(
            world.resource::<EconomyLedger>().balances
                [&(0, ContentId::parse("probe:ore").unwrap())]
                .on_hand,
            u64::MAX
        );
    }
}

#[cfg(test)]
mod refund_tests {
    use super::inventory_tests::inventory_world;
    use super::*;

    #[test]
    fn refund_preflights_combined_inventory_credit_across_resources() {
        let mut world = inventory_world();
        let timber = ContentId::parse("probe:timber").unwrap();
        let wood = ContentId::parse("probe:wood").unwrap();
        {
            let mut ledger = world.resource_mut::<EconomyLedger>();
            let destination = ledger.inventories.get_mut(&2).unwrap();
            destination.capacity = 10;
            destination.accepted_items.insert(wood.clone());
            destination.items.insert(
                wood.clone(),
                Account {
                    on_hand: 4,
                    reserved: 0,
                },
            );
        }
        let before = world.resource::<EconomyLedger>().clone();
        let lines = [
            ReservationLine {
                endpoint: Endpoint::Inventory(2),
                resource: timber,
                amount: 4,
            },
            ReservationLine {
                endpoint: Endpoint::Inventory(2),
                resource: wood,
                amount: 4,
            },
        ];
        assert_eq!(
            transact(&mut world, |tx| refund_charged(tx, &lines, 1, 1)),
            Err(RejectReason::RefundDestinationFull)
        );
        assert_eq!(*world.resource::<EconomyLedger>(), before);
    }
}

#[cfg(test)]
mod staged_refund_tests {
    use super::inventory_tests::inventory_world;
    use super::*;

    fn prepare_empty_tight_inventory(world: &mut World) {
        let wood = ContentId::parse("probe:wood").unwrap();
        let mut ledger = world.resource_mut::<EconomyLedger>();
        let destination = ledger.inventories.get_mut(&2).unwrap();
        destination.capacity = 5;
        destination.accepted_items.insert(wood);
    }

    #[test]
    fn second_refund_to_new_same_resource_rejects_and_outer_transaction_rolls_back() {
        let mut world = inventory_world();
        prepare_empty_tight_inventory(&mut world);
        let before = world.resource::<EconomyLedger>().clone();
        let line = ReservationLine {
            endpoint: Endpoint::Inventory(2),
            resource: ContentId::parse("probe:timber").unwrap(),
            amount: 4,
        };
        let result = transact(&mut world, |tx| {
            refund_charged(tx, std::slice::from_ref(&line), 1, 1)?;
            refund_charged(tx, std::slice::from_ref(&line), 1, 1)?;
            Ok(())
        });
        assert_eq!(result, Err(RejectReason::RefundDestinationFull));
        assert_eq!(*world.resource::<EconomyLedger>(), before);
    }

    #[test]
    fn second_refund_to_different_new_resource_rejects_but_first_can_commit() {
        let mut world = inventory_world();
        prepare_empty_tight_inventory(&mut world);
        let timber = ReservationLine {
            endpoint: Endpoint::Inventory(2),
            resource: ContentId::parse("probe:timber").unwrap(),
            amount: 4,
        };
        let wood = ReservationLine {
            endpoint: Endpoint::Inventory(2),
            resource: ContentId::parse("probe:wood").unwrap(),
            amount: 4,
        };
        transact(&mut world, |tx| {
            refund_charged(tx, std::slice::from_ref(&timber), 1, 1)?;
            assert_eq!(
                refund_charged(tx, std::slice::from_ref(&wood), 1, 1),
                Err(RejectReason::RefundDestinationFull)
            );
            Ok(())
        })
        .unwrap();
        let inventory = &world.resource::<EconomyLedger>().inventories[&2];
        assert_eq!(inventory.items[&timber.resource].on_hand, 4);
        assert!(!inventory.items.contains_key(&wood.resource));
    }
}

#[cfg(test)]
mod audit_capture_tests {
    use super::{AuditTrail, capture_operation};
    use bevy_ecs::prelude::{Resource, World};

    #[derive(Resource)]
    struct Marker(u32);

    #[test]
    fn disabled_capture_runs_directly_without_creating_audit_records() {
        let mut world = World::new();
        world.insert_resource(AuditTrail::default());
        let result = capture_operation(&mut world, |world| {
            world.insert_resource(Marker(7));
            11
        });
        assert_eq!(result, 11);
        assert_eq!(world.resource::<Marker>().0, 7);
        let trail = world.resource::<AuditTrail>();
        assert!(!trail.enabled);
        assert!(trail.operations.is_empty());
        assert!(trail.commands.is_empty());
    }

    #[test]
    fn diagnostic_id_exhaustion_invalidates_evidence_without_changing_gameplay() {
        let mut world = World::new();
        world.insert_resource(AuditTrail::default());
        {
            let mut trail = world.resource_mut::<AuditTrail>();
            trail.enable();
            trail.next_operation_id = u64::MAX;
        }
        let result = capture_operation(&mut world, |world| {
            world.insert_resource(Marker(19));
            23
        });
        assert_eq!(result, 23);
        assert_eq!(world.resource::<Marker>().0, 19);
        let trail = world.resource::<AuditTrail>();
        assert!(!trail.valid);
        assert!(trail.operations.is_empty());
    }
}

#[cfg(test)]
mod raw_audit_capture_tests {
    use super::*;
    use crate::{
        economy::{
            events::{NextEventOrdinal, PendingEconomyEvents},
            ledger::{Endpoint, Reservation, ReservationLine},
            production::{JobStage, ProductionJob, ProductionQueues},
            views::{ReservationEndpointView, ReservationLineView, audit_state},
        },
        world::Tick,
    };
    use bevy_ecs::world::World;

    fn line(endpoint: Endpoint, resource: &str, amount: u64) -> ReservationLine {
        ReservationLine {
            endpoint,
            resource: ContentId::parse(resource).unwrap(),
            amount,
        }
    }

    #[test]
    fn raw_queue_capture_preserves_keys_fifo_job_fields_and_tokens() {
        let mut queues = ProductionQueues::default();
        queues.0.insert(
            7,
            vec![
                ProductionJob {
                    funding: None,

                    id: JobId(11),
                    recipe: ContentId::parse("probe:unit").unwrap(),
                    stage: JobStage::Running,
                    elapsed_ticks: 4,
                    duration_ticks: 19,
                    total: 19,
                    held: false,
                    held_since_tick: 0,
                    charged: vec![line(Endpoint::Slot(3), "probe:ore", 7)],
                    reservation: Some(Reservation {
                        job_id: JobId(99),
                        lines: vec![line(Endpoint::Inventory(42), "probe:wood", 5)],
                    }),
                },
                ProductionJob {
                    funding: None,

                    id: JobId(12),
                    recipe: ContentId::parse("probe:other").unwrap(),
                    stage: JobStage::OutputBlocked,
                    elapsed_ticks: 19,
                    duration_ticks: 19,
                    total: 19,
                    held: false,
                    held_since_tick: 0,
                    charged: vec![],
                    reservation: Some(Reservation {
                        job_id: JobId(12),
                        lines: vec![],
                    }),
                },
            ],
        );
        queues.0.insert(8, vec![]);
        queues.0.insert(
            900,
            vec![ProductionJob {
                funding: None,

                id: JobId(13),
                recipe: ContentId::parse("probe:orphan").unwrap(),
                stage: JobStage::Queued,
                elapsed_ticks: 0,
                duration_ticks: 3,
                total: 3,
                held: false,
                held_since_tick: 0,
                charged: vec![],
                reservation: None,
            }],
        );
        let mut world = World::new();
        world.insert_resource(crate::registry::UnitTypes::default());
        world.insert_resource(queues);
        let captured = audit_state(&mut world);
        assert_eq!(
            captured
                .raw_queues
                .iter()
                .map(|q| q.producer)
                .collect::<Vec<_>>(),
            [7, 8, 900]
        );
        assert!(captured.raw_queues[1].jobs.is_empty());
        let jobs = &captured.raw_queues[0].jobs;
        assert_eq!(jobs.iter().map(|j| j.id).collect::<Vec<_>>(), [11, 12]);
        assert_eq!(jobs[0].recipe, ContentId::parse("probe:unit").unwrap());
        assert_eq!(jobs[0].stage, JobStage::Running);
        assert_eq!((jobs[0].elapsed_ticks, jobs[0].duration_ticks), (4, 19));
        assert_eq!(
            jobs[0].charged,
            vec![ReservationLineView {
                endpoint: ReservationEndpointView::Slot(3),
                resource: ContentId::parse("probe:ore").unwrap(),
                amount: 7
            }]
        );
        assert_eq!(jobs[0].reservation.as_ref().unwrap().job_id, 99);
        assert_eq!(
            jobs[0].reservation.as_ref().unwrap().lines,
            vec![ReservationLineView {
                endpoint: ReservationEndpointView::Inventory(42),
                resource: ContentId::parse("probe:wood").unwrap(),
                amount: 5
            }]
        );
        assert_eq!(jobs[1].reservation.as_ref().unwrap().job_id, 12);
        assert!(jobs[1].reservation.as_ref().unwrap().lines.is_empty());
    }

    #[test]
    fn rejected_capture_detects_hidden_queue_endpoint_and_token_mutation() {
        let mut queues = ProductionQueues::default();
        queues.0.insert(
            7,
            vec![ProductionJob {
                funding: None,

                id: JobId(1),
                recipe: ContentId::parse("probe:unit").unwrap(),
                stage: JobStage::Queued,
                elapsed_ticks: 0,
                duration_ticks: 5,
                total: 5,
                held: false,
                held_since_tick: 0,
                charged: vec![line(Endpoint::Slot(0), "probe:ore", 2)],
                reservation: Some(Reservation {
                    job_id: JobId(1),
                    lines: vec![line(Endpoint::Slot(0), "probe:ore", 3)],
                }),
            }],
        );
        let mut world = World::new();
        world.insert_resource(crate::registry::UnitTypes::default());
        world.insert_resource(queues);
        world.insert_resource(AuditTrail::default());
        world.resource_mut::<AuditTrail>().enable();
        let input = crate::command::Command {
            slot: SlotId(0),
            seq: 1,
            kind: crate::command::CommandKind::Produce {
                producer_id: 7,
                recipe_id: ContentId::parse("probe:unit").unwrap(),
            },
        };
        let result = capture_command(&mut world, &input, |world| {
            let mut queues = world.resource_mut::<ProductionQueues>();
            let job = &mut queues.0.get_mut(&7).unwrap()[0];
            job.charged[0].endpoint = Endpoint::Slot(1);
            let reservation = job.reservation.as_mut().unwrap();
            reservation.job_id = JobId(99);
            reservation.lines[0].endpoint = Endpoint::Slot(1);
            crate::command::CommandResult {
                slot: input.slot,
                seq: input.seq,
                outcome: Err(RejectReason::UnknownRecipe),
                units: Default::default(),
            }
        });
        assert_eq!(result.outcome, Err(RejectReason::UnknownRecipe));
        let boundary = &world.resource::<AuditTrail>().commands[0];
        assert_eq!(boundary.result, result);
        assert_ne!(boundary.before, boundary.after);
    }

    #[test]
    fn resource_presence_distinguishes_absent_defaults_and_exhausted_cursor() {
        let mut world = World::new();
        world.insert_resource(crate::registry::UnitTypes::default());
        world.insert_resource(IdAllocators::default());
        world.insert_resource(Tick(0));
        world.insert_resource(PendingEconomyEvents::default());
        world.insert_resource(NextEventOrdinal(None));
        let present = audit_state(&mut world);
        assert!(present.resources.allocators && present.resources.tick);
        assert!(present.resources.pending_events && present.resources.event_ordinal);
        assert_eq!(present.next_event_ordinal, None);
        world.remove_resource::<IdAllocators>();
        let missing = audit_state(&mut world);
        assert_ne!(present, missing);
        assert!(!missing.resources.allocators);
        world.insert_resource(IdAllocators::default());
        world.remove_resource::<Tick>();
        let missing = audit_state(&mut world);
        assert_ne!(present, missing);
        assert!(!missing.resources.tick);
        world.insert_resource(Tick(0));
        world.remove_resource::<PendingEconomyEvents>();
        let missing = audit_state(&mut world);
        assert_ne!(present, missing);
        assert!(!missing.resources.pending_events);
        world.insert_resource(PendingEconomyEvents::default());
        world.remove_resource::<NextEventOrdinal>();
        let missing = audit_state(&mut world);
        assert_ne!(present, missing);
        assert!(!missing.resources.event_ordinal);
        assert_eq!(missing.next_event_ordinal, None);
    }
}

#[cfg(test)]
mod m3_transaction_red_tests {
    use super::*;

    fn belt_line(pieces: Vec<u32>) -> crate::economy::conveyor::BeltLine {
        let mut carry = crate::economy::gather::RateCarry::default();
        carry.take_budget(1, 20).unwrap();
        crate::economy::conveyor::BeltLine {
            def: ContentId::parse("probe:belt").unwrap(),
            owner: 0,
            slots: (1..=(pieces.len() * 2) as u16).collect(),
            slots_per_piece: 2,
            pieces,
            slots_per_second: 1,
            carry,
        }
    }

    #[test]
    fn split_line_first_middle_last_and_only_piece() {
        let line = belt_line(vec![10, 11, 12, 13]);

        let (first_left, first_right) = split_line(&line, 0);
        assert!(first_left.is_none());
        let first_right = first_right.unwrap();
        assert_eq!(first_right.pieces, vec![11, 12, 13]);
        assert_eq!(first_right.slots, vec![3, 4, 5, 6, 7, 8]);
        assert_eq!(first_right.carry, line.carry);

        let (middle_left, middle_right) = split_line(&line, 1);
        let middle_left = middle_left.unwrap();
        let middle_right = middle_right.unwrap();
        assert_eq!(middle_left.pieces, vec![10]);
        assert_eq!(middle_left.slots, vec![1, 2]);
        assert_eq!(middle_right.pieces, vec![12, 13]);
        assert_eq!(middle_right.slots, vec![5, 6, 7, 8]);
        assert_eq!(middle_left.carry, line.carry);
        assert_eq!(middle_right.carry, line.carry);

        let (last_left, last_right) = split_line(&line, 3);
        let last_left = last_left.unwrap();
        assert_eq!(last_left.pieces, vec![10, 11, 12]);
        assert_eq!(last_left.slots, vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(last_left.carry, line.carry);
        assert!(last_right.is_none());

        let (only_left, only_right) = split_line(&belt_line(vec![99]), 0);
        assert!(only_left.is_none());
        assert!(only_right.is_none());
    }

    #[test]
    fn write_to_missing_output_endpoint_is_integrity_violation() {
        let mut world = World::new();
        world.insert_resource(EconomyLedger::default());
        let item = ContentId::parse("probe:item").unwrap();
        assert_eq!(
            transact(&mut world, |tx| tx
                .validate_endpoint(Endpoint::Output(404), &item)),
            Err(RejectReason::IntegrityViolation),
        );
    }
}

#[cfg(test)]
mod m3_transaction_contract_tests {
    use super::*;
    use crate::{
        economy::{
            EconomyOrders, SurfaceNodes,
            combat::{Healths, Weapons},
            conveyor::{BeltLine, Conveyors, ItemTable},
            events::{
                CommittedTick, DestroyedLine, DestroyedLocation, RemoveCause, RemovedThisTick,
            },
            extractor::Extractors,
            gather::{GatherStage, RateCarry},
            inserter::{InserterState, Inserters},
            ledger::Inventory,
            production::ProductionQueues,
            research::{Disabled, ResearchState},
        },
        ids::NodeId,
        world::{Position, Tick},
    };
    use bevy_ecs::prelude::World;
    use bevy_math::Vec2;
    use std::collections::BTreeMap;

    fn content(value: &str) -> ContentId {
        ContentId::parse(value).unwrap()
    }

    fn inventory(capacity: u64, accepted: &[ContentId]) -> Inventory {
        Inventory {
            capacity,
            accepted_items: accepted.iter().cloned().collect(),
            items: BTreeMap::new(),
        }
    }

    fn install_extraction_node(world: &mut World, item: &ContentId, remaining: u64) {
        let node_id = content("probe:deposit");
        let mut catalog = turts_mod_api::ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_movement_classes: Default::default(),
            terrain_tools: Default::default(),
            bots: Default::default(),

            combat: None,
            resources: BTreeMap::new(),
            units: BTreeMap::new(),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::new(),
            order_queue_depths: std::collections::BTreeMap::new(),
            smart_orders: std::collections::BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        catalog.nodes.insert(
            node_id.clone(),
            turts_mod_api::ResolvedNode {
                id: node_id.clone(),
                name: "Deposit".to_string(),
                item: item.clone(),
                radius: 1.0,
            },
        );
        world.insert_resource(crate::bootstrap::InstalledCatalog(catalog));
        world.insert_resource(SurfaceNodes(vec![crate::economy::NodeRecord {
            id: NodeId(1),
            content_id: node_id,
            position: Position(Vec2::ZERO),
            remaining,
        }]));
    }

    fn removal_world() -> World {
        let unit = 7;
        let ore = content("probe:ore");
        let parts = content("probe:parts");
        let held = content("probe:held");
        let belt_item = content("probe:belt_item");
        let mut world = World::new();
        world.insert_resource(crate::slots::Slots::new(1));
        world.insert_resource(crate::ids::IdAllocators::default());
        world.insert_resource(Tick::default());
        world.insert_resource(ProductionQueues::default());
        world.insert_resource(EconomyOrders::default());
        let mut nodes = SurfaceNodes::default();
        nodes.0.push(crate::economy::NodeRecord {
            id: NodeId(1),
            content_id: ore.clone(),
            position: Position(Vec2::ZERO),
            remaining: 4,
        });
        world.insert_resource(nodes);
        world.insert_resource(RemovedThisTick::default());
        world.insert_resource(PendingEconomyEvents::default());
        world.insert_resource(NextEventOrdinal::default());

        let mut ledger = EconomyLedger::default();
        let mut main = inventory(10, &[ore.clone(), held.clone()]);
        main.items.insert(
            ore,
            Account {
                on_hand: 2,
                reserved: 0,
            },
        );
        main.items.insert(
            held,
            Account {
                on_hand: 4,
                reserved: 0,
            },
        );
        ledger.inventories.insert(unit, main);
        let mut output = inventory(10, std::slice::from_ref(&parts));
        output.items.insert(
            parts,
            Account {
                on_hand: 3,
                reserved: 0,
            },
        );
        ledger.output_inventories.insert(unit, output);
        world.insert_resource(ledger);

        let mut carry = RateCarry::default();
        carry.take_budget(1, 20).unwrap();
        let mut conveyors = Conveyors::default();
        conveyors.lines.insert(
            70,
            BeltLine {
                def: content("probe:belt"),
                owner: 0,
                pieces: vec![70, 7, 90],
                slots: vec![1, 0, 1, 1, 1, 0],
                slots_per_piece: 2,
                slots_per_second: 2,
                carry,
            },
        );
        conveyors
            .piece_line
            .extend([(70, (70, 0)), (7, (70, 1)), (90, (70, 2))]);
        world.insert_resource(conveyors);
        world.insert_resource(ItemTable(vec![belt_item.clone()]));
        let mut inserters = Inserters::default();
        inserters.0.insert(7, InserterState::default());
        inserters.0.insert(
            10,
            InserterState {
                source: Some(7),
                destination: Some(9),
                ..Default::default()
            },
        );
        world.insert_resource(inserters);
        world.insert_resource(Extractors::default());
        world.insert_resource(Weapons::default());
        world.insert_resource(Healths::default());
        world.insert_resource(ResearchState::default());
        world.insert_resource(Disabled::default());
        world.spawn((UnitId(unit), Owner(SlotId(0)), Position(Vec2::ZERO)));
        world.resource_mut::<EconomyOrders>().0.insert(
            unit,
            crate::economy::GatherOrder {
                node: Some(NodeId(1)),
                deposit: Some(NodeId(1)),
                receiver: Some(8),
                stage: GatherStage::Idle,
                carry: RateCarry::default(),
            },
        );
        world
            .resource_mut::<Extractors>()
            .0
            .insert(unit, crate::economy::extractor::ExtractorState::default());
        world
            .resource_mut::<Weapons>()
            .0
            .insert(unit, crate::economy::combat::WeaponState::default());
        world.resource_mut::<Healths>().0.insert(unit, 5);
        world.resource_mut::<Disabled>().0.insert(unit);
        world
    }

    #[test]
    fn output_inventory_is_its_own_inventory() {
        let mut world = removal_world();
        {
            let mut ledger = world.resource_mut::<EconomyLedger>();
            ledger.inventories.get_mut(&7).unwrap().capacity = 10;
            ledger.output_inventories.get_mut(&7).unwrap().capacity = 5;
        }
        let result = transact(&mut world, |tx| {
            assert_eq!(tx.inventory(Endpoint::Output(7))?.capacity, 5);
            assert_eq!(tx.inventory_used(Endpoint::Output(7))?, 3);
            assert_eq!(tx.inventory_used_legacy(7)?, 6);
            Ok(())
        });
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn remove_unit_destroys_and_lists_inventory_output_hand_and_belt_contents() {
        let mut world = removal_world();
        let belt_item = content("probe:belt_item");
        let mut conveyors = Conveyors::default();
        let belt = BeltLine {
            def: content("probe:belt"),
            owner: 0,
            pieces: vec![70, 7, 90],
            slots: vec![1, 0, 1, 1, 1, 0],
            slots_per_piece: 2,
            slots_per_second: 2,
            carry: RateCarry::default(),
        };
        conveyors
            .piece_line
            .extend([(70, (70, 0)), (7, (70, 1)), (90, (70, 2))]);
        conveyors.lines.insert(70, belt);
        world.insert_resource(conveyors);
        world.resource_mut::<ItemTable>().0 = vec![belt_item.clone()];
        let mut inserters = Inserters::default();
        inserters.0.insert(7, InserterState::default());
        inserters.0.insert(
            10,
            InserterState {
                source: Some(7),
                destination: Some(9),
                ..Default::default()
            },
        );
        world.insert_resource(inserters);

        transact(&mut world, |tx| remove_unit(tx, 7, RemoveCause::Removed)).unwrap();

        assert!(
            world
                .iter_entities()
                .all(|entity| entity.get::<UnitId>().map(|id| id.0) != Some(7))
        );
        assert!(
            !world
                .resource::<EconomyLedger>()
                .inventories
                .contains_key(&7)
        );
        assert!(
            !world
                .resource::<EconomyLedger>()
                .output_inventories
                .contains_key(&7)
        );
        assert!(!world.resource::<EconomyOrders>().0.contains_key(&7));
        assert!(!world.resource::<Extractors>().0.contains_key(&7));
        assert!(!world.resource::<Weapons>().0.contains_key(&7));
        assert!(!world.resource::<Healths>().0.contains_key(&7));
        assert!(!world.resource::<Disabled>().0.contains(&7));
        assert_eq!(world.resource::<Inserters>().0[&10].source, None);
        assert_eq!(world.resource::<Inserters>().0[&10].destination, Some(9));
        let expected = vec![
            DestroyedLine {
                location: DestroyedLocation::Inventory(7),
                item: content("probe:held"),
                amount: 4,
            },
            DestroyedLine {
                location: DestroyedLocation::Inventory(7),
                item: content("probe:ore"),
                amount: 2,
            },
            DestroyedLine {
                location: DestroyedLocation::Output(7),
                item: content("probe:parts"),
                amount: 3,
            },
            DestroyedLine {
                location: DestroyedLocation::BeltPiece(7),
                item: belt_item,
                amount: 2,
            },
        ];
        assert_eq!(
            world
                .resource::<PendingEconomyEvents>()
                .0
                .last()
                .unwrap()
                .kind,
            EconomyEventKind::Destroyed {
                unit: 7,
                cause: RemoveCause::Removed,
                items: expected
            },
        );
        assert_eq!(world.resource::<RemovedThisTick>().0, vec![7]);
        let lines = &world.resource::<Conveyors>().lines;
        assert_eq!(lines[&70].pieces, vec![70]);
        assert_eq!(lines[&70].slots, vec![1, 0]);
        assert_eq!(lines[&90].pieces, vec![90]);
        assert_eq!(lines[&90].slots, vec![1, 0]);
    }

    #[test]
    fn remove_unit_with_reserved_stock_rejects_integrity_violation() {
        let mut world = removal_world();
        world
            .resource_mut::<EconomyLedger>()
            .inventories
            .get_mut(&7)
            .unwrap()
            .items
            .get_mut(&content("probe:ore"))
            .unwrap()
            .reserved = 1;
        let before_ledger = world.resource::<EconomyLedger>().clone();
        let before_events = world.resource::<PendingEconomyEvents>().clone();
        let result = transact(&mut world, |tx| remove_unit(tx, 7, RemoveCause::Removed));
        assert_eq!(result, Err(RejectReason::IntegrityViolation));
        assert_eq!(*world.resource::<EconomyLedger>(), before_ledger);
        assert_eq!(*world.resource::<PendingEconomyEvents>(), before_events);
        assert!(
            world
                .iter_entities()
                .any(|entity| entity.get::<UnitId>().map(|id| id.0) == Some(7))
        );
    }

    #[test]
    fn failed_write_leaves_all_internal_state_equal() {
        let mut world = removal_world();
        world.resource_mut::<EconomyLedger>().balances.insert(
            (0, content("probe:credits")),
            Account {
                on_hand: 2,
                reserved: 0,
            },
        );
        let ledger = world.resource::<EconomyLedger>().clone();
        let nodes = world.resource::<SurfaceNodes>().clone();
        let orders = world.resource::<EconomyOrders>().clone();
        let conveyors = world.resource::<Conveyors>().clone();
        let inserters = world.resource::<Inserters>().clone();
        let extractors = world.resource::<Extractors>().clone();
        let weapons = world.resource::<Weapons>().clone();
        let healths = world.resource::<Healths>().clone();
        let research = world.resource::<ResearchState>().clone();
        let disabled = world.resource::<Disabled>().clone();
        let queues = world.resource::<ProductionQueues>().clone();
        let allocators = *world.resource::<crate::ids::IdAllocators>();
        let events = world.resource::<PendingEconomyEvents>().clone();
        let next_event = *world.resource::<NextEventOrdinal>();
        let removed = world.resource::<RemovedThisTick>().clone();
        let unit_count = crate::world::gameplay_entity_count(&mut world);

        let result = transact(&mut world, |tx| {
            reserve_costs(
                tx,
                JobId(50),
                &[ReservationLine {
                    endpoint: Endpoint::Slot(0),
                    resource: content("probe:credits"),
                    amount: 1,
                }],
            )?;
            tx.allocate_unit_id()?;
            tx.stage_event(
                0,
                EconomyEventKind::Destroyed {
                    unit: 999,
                    cause: RemoveCause::Removed,
                    items: Vec::new(),
                },
            )?;
            remove_unit(tx, 7, RemoveCause::Removed)?;
            tx.stage_account(
                Endpoint::Output(404),
                content("probe:missing"),
                Account {
                    on_hand: 1,
                    reserved: 0,
                },
            );
            Ok(())
        });
        assert_eq!(result, Err(RejectReason::IntegrityViolation));
        assert_eq!(*world.resource::<EconomyLedger>(), ledger);
        assert_eq!(*world.resource::<SurfaceNodes>(), nodes);
        assert_eq!(*world.resource::<EconomyOrders>(), orders);
        assert_eq!(*world.resource::<Conveyors>(), conveyors);
        assert_eq!(*world.resource::<Inserters>(), inserters);
        assert_eq!(*world.resource::<Extractors>(), extractors);
        assert_eq!(*world.resource::<Weapons>(), weapons);
        assert_eq!(*world.resource::<Healths>(), healths);
        assert_eq!(*world.resource::<ResearchState>(), research);
        assert_eq!(*world.resource::<Disabled>(), disabled);
        assert_eq!(*world.resource::<ProductionQueues>(), queues);
        assert_eq!(*world.resource::<crate::ids::IdAllocators>(), allocators);
        assert_eq!(*world.resource::<PendingEconomyEvents>(), events);
        assert_eq!(*world.resource::<NextEventOrdinal>(), next_event);
        assert_eq!(*world.resource::<RemovedThisTick>(), removed);
        assert_eq!(crate::world::gameplay_entity_count(&mut world), unit_count);
    }

    #[test]
    fn extract_from_node_is_atomic() {
        let mut world = removal_world();
        let item = content("probe:ore");
        install_extraction_node(&mut world, &item, 2);
        let mut output = inventory(0, std::slice::from_ref(&item));
        output.capacity = 0;
        world
            .resource_mut::<EconomyLedger>()
            .output_inventories
            .insert(20, output);
        let before_nodes = world.resource::<SurfaceNodes>().clone();
        let before_ledger = world.resource::<EconomyLedger>().clone();

        assert_eq!(
            transact(&mut world, |tx| extract_from_node(
                tx,
                NodeId(1),
                Endpoint::Output(20),
                item,
                1
            )),
            Err(RejectReason::RefundDestinationFull),
        );
        assert_eq!(*world.resource::<SurfaceNodes>(), before_nodes);
        assert_eq!(*world.resource::<EconomyLedger>(), before_ledger);
    }

    #[test]
    fn extract_from_node_credits_output_and_records_extracted_event() {
        let mut world = removal_world();
        let item = content("probe:ore");
        install_extraction_node(&mut world, &item, 2);
        world
            .resource_mut::<EconomyLedger>()
            .output_inventories
            .insert(20, inventory(1, std::slice::from_ref(&item)));
        world.spawn((UnitId(20), Owner(SlotId(0)), Position(Vec2::ZERO)));

        transact(&mut world, |tx| {
            extract_from_node(tx, NodeId(1), Endpoint::Output(20), item.clone(), 1)
        })
        .unwrap();

        assert_eq!(world.resource::<SurfaceNodes>().0[0].remaining, 1);
        assert_eq!(
            world.resource::<EconomyLedger>().output_inventories[&20].items[&item].on_hand,
            1,
        );
        assert!(matches!(
            &world.resource::<PendingEconomyEvents>().0[0].kind,
            EconomyEventKind::Extracted { node: 1, cargo: 20, item: actual, amount: 1 } if actual == &item,
        ));
    }

    #[test]
    fn removed_this_tick_reaches_committed_tick() {
        let mut app = crate::headless_app(20);
        app.world_mut().resource_mut::<RemovedThisTick>().0.push(42);
        app.update();
        assert_eq!(app.world().resource::<CommittedTick>().removed, vec![42]);
        assert!(app.world().resource::<RemovedThisTick>().0.is_empty());
    }

    #[test]
    fn missing_belt_item_index_rejects_removal_without_changes() {
        let mut world = removal_world();
        world.resource_mut::<ItemTable>().0.clear();
        let ledger = world.resource::<EconomyLedger>().clone();
        let conveyors = world.resource::<Conveyors>().clone();
        let inserters = world.resource::<Inserters>().clone();
        let removed = world.resource::<RemovedThisTick>().clone();
        let unit_count = crate::world::gameplay_entity_count(&mut world);

        assert_eq!(
            transact(&mut world, |tx| remove_unit(tx, 7, RemoveCause::Removed)),
            Err(RejectReason::IntegrityViolation),
        );
        assert_eq!(*world.resource::<EconomyLedger>(), ledger);
        assert_eq!(*world.resource::<Conveyors>(), conveyors);
        assert_eq!(*world.resource::<Inserters>(), inserters);
        assert_eq!(*world.resource::<RemovedThisTick>(), removed);
        assert_eq!(crate::world::gameplay_entity_count(&mut world), unit_count);
    }

    #[test]
    fn m3_extract_to_missing_main_inventory_is_integrity_violation() {
        let mut world = removal_world();
        let item = content("probe:ore");
        install_extraction_node(&mut world, &item, 2);
        let before_nodes = world.resource::<SurfaceNodes>().clone();
        let before_ledger = world.resource::<EconomyLedger>().clone();

        assert_eq!(
            transact(&mut world, |tx| extract_from_node(
                tx,
                NodeId(1),
                Endpoint::Inventory(404),
                item,
                1,
            )),
            Err(RejectReason::IntegrityViolation),
        );
        assert_eq!(*world.resource::<SurfaceNodes>(), before_nodes);
        assert_eq!(*world.resource::<EconomyLedger>(), before_ledger);
    }

    #[test]
    fn legacy_main_inventory_write_to_missing_row_keeps_skip_behavior() {
        let mut world = World::new();
        world.insert_resource(EconomyLedger::default());
        let item = content("probe:legacy");

        let result = transact(&mut world, |tx| {
            tx.stage_account(
                Endpoint::Inventory(404),
                item.clone(),
                Account {
                    on_hand: 3,
                    reserved: 0,
                },
            );
            Ok(())
        });

        assert_eq!(result, Ok(()));
        assert!(
            !world
                .resource::<EconomyLedger>()
                .inventories
                .contains_key(&404)
        );
    }

    #[test]
    fn removing_a_unit_spawned_earlier_this_tick_is_rejected() {
        let mut world = removal_world();
        world.insert_resource(crate::economy::events::SpawnedThisTick(vec![
            crate::world::UnitState {
                unit_id: 7,
                content_id: "probe:unit".to_string(),
                owner_slot: 0,
                facing: None,
                pos: Vec2::ZERO,
            },
        ]));
        let ledger = world.resource::<EconomyLedger>().clone();
        let conveyors = world.resource::<Conveyors>().clone();
        let inserters = world.resource::<Inserters>().clone();

        assert_eq!(
            transact(&mut world, |tx| remove_unit(tx, 7, RemoveCause::Removed)),
            Err(RejectReason::IntegrityViolation),
        );
        assert_eq!(*world.resource::<EconomyLedger>(), ledger);
        assert_eq!(*world.resource::<Conveyors>(), conveyors);
        assert_eq!(*world.resource::<Inserters>(), inserters);
        assert_eq!(
            world
                .resource::<crate::economy::events::SpawnedThisTick>()
                .0[0]
                .unit_id,
            7
        );
        assert!(
            world
                .iter_entities()
                .any(|entity| entity.get::<UnitId>().map(|id| id.0) == Some(7))
        );
    }
}

#[cfg(test)]
mod unit_index_tests {
    use super::inventory_owner;
    use crate::command::RejectReason;
    use crate::unit_index::index_entry_for_test;
    use crate::{Owner, SlotId, UnitId, headless_app};

    #[test]
    fn inventory_owner_reads_the_unit_index_and_does_not_scan() {
        let mut app = headless_app(20);
        app.world_mut().spawn((UnitId(5), Owner(SlotId(1))));
        assert_eq!(inventory_owner(app.world(), 5), Ok(SlotId(1)));
        // The entry of unit 5 points at an entity with no owner: the answer follows the index.
        index_entry_for_test(app.world_mut(), 5);
        assert_eq!(
            inventory_owner(app.world(), 5),
            Err(RejectReason::UnknownInventory),
            "inventory_owner scanned the world"
        );
    }
}

#[cfg(test)]
mod operating_transaction_tests {
    use super::*;
    use crate::{
        Position, Tick, UnitType,
        bootstrap::{IncomePeriods, InstalledCatalog},
        economy::{
            combat::Healths,
            events::RemoveCause,
            income,
            power::{self, OperatingResources},
        },
    };
    use bevy_math::Vec2;
    use turts_mod_api::{
        ContentCatalog, ContentsPolicy, Footprint, HealthDef, IncomeDef, RemovalDef,
        ResolvedProducer, ResolvedUnit, ResourceDef, ResourceKind, SupplyAmount, SupplyCounts,
        SupplyScope,
    };

    fn id(text: &str) -> ContentId {
        ContentId::parse(text).unwrap()
    }

    fn fixture() -> (bevy_app::App, ResolvedUnit) {
        let definition = ResolvedUnit {
            upkeep: Vec::new(),
            powered_by: None,
            terrain_class: None,
            terrain_cargo: None,
            terrain_foundation: None,
            terrain_tools: Vec::new(),
            vision: None,
            repairer: None,

            id: id("test:generator"),
            name: "Generator".into(),
            footprint: Footprint::Circle { radius: 0.5 },
            movement: None,
            inventory: None,
            gatherer: None,
            drop_off: None,
            producer: Some(ResolvedProducer {
                recipes: Vec::new(),
                queue_capacity: 1,
                spawn_offsets: Vec::new(),
                when_short: Vec::new(),
            }),
            constructor: None,
            placement: None,
            build_area: None,
            output_inventory: None,
            extractor: None,
            conveyor: None,
            inserter: None,
            machine: None,
            research: None,
            health: Some(HealthDef { max: 100 }),
            weapon: None,
            removal: Some(RemovalDef {
                by_command: true,
                contents: ContentsPolicy::Destroy,
            }),
            acquire: None,
            armour: None,
            provides: vec![SupplyAmount {
                resource: "test:power".into(),
                amount: 10,
            }],
            consumes: Vec::new(),
            income: Some(IncomeDef {
                resource: "test:credits".into(),
                amount: 7,
                period_ms: 500,
            }),
            field: None,
        };
        let resources = [
            (
                "test:power",
                ResourceKind::Supply {
                    scope: SupplyScope::Slot,
                    counts: SupplyCounts::Completed,
                },
            ),
            ("test:credits", ResourceKind::Balance),
        ]
        .into_iter()
        .map(|(name, kind)| {
            (
                id(name),
                ResourceDef {
                    id: name.split_once(':').unwrap().1.into(),
                    name: name.into(),
                    unit_name: String::new(),
                    kind,
                },
            )
        })
        .collect();
        let catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_movement_classes: Default::default(),
            terrain_tools: Default::default(),
            bots: Default::default(),

            combat: None,
            resources,
            units: BTreeMap::from([(definition.id.clone(), definition.clone())]),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::new(),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        let mut app = crate::headless_app(20);
        let world = app.world_mut();
        let types =
            crate::registry::UnitTypes::from_catalog(&catalog, &Default::default()).unwrap();
        let kind = types.find("test:generator").unwrap();
        world.insert_resource(types);
        world.insert_resource(OperatingResources::from_catalog(&catalog, 2));
        world.insert_resource(IncomePeriods(BTreeMap::from([(definition.id.clone(), 10)])));
        world.insert_resource(InstalledCatalog(catalog));
        world.resource_mut::<EconomyLedger>().balances.insert(
            (0, id("test:credits")),
            Account {
                on_hand: 30,
                reserved: 0,
            },
        );
        world.spawn((
            UnitId(1),
            UnitType(kind),
            Owner(SlotId(0)),
            Position(Vec2::new(10.0, 10.0)),
        ));
        crate::boot_m3::apply_capability_rows(
            world,
            1,
            crate::boot_m3::install_capability_rows(&definition, Default::default()),
        );
        world.resource_mut::<IdAllocators>().next_unit = 2;
        (app, definition)
    }

    fn prepared(
        world: &World,
        definition: &ResolvedUnit,
        slot: u8,
    ) -> (power::Activation, Option<income::IncomeActivation>) {
        let grant = power::can_activate(world, definition, slot).unwrap();
        let clock = definition.income.as_ref().map(|definition| {
            income::prepare_activation(slot, definition, 10, world.resource::<Tick>().0).unwrap()
        });
        (grant, clock)
    }

    fn activate(world: &mut World, definition: &ResolvedUnit) {
        let (grant, clock) = prepared(world, definition, 0);
        transact(world, |tx| tx.stage_operating_activation(1, grant, clock)).unwrap();
    }

    fn cash(world: &World) -> u64 {
        world.resource::<EconomyLedger>().balances[&(0, id("test:credits"))].on_hand
    }

    fn spawn(tx: &mut Transaction<'_>, definition: &ResolvedUnit) -> Result<u32, RejectReason> {
        let unit = tx.allocate_unit_id()?;
        let kind = tx
            .world
            .resource::<crate::registry::UnitTypes>()
            .find("test:generator")
            .unwrap();
        tx.stage_spawn(SpawnWrite {
            id: unit,
            unit_type: kind,
            owner_slot: 0,
            position: Vec2::new(20.0, 10.0),
            state: crate::world::UnitState {
                unit_id: unit,
                content_id: definition.id.to_string(),
                owner_slot: 0,
                pos: Vec2::new(20.0, 10.0),
                facing: None,
            },
            inventory: None,
            gatherer: false,
            producer: true,
            capability_rows: crate::boot_m3::install_capability_rows(
                definition,
                Default::default(),
            ),
        });
        Ok(unit)
    }

    #[test]
    fn an_activation_and_charge_roll_back_when_the_operation_refuses() {
        let (mut app, definition) = fixture();
        let world = app.world_mut();
        let before = crate::audit_state(world);
        let operating = world.resource::<OperatingResources>().clone();
        let (grant, clock) = prepared(world, &definition, 0);
        let result = transact(world, |tx| {
            tx.stage_account(Endpoint::Slot(0), id("test:credits"), Account::default());
            let unit = spawn(tx, &definition)?;
            tx.stage_operating_activation(unit, grant, clock)?;
            Err::<(), _>(RejectReason::ArithmeticOverflow)
        });
        assert_eq!(result, Err(RejectReason::ArithmeticOverflow));
        assert_eq!(crate::audit_state(world), before);
        assert_eq!(*world.resource::<OperatingResources>(), operating);
        assert!(income::clock_audit(world).is_empty());
        assert!(crate::unit_entity(world, 2).is_none());
    }

    #[test]
    fn a_creation_without_its_required_grant_refuses_before_entity_or_charge_commit() {
        let (mut app, definition) = fixture();
        let world = app.world_mut();
        let before = crate::audit_state(world);
        let result = transact(world, |tx| {
            tx.stage_account(Endpoint::Slot(0), id("test:credits"), Account::default());
            spawn(tx, &definition).map(|_| ())
        });
        assert_eq!(result, Err(RejectReason::IntegrityViolation));
        assert_eq!(crate::audit_state(world), before);
        assert!(crate::unit_entity(world, 2).is_none());
        assert!(income::clock_audit(world).is_empty());
    }

    #[test]
    fn a_committed_spawn_activates_after_its_rows_and_inside_its_audit_boundary() {
        let (mut app, definition) = fixture();
        let world = app.world_mut();
        world.resource_mut::<Tick>().0 = 4;
        world.resource_mut::<AuditTrail>().enable();
        let (grant, clock) = prepared(world, &definition, 0);
        transact(world, |tx| {
            tx.stage_account(
                Endpoint::Slot(0),
                id("test:credits"),
                Account {
                    on_hand: 20,
                    reserved: 0,
                },
            );
            let unit = spawn(tx, &definition)?;
            tx.stage_operating_activation(unit, grant, clock)
        })
        .unwrap();
        assert_eq!(cash(world), 20);
        assert_eq!(world.resource::<Healths>().0[&2], 100);
        assert_eq!(
            world
                .resource::<OperatingResources>()
                .income_amount(0, &id("test:credits")),
            7
        );
        let clocks = income::clock_audit(world);
        assert_eq!(
            (
                clocks[0].unit,
                clocks[0].activation_tick,
                clocks[0].next_due
            ),
            (2, 4, 14)
        );
        let after = crate::audit_state(world);
        assert_eq!(
            world
                .resource::<AuditTrail>()
                .operations
                .last()
                .unwrap()
                .after,
            after
        );
    }

    #[test]
    fn a_stale_or_duplicate_grant_refuses_before_any_charge_or_spawn() {
        let (mut app, definition) = fixture();
        let world = app.world_mut();
        let stale = prepared(world, &definition, 0);
        activate(world, &definition);
        let before = crate::audit_state(world);
        let result = transact(world, |tx| {
            tx.stage_account(Endpoint::Slot(0), id("test:credits"), Account::default());
            let unit = spawn(tx, &definition)?;
            tx.stage_operating_activation(unit, stale.0, stale.1)
        });
        assert_eq!(result, Err(RejectReason::IntegrityViolation));
        assert_eq!(crate::audit_state(world), before);
        assert!(crate::unit_entity(world, 2).is_none());
        let duplicate = prepared(world, &definition, 0);
        assert_eq!(
            transact(world, |tx| tx.stage_operating_activation(
                1,
                duplicate.0,
                duplicate.1
            )),
            Err(RejectReason::IntegrityViolation)
        );
        assert_eq!(crate::audit_state(world), before);
    }

    #[test]
    fn wrong_owner_period_clock_and_missing_income_payloads_refuse_atomically() {
        for case in ["owner", "period", "activation_tick", "amount", "missing"] {
            let (mut app, definition) = fixture();
            let world = app.world_mut();
            world.resource_mut::<Tick>().0 = 5;
            let (mut grant, mut clock) = prepared(world, &definition, 0);
            match case {
                "owner" => grant = power::can_activate(world, &definition, 1).unwrap(),
                "period" => {
                    clock = Some(
                        income::prepare_activation(0, definition.income.as_ref().unwrap(), 9, 5)
                            .unwrap(),
                    )
                }
                "activation_tick" => {
                    clock = Some(
                        income::prepare_activation(0, definition.income.as_ref().unwrap(), 10, 0)
                            .unwrap(),
                    )
                }
                "amount" => {
                    let mut altered = definition.income.clone().unwrap();
                    altered.amount = 8;
                    clock = Some(income::prepare_activation(0, &altered, 10, 5).unwrap());
                }
                "missing" => clock = None,
                _ => unreachable!(),
            }
            let before = crate::audit_state(world);
            let result = transact(world, |tx| {
                tx.stage_account(Endpoint::Slot(0), id("test:credits"), Account::default());
                tx.stage_operating_activation(1, grant, clock)
            });
            assert_eq!(result, Err(RejectReason::IntegrityViolation), "{case}");
            assert_eq!(crate::audit_state(world), before, "{case}");
            assert_eq!(
                world
                    .resource::<OperatingResources>()
                    .income_amount(0, &id("test:credits")),
                0,
                "{case}"
            );
            assert!(income::clock_audit(world).is_empty(), "{case}");
        }
    }

    #[test]
    fn zero_health_releases_admission_and_revival_requires_a_new_full_period() {
        let (mut app, definition) = fixture();
        let world = app.world_mut();
        activate(world, &definition);
        world.resource_mut::<Tick>().0 = 6;
        transact(world, |tx| {
            tx.stage_health(1, 0);
            Ok(())
        })
        .unwrap();
        assert!(crate::unit_entity(world, 1).is_some());
        assert!(income::clock_audit(world).is_empty());
        assert_eq!(
            world
                .resource::<OperatingResources>()
                .income_amount(0, &id("test:credits")),
            0
        );
        assert_eq!(
            transact(world, |tx| {
                tx.stage_health(1, 100);
                Ok(())
            }),
            Err(RejectReason::IntegrityViolation)
        );
        assert_eq!(world.resource::<Healths>().0[&1], 0);
        let (grant, clock) = prepared(world, &definition, 0);
        transact(world, |tx| {
            tx.stage_health(1, 100);
            tx.stage_operating_activation(1, grant, clock)
        })
        .unwrap();
        let clocks = income::clock_audit(world);
        assert_eq!((clocks[0].activation_tick, clocks[0].next_due), (6, 16));
        world.resource_mut::<Tick>().0 = 10;
        income::run_income(world);
        assert_eq!(cash(world), 30, "the old partial period was discarded");
        world.resource_mut::<Tick>().0 = 16;
        income::run_income(world);
        assert_eq!(cash(world), 37);
    }

    #[test]
    fn manual_disable_keeps_operating_state_and_real_removal_releases_it() {
        let (mut app, definition) = fixture();
        let world = app.world_mut();
        activate(world, &definition);
        let clocks = income::clock_audit(world);
        let state = world.resource::<OperatingResources>().clone();
        crate::command_m3::set_enabled(world, SlotId(0), 1, false).unwrap();
        assert_eq!(*world.resource::<OperatingResources>(), state);
        assert_eq!(income::clock_audit(world), clocks);
        crate::command_m3::remove(world, SlotId(0), 1).unwrap();
        assert!(crate::unit_entity(world, 1).is_none());
        assert!(income::clock_audit(world).is_empty());
        assert_eq!(
            world
                .resource::<OperatingResources>()
                .income_amount(0, &id("test:credits")),
            0
        );
    }

    #[test]
    fn rejected_removal_keeps_the_contribution_and_clock() {
        let (mut app, definition) = fixture();
        let world = app.world_mut();
        activate(world, &definition);
        let state = world.resource::<OperatingResources>().clone();
        let clocks = income::clock_audit(world);
        assert_eq!(
            transact(world, |tx| {
                remove_unit(tx, 1, RemoveCause::Removed)?;
                Err::<(), _>(RejectReason::ArithmeticOverflow)
            }),
            Err(RejectReason::ArithmeticOverflow)
        );
        assert!(crate::unit_entity(world, 1).is_some());
        assert_eq!(*world.resource::<OperatingResources>(), state);
        assert_eq!(income::clock_audit(world), clocks);
    }

    #[test]
    fn reversed_tentative_grants_refuse_the_whole_creation_batch() {
        let (mut app, definition) = fixture();
        let world = app.world_mut();
        let mut tentative = world.resource::<OperatingResources>().clone();
        let first = tentative.prepare_activation(&definition, 0).unwrap();
        tentative.apply_activation(2, first.clone());
        let second = tentative.prepare_activation(&definition, 0).unwrap();
        let clock = prepared(world, &definition, 0).1;
        let before = crate::audit_state(world);
        let result = transact(world, |tx| {
            let unit = spawn(tx, &definition)?;
            tx.stage_operating_activation(unit, second, clock.clone())?;
            let unit = spawn(tx, &definition)?;
            tx.stage_operating_activation(unit, first, clock)
        });
        assert_eq!(result, Err(RejectReason::IntegrityViolation));
        assert_eq!(crate::audit_state(world), before);
        assert!(crate::unit_entity(world, 2).is_none());
        assert!(crate::unit_entity(world, 3).is_none());
        assert!(income::clock_audit(world).is_empty());
    }

    #[test]
    fn a_real_combat_kill_releases_live_admission_but_preserves_this_ticks_supply() {
        let (mut app, definition) = fixture();
        let world = app.world_mut();
        activate(world, &definition);
        world.resource_mut::<OperatingResources>().begin_tick();
        let mut attacker = definition.clone();
        attacker.id = id("test:attacker");
        attacker.provides.clear();
        attacker.income = None;
        attacker.producer = None;
        attacker.weapon = Some(turts_mod_api::ResolvedWeapon {
            range: 8.0,
            range_mode: turts_mod_api::WeaponRangeMode::Centre,
            cooldown_ms: 1000,
            damage: 100,
            ammo: None,
            targets: turts_mod_api::TargetFilter::new(turts_mod_api::SlotRelation::Enemy),
            damage_type: None,
            bonus: Vec::new(),
            when_short: Vec::new(),
            convert: None,
            on_hit: Vec::new(),
        });
        world
            .resource_mut::<InstalledCatalog>()
            .0
            .units
            .insert(attacker.id.clone(), attacker.clone());
        let mut additions = world.resource::<InstalledCatalog>().0.clone();
        additions.units = BTreeMap::from([(attacker.id.clone(), attacker.clone())]);
        let types = crate::registry::UnitTypes::from_catalog(
            &additions,
            world.resource::<crate::registry::UnitTypes>(),
        )
        .unwrap();
        let kind = types.find("test:attacker").unwrap();
        world.insert_resource(types);
        world.spawn((
            UnitId(2),
            UnitType(kind),
            Owner(SlotId(1)),
            Position(Vec2::new(9.0, 10.0)),
        ));
        crate::boot_m3::apply_capability_rows(
            world,
            2,
            crate::boot_m3::install_capability_rows(&attacker, Default::default()),
        );
        crate::economy::combat::run_combat(world);
        assert!(crate::unit_entity(world, 1).is_none());
        assert!(income::clock_audit(world).is_empty());
        let state = world.resource::<OperatingResources>();
        assert_eq!(state.income_amount(0, &id("test:credits")), 0);
        assert_eq!(state.effects[&(0, id("test:power"))].provided, 10);
        power::run_supply(world);
        assert_eq!(
            world.resource::<OperatingResources>().effects[&(0, id("test:power"))].provided,
            0
        );
        assert!(
            world
                .resource::<PendingEconomyEvents>()
                .0
                .iter()
                .any(|event| matches!(
                    event.kind,
                    EconomyEventKind::Destroyed {
                        unit: 1,
                        cause: RemoveCause::Killed { by: 2 },
                        ..
                    }
                ))
        );
    }
}

#[cfg(test)]
mod reuse_tests {
    use super::*;
    use crate::headless_app;

    fn app_with_trail() -> bevy_app::App {
        let mut app = headless_app(20);
        let mut trail = app.world_mut().resource_mut::<AuditTrail>();
        trail.enable();
        trail.verify_reuse = true;
        app
    }

    /// An operation that changes nothing hands the state on: the next capture of an unchanged world gets the
    /// very same state (no rows are built), and a write that the world sees gives a new state. Red when the
    /// capture builds a state at each call (nothing is shared), or when a write is not seen (a stale state).
    #[test]
    fn an_unchanged_world_gives_the_same_state_and_a_write_gives_a_new_one() {
        let mut app = app_with_trail();
        let world = app.world_mut();
        let first = current_state(world);
        let second = current_state(world);
        assert!(first.ptr_eq(&second), "nothing was written: one state");
        world.resource_mut::<crate::world::Tick>().0 += 1;
        let third = current_state(world);
        assert!(!third.ptr_eq(&first), "a write: a new state");
        assert_eq!(third.economy.tick, first.economy.tick + 1);
    }

    /// `TURTS_AUDIT_VERIFY_REUSE` builds a state again at each reuse and stops when they differ. A write that
    /// leaves no change tick (`bypass_change_detection`: an engine that writes behind the change detection) is
    /// the defect that the mode is for. Red when the mode does not compare: the stale state would pass.
    #[test]
    #[should_panic(expected = "the reused audit state differs from a new one")]
    fn a_write_behind_the_change_detection_stops_the_verify_mode() {
        use bevy_ecs::change_detection::DetectChangesMut;
        let mut app = app_with_trail();
        let world = app.world_mut();
        let _ = current_state(world);
        world
            .resource_mut::<crate::world::Tick>()
            .bypass_change_detection()
            .0 += 5;
        let _ = current_state(world);
    }
}
