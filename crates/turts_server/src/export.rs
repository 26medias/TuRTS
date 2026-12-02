//! Pure projection of immutable simulation views into protocol 5 public state.
//!
//! Private economy records are filtered by owner before any wire values are built. The
//! visibility filter is in one place: [`unit_exists`] and the owner filters below (design 6.8).
//! AllVisible preserves the old projection. Authored fog sanitizes the view before this writer.
//!
//! Removal rule (design 6.8): a final health update can name a unit removed in the same delta.
//! Other records omit removed units. `unit_orders` and `orders_cleared` skip them; the weapon record
//! drops a `last_target` that does not exist and is resent when its target leaves
//! ([`weapon_records`]); the site, job and queue writers skip a removed owner.

use turts_mod_api::Cost;
#[path = "export_terrain.rs"]
pub(crate) mod export_terrain;
#[path = "export_visibility.rs"]
mod export_visibility;
// Legacy standalone export fixtures include this module without the atomic sender.
#[cfg_attr(test, allow(unused_imports))]
pub use export_visibility::PermittedBaseline;
#[path = "export_observation.rs"]
mod export_observation;
#[path = "export_permitted.rs"]
mod export_permitted;
pub use export_observation::{ObservationChanged, ObservationHistory};

pub fn snapshot_for_with_permissions(
    view: &WorldView,
    slot: SlotId,
    policy: &dyn crate::permissions::ObservationPermissions,
) -> (wire::Snapshot, ObservationHistory) {
    export_observation::snapshot(view, slot, policy)
}

pub fn delta_for_with_permissions(
    batch: &CommittedTick,
    view: &WorldView,
    slot: SlotId,
    policy: &dyn crate::permissions::ObservationPermissions,
    previous: &ObservationHistory,
) -> Result<(wire::WorldDelta, ObservationHistory), ObservationChanged> {
    export_observation::delta(batch, view, slot, policy, previous)
}

use turts_net_protocol::messages as wire;
use turts_net_protocol::messages;

/// The public outcome table as wire records (the statistics message builds its slot rows from it).
pub(crate) fn outcome_state(outcomes: &turts_sim::outcome::MatchOutcomes) -> wire::MatchState {
    export_match::state(outcomes)
}
#[path = "export_effects.rs"]
mod export_effects;
#[path = "export_jobs.rs"]
mod export_jobs;
#[path = "export_match.rs"]
mod export_match;
#[path = "export_notices.rs"]
mod export_notices;
#[path = "export_repair.rs"]
mod export_repair;
#[path = "export_sites.rs"]
mod export_sites;
#[path = "export_supply.rs"]
mod export_supply;
#[path = "export_surveys.rs"]
pub(crate) mod export_surveys;
#[path = "export_utilities.rs"]
mod export_utilities;

use turts_sim::{
    CommittedTick, SlotId, WorldView,
    economy::{
        gather::{GatherStage, WaitReason},
        production::JobStage,
        views::{
            BalanceView, CostView, InventoryView, ItemView, JobView, NodeView, OrderView, QueueView,
        },
        views_m3::{
            RawBeltAudit, RawExtractorAudit, RawHealthAudit, RawInserterAudit, RawResearchAudit,
            RawWeaponAudit,
        },
    },
    world::UnitState,
};

/// Build a snapshot from an already-permitted completed view. Live transport applies the shared
/// permission provider first. Direct full-world use is only valid for AllVisible.
pub fn snapshot_for(view: &WorldView, slot: SlotId) -> wire::Snapshot {
    let mut state = snapshot_projected(view, slot, None);
    state.records.terrain = export_terrain::snapshot(view, slot, &crate::permissions::AllVisible);
    state
}

