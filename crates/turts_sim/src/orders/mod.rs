//! Per-unit orders and the fixed-tick order phase.

mod apply;
mod behaviours;
mod pending;
mod plain;
mod run;
pub(crate) mod start;
#[cfg(test)]
mod tests;
pub mod writer;

pub(crate) use apply::{
    apply_order, clear_current_motion, clear_replaced_movement, note_accepted_player_order,
    unit_has_pending_move, unit_order_capable, unit_toggleable,
};
pub use pending::{MovementDispatchState, PendingMovementOrders};
pub(crate) use pending::{
    prepare_legacy_move_to_waiters, queue_legacy_move_to_envelope, reset_legacy_move_to_unit,
};
pub use plain::PlainMoveOrderIdentities;
pub(crate) use plain::{
    forget_plain_move_identity, plain_move_has_no_prior_order_state, plain_move_reservation_exists,
};
pub(crate) use run::run_orders;
pub use start::{SpawnOrders, install_spawn_orders, qualified as qualified_order};

use crate::{JobId, NodeId, SlotId};
use bevy_ecs::prelude::Component;
use bevy_math::Vec2;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use turts_mod_api::{Behaviour, ContentId};

#[cfg(test)]
thread_local! {
    static PENDING_QUEUE_MEMBER_SCAN_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PENDING_CAPACITY_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PLAIN_CANDIDATE_INDEX_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PLAIN_PROMOTION_HEADER_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static LEGACY_WAITER_ENTITY_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn count_pending_queue_member_scan_step() {
    PENDING_QUEUE_MEMBER_SCAN_STEPS.with(|count| count.set(count.get() + 1));
}

#[cfg(test)]
fn count_pending_capacity_lookup() {
    PENDING_CAPACITY_LOOKUPS.with(|count| count.set(count.get() + 1));
}

#[cfg(test)]
fn count_plain_candidate_index_step() {
    PLAIN_CANDIDATE_INDEX_STEPS.with(|count| count.set(count.get() + 1));
}

#[cfg(test)]
fn count_plain_promotion_header_step() {
    PLAIN_PROMOTION_HEADER_STEPS.with(|count| count.set(count.get() + 1));
}

#[cfg(test)]
fn count_legacy_waiter_entity_lookup() {
    LEGACY_WAITER_ENTITY_LOOKUPS.with(|count| count.set(count.get() + 1));
}

/// A complete move envelope waiting for its atomic spread turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingMovementOrder {
    pub slot: SlotId,
    pub accepted_tick: u32,
    pub seq: u32,
    pub group: u32,
    pub pool_id: u64,
    pub point: Vec2,
    pub unit_ids: Vec<u32>,
    pub order: Option<Order>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub member_orders: BTreeMap<u32, Order>,
    pub plain: bool,
}

impl PendingMovementOrder {
    pub fn order_for_unit(&self, unit_id: u32) -> Option<&Order> {
        if self.member_orders.is_empty() {
            self.order.as_ref()
        } else {
            self.member_orders.get(&unit_id)
        }
    }
}

/// The target carried by one simulation order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum OrderTargetSim {
    Invalid,
    None,
    Point(#[serde(with = "crate::command::vec2_bits")] Vec2),
    Unit(u32),
    Node(NodeId),
    Job(JobId),
    Content(ContentId),
    ContentAtPoint {
        content: ContentId,
        point: Vec2,
        /// API 0.2.28 (G7): the side that a placed belt piece or arm faces.
        #[serde(default)]
        facing: Option<turts_mod_api::Facing>,
    },
    TerrainWork {
        tool: ContentId,
        cells: turts_mod_api::TerrainRect,
        target_elevation: i32,
    },
    /// M6: one new utility segment, applied on admission by `crate::utilities`.
    UtilityRoute(turts_mod_api::UtilityRouteTarget),
}

/// Whether an order replaces or appends to a unit's queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueueMode {
    Replace,
    Append,
}

/// One resolved order stored on a unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub order: ContentId,
    pub behaviour: Behaviour,
    pub target: OrderTargetSim,
    pub group: u32,
}

/// Orders currently assigned to one unit.
#[derive(Component, Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UnitOrders {
    /// Explicit Stop suppresses automatic repair until an accepted non-Stop player order.
    #[serde(default, skip_serializing_if = "repair_not_stopped")]
    pub repair_stopped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acquired: Option<AcquiredTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rally: Option<Vec2>,
    /// The resource node that `rally` was set on (design 6.5). `rally` holds the node position,
    /// so the owner sees the marker on the node. A unit that leaves the producer gets the smart
    /// order of this node, when it can use it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rally_node: Option<NodeId>,
    pub current: Option<Order>,
    pub queue: VecDeque<Order>,
    pub last_failure: Option<OrderFailure>,
}

fn repair_not_stopped(stopped: &bool) -> bool {
    !*stopped
}

