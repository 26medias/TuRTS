//! Committed domain events and immutable tick exports.

use bevy_ecs::prelude::Resource;
use serde::{Deserialize, Serialize};
use turts_mod_api::ContentId;

use crate::{
    economy::{
        views::{EconomyChangesView, UnitOrderView, WorldView},
        views_m3::{
            RawBeltAudit, RawEnabledAudit, RawExtractorAudit, RawHealthAudit, RawInserterAudit,
            RawOutputInventoryAudit, RawResearchAudit, RawWeaponAudit,
        },
    },
    world::UnitState,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EconomyEvent {
    pub tick: u32,
    pub ordinal: u64,
    pub owner_slot: u8,
    pub kind: EconomyEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EconomyEventKind {
    TerrainStepCommitted {
        unit: u32,
        cell: turts_mod_api::TerrainCell,
        before: i32,
        after: i32,
        material: ContentId,
        placed: bool,
        inputs: Vec<CostLine>,
        outputs: Vec<CostLine>,
    },
    /// Mandatory refunds account for every desired, credited, and discarded amount.
    DestructionRefunded {
        unit: u32,
        desired: Vec<CostLine>,
        credited: Vec<CostLine>,
        discarded: Vec<CostLine>,
    },
    /// Coalesced paid-work buffer flush; raw job/site state records intermediate debits.
    ProgressCharged {
        unit: u32,
        job: u64,
        charged: Vec<CostLine>,
    },
    Extracted {
        node: u32,
        cargo: u32,
        item: ContentId,
        amount: u64,
    },
    Stored {
        from: u32,
        to: u32,
        item: ContentId,
        amount: u64,
    },
    Converted {
        from: u32,
        to: u32,
        item: ContentId,
        amount: u64,
        balance: ContentId,
        credited: u64,
    },
    IncomeCredited {
        unit: u32,
        balance: ContentId,
        credited: u64,
    },
    /// API 0.2.25 (G13): one payment of the upkeep of a group (`units` units of type `unit`).
    UpkeepPaid {
        unit: ContentId,
        resource: ContentId,
        units: u32,
        amount: u64,
    },
    ProductionQueued {
        producer: u32,
        job: u64,
        recipe: ContentId,
    },
    ProductionStarted {
        producer: u32,
        job: u64,
        charged: Vec<CostLine>,
    },
    ProductionCompleted {
        producer: u32,
        job: u64,
        output_unit_id: u32,
    },
    ProductionCancelled {
        producer: u32,
        job: u64,
        released: Vec<CostLine>,
        refunded: Vec<CostLine>,
    },
    Destroyed {
        unit: u32,
        cause: RemoveCause,
        items: Vec<DestroyedLine>,
    },
    ItemsProduced {
        machine: u32,
        job: u64,
        outputs: Vec<CostLine>,
    },
    ResearchCompleted {
        station: u32,
        job: u64,
        slot: u8,
        technology: ContentId,
    },
    Fired {
        weapon: u32,
        target: u32,
        item: Option<ContentId>,
        ammo: u64,
        damage: u64,
        applied: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reduced: bool,
        /// The armour that the hit met after research and fields, as `(points, flat)`. `None`
        /// when the package has no damage table. The audit recomputes `applied` from it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        armour: Option<(u64, u64)>,
    },
    EnabledChanged {
        unit: u32,
        enabled: bool,
    },
    /// API 0.2.26 (status effects): a hit put `effect` on `target`; the effect lasts to the tick
    /// `until_tick` (the last tick). The owner slot of the event is the owner of the weapon.
    StatusApplied {
        target: u32,
        effect: turts_mod_api::StatusEffect,
        until_tick: u32,
    },
    /// API 0.2.26 (fields): a field gave `amount` health to `unit`.
    FieldRepaired {
        unit: u32,
        amount: u64,
    },
    /// API 0.2.26 (take control): a weapon with `convert` finished its channel and `unit` changed
    /// its owner from `from` to `to`. `by` is the unit of the weapon. The owner slot of the event
    /// is `from`.
    UnitConverted {
        unit: u32,
        from: u8,
        to: u8,
        by: u32,
    },
    /// A game operation (`gameops`) credited a slot balance. The audit replays it
    /// (`turts_audit/src/script.rs`). The owner slot of the event is the slot.
    ScriptCredited {
        resource: ContentId,
        amount: u64,
    },
    /// A game operation debited a slot balance. `amount` is what it took: never more than the
    /// balance that no reservation holds.
    ScriptDebited {
        resource: ContentId,
        amount: u64,
    },
    ScriptSpawned {
        unit: u32,
        unit_type: ContentId,
    },
    /// A game operation removed the unit. The same transaction holds a `Destroyed` event.
    ScriptRemoved {
        unit: u32,
    },
    /// A game operation took `applied` health. A unit with no health left is also destroyed.
    ScriptDamaged {
        unit: u32,
        applied: u64,
        remaining: u64,
    },
    ScriptHealed {
        unit: u32,
        applied: u64,
        health: u64,
    },
    ScriptOwnerChanged {
        unit: u32,
        from: u8,
        to: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoveCause {
    /// The site running refund already committed in this removal transaction.
    CancelledConstruction,
    Removed,
    Killed {
        by: u32,
    },
    /// Damage of a game operation took the last health. There is no killer unit.
    KilledNoKiller,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DestroyedLocation {
    Inventory(u32),
    Output(u32),
    BeltPiece(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestroyedLine {
    pub location: DestroyedLocation,
    pub item: ContentId,
    pub amount: u64,
}

/// Unit ids removed by the current tick; publication drains this into `CommittedTick`.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RemovedThisTick(pub(crate) Vec<u32>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostLine {
    pub source: EventSource,
    pub resource: ContentId,
    pub amount: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventSource {
    Slot(u8),
    Inventory(u32),
    Output(u32),
}

/// The job state of a site or a job record (design 1.1). The shape is frozen in lane 0; the
/// writers are empty until `L-PAY`, `L-CON1` and `L-PWR`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordStateRow {
    Running,
    Slowed,
    WaitingForFunds(ContentId),
    OutputBlocked,
    Held,
    /// G3 (API 0.2.25): the next job waits because a `BlockStart` rule of this supply resource
    /// stops it ("Not enough food").
    SupplyBlocked(ContentId),
}

/// One rate record of a site or a production job (design 6.8). `unit` is the site, or the
/// producer when `job` is `Some`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateRecordRow {
    /// The exact construction recipe for site records; absent for ordinary jobs.
    pub production: Option<ContentId>,
    pub unit: u32,
    pub owner_slot: u8,
    pub job: Option<u64>,
    pub done: u64,
    pub total: u64,
    pub per_tick: u64,
    pub at_tick: u32,
    pub state: RecordStateRow,
    pub charged: Vec<crate::economy::views::CostView>,
    pub held: bool,
    pub held_since_tick: u32,
}

/// The held `Construct` orders of one constructor (design 6.1), complete.
#[derive(Debug, Clone, PartialEq)]
pub struct ConstructionQueueRow {
    pub constructor: u32,
    pub owner_slot: u8,
    pub orders: Vec<(ContentId, bevy_math::Vec2)>,
}

/// The supply of one slot and one resource (design 6.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplyRow {
    pub slot: u8,
    pub resource: ContentId,
    pub provided: u64,
    pub consumed: u64,
}

/// One effect of the tick (design 6.8). `Credited` belongs to the slot `owner_slot`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectRow {
    Fired {
        unit: u32,
        target: u32,
        weapon: u8,
        reduced: bool,
    },
    Destroyed {
        unit: u32,
    },
    Credited {
        unit: u32,
        owner_slot: u8,
        resource: ContentId,
        amount: u64,
    },
}

#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct CommittedTick {
    /// Private host accounting facts; these are never projected to another slot.
    pub terminal_work: Vec<crate::receipts::TerminalWork>,
    pub repairs: Vec<super::repair::RepairRow>,
    pub repairs_cleared: Vec<u32>,
    pub match_outcomes: Option<crate::outcome::MatchOutcomes>,
    pub tick: u32,
    pub spawned: Vec<UnitState>,
    pub removed: Vec<u32>,
    pub positions: Vec<(u32, bevy_math::Vec2)>,
    pub nodes: Vec<crate::economy::views::NodeView>,
    pub economy: EconomyChangesView,
    pub output_inventories: Vec<RawOutputInventoryAudit>,
    pub belts: Vec<RawBeltAudit>,
    pub inserters: Vec<RawInserterAudit>,
    pub extractors: Vec<RawExtractorAudit>,
    pub weapons: Vec<RawWeaponAudit>,
    pub healths: Vec<RawHealthAudit>,
    pub research: Vec<RawResearchAudit>,
    pub enabled: Vec<RawEnabledAudit>,
    pub events: Vec<EconomyEvent>,
    /// The complete record of each unit whose order record changed in this tick, in unit id
    /// order (design 6.8, `unit_orders` as changes). The writer is `orders::writer`.
    pub unit_orders: Vec<UnitOrderView>,
    /// The units whose order record left the view, with their owner slot. A unit that this tick
    /// removes is not listed.
    pub orders_cleared: Vec<(u32, u8)>,
    /// Sites that completed in this tick. The writer is `L-CON1`; it is empty in lane 0.
    pub sites_completed: Vec<u32>,
    /// The site records that changed. Empty in lane 0 (`L-CON1`).
    pub site_progress: Vec<RateRecordRow>,
    /// The job records that changed. Empty in lane 0 (`L-PAY`).
    pub job_progress: Vec<RateRecordRow>,
    /// The constructor queues that changed. Empty in lane 0 (`L-CON1`).
    pub construction_queues: Vec<ConstructionQueueRow>,
    /// The supply rows that changed. Empty in lane 0 (`L-PWR`).
    pub supply: Vec<SupplyRow>,
    /// The effects of this tick. Empty in lane 0 (`L-FX-WIRE`).
    pub effects: Vec<EffectRow>,
    /// Protocol 14: the units that changed their owner in this tick, with the new owner slot, in
    /// the order of the changes (a conversion or the script operation `change_owner`).
    pub owner_changes: Vec<(u32, u8)>,
}

pub fn committed_tick(world: &bevy_ecs::world::World) -> &CommittedTick {
    world.resource::<CommittedTick>()
}

pub fn completed_world(world: &bevy_ecs::world::World) -> &WorldView {
    &world.resource::<CompletedWorld>().0
}

#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct CompletedWorld(pub WorldView);

#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct PendingEconomyEvents(pub Vec<EconomyEvent>);

#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextEventOrdinal(pub Option<u64>);

impl Default for NextEventOrdinal {
    fn default() -> Self {
        Self(Some(0))
    }
}

#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct SpawnedThisTick(pub Vec<UnitState>);

/// The units that changed their owner in this tick, with the new owner slot (protocol 14). The
/// publish step of the tick takes it.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnerChangesThisTick(pub Vec<(u32, u8)>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    TickExhausted,
}

impl StopReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TickExhausted => "tick_exhausted",
        }
    }
}