pub(super) fn snapshot_permitted(
    view: &WorldView,
    slot: SlotId,
    policy: &dyn crate::permissions::ObservationPermissions,
) -> wire::Snapshot {
    export_permitted::snapshot(view, slot, policy)
}
fn snapshot_projected(
    view: &WorldView,
    slot: SlotId,
    permitted: Option<&export_permitted::Geometry>,
) -> wire::Snapshot {
    snapshot_projected_reusing(view, slot, permitted, None)
}
fn snapshot_projected_reusing(
    view: &WorldView,
    slot: SlotId,
    permitted: Option<&export_permitted::Geometry>,
    mut reuse: Option<&mut [wire::UnitSnapshot]>,
) -> wire::Snapshot {
    // Published simulation views and their baseline use canonical unit IDs.
    // Defensive unsorted fixtures keep the ordinary cloning path.
    let reusable = reuse.as_ref().is_some_and(|rows| {
        rows.windows(2)
            .all(|pair| pair[0].unit_id.0 < pair[1].unit_id.0)
    });
    let mut reuse_cursor = 0;
    wire::Snapshot {
        tick: view.tick,
        units: view
            .units
            .iter()
            .filter(|unit| unit_shown(permitted, unit.unit_id))
            .map(|unit| {
                let content = if reusable {
                    reuse
                        .as_deref_mut()
                        .and_then(|rows| {
                            let index = if rows
                                .get(reuse_cursor)
                                .is_some_and(|row| row.unit_id.0 == unit.unit_id)
                            {
                                reuse_cursor
                            } else {
                                rows.binary_search_by_key(&unit.unit_id, |row| row.unit_id.0)
                                    .ok()?
                            };
                            reuse_cursor = index + 1;
                            (rows[index].content_id == unit.content_id)
                                .then(|| std::mem::take(&mut rows[index].content_id))
                        })
                        .unwrap_or_else(|| unit.content_id.clone())
                } else {
                    unit.content_id.clone()
                };
                let mut snapshot = unit_snapshot_with_content(unit, content);
                snapshot.site = view.construction.sites.contains_key(&unit.unit_id);
                snapshot
            })
            .collect(),
        nodes: view
            .nodes
            .iter()
            .filter(|node| permitted.is_none_or(|p| p.node(node.id.0)))
            .map(node_state)
            .collect(),
        economy: wire::EconomyState {
            balances: view
                .economy
                .balances
                .iter()
                .filter(|record| owns_balance(record, slot))
                .map(balance_state)
                .collect(),
            inventories: view
                .economy
                .inventories
                .iter()
                .filter(|record| record.owner_slot == slot.0)
                .map(|record| inventory_state(record, wire::InventoryPort::Main))
                .chain(
                    view.m3
                        .raw_output_inventories
                        .iter()
                        .filter(|record| owner_of(view, record.unit) == Some(slot.0))
                        .map(output_inventory_state),
                )
                .collect(),
            orders: view
                .economy
                .orders
                .iter()
                .filter(|record| record.owner_slot == slot.0)
                .map(order_state)
                .collect(),
            queues: view
                .economy
                .queues
                .iter()
                .filter(|record| record.owner_slot == slot.0)
                .map(|record| queue_state(record, is_enabled(view, record.producer)))
                .collect(),
        },
        belts: view
            .m3
            .raw_belts
            .iter()
            .flat_map(|record| belt_records(record, view, permitted))
            .collect(),
        inserters: view
            .m3
            .raw_inserters
            .iter()
            .filter(|record| owner_of(view, record.unit) == Some(slot.0))
            .map(inserter_state)
            .collect(),
        extractors: view
            .m3
            .raw_extractors
            .iter()
            .filter(|record| owner_of(view, record.unit) == Some(slot.0))
            .map(extractor_state)
            .collect(),
        weapons: view
            .m3
            .raw_weapons
            .iter()
            .filter(|record| owner_of(view, record.unit) == Some(slot.0))
            .map(|record| weapon_state(record, view.tick, view))
            .collect(),
        healths: view
            .m3
            .raw_healths
            .iter()
            .filter(|row| unit_shown(permitted, row.unit))
            .map(health_state)
            .collect(),
        research: research_records(&view.m3.research, Some(slot)),
        unit_orders: view
            .unit_orders
            .iter()
            .filter(|record| record.owner_slot == slot.0)
            .map(unit_order_state)
            .collect(),
        // Reliable baselines project the same completed immutable view as change records.
        records: wire::SnapshotRecords {
            terrain: None,
            utilities: export_utilities::snapshot(view, slot),
            surveys: export_surveys::snapshot(view, slot),
            notices: export_notices::snapshot(view, slot),
            repairs: export_repair::snapshot(&view.economy.repairs, slot),
            supply: export_supply::snapshot(view.operating.as_ref(), slot),
            sites: turts_sim::economy::construction::progress_rows_for_slot(view, slot)
                .map(|row| wire::SiteProgress {
                    production: row
                        .production
                        .as_ref()
                        .expect("site progress carries its validated recipe")
                        .to_string(),
                    unit: wire::UnitId(row.unit),
                    progress: export_jobs::rate_record(&row),
                })
                .collect(),
            construction_queues: turts_sim::economy::construction::queue_rows_for_slot(view, slot)
                .map(|row| wire::ConstructionQueue {
                    constructor: wire::UnitId(row.constructor),
                    orders: row
                        .orders
                        .iter()
                        .map(|(content, point)| wire::HeldOrder {
                            content: content.to_string(),
                            point: wire::Pos {
                                x: point.x,
                                y: point.y,
                            },
                        })
                        .collect(),
                })
                .collect(),
            statuses: status_rows(view, permitted),
            // Every Snapshot carries `Some` (design 6.7.13, ruling for `L0-STORE`): the empty state
            // is the lane-0 value for "no match state yet"; `L-MATCH-SIM` fills it from the sim.
            match_state: Some(export_match::snapshot_state(view)),
            jobs: export_jobs::queue_job_records(
                &owned_queues(&view.economy.queues, slot),
                view.tick,
                view,
            ),
        },
    }
}