/// Implicit combat intent. It is part of the authoritative order audit, not a player command.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AcquiredTarget {
    #[serde(with = "crate::command::vec2_bits")]
    pub home: Vec2,
    pub target: u32,
    pub returning: bool,
}

/// The last accepted order failure, retained for the owner-facing projection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderFailure {
    pub order: ContentId,
    pub reason: crate::command::RejectReason,
    pub tick: u32,
}

/// The order request after server-side content resolution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderCommand {
    pub order: ContentId,
    pub behaviour: Behaviour,
    pub target_kind: turts_mod_api::TargetKind,
    /// The server-captured definition used to resolve this envelope.
    pub policy: Option<OrderPolicyAudit>,
    pub units: Vec<u32>,
    pub target: OrderTargetSim,
    pub queue: QueueMode,
    pub group: u32,
    pub allowed_units: Vec<String>,
    pub queue_depth: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderPolicyAudit {
    pub id: ContentId,
    pub behaviour: Behaviour,
    pub target: turts_mod_api::TargetKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fire: Option<turts_mod_api::FirePolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engage: Option<turts_mod_api::EngagePolicy>,
    pub units: Vec<String>,
    pub queue_depth: u8,
    pub unit_capabilities: Vec<OrderUnitCapabilitiesAudit>,
}

/// The catalog definition of an order, as the audit records it with each order command (the
/// replay compares it with the immutable catalog). The server uses it for the orders of players
/// and bots, and the engine uses it for its own orders (`orders::start`).
pub fn order_policy_audit(
    catalog: &turts_mod_api::ContentCatalog,
    id: &ContentId,
    definition: &turts_mod_api::OrderDef,
    queue_depth: u8,
) -> OrderPolicyAudit {
    OrderPolicyAudit {
        id: id.clone(),
        behaviour: definition.behaviour,
        target: definition.target,
        fire: definition.fire,
        engage: definition.engage,
        units: definition.units.clone(),
        queue_depth,
        unit_capabilities: catalog
            .units
            .iter()
            .map(|(id, unit)| OrderUnitCapabilitiesAudit {
                terrain_worker: !unit.terrain_tools.is_empty(),
                cargo_unloader: unit.terrain_cargo.is_some(),
                unit: id.to_string(),
                movement: unit.movement.is_some(),
                weapon: unit.weapon.is_some(),
                gatherer: unit.gatherer.is_some(),
                producer: unit.producer.is_some(),
                research: unit.research.is_some(),
                removable: unit
                    .removal
                    .as_ref()
                    .is_some_and(|policy| policy.by_command),
                toggleable: unit.extractor.is_some()
                    || unit.inserter.is_some()
                    || unit.machine.is_some()
                    || unit.research.is_some()
                    || unit.producer.is_some()
                    || unit.weapon.is_some()
                    || unit.constructor.is_some()
                    || unit.repairer.is_some()
                    || !unit.terrain_tools.is_empty()
                    || unit.terrain_cargo.is_some(),
            })
            .collect(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderUnitCapabilitiesAudit {
    pub unit: String,
    pub movement: bool,
    pub weapon: bool,
    pub gatherer: bool,
    pub producer: bool,
    pub research: bool,
    pub removable: bool,
    pub toggleable: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub terrain_worker: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub cargo_unloader: bool,
}
fn is_false(value: &bool) -> bool {
    !*value
}

/// Per-unit outcome of an order envelope.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitOutcomes {
    pub accepted: Vec<u32>,
    pub refused: Vec<(u32, crate::command::RejectReason)>,
}

pub(crate) struct MovementEnvelopeRequest {
    pub(crate) slot: SlotId,
    pub(crate) seq: u32,
    pub(crate) group: u32,
    pub(crate) point: Vec2,
    pub(crate) unit_ids: Vec<u32>,
    pub(crate) order: Option<Order>,
    pub(crate) member_orders: BTreeMap<u32, Order>,
    pub(crate) plain: bool,
}

/// Complete one terrain/cargo order through the ordinary queue transition.
pub(crate) fn finish_terrain_order(world: &mut bevy_ecs::world::World, unit: u32) {
    let Some(entity) = crate::unit_index::unit_entity(world, unit) else {
        return;
    };
    let Some(slot) = world.get::<crate::Owner>(entity).map(|owner| owner.0) else {
        return;
    };
    crate::economy::transaction::capture_post_movement_order_operation(world, unit, |world| {
        writer::edit_unit_orders(world, entity, |orders| orders.current = None);
        if crate::terrain::pause::has_pending_resume(world, unit) {
            apply::clear_motion(world, slot, entity, unit);
        } else {
            apply::clear_replaced_movement(world, slot, entity, unit);
        }
        behaviours::queue::start_next_queued_order(world, slot, entity, unit);
    });
}