#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchStopped {
    pub reason: StopReason,
}

#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct StopDiagnostic(pub String);

/// Append one already committed domain operation to this tick's immutable event batch.
pub fn record_committed_event(
    world: &mut bevy_ecs::world::World,
    owner_slot: u8,
    kind: EconomyEventKind,
) -> Result<u64, crate::RejectReason> {
    let ordinal = world
        .resource::<NextEventOrdinal>()
        .0
        .ok_or(crate::RejectReason::ArithmeticOverflow)?;
    let next = ordinal.checked_add(1);
    world.resource_mut::<NextEventOrdinal>().0 = next;
    let tick = world.resource::<crate::world::Tick>().0;
    world
        .resource_mut::<PendingEconomyEvents>()
        .0
        .push(EconomyEvent {
            tick,
            ordinal,
            owner_slot,
            kind,
        });
    Ok(ordinal)
}

/// Export cosmetic facts from committed transactions. This does not perform gameplay writes.
pub(crate) fn visual_effects(events: &[EconomyEvent]) -> Vec<EffectRow> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EconomyEventKind::Fired {
                weapon,
                target,
                reduced,
                ..
            } => Some(EffectRow::Fired {
                unit: *weapon,
                target: *target,
                weapon: 0,
                reduced: *reduced,
            }),
            EconomyEventKind::Destroyed { unit, .. } => Some(EffectRow::Destroyed { unit: *unit }),
            EconomyEventKind::IncomeCredited {
                unit,
                balance,
                credited,
            } => Some(EffectRow::Credited {
                unit: *unit,
                owner_slot: event.owner_slot,
                resource: balance.clone(),
                amount: *credited,
            }),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod visual_effect_tests {
    use super::*;
    #[test]
    fn committed_shot_and_death_keep_transaction_order_and_unit_ids() {
        let events = vec![
            EconomyEvent {
                tick: 5,
                ordinal: 0,
                owner_slot: 0,
                kind: EconomyEventKind::Fired {
                    reduced: false,
                    weapon: 7,
                    target: 9,
                    item: None,
                    ammo: 0,
                    damage: 20,
                    applied: 20,
                    armour: None,
                },
            },
            EconomyEvent {
                tick: 5,
                ordinal: 1,
                owner_slot: 1,
                kind: EconomyEventKind::Destroyed {
                    unit: 9,
                    cause: RemoveCause::Killed { by: 7 },
                    items: vec![],
                },
            },
        ];
        assert_eq!(
            visual_effects(&events),
            vec![
                EffectRow::Fired {
                    reduced: false,
                    unit: 7,
                    target: 9,
                    weapon: 0
                },
                EffectRow::Destroyed { unit: 9 }
            ]
        );
    }
}