/// Protocol 14: the status effects of the units that the viewer may see, from the view of the tick
/// (the rows are active at `view.tick`).
fn status_rows(
    view: &WorldView,
    permitted: Option<&export_permitted::Geometry>,
) -> Vec<wire::StatusRecord> {
    view.statuses.as_deref().map_or_else(Vec::new, |statuses| {
        statuses
            .rows
            .iter()
            .filter(|row| unit_shown(permitted, row.unit))
            .map(|row| wire::StatusRecord {
                unit: wire::UnitId(row.unit),
                effect: match row.effect {
                    turts_mod_api::StatusEffect::Stun => wire::StatusKind::Stun,
                    turts_mod_api::StatusEffect::Slow { percent } => {
                        wire::StatusKind::Slow { percent }
                    }
                    turts_mod_api::StatusEffect::DisableWeapon => wire::StatusKind::DisableWeapon,
                },
                until_tick: row.until,
            })
            .collect()
    })
}

/// Build the owner-specific absolute replacements for one committed simulation tick.
pub fn delta_for(batch: &CommittedTick, view: &WorldView, slot: SlotId) -> wire::WorldDelta {
    delta_projected(batch, view, slot)
}

fn delta_projected(batch: &CommittedTick, view: &WorldView, slot: SlotId) -> wire::WorldDelta {
    let (repairs, repairs_cleared) = export_repair::changes(
        &batch.repairs,
        &batch.repairs_cleared,
        &batch.removed,
        &view.units,
        slot,
    );
    wire::WorldDelta {
        tick: batch.tick,
        base_tick: batch.tick.saturating_sub(1),
        spawned: batch
            .spawned
            .iter()
            .map(|unit| {
                let mut snapshot = unit_snapshot(unit);
                snapshot.site = view.construction.sites.contains_key(&unit.unit_id)
                    || batch.sites_completed.contains(&unit.unit_id);
                snapshot
            })
            .collect(),
        removed: batch
            .removed
            .iter()
            .copied()
            .map(messages::UnitId)
            .collect(),
        positions: batch
            .positions
            .iter()
            .map(|(id, pos)| messages::UnitDelta {
                unit_id: messages::UnitId(*id),
                pos: messages::Pos { x: pos.x, y: pos.y },
            })
            .collect(),
        nodes: batch.nodes.iter().map(node_state).collect(),
        economy: wire::EconomyChanges {
            balances: batch
                .economy
                .balances
                .iter()
                .filter(|record| owns_balance(record, slot))
                .map(balance_state)
                .collect(),
            inventories: batch
                .economy
                .inventories
                .iter()
                .filter(|record| record.owner_slot == slot.0)
                .map(|record| inventory_state(record, wire::InventoryPort::Main))
                .chain(
                    batch
                        .output_inventories
                        .iter()
                        .filter(|record| owner_of(view, record.unit) == Some(slot.0))
                        .map(output_inventory_state),
                )
                .collect(),
            orders: batch
                .economy
                .orders
                .iter()
                .filter(|record| record.owner_slot == slot.0)
                .map(order_state)
                .collect(),
            queues: queue_replacements(batch, view, slot),
        },
        belts: batch
            .belts
            .iter()
            .flat_map(|record| belt_records(record, view, None))
            .collect(),
        inserters: batch
            .inserters
            .iter()
            .filter(|record| owner_of(view, record.unit) == Some(slot.0))
            .map(inserter_state)
            .collect(),
        extractors: batch
            .extractors
            .iter()
            .filter(|record| owner_of(view, record.unit) == Some(slot.0))
            .map(extractor_state)
            .collect(),
        weapons: weapon_records(batch, view, slot),
        healths: batch.healths.iter().map(health_state).collect(),
        research: research_records(&view.m3.research, Some(slot))
            .into_iter()
            .filter(|record| {
                batch
                    .research
                    .iter()
                    .any(|changed| changed.slot == record.slot.0)
            })
            .collect(),
        // Only the units whose record changed (design 6.8); the Snapshot keeps the full table.
        unit_orders: batch
            .unit_orders
            .iter()
            .filter(|record| record.owner_slot == slot.0)
            .map(unit_order_state)
            .collect(),
        records: wire::DeltaRecords {
            terrain: None,
            statuses: view
                .statuses
                .as_deref()
                .filter(|statuses| statuses.changed)
                .map(|_| status_rows(view, None)),
            owner_changes: batch
                .owner_changes
                .iter()
                .map(|(unit, owner)| wire::OwnerChange {
                    unit: wire::UnitId(*unit),
                    owner: wire::SlotId(*owner),
                })
                .collect(),
            utilities: export_utilities::delta(view, slot, batch.tick),
            surveys: export_surveys::delta(view, slot, batch.tick),
            notices: export_notices::delta(view, slot, batch.tick),
            repairs,
            repairs_cleared,
            sites_completed: export_sites::sites_completed(batch),
            sites: export_sites::site_progress(batch, slot),
            jobs: export_jobs::queue_job_records(
                &job_record_queues(batch, view, slot),
                batch.tick,
                view,
            )
            .into_iter()
            .chain(export_jobs::job_progress(batch, slot))
            .collect(),
            construction_queues: export_sites::construction_queues(batch, slot),
            supply: export_supply::supply(batch, slot),
            orders_cleared: batch
                .orders_cleared
                .iter()
                .filter(|(_, owner)| *owner == slot.0)
                .map(|(unit, _)| messages::UnitId(*unit))
                .collect(),
            effects: export_effects::effects(batch, slot),
            match_state: export_match::match_state(batch, view),
        },
    }
}

fn owns_balance(record: &BalanceView, slot: SlotId) -> bool {
    record.slot == slot.0
}

fn unit_snapshot(unit: &UnitState) -> messages::UnitSnapshot {
    unit_snapshot_with_content(unit, unit.content_id.clone())
}
fn unit_snapshot_with_content(unit: &UnitState, content_id: String) -> messages::UnitSnapshot {
    messages::UnitSnapshot {
        unit_id: messages::UnitId(unit.unit_id),
        content_id,
        owner_slot: messages::SlotId(unit.owner_slot),
        facing: unit.facing,
        pos: messages::Pos {
            x: unit.pos.x,
            y: unit.pos.y,
        },
        // A site is a unit with a site flag; `L-CON1` writes it. No unit is a site in lane 0.
        site: false,
    }
}

fn node_state(node: &NodeView) -> wire::NodeState {
    wire::NodeState {
        id: wire::NodeId(node.id.0),
        content_id: node.content_id.to_string(),
        pos: messages::Pos {
            x: node.pos.x,
            y: node.pos.y,
        },
        remaining: node.remaining,
    }
}

fn balance_state(balance: &BalanceView) -> wire::BalanceState {
    wire::BalanceState {
        resource: balance.resource.to_string(),
        on_hand: balance.on_hand,
        reserved: balance.reserved,
    }
}

fn item_state(item: &ItemView) -> wire::BalanceState {
    wire::BalanceState {
        resource: item.resource.to_string(),
        on_hand: item.on_hand,
        reserved: item.reserved,
    }
}

fn inventory_state(inventory: &InventoryView, port: wire::InventoryPort) -> wire::InventoryState {
    wire::InventoryState {
        unit: messages::UnitId(inventory.unit),
        port,
        items: inventory.items.iter().map(item_state).collect(),
    }
}

fn order_state(order: &OrderView) -> wire::OrderState {
    wire::OrderState {
        unit: messages::UnitId(order.unit),
        node: order.node.map(|id| wire::NodeId(id.0)),
        receiver: order.receiver.map(messages::UnitId),
        stage: match order.stage {
            GatherStage::MovingToNode => wire::GatherStage::ToNode,
            GatherStage::Gathering => wire::GatherStage::Gathering,
            GatherStage::MovingToReceiver => wire::GatherStage::ToDropOff,
            GatherStage::Unloading => wire::GatherStage::Unloading,
            GatherStage::Idle => wire::GatherStage::Idle,
            GatherStage::Waiting { reason } => wire::GatherStage::Waiting {
                reason: match reason {
                    WaitReason::NoReceiver => wire::GatherWaitReason::NoDropOff,
                    WaitReason::NoDeposit => wire::GatherWaitReason::NoDeposit,
                    WaitReason::DestinationFull => wire::GatherWaitReason::DestinationFull,
                    WaitReason::DestinationOverflow => wire::GatherWaitReason::DestinationOverflow,
                    WaitReason::Blocked => wire::GatherWaitReason::Blocked,
                },
            },
        },
    }
}

/// The queues of one owner, as owned rows (a queue of a removed producer is not in the view).
fn owned_queues(queues: &[QueueView], slot: SlotId) -> Vec<QueueView> {
    queues
        .iter()
        .filter(|queue| queue.owner_slot == slot.0)
        .cloned()
        .collect()
}

/// The queues whose job records go into the delta: the queues that the sim changed, and the queues
/// of each producer whose enabled state changed in this tick (a disabled producer keeps its jobs
/// `Running`, but the rate is 0 until it is enabled again, so the record must be written at both
/// changes). The job rows come from the view for the second group.
fn job_record_queues(batch: &CommittedTick, view: &WorldView, slot: SlotId) -> Vec<QueueView> {
    let mut queues = owned_queues(&batch.economy.queues, slot);
    for change in &batch.enabled {
        if owner_of(view, change.unit) != Some(slot.0)
            || queues.iter().any(|queue| queue.producer == change.unit)
        {
            continue;
        }
        if let Some(queue) = view
            .economy
            .queues
            .iter()
            .find(|queue| queue.producer == change.unit)
        {
            queues.push(queue.clone());
        }
    }
    queues
}

fn queue_state(queue: &QueueView, enabled: bool) -> wire::QueueState {
    wire::QueueState {
        producer: messages::UnitId(queue.producer),
        enabled,
        jobs: queue.jobs.iter().map(job_state).collect(),
    }
}

fn job_state(job: &JobView) -> wire::JobState {
    wire::JobState {
        id: wire::JobId(job.id),
        recipe: job.recipe.to_string(),
        stage: match job.stage {
            JobStage::Queued => wire::JobStage::Queued,
            JobStage::Running => wire::JobStage::Running,
            JobStage::OutputBlocked => wire::JobStage::OutputBlocked,
        },
        duration_ticks: job.duration_ticks,
        charged: job.charged.iter().map(cost).collect(),
        reserved: job.reserved.iter().map(cost).collect(),
    }
}

/// The row of `unit`. `view.units` is sorted by unit id (`turts_sim::world::snapshot`), so this
/// is a binary search, not a scan for each record and slot.
fn unit_row(view: &WorldView, unit: u32) -> Option<&UnitState> {
    view.units
        .binary_search_by_key(&unit, |row| row.unit_id)
        .ok()
        .map(|index| &view.units[index])
}

fn owner_of(view: &WorldView, unit: u32) -> Option<u8> {
    unit_row(view, unit).map(|row| row.owner_slot)
}

/// True when the unit exists in the view. This is the per-viewer visible set of design 6.8: in
/// MP1 it holds every unit. A record never names a unit for which this is false.
pub(crate) fn unit_exists(view: &WorldView, unit: u32) -> bool {
    unit_row(view, unit).is_some()
}

fn is_enabled(view: &WorldView, unit: u32) -> bool {
    view.m3.disabled.binary_search(&unit).is_err()
}

fn queue_replacements(
    batch: &CommittedTick,
    view: &WorldView,
    slot: SlotId,
) -> Vec<wire::QueueState> {
    let mut producers: std::collections::BTreeSet<u32> = batch
        .economy
        .queues
        .iter()
        .filter(|row| row.owner_slot == slot.0)
        .map(|row| row.producer)
        .collect();
    producers.extend(
        batch
            .enabled
            .iter()
            .filter(|row| owner_of(view, row.unit) == Some(slot.0))
            .map(|row| row.unit),
    );
    producers
        .into_iter()
        .filter_map(|producer| {
            let changed = batch
                .economy
                .queues
                .iter()
                .find(|row| row.producer == producer && row.owner_slot == slot.0);
            changed
                .or_else(|| {
                    view.economy
                        .queues
                        .iter()
                        .find(|row| row.producer == producer && row.owner_slot == slot.0)
                })
                .map(|row| queue_state(row, is_enabled(view, producer)))
        })
        .collect()
}

fn output_inventory_state(
    row: &turts_sim::economy::views_m3::RawOutputInventoryAudit,
) -> wire::InventoryState {
    wire::InventoryState {
        unit: messages::UnitId(row.unit),
        port: wire::InventoryPort::Output,
        items: row
            .items
            .iter()
            .map(|(resource, account)| wire::BalanceState {
                resource: resource.to_string(),
                on_hand: account.on_hand,
                reserved: account.reserved,
            })
            .collect(),
    }
}

/// True when the receiver gets the unit record of `unit`: the visible set of design 6.8. With no
/// permitted geometry (all units are public, or the view is projected already) that is each unit of
/// the view. The records that follow a unit (its health, the contents of its belt piece) use this
/// one rule.
fn unit_shown(permitted: Option<&export_permitted::Geometry>, unit: u32) -> bool {
    permitted.is_none_or(|p| p.unit(unit))
}

/// The contents of the belt pieces that the receiver gets the unit record of, whoever owns them
/// (belt decision 7 of 2026-12-02: a player sees the items on a belt piece where the player sees
/// the piece).
fn belt_records<'a>(
    row: &'a RawBeltAudit,
    view: &'a WorldView,
    permitted: Option<&'a export_permitted::Geometry>,
) -> impl Iterator<Item = wire::BeltPieceRecord> + 'a {
    row.pieces
        .iter()
        .filter(move |piece| unit_exists(view, piece.unit) && unit_shown(permitted, piece.unit))
        .map(|piece| wire::BeltPieceRecord {
            piece: messages::UnitId(piece.unit),
            slots: piece
                .slots
                .iter()
                .map(|slot| slot.item.as_ref().map(ToString::to_string))
                .collect(),
        })
}

fn inserter_state(row: &RawInserterAudit) -> wire::InserterRecord {
    use turts_sim::economy::views_m3::{RawInserterStageAudit as S, RawInserterWaitAudit as W};
    let wait = |reason| match reason {
        W::NoSource => wire::InserterWaitReason::NoSource,
        W::NoDestination => wire::InserterWaitReason::NoDestination,
        W::SourceEmpty => wire::InserterWaitReason::SourceEmpty,
        W::DestinationFull => wire::InserterWaitReason::DestinationFull,
    };
    wire::InserterRecord {
        unit: messages::UnitId(row.unit),
        enabled: row.enabled,
        stage: match row.stage {
            S::AtSource(reason) => wire::InserterStage::AtSource(reason.map(wait)),
            S::ToDestination => wire::InserterStage::ToDestination,
            S::AtDestination(reason) => wire::InserterStage::AtDestination(wait(reason)),
            S::Returning => wire::InserterStage::Returning,
        },
        elapsed: row.elapsed,
        source: row.source.map(messages::UnitId),
        destination: row.destination.map(messages::UnitId),
    }
}

fn extractor_state(row: &RawExtractorAudit) -> wire::ExtractorRecord {
    use turts_sim::economy::views_m3::RawExtractorStatusAudit as S;
    wire::ExtractorRecord {
        unit: messages::UnitId(row.unit),
        enabled: row.enabled,
        node: row.node.map(wire::NodeId),
        status: match row.status {
            S::Extracting => wire::ExtractorStatus::Extracting,
            S::Full => wire::ExtractorStatus::Full,
            S::Depleted => wire::ExtractorStatus::Depleted,
        },
    }
}

/// The weapon records of one delta (design 6.8, "Records with a start tick and a rate").
///
/// `batch.weapons` holds a row only when something other than the cooldown countdown changed
/// (`views_m3::changed_weapons`), so an idle or cooling weapon costs no bytes. Removal rule: a
/// record never names a unit that the same delta removes. A weapon whose `last_target` leaves in
/// this tick may have no change row (an ordered attack keeps `last_target` inside the sim), so
/// the owner's weapons that name a removed unit are resent, and `weapon_state` writes `None`
/// for a target that does not exist.
fn weapon_records(
    batch: &CommittedTick,
    view: &WorldView,
    slot: SlotId,
) -> Vec<wire::WeaponRecord> {
    let mut rows: std::collections::BTreeMap<u32, &RawWeaponAudit> = batch
        .weapons
        .iter()
        .filter(|row| owner_of(view, row.unit) == Some(slot.0))
        .map(|row| (row.unit, row))
        .collect();
    if !batch.removed.is_empty() {
        for row in &view.m3.raw_weapons {
            if row
                .last_target
                .is_some_and(|target| batch.removed.binary_search(&target).is_ok())
                && owner_of(view, row.unit) == Some(slot.0)
            {
                rows.entry(row.unit).or_insert(row);
            }
        }
    }
    rows.into_values()
        .map(|row| weapon_state(row, batch.tick, view))
        .collect()
}

/// One weapon record at `tick`. `ready_tick` is the tick at which the weapon can fire again; it
/// changes only when the weapon fires, so it is not sent in each tick. A `last_target` that is
/// not in the view is sent as `None`.
fn weapon_state(row: &RawWeaponAudit, tick: u32, view: &WorldView) -> wire::WeaponRecord {
    use turts_sim::economy::views_m3::RawWeaponStatusAudit as S;
    wire::WeaponRecord {
        unit: messages::UnitId(row.unit),
        enabled: row.enabled,
        // A weapon that is ready has no ready tick: it is written as 0, a fixed value. `tick +
        // 0` would be the tick of the write, so a client that joined at tick N (a Snapshot)
        // and a client that followed the deltas would hold different records.
        ready_tick: if row.cooldown == 0 {
            0
        } else {
            tick.saturating_add(row.cooldown)
        },
        damage: row.effective_damage.map_err(command_reject_reason),
        status: match row.status {
            S::Ready => wire::WeaponStatus::Ready,
            S::Cooling => wire::WeaponStatus::Cooling,
            S::NoTarget => wire::WeaponStatus::NoTarget,
            S::OutOfAmmo => wire::WeaponStatus::OutOfAmmo,
        },
        last_target: row
            .last_target
            .filter(|target| unit_exists(view, *target))
            .map(messages::UnitId),
    }
}

fn command_reject_reason(reason: turts_sim::RejectReason) -> wire::CommandRejectReason {
    use turts_sim::RejectReason as R;
    match reason {
        R::MatchOver => wire::CommandRejectReason::MatchOver,
        R::UtilityNotObserved => wire::CommandRejectReason::UtilityNotObserved,
        R::UtilityLimitReached => wire::CommandRejectReason::UtilityLimitReached,
        R::SlotDefeated => wire::CommandRejectReason::SlotDefeated,
        R::SiteOutsideMap => wire::CommandRejectReason::SiteOutsideMap,
        R::SiteOutOfArea => wire::CommandRejectReason::SiteOutOfArea,
        R::SiteBlocked => wire::CommandRejectReason::SiteBlocked,
        R::SiteNearBuilding => wire::CommandRejectReason::SiteNearBuilding,
        R::SiteNearResource => wire::CommandRejectReason::SiteNearResource,
        R::ConstructionQueueFull => wire::CommandRejectReason::ConstructionQueueFull,
        R::EmptyCommand => wire::CommandRejectReason::EmptyCommand,
        R::TooManyUnits => wire::CommandRejectReason::TooManyUnits,
        R::DuplicateUnit => wire::CommandRejectReason::DuplicateUnit,
        R::UnknownUnit => wire::CommandRejectReason::UnknownUnit,
        R::NotOwner => wire::CommandRejectReason::NotOwner,
        R::NotMobile => wire::CommandRejectReason::NotMobile,
        R::TargetNotFinite => wire::CommandRejectReason::TargetNotFinite,
        R::TargetOutsideMap => wire::CommandRejectReason::TargetOutsideMap,
        R::MissingCapability => wire::CommandRejectReason::MissingCapability,
        R::UnknownNode => wire::CommandRejectReason::UnknownNode,
        R::IncompatibleItem => wire::CommandRejectReason::IncompatibleItem,
        R::NodeDepleted => wire::CommandRejectReason::NodeDepleted,
        R::UnknownRecipe => wire::CommandRejectReason::UnknownRecipe,
        R::RecipeNotEnabled => wire::CommandRejectReason::RecipeNotEnabled,
        R::QueueFull => wire::CommandRejectReason::QueueFull,
        R::RateLimited => wire::CommandRejectReason::RateLimited,
        R::InsufficientBalance | R::UnknownBalance => {
            wire::CommandRejectReason::InsufficientBalance
        }
        R::InsufficientItems | R::UnknownInventory | R::InvalidAmount => {
            wire::CommandRejectReason::InsufficientItems
        }
        R::UnknownJob => wire::CommandRejectReason::UnknownJob,
        R::RefundDestinationFull => wire::CommandRejectReason::RefundDestinationFull,
        R::RefundDestinationOverflow => wire::CommandRejectReason::RefundDestinationOverflow,
        R::ArithmeticOverflow => wire::CommandRejectReason::ArithmeticOverflow,
        R::IdExhausted => wire::CommandRejectReason::IdExhausted,
        R::BadSequence => wire::CommandRejectReason::BadSequence,
        R::NotRemovable => wire::CommandRejectReason::NotRemovable,
        R::NotToggleable => wire::CommandRejectReason::NotToggleable,
        R::PrerequisitesMissing => wire::CommandRejectReason::PrerequisitesMissing,
        R::AlreadyResearched => wire::CommandRejectReason::AlreadyResearched,
        R::ResearchInProgress => wire::CommandRejectReason::ResearchInProgress,
        R::IntegrityViolation => wire::CommandRejectReason::Internal,
        R::NotApplicable => wire::CommandRejectReason::NotApplicable,
        R::TargetInvalid => wire::CommandRejectReason::TargetInvalid,
        R::TargetGone => wire::CommandRejectReason::TargetGone,
        R::OutOfRange => wire::CommandRejectReason::OutOfRange,
        R::NotQueueable => wire::CommandRejectReason::NotQueueable,
        R::Blocked => wire::CommandRejectReason::Blocked,
    }
}

fn unit_order_state(record: &turts_sim::economy::views::UnitOrderView) -> wire::UnitOrderRecord {
    use turts_sim::economy::views::{
        UnitOrderActivityView as Activity, UnitOrderSummaryView as Summary,
        UnitOrderTargetView as Target,
    };
    let summary = |summary: &Summary| wire::OrderSummary {
        order: summary.order.clone(),
        target: match &summary.target {
            Target::TerrainWork {
                tool,
                cells,
                target_elevation,
            } => wire::OrderTarget::TerrainWork(turts_mod_api::TerrainDesignation {
                tool: tool.to_string(),
                cells: *cells,
                target_elevation: *target_elevation,
            }),
            Target::None => wire::OrderTarget::None,
            Target::Point(point) => wire::OrderTarget::Point(messages::Pos {
                x: point.x,
                y: point.y,
            }),
            Target::Unit(unit) => wire::OrderTarget::Unit(messages::UnitId(*unit)),
            Target::Node(node) => wire::OrderTarget::Node(messages::NodeId(node.0)),
            Target::Job(job) => wire::OrderTarget::Job(messages::JobId(job.0)),
            Target::Content(content) => wire::OrderTarget::Content(content.to_string()),
            Target::ContentAtPoint { content, point } => wire::OrderTarget::ContentAtPoint {
                content: content.to_string(),
                point: wire::Pos {
                    x: point.x,
                    y: point.y,
                },
                facing: None,
            },
        },
    };
    wire::UnitOrderRecord {
        unit: messages::UnitId(record.unit_id),
        activity: match record.activity {
            Activity::Idle => wire::Activity::Idle,
            Activity::Pending => wire::Activity::Pending,
            Activity::Moving => wire::Activity::Moving,
            Activity::Attacking => wire::Activity::Attacking,
            Activity::Holding => wire::Activity::Holding,
            Activity::Gathering => wire::Activity::Gathering,
            Activity::Blocked => wire::Activity::Blocked,
        },
        current: record.current.as_ref().map(summary),
        queued: record.queued.iter().map(summary).collect(),
        last_failure: record
            .last_failure
            .as_ref()
            .map(|failure| wire::OrderFailure {
                order: failure.order.clone(),
                reason: command_reject_reason(failure.reason),
                tick: failure.tick,
            }),
        rally: record
            .rally
            .as_ref()
            .map(|p| wire::RallyTarget::Point(wire::Pos { x: p.x, y: p.y })),
    }
}

fn health_state(row: &RawHealthAudit) -> wire::HealthRecord {
    wire::HealthRecord {
        unit: messages::UnitId(row.unit),
        current: row.current,
        max: row.max,
    }
}

fn research_records(
    rows: &[RawResearchAudit],
    only_slot: Option<SlotId>,
) -> Vec<wire::ResearchRecord> {
    let mut by_slot = std::collections::BTreeMap::<u8, Vec<&RawResearchAudit>>::new();
    for row in rows
        .iter()
        .filter(|row| only_slot.is_none_or(|slot| row.slot == slot.0))
    {
        by_slot.entry(row.slot).or_default().push(row);
    }
    by_slot
        .into_iter()
        .map(|(slot, rows)| {
            let mut armour = rows
                .iter()
                .filter_map(|row| {
                    row.armour_ordinal
                        .map(|ordinal| (ordinal, row.technology.to_string()))
                })
                .collect::<Vec<_>>();
            armour.sort_by_key(|(ordinal, _)| *ordinal);
            wire::ResearchRecord {
                slot: messages::SlotId(slot),
                completed: rows.iter().map(|row| row.technology.to_string()).collect(),
                armour_order: armour.into_iter().map(|(_, id)| id).collect(),
            }
        })
        .collect()
}

pub(crate) fn cost(line: &CostView) -> Cost {
    Cost {
        source: line.source,
        resource: line.resource.to_string(),
        amount: line.amount,
    }
}
