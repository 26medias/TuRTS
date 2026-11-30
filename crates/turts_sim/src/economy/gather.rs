//! Deterministic gathering, receiver selection, and cargo delivery.

use std::collections::BTreeMap;

use bevy_ecs::{prelude::*, world::World};
use bevy_math::Vec2;
use serde::{Deserialize, Serialize};
use turts_mod_api::{ContentId, ResolvedDropOffEffect};

use super::{
    EconomyOrders, SurfaceNodes,
    events::EconomyEventKind,
    ledger::{Account, Endpoint},
    transaction::transact,
};
use crate::{
    Owner, RejectReason, SimClock, SlotId, UnitId,
    bootstrap::InstalledCatalog,
    ids::NodeId,
    registry::UnitTypes,
    unit_index::unit_entity,
    world::{MapBounds, MoveTarget, Position, UnitType},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaitReason {
    NoDeposit,
    NoReceiver,
    DestinationFull,
    DestinationOverflow,
    /// A unit footprint blocks the trip to the node or the receiver. The cycle tries the
    /// approach again after `BLOCKED_RETRY_TICKS` (M2 design 5: wait visibly; ruling O16).
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GatherStage {
    Idle,
    MovingToNode,
    Gathering,
    MovingToReceiver,
    Unloading,
    Waiting { reason: WaitReason },
}

impl GatherStage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::MovingToNode => "MovingToNode",
            Self::Gathering => "Gathering",
            Self::MovingToReceiver => "MovingToReceiver",
            Self::Unloading => "Unloading",
            Self::Waiting {
                reason: WaitReason::NoDeposit,
            } => "Waiting(NoDeposit)",
            Self::Waiting {
                reason: WaitReason::NoReceiver,
            } => "Waiting(NoReceiver)",
            Self::Waiting {
                reason: WaitReason::DestinationFull,
            } => "Waiting(DestinationFull)",
            Self::Waiting {
                reason: WaitReason::DestinationOverflow,
            } => "Waiting(DestinationOverflow)",
            Self::Waiting {
                reason: WaitReason::Blocked,
            } => "Waiting(Blocked)",
        }
    }
}

/// Ticks that a gather cycle waits in `Waiting(Blocked)` before it tries the approach again.
/// The wait counts in `GatherOrder::carry`, which holds no rate remainder outside the
/// Gathering and Unloading stages.
pub(crate) const BLOCKED_RETRY_TICKS: u16 = 10;

/// The rest of a rate that a tick could not pay out. The unit is `1 / tick_hz` of an item for a
/// whole rate, and `1 / (1000 * tick_hz)` of an item for a rate in thousandths (below 65,535,000
/// at the largest clock: the `u32` holds it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RateCarry(u32);

impl RateCarry {
    pub(crate) fn remainder(self) -> u32 {
        self.0
    }

    pub fn take_budget(&mut self, per_second: u64, tick_hz: u16) -> Result<u64, RejectReason> {
        self.take(per_second, 1, tick_hz)
    }

    /// API 0.2.20: the budget of one tick for a rate of `milli_per_second` thousandths of an item
    /// each second. The sum over any number of ticks is exact: no tick loses a fraction.
    pub fn take_budget_milli(
        &mut self,
        milli_per_second: u64,
        tick_hz: u16,
    ) -> Result<u64, RejectReason> {
        self.take(milli_per_second, 1000, tick_hz)
    }

    fn take(&mut self, numerator: u64, scale: u128, tick_hz: u16) -> Result<u64, RejectReason> {
        if tick_hz == 0 {
            return Err(RejectReason::InvalidAmount);
        }
        let numerator = u128::from(numerator)
            .checked_add(u128::from(self.0))
            .ok_or(RejectReason::ArithmeticOverflow)?;
        let denominator = scale * u128::from(tick_hz);
        let budget = numerator / denominator;
        self.0 =
            u32::try_from(numerator % denominator).map_err(|_| RejectReason::ArithmeticOverflow)?;
        u64::try_from(budget).map_err(|_| RejectReason::ArithmeticOverflow)
    }
}

pub fn assign_gather(
    world: &mut World,
    slot: SlotId,
    unit: u32,
    node: NodeId,
) -> Result<(), RejectReason> {
    let entity = unit_entity(world, unit).ok_or(RejectReason::UnknownUnit)?;
    if world.get::<Owner>(entity).map(|owner| owner.0) != Some(slot) {
        return Err(RejectReason::NotOwner);
    }
    if crate::visibility::active_basis(world).is_some_and(|basis| !basis.node_known(slot.0, node.0))
    {
        return Err(RejectReason::TargetInvalid);
    }
    let unit_type = world
        .get::<UnitType>(entity)
        .ok_or(RejectReason::UnknownUnit)?
        .0;
    let types = world
        .get_resource::<UnitTypes>()
        .ok_or(RejectReason::MissingCapability)?;
    let type_entry = types
        .get(unit_type)
        .ok_or(RejectReason::MissingCapability)?;
    if type_entry.movement.is_none() {
        return Err(RejectReason::NotMobile);
    }
    let catalog = world
        .get_resource::<InstalledCatalog>()
        .ok_or(RejectReason::MissingCapability)?;
    let unit_id =
        ContentId::parse(&type_entry.content_id).map_err(|_| RejectReason::MissingCapability)?;
    let gatherer = catalog
        .0
        .units
        .get(&unit_id)
        .and_then(|definition| definition.gatherer.as_ref())
        .ok_or(RejectReason::MissingCapability)?;
    let node_record = world
        .get_resource::<SurfaceNodes>()
        .and_then(|nodes| nodes.0.iter().find(|record| record.id == node))
        .ok_or(RejectReason::UnknownNode)?;
    // A node out of sight is judged by what the slot saw, never by its live amount.
    if believed_amount(world, unit, node_record) == 0 {
        return Err(RejectReason::NodeDepleted);
    }
    let node_item = catalog
        .0
        .nodes
        .get(&node_record.content_id)
        .ok_or(RejectReason::UnknownNode)?
        .item
        .clone();
    if !gatherer.items.contains(&node_item) {
        return Err(RejectReason::IncompatibleItem);
    }
    let Some(_existing) = world
        .get_resource::<EconomyOrders>()
        .and_then(|orders| orders.0.get(&unit))
    else {
        return Err(RejectReason::MissingCapability);
    };
    let inventory = world
        .resource::<crate::EconomyLedger>()
        .inventories
        .get(&unit)
        .ok_or(RejectReason::MissingCapability)?;
    let has_other_item = inventory
        .items
        .iter()
        .any(|(item, account)| account.on_hand > account.reserved && item != &node_item);
    let used = inventory
        .items
        .values()
        .try_fold(0u128, |sum, account| {
            sum.checked_add(u128::from(account.on_hand))
        })
        .ok_or(RejectReason::ArithmeticOverflow)?;
    let must_deliver = used >= u128::from(inventory.capacity) || has_other_item;
    crate::orders::clear_replaced_movement(world, slot, entity, unit);
    let mut orders = world.resource_mut::<EconomyOrders>();
    let order = orders
        .0
        .get_mut(&unit)
        .ok_or(RejectReason::MissingCapability)?;
    order.node = Some(node);
    order.deposit = Some(node);
    order.receiver = None;
    order.stage = if must_deliver {
        GatherStage::MovingToReceiver
    } else {
        GatherStage::MovingToNode
    };
    order.carry = RateCarry::default();
    Ok(())
}

pub fn interrupt_order(world: &mut World, slot: SlotId, unit: u32) -> Result<(), RejectReason> {
    let entity = unit_entity(world, unit).ok_or(RejectReason::UnknownUnit)?;
    if world.get::<Owner>(entity).map(|owner| owner.0) != Some(slot) {
        return Err(RejectReason::NotOwner);
    }
    if !world.resource::<EconomyOrders>().0.contains_key(&unit) {
        return Err(RejectReason::MissingCapability);
    }
    world.entity_mut(entity).remove::<MoveTarget>();
    let mut orders = world.resource_mut::<EconomyOrders>();
    let order = orders
        .0
        .get_mut(&unit)
        .ok_or(RejectReason::MissingCapability)?;
    order.node = None;
    order.deposit = None;
    order.receiver = None;
    order.stage = GatherStage::Idle;
    order.carry = RateCarry::default();
    Ok(())
}

pub(crate) fn run_gather(world: &mut World) {
    if !world.contains_resource::<InstalledCatalog>() || !world.contains_resource::<EconomyOrders>()
    {
        return;
    }
    let mut units: Vec<_> = world
        .resource::<EconomyOrders>()
        .0
        .keys()
        .copied()
        .collect();
    units.sort_unstable();
    let auditing = world
        .get_resource::<super::transaction::AuditTrail>()
        .is_some_and(|t| t.enabled);
    if !auditing {
        world.resource_scope(|world, catalog: Mut<InstalledCatalog>| {
            super::approach::claim_trips(world, &catalog.0, false);
            for unit in units {
                process_gatherer(world, unit, &catalog.0);
            }
        });
        return;
    }
    // The catalog does not change in a match: one copy for all the operations of the tick (a copy for each
    // gatherer was a large part of the time of an audited tick).
    let catalog = world.resource::<InstalledCatalog>().0.clone();
    super::approach::claim_trips(world, &catalog, true);
    for unit in units {
        super::transaction::capture_operation(world, |world| {
            process_gatherer(world, unit, &catalog);
        });
    }
}

fn process_gatherer(world: &mut World, unit: u32, catalog: &turts_mod_api::ContentCatalog) {
    let Some(order) = world.resource::<EconomyOrders>().0.get(&unit).cloned() else {
        return;
    };
    if order.stage == GatherStage::Idle {
        return;
    }
    let Some(entity) = unit_entity(world, unit) else {
        return;
    };
    let Some(owner) = world.get::<Owner>(entity).map(|owner| owner.0) else {
        return;
    };
    let Some(position) = world.get::<Position>(entity).map(|position| position.0) else {
        return;
    };
    let Some(unit_type) = world.get::<UnitType>(entity).map(|kind| kind.0) else {
        return;
    };
    let Some(type_entry) = world.resource::<UnitTypes>().get(unit_type).cloned() else {
        return;
    };
    let Ok(content_id) = ContentId::parse(&type_entry.content_id) else {
        return;
    };
    let Some(gatherer) = catalog
        .units
        .get(&content_id)
        .and_then(|definition| definition.gatherer.as_ref())
    else {
        return;
    };
    let Some(node_id) = order.deposit else {
        return;
    };
    let permitted = crate::visibility::active_basis(world).is_none_or(|basis| {
        basis.node_known(owner.0, node_id.0)
            && order
                .receiver
                .is_none_or(|receiver| basis.unit_permitted(owner.0, receiver))
    });
    if !permitted {
        let _ = interrupt_order(world, owner, unit);
        return;
    }
    match order.stage {
        GatherStage::Idle => {}
        GatherStage::MovingToNode => move_or_arrive_node(
            world,
            unit,
            position,
            type_entry.radius,
            gatherer,
            node_id,
            catalog,
        ),
        GatherStage::Gathering => gather_one_tick(world, unit, owner, gatherer, node_id, catalog),
        GatherStage::Waiting {
            reason: WaitReason::Blocked,
        } => retry_blocked_trip(
            world,
            unit,
            owner,
            position,
            type_entry.radius,
            node_id,
            gatherer,
            catalog,
        ),
        GatherStage::MovingToReceiver | GatherStage::Waiting { .. }
            if cargo_amount(world, unit) > 0 =>
        {
            move_or_arrive_receiver(
                world,
                unit,
                owner,
                position,
                type_entry.radius,
                node_id,
                gatherer,
                catalog,
            )
        }
        GatherStage::Waiting {
            reason: WaitReason::NoDeposit,
        } => {}
        GatherStage::Unloading => {
            unload_one_tick(world, unit, owner, position, node_id, gatherer, catalog)
        }
        GatherStage::MovingToReceiver | GatherStage::Waiting { .. } => {
            resume_after_delivery(world, unit, position, node_id, gatherer, catalog);
        }
    }
}

/// The Orders phase found that a unit footprint blocks the trip of this cycle to its node or
/// receiver. The cycle keeps its cargo and its order, and waits visibly (M2 design 5: "the
/// order waits visibly if movement cannot reach range"; ruling O16 extension).
pub(crate) fn wait_after_blocked_trip(world: &mut World, unit: u32) {
    set_stage(
        world,
        unit,
        GatherStage::Waiting {
            reason: WaitReason::Blocked,
        },
        None,
    );
}

/// Count the blocked wait. After `BLOCKED_RETRY_TICKS`, start the trip again: to a receiver
/// when the cycle holds cargo, else to the node. The new approach point is the nearest point
/// on the reach ring that no unit footprint covers.
#[allow(clippy::too_many_arguments)]
fn retry_blocked_trip(
    world: &mut World,
    unit: u32,
    owner: SlotId,
    position: Vec2,
    unit_radius: f32,
    node_id: NodeId,
    gatherer: &turts_mod_api::ResolvedGatherer,
    catalog: &turts_mod_api::ContentCatalog,
) {
    {
        let mut orders = world.resource_mut::<EconomyOrders>();
        let Some(order) = orders.0.get_mut(&unit) else {
            return;
        };
        let waited = order.carry.0.saturating_add(1);
        if waited < u32::from(BLOCKED_RETRY_TICKS) {
            order.carry = RateCarry(waited);
            return;
        }
    }
    if let Some(item) = lowest_cargo(world, unit) {
        let Some((receiver, receiver_pos, receiver_radius)) =
            choose_receiver(world, unit, owner, position, &item, catalog)
        else {
            let reason = receiver_wait_reason(world, unit, owner, &item, catalog);
            set_stage(world, unit, GatherStage::Waiting { reason }, None);
            return;
        };
        set_stage(world, unit, GatherStage::MovingToReceiver, Some(receiver));
        let reach = unit_radius + receiver_radius + gatherer.interaction_range;
        if position.distance(receiver_pos) > reach + 1.0e-4 {
            let target = if gatherer.pass_own_gatherers {
                super::approach::approach_point(
                    world,
                    unit,
                    position,
                    receiver_pos,
                    reach,
                    unit_radius,
                    false,
                )
            } else {
                free_approach(world, unit, position, receiver_pos, reach, unit_radius)
            };
            set_target(
                world,
                unit,
                target,
                crate::movement::PlainGatherGoal::Receiver(receiver),
            );
        }
        return;
    }
    resume_after_delivery(world, unit, position, node_id, gatherer, catalog);
    let Some(order) = world.resource::<EconomyOrders>().0.get(&unit).cloned() else {
        return;
    };
    let (GatherStage::MovingToNode, Some(deposit)) = (order.stage, order.deposit) else {
        return;
    };
    let Some(node) = world
        .resource::<SurfaceNodes>()
        .0
        .iter()
        .find(|node| node.id == deposit)
        .cloned()
    else {
        return;
    };
    let Some(node_def) = catalog.nodes.get(&node.content_id) else {
        return;
    };
    let reach = unit_radius + node_def.radius + gatherer.interaction_range;
    if position.distance(node.position.0) > reach + 1.0e-4 {
        let target = if gatherer.pass_own_gatherers {
            super::approach::approach_point(
                world,
                unit,
                position,
                node.position.0,
                reach,
                unit_radius,
                false,
            )
        } else {
            free_approach(world, unit, position, node.position.0, reach, unit_radius)
        };
        set_target(
            world,
            unit,
            target,
            crate::movement::PlainGatherGoal::Node(deposit.0),
        );
    }
}

/// The approach point on the reach ring around `center`, nearest in angle to the line from
/// `center` to `from`, that no footprint of another unit covers. It tries the direct point,
/// then 16 ring points in steps of 22.5 degrees, alternating sides. When every point is
/// covered, it returns the direct point.
fn free_approach(
    world: &World,
    unit: u32,
    from: Vec2,
    center: Vec2,
    reach: f32,
    unit_radius: f32,
) -> Vec2 {
    let bounds = world.get_resource::<MapBounds>().map(|bounds| bounds.size);
    let direct = approach_position(from, center, reach, unit_radius, bounds);
    let types = world.resource::<UnitTypes>();
    let footprints: Vec<(Vec2, f32)> = world
        .iter_entities()
        .filter(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 != unit))
        .filter_map(|entity| {
            let position = entity.get::<Position>()?.0;
            let radius = types.get(entity.get::<UnitType>()?.0)?.radius;
            Some((position, radius))
        })
        .collect();
    let free = |point: Vec2| {
        footprints
            .iter()
            .all(|(position, radius)| point.distance(*position) >= radius + unit_radius)
    };
    if free(direct) {
        return direct;
    }
    let offset = direct - center;
    let base = offset.y.atan2(offset.x);
    for step in 1..=8_u8 {
        for side in [1.0_f32, -1.0] {
            let angle = base + side * f32::from(step) * std::f32::consts::FRAC_PI_8;
            let toward = center + Vec2::new(angle.cos(), angle.sin()) * reach;
            let candidate = approach_position(toward, center, reach, unit_radius, bounds);
            if free(candidate) {
                return candidate;
            }
        }
    }
    direct
}

fn resume_after_delivery(
    world: &mut World,
    unit: u32,
    position: Vec2,
    current_deposit: NodeId,
    gatherer: &turts_mod_api::ResolvedGatherer,
    catalog: &turts_mod_api::ContentCatalog,
) {
    let original = world
        .resource::<EconomyOrders>()
        .0
        .get(&unit)
        .and_then(|order| order.node);
    let original_live = original.filter(|id| {
        world
            .resource::<SurfaceNodes>()
            .0
            .iter()
            .any(|node| node.id == *id && believed_amount(world, unit, node) > 0)
    });
    let item = world
        .resource::<SurfaceNodes>()
        .0
        .iter()
        .find(|node| node.id == current_deposit)
        .and_then(|node| catalog.nodes.get(&node.content_id))
        .map(|node| &node.item);
    let next = original_live.or_else(|| {
        item.and_then(|item| closest_deposit(world, unit, position, item, gatherer, catalog))
            .map(|node| node.id)
    });
    if let Some(next) = next {
        set_deposit(world, unit, next);
        set_stage(world, unit, GatherStage::MovingToNode, None);
    } else {
        set_stage(
            world,
            unit,
            GatherStage::Waiting {
                reason: WaitReason::NoDeposit,
            },
            None,
        );
    }
}

/// What the slot of `unit` may know that a node holds: the live amount for a node in its sight,
/// the last seen amount for a node that it only remembers, nothing for a node that it never saw.
/// A cycle that decides by this number reveals no live state of a node out of sight. With no fog
/// the live amount counts.
fn believed_amount(world: &World, unit: u32, node: &super::NodeRecord) -> u64 {
    let Some(basis) = crate::visibility::active_basis(world) else {
        return node.remaining;
    };
    let Ok(owner) = owner_of(world, unit) else {
        return 0;
    };
    if basis.node_permitted(owner.0, node.id.0) {
        node.remaining
    } else {
        basis
            .remembered_node(owner.0, node.id.0)
            .map_or(0, |row| row.remaining)
    }
}

fn closest_deposit(
    world: &World,
    unit: u32,
    position: Vec2,
    item: &ContentId,
    gatherer: &turts_mod_api::ResolvedGatherer,
    catalog: &turts_mod_api::ContentCatalog,
) -> Option<super::NodeRecord> {
    world
        .resource::<SurfaceNodes>()
        .0
        .iter()
        .filter(|candidate| {
            believed_amount(world, unit, candidate) > 0
                && catalog
                    .nodes
                    .get(&candidate.content_id)
                    .is_some_and(|definition| {
                        &definition.item == item && gatherer.items.contains(item)
                    })
        })
        .min_by(|a, b| {
            position
                .distance_squared(a.position.0)
                .total_cmp(&position.distance_squared(b.position.0))
                .then(a.id.cmp(&b.id))
        })
        .cloned()
}

fn move_or_arrive_node(
    world: &mut World,
    unit: u32,
    position: Vec2,
    unit_radius: f32,
    gatherer: &turts_mod_api::ResolvedGatherer,
    node_id: NodeId,
    catalog: &turts_mod_api::ContentCatalog,
) {
    let Some(node) = world
        .resource::<SurfaceNodes>()
        .0
        .iter()
        .find(|node| node.id == node_id)
        .cloned()
    else {
        set_stage(
            world,
            unit,
            GatherStage::Waiting {
                reason: WaitReason::NoDeposit,
            },
            None,
        );
        return;
    };
    if believed_amount(world, unit, &node) == 0 {
        if cargo_amount(world, unit) > 0 {
            set_stage(world, unit, GatherStage::MovingToReceiver, None);
            return;
        }
        let Some(item) = catalog
            .nodes
            .get(&node.content_id)
            .map(|definition| &definition.item)
        else {
            return;
        };
        let replacement = closest_deposit(world, unit, position, item, gatherer, catalog);
        if let Some(next) = replacement {
            set_deposit(world, unit, next.id);
            set_stage(world, unit, GatherStage::MovingToNode, None);
        } else {
            set_stage(
                world,
                unit,
                GatherStage::Waiting {
                    reason: WaitReason::NoDeposit,
                },
                None,
            );
        }
        return;
    }
    let Some(node_def) = catalog.nodes.get(&node.content_id) else {
        return;
    };
    let reach = unit_radius + node_def.radius + gatherer.interaction_range;
    if position.distance(node.position.0) <= reach + 1.0e-4 {
        if let Some(entity) = unit_entity(world, unit) {
            world.entity_mut(entity).remove::<MoveTarget>();
        }
        set_stage(world, unit, GatherStage::Gathering, None);
        return;
    }
    let reach = unit_radius + node_def.radius + gatherer.interaction_range;
    let target = if gatherer.pass_own_gatherers {
        super::approach::approach_point(
            world,
            unit,
            position,
            node.position.0,
            reach,
            unit_radius,
            true,
        )
    } else {
        approach_position(
            position,
            node.position.0,
            reach,
            unit_radius,
            world.get_resource::<MapBounds>().map(|bounds| bounds.size),
        )
    };
    set_target(
        world,
        unit,
        target,
        crate::movement::PlainGatherGoal::Node(node_id.0),
    );
}

fn gather_one_tick(
    world: &mut World,
    unit: u32,
    owner: SlotId,
    gatherer: &turts_mod_api::ResolvedGatherer,
    node_id: NodeId,
    catalog: &turts_mod_api::ContentCatalog,
) {
    let Some(node) = world
        .resource::<SurfaceNodes>()
        .0
        .iter()
        .find(|node| node.id == node_id)
        .cloned()
    else {
        set_stage(
            world,
            unit,
            GatherStage::Waiting {
                reason: WaitReason::NoDeposit,
            },
            None,
        );
        return;
    };
    if node.remaining == 0 {
        if cargo_amount(world, unit) > 0 {
            set_stage(world, unit, GatherStage::MovingToReceiver, None);
            return;
        }
        let Some(item) = catalog
            .nodes
            .get(&node.content_id)
            .map(|definition| &definition.item)
        else {
            return;
        };
        let current_position = unit_entity(world, unit)
            .and_then(|entity| world.get::<Position>(entity).map(|position| position.0))
            .unwrap_or(Vec2::ZERO);
        let replacement = closest_deposit(world, unit, current_position, item, gatherer, catalog)
            .map(|node| node.id);
        if let Some(next) = replacement {
            set_deposit(world, unit, next);
            set_stage(world, unit, GatherStage::MovingToNode, None);
        } else {
            set_stage(
                world,
                unit,
                GatherStage::Waiting {
                    reason: WaitReason::NoDeposit,
                },
                None,
            );
        }
        return;
    }
    let Some(node_def) = catalog.nodes.get(&node.content_id) else {
        return;
    };
    if !gatherer.items.contains(&node_def.item) {
        set_stage(
            world,
            unit,
            GatherStage::Waiting {
                reason: WaitReason::NoDeposit,
            },
            None,
        );
        return;
    }
    let Some(inventory) = world
        .resource::<crate::EconomyLedger>()
        .inventories
        .get(&unit)
    else {
        set_stage(
            world,
            unit,
            GatherStage::Waiting {
                reason: WaitReason::DestinationFull,
            },
            None,
        );
        return;
    };
    let used = inventory
        .items
        .values()
        .map(|account| u128::from(account.on_hand))
        .sum::<u128>();
    let headroom =
        u64::try_from(u128::from(inventory.capacity).saturating_sub(used)).unwrap_or(u64::MAX);
    if headroom == 0 {
        set_stage(
            world,
            unit,
            GatherStage::Waiting {
                reason: WaitReason::DestinationFull,
            },
            None,
        );
        return;
    }
    if world
        .resource::<crate::economy::events::NextEventOrdinal>()
        .0
        .is_none()
    {
        return;
    }
    let budget = match take_gather_budget(world, unit, gatherer) {
        Ok(value) => value,
        Err(_) => return,
    };
    let amount = budget.min(node.remaining).min(headroom);
    if amount == 0 {
        return;
    }
    if extract(world, unit, &node_def.item, amount).is_err() {
        return;
    }
    if let Some(record) = world
        .resource_mut::<SurfaceNodes>()
        .0
        .iter_mut()
        .find(|record| record.id == node_id)
    {
        record.remaining = record.remaining.saturating_sub(amount);
    }
    let _ = crate::economy::events::record_committed_event(
        world,
        owner.0,
        EconomyEventKind::Extracted {
            node: node_id.0,
            cargo: unit,
            item: node_def.item.clone(),
            amount,
        },
    );
    let depleted = world
        .resource::<SurfaceNodes>()
        .0
        .iter()
        .find(|record| record.id == node_id)
        .is_some_and(|record| record.remaining == 0);
    let capacity = world
        .resource::<crate::EconomyLedger>()
        .inventories
        .get(&unit)
        .map_or(0, |inventory| inventory.capacity);
    if depleted || cargo_amount(world, unit) >= capacity {
        set_stage(world, unit, GatherStage::MovingToReceiver, None);
    }
}

#[allow(clippy::too_many_arguments)]
fn move_or_arrive_receiver(
    world: &mut World,
    unit: u32,
    owner: SlotId,
    position: Vec2,
    unit_radius: f32,
    node_id: NodeId,
    gatherer: &turts_mod_api::ResolvedGatherer,
    catalog: &turts_mod_api::ContentCatalog,
) {
    let Some(item) = lowest_cargo(world, unit) else {
        resume_after_delivery(world, unit, position, node_id, gatherer, catalog);
        return;
    };
    let selected = choose_receiver(world, unit, owner, position, &item, catalog);
    let Some((receiver, receiver_pos, receiver_radius)) = selected else {
        let reason = receiver_wait_reason(world, unit, owner, &item, catalog);
        set_stage(world, unit, GatherStage::Waiting { reason }, None);
        return;
    };
    let Some(entity) = unit_entity(world, unit) else {
        return;
    };
    let Some(gatherer_pos) = world.get::<Position>(entity).map(|pos| pos.0) else {
        return;
    };
    if receiver
        != world.resource::<EconomyOrders>().0[&unit]
            .receiver
            .unwrap_or(u32::MAX)
    {
        set_stage(world, unit, GatherStage::MovingToReceiver, Some(receiver));
        return;
    }
    let receiver_range = unit_radius + receiver_radius + gatherer.interaction_range;
    if gatherer_pos.distance(receiver_pos) <= receiver_range + 1.0e-4 {
        if let Some(entity) = unit_entity(world, unit) {
            world.entity_mut(entity).remove::<MoveTarget>();
        }
        set_stage(world, unit, GatherStage::Unloading, Some(receiver));
        return;
    }
    let target = if gatherer.pass_own_gatherers {
        super::approach::approach_point(
            world,
            unit,
            position,
            receiver_pos,
            receiver_range,
            unit_radius,
            true,
        )
    } else {
        approach_position(
            position,
            receiver_pos,
            receiver_range,
            unit_radius,
            world.get_resource::<MapBounds>().map(|bounds| bounds.size),
        )
    };
    set_target(
        world,
        unit,
        target,
        crate::movement::PlainGatherGoal::Receiver(receiver),
    );
    let _ = gatherer;
    let _ = node_id;
}

fn unload_one_tick(
    world: &mut World,
    unit: u32,
    owner: SlotId,
    position: Vec2,
    node_id: NodeId,
    gatherer: &turts_mod_api::ResolvedGatherer,
    catalog: &turts_mod_api::ContentCatalog,
) {
    let Some(item) = lowest_cargo(world, unit) else {
        resume_after_delivery(world, unit, position, node_id, gatherer, catalog);
        return;
    };
    let Some((receiver, receiver_pos, receiver_radius)) =
        choose_receiver(world, unit, owner, position, &item, catalog)
    else {
        let reason = receiver_wait_reason(world, unit, owner, &item, catalog);
        set_stage(world, unit, GatherStage::Waiting { reason }, None);
        return;
    };
    if receiver
        != world.resource::<EconomyOrders>().0[&unit]
            .receiver
            .unwrap_or(u32::MAX)
    {
        set_stage(world, unit, GatherStage::MovingToReceiver, Some(receiver));
        return;
    }
    let Some(entity) = unit_entity(world, unit) else {
        return;
    };
    let Some(unit_type) = world.get::<UnitType>(entity).map(|kind| kind.0) else {
        return;
    };
    let radius = world
        .resource::<UnitTypes>()
        .get(unit_type)
        .map_or(0.0, |entry| entry.radius);
    if position.distance(receiver_pos)
        > radius + receiver_radius + gatherer.interaction_range + 1.0e-4
    {
        set_stage(world, unit, GatherStage::MovingToReceiver, Some(receiver));
        return;
    }
    if world
        .resource::<crate::economy::events::NextEventOrdinal>()
        .0
        .is_none()
    {
        return;
    }
    let budget = match take_budget(world, unit, gatherer.unload_per_second) {
        Ok(value) => value,
        Err(_) => return,
    };
    if budget == 0 {
        return;
    }
    let Some((effect, available)) = receiver_rule(world, receiver, owner, &item, catalog) else {
        set_stage(
            world,
            unit,
            GatherStage::Waiting {
                reason: WaitReason::NoReceiver,
            },
            None,
        );
        return;
    };
    let amount = budget
        .min(cargo_available(world, unit, &item))
        .min(available);
    if amount == 0 {
        set_stage(
            world,
            unit,
            GatherStage::Waiting {
                reason: receiver_wait_reason(world, unit, owner, &item, catalog),
            },
            None,
        );
        return;
    }
    let credited = match effect {
        ResolvedDropOffEffect::Store => amount,
        ResolvedDropOffEffect::Convert { per_item, .. } => match amount.checked_mul(per_item) {
            Some(value) => value,
            None => {
                set_stage(
                    world,
                    unit,
                    GatherStage::Waiting {
                        reason: WaitReason::DestinationOverflow,
                    },
                    None,
                );
                return;
            }
        },
    };
    if !world
        .resource::<crate::economy::events::NextEventOrdinal>()
        .0
        .is_some()
    {
        return;
    }
    let result = match &effect {
        ResolvedDropOffEffect::Store => store(world, owner, unit, receiver, &item, amount),
        ResolvedDropOffEffect::Convert { balance, per_item } => convert(
            world, owner, unit, receiver, &item, balance, *per_item, amount,
        ),
    };
    if result.is_err() {
        set_stage(
            world,
            unit,
            GatherStage::Waiting {
                reason: WaitReason::DestinationOverflow,
            },
            None,
        );
        return;
    }
    let kind = match effect {
        ResolvedDropOffEffect::Store => EconomyEventKind::Stored {
            from: unit,
            to: receiver,
            item: item.clone(),
            amount,
        },
        ResolvedDropOffEffect::Convert { balance, .. } => EconomyEventKind::Converted {
            from: unit,
            to: receiver,
            item: item.clone(),
            amount,
            balance,
            credited,
        },
    };
    let _ = crate::economy::events::record_committed_event(world, owner.0, kind);
    let _ = node_id;
}

fn extract(
    world: &mut World,
    unit: u32,
    item: &ContentId,
    amount: u64,
) -> Result<(), RejectReason> {
    transact(world, |tx| {
        let endpoint = Endpoint::Inventory(unit);
        tx.validate_endpoint_legacy(endpoint, item)?;
        let inventory = tx.inventory_legacy(unit)?;
        let used = tx.inventory_used_legacy(unit)?;
        if used
            .checked_add(u128::from(amount))
            .ok_or(RejectReason::ArithmeticOverflow)?
            > u128::from(inventory.capacity)
        {
            return Err(RejectReason::RefundDestinationFull);
        }
        let old = tx.account(endpoint, item);
        let on_hand = old
            .on_hand
            .checked_add(amount)
            .ok_or(RejectReason::ArithmeticOverflow)?;
        tx.stage_account(endpoint, item.clone(), Account { on_hand, ..old });
        Ok(())
    })
}

fn store(
    world: &mut World,
    owner: SlotId,
    from: u32,
    to: u32,
    item: &ContentId,
    amount: u64,
) -> Result<(), RejectReason> {
    if from == to {
        return Err(RejectReason::InvalidAmount);
    }
    if owner_of(world, from)? != owner || owner_of(world, to)? != owner {
        return Err(RejectReason::NotOwner);
    }
    transact(world, |tx| stage_store(tx, owner, from, to, item, amount))
}

/// Share the ordinary physical store transaction with explicit terrain cargo unloading.
pub(crate) fn stage_store(
    tx: &mut super::transaction::Transaction<'_>,
    owner: SlotId,
    from: u32,
    to: u32,
    item: &ContentId,
    amount: u64,
) -> Result<(), RejectReason> {
    if from == to {
        return Err(RejectReason::InvalidAmount);
    }
    if owner_of(tx.world(), from)? != owner || owner_of(tx.world(), to)? != owner {
        return Err(RejectReason::NotOwner);
    }
    let src = Endpoint::Inventory(from);
    let dst = Endpoint::Inventory(to);
    tx.validate_endpoint_legacy(src, item)?;
    tx.validate_endpoint_legacy(dst, item)?;
    let source = tx.account(src, item);
    let destination = tx.account(dst, item);
    let available = source
        .on_hand
        .checked_sub(source.reserved)
        .ok_or(RejectReason::ArithmeticOverflow)?;
    if available < amount {
        return Err(RejectReason::InsufficientItems);
    }
    let used = tx.inventory_used_legacy(to)?;
    if used
        .checked_add(u128::from(amount))
        .ok_or(RejectReason::ArithmeticOverflow)?
        > u128::from(tx.inventory_legacy(to)?.capacity)
    {
        return Err(RejectReason::RefundDestinationFull);
    }
    tx.stage_account(
        src,
        item.clone(),
        Account {
            on_hand: source.on_hand - amount,
            ..source
        },
    );
    tx.stage_account(
        dst,
        item.clone(),
        Account {
            on_hand: destination
                .on_hand
                .checked_add(amount)
                .ok_or(RejectReason::ArithmeticOverflow)?,
            ..destination
        },
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn convert(
    world: &mut World,
    owner: SlotId,
    from: u32,
    _to: u32,
    item: &ContentId,
    balance: &ContentId,
    per_item: u64,
    amount: u64,
) -> Result<(), RejectReason> {
    if owner_of(world, from)? != owner {
        return Err(RejectReason::NotOwner);
    }
    transact(world, |tx| {
        let inventory_endpoint = Endpoint::Inventory(from);
        let balance_endpoint = Endpoint::Slot(owner.0);
        tx.validate_endpoint(inventory_endpoint, item)?;
        tx.validate_endpoint(balance_endpoint, balance)?;
        let source = tx.account(inventory_endpoint, item);
        let destination = tx.account(balance_endpoint, balance);
        if source
            .on_hand
            .checked_sub(source.reserved)
            .ok_or(RejectReason::ArithmeticOverflow)?
            < amount
        {
            return Err(RejectReason::InsufficientItems);
        }
        let credit = amount
            .checked_mul(per_item)
            .ok_or(RejectReason::RefundDestinationOverflow)?;
        let on_hand = destination
            .on_hand
            .checked_add(credit)
            .ok_or(RejectReason::RefundDestinationOverflow)?;
        tx.stage_account(
            inventory_endpoint,
            item.clone(),
            Account {
                on_hand: source.on_hand - amount,
                ..source
            },
        );
        tx.stage_account(
            balance_endpoint,
            balance.clone(),
            Account {
                on_hand,
                ..destination
            },
        );
        Ok(())
    })
}

fn choose_receiver(
    world: &World,
    unit: u32,
    owner: SlotId,
    position: Vec2,
    item: &ContentId,
    catalog: &turts_mod_api::ContentCatalog,
) -> Option<(u32, Vec2, f32)> {
    let types = world.get_resource::<UnitTypes>()?;
    let positions: BTreeMap<_, _> = world
        .iter_entities()
        .filter_map(|entity| {
            let id = entity.get::<UnitId>()?.0;
            let unit_type = entity.get::<UnitType>()?.0;
            let owner_id = entity.get::<Owner>()?.0;
            let pos = entity.get::<Position>()?.0;
            (owner_id == owner).then_some((id, (pos, unit_type)))
        })
        .collect();
    positions
        .iter()
        .filter_map(|(&id, &(pos, unit_type))| {
            let entry = types.get(unit_type)?;
            let content = ContentId::parse(&entry.content_id).ok()?;
            catalog.units.get(&content)?.drop_off.as_ref()?;
            let (effect, available) = receiver_rule(world, id, owner, item, catalog)?;
            if id == unit && matches!(effect, ResolvedDropOffEffect::Store) {
                return None;
            }
            if available == 0 {
                return None;
            }
            Some((id, position.distance_squared(pos), pos, entry.radius))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .map(|(id, _, pos, radius)| (id, pos, radius))
}

pub(crate) fn receiver_rule(
    world: &World,
    receiver: u32,
    owner: SlotId,
    item: &ContentId,
    catalog: &turts_mod_api::ContentCatalog,
) -> Option<(ResolvedDropOffEffect, u64)> {
    if world
        .get_resource::<super::construction::ConstructionState>()
        .is_some_and(|state| state.sites.contains_key(&receiver))
    {
        return None;
    }
    let types = world.get_resource::<UnitTypes>()?;
    let entity = unit_entity(world, receiver)?;
    let type_id = world.get::<UnitType>(entity)?.0;
    let type_entry = types.get(type_id)?;
    let content = ContentId::parse(&type_entry.content_id).ok()?;
    let rule = catalog
        .units
        .get(&content)?
        .drop_off
        .as_ref()?
        .rules
        .iter()
        .find(|rule| &rule.item == item)?;
    match &rule.effect {
        ResolvedDropOffEffect::Store => {
            let inventory = world
                .resource::<crate::EconomyLedger>()
                .inventories
                .get(&receiver)?;
            if !inventory.accepted_items.contains(item) {
                return None;
            }
            let used = inventory
                .items
                .values()
                .map(|account| u128::from(account.on_hand))
                .sum::<u128>();
            let capacity = u128::from(inventory.capacity);
            let headroom = u64::try_from(capacity.saturating_sub(used)).unwrap_or(u64::MAX);
            Some((ResolvedDropOffEffect::Store, headroom))
        }
        ResolvedDropOffEffect::Convert { balance, per_item } => {
            let ledger = world.get_resource::<crate::EconomyLedger>()?;
            let account = ledger.balances.get(&(owner.0, balance.clone()))?;
            if *per_item == 0 {
                return Some((rule.effect.clone(), u64::MAX));
            }
            let headroom = u64::MAX.saturating_sub(account.on_hand) / *per_item;
            Some((rule.effect.clone(), headroom))
        }
    }
}

fn receiver_wait_reason(
    world: &World,
    unit: u32,
    owner: SlotId,
    item: &ContentId,
    catalog: &turts_mod_api::ContentCatalog,
) -> WaitReason {
    let mut saw_overflow = false;
    let mut saw_full = false;
    let types = world.get_resource::<UnitTypes>();
    for entity in world.iter_entities() {
        if entity.get::<Owner>().is_none_or(|slot| slot.0 != owner) {
            continue;
        }
        let Some(kind) = entity
            .get::<UnitType>()
            .and_then(|kind| types.and_then(|types| types.get(kind.0)))
        else {
            continue;
        };
        let Ok(id) = ContentId::parse(&kind.content_id) else {
            continue;
        };
        let Some(rule) = catalog
            .units
            .get(&id)
            .and_then(|definition| definition.drop_off.as_ref())
            .and_then(|drop_off| drop_off.rules.iter().find(|rule| &rule.item == item))
        else {
            continue;
        };
        match &rule.effect {
            ResolvedDropOffEffect::Store => {
                let receiver = entity.get::<UnitId>().map_or(u32::MAX, |id| id.0);
                if receiver == unit {
                    continue;
                }
                if let Some(inventory) = world
                    .resource::<crate::EconomyLedger>()
                    .inventories
                    .get(&receiver)
                    && inventory.accepted_items.contains(item)
                {
                    let used = inventory
                        .items
                        .values()
                        .map(|account| u128::from(account.on_hand))
                        .sum::<u128>();
                    saw_full |= used >= u128::from(inventory.capacity);
                }
            }
            ResolvedDropOffEffect::Convert { balance, per_item } => {
                if world
                    .resource::<crate::EconomyLedger>()
                    .balances
                    .get(&(owner.0, balance.clone()))
                    .is_some_and(|account| {
                        *per_item > 0 && u64::MAX.saturating_sub(account.on_hand) / *per_item == 0
                    })
                {
                    saw_overflow = true;
                }
            }
        }
    }
    if saw_full {
        WaitReason::DestinationFull
    } else if saw_overflow {
        WaitReason::DestinationOverflow
    } else {
        WaitReason::NoReceiver
    }
}

fn approach_position(
    from: Vec2,
    center: Vec2,
    reach: f32,
    unit_radius: f32,
    bounds: Option<Vec2>,
) -> Vec2 {
    let mut direction = from - center;
    if direction.length_squared() <= f32::EPSILON {
        direction = Vec2::X;
    } else {
        direction = direction.normalize();
    }
    let mut target = center + direction * reach;
    if let Some(bounds) = bounds {
        target.x = target
            .x
            .clamp(unit_radius, (bounds.x - unit_radius).max(unit_radius));
        target.y = target
            .y
            .clamp(unit_radius, (bounds.y - unit_radius).max(unit_radius));
    }
    target
}

/// API 0.2.34: the units that pass through the own gatherers in the movement of this tick: a unit
/// of a type with `gatherer.pass_own_gatherers` whose gather cycle is not Idle. A package that sets
/// the field nowhere gets an empty set at the cost of one scan of the unit types.
pub(crate) fn passing_gatherers(world: &World) -> std::collections::BTreeSet<u32> {
    let mut passing = std::collections::BTreeSet::new();
    let (Some(catalog), Some(types), Some(orders)) = (
        world.get_resource::<InstalledCatalog>(),
        world.get_resource::<UnitTypes>(),
        world.get_resource::<EconomyOrders>(),
    ) else {
        return passing;
    };
    let flagged: std::collections::BTreeSet<u32> = types
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            ContentId::parse(&entry.content_id)
                .ok()
                .and_then(|id| catalog.0.units.get(&id))
                .and_then(|unit| unit.gatherer.as_ref())
                .is_some_and(|gatherer| gatherer.pass_own_gatherers)
        })
        .map(|(index, _)| index as u32)
        .collect();
    if flagged.is_empty() {
        return passing;
    }
    for (&unit, order) in &orders.0 {
        if order.stage != GatherStage::Idle
            && unit_entity(world, unit)
                .and_then(|entity| world.get::<UnitType>(entity))
                .is_some_and(|kind| flagged.contains(&kind.0.0))
        {
            passing.insert(unit);
        }
    }
    passing
}

/// The budget of one gather tick: the whole rate, or the rate in thousandths (API 0.2.20).
fn take_gather_budget(
    world: &mut World,
    unit: u32,
    gatherer: &turts_mod_api::ResolvedGatherer,
) -> Result<u64, RejectReason> {
    let hz = world.resource::<SimClock>().tick_hz;
    // API 0.2.31: research changes the gather rate (`GatherRate`, in thousandths of an item each
    // second). A unit that research does not touch keeps the path below, bit for bit.
    let base_milli = turts_mod_api::stats::rate_milli(
        gatherer.gather_per_second,
        gatherer.gather_per_second_milli,
    );
    let effective =
        super::stats::unit_u64(world, unit, turts_mod_api::StatKind::GatherRate, base_milli);
    let mut orders = world.resource_mut::<EconomyOrders>();
    let carry = &mut orders
        .0
        .get_mut(&unit)
        .ok_or(RejectReason::MissingCapability)?
        .carry;
    if effective != base_milli {
        return carry.take_budget_milli(effective, hz);
    }
    match gatherer.gather_per_second_milli {
        Some(milli) => carry.take_budget_milli(milli, hz),
        None => carry.take_budget(gatherer.gather_per_second, hz),
    }
}

fn take_budget(world: &mut World, unit: u32, rate: u64) -> Result<u64, RejectReason> {
    let hz = world.resource::<SimClock>().tick_hz;
    world
        .resource_mut::<EconomyOrders>()
        .0
        .get_mut(&unit)
        .ok_or(RejectReason::MissingCapability)?
        .carry
        .take_budget(rate, hz)
}

fn lowest_cargo(world: &World, unit: u32) -> Option<ContentId> {
    world
        .resource::<crate::EconomyLedger>()
        .inventories
        .get(&unit)?
        .items
        .iter()
        .filter(|(_, account)| account.on_hand > account.reserved)
        .map(|(item, _)| item.clone())
        .next()
}

/// True when the gather cycle of `unit` is active and holds cargo to deliver. Then the cycle
/// moves to a receiver and unloads before it stops (M2 design 5: never discard cargo).
pub(crate) fn delivers_cargo(world: &World, unit: u32) -> bool {
    world
        .get_resource::<EconomyOrders>()
        .and_then(|orders| orders.0.get(&unit))
        .is_some_and(|order| order.stage != GatherStage::Idle)
        && cargo_amount(world, unit) > 0
}

fn cargo_amount(world: &World, unit: u32) -> u64 {
    world
        .resource::<crate::EconomyLedger>()
        .inventories
        .get(&unit)
        .map_or(0, |inventory| {
            inventory
                .items
                .values()
                .map(|account| account.on_hand.saturating_sub(account.reserved))
                .sum()
        })
}
fn cargo_available(world: &World, unit: u32, item: &ContentId) -> u64 {
    world
        .resource::<crate::EconomyLedger>()
        .inventories
        .get(&unit)
        .and_then(|inventory| inventory.items.get(item))
        .map_or(0, |account| {
            account.on_hand.saturating_sub(account.reserved)
        })
}
fn owner_of(world: &World, unit: u32) -> Result<SlotId, RejectReason> {
    let entity = unit_entity(world, unit).ok_or(RejectReason::UnknownUnit)?;
    world
        .get::<Owner>(entity)
        .map(|owner| owner.0)
        .ok_or(RejectReason::UnknownUnit)
}
fn set_stage(world: &mut World, unit: u32, stage: GatherStage, receiver: Option<u32>) {
    let changed = {
        let mut orders = world.resource_mut::<EconomyOrders>();
        let Some(order) = orders.0.get_mut(&unit) else {
            return;
        };
        let changed = order.stage != stage;
        if changed {
            order.stage = stage;
            order.carry = RateCarry::default();
        }
        if let Some(receiver) = receiver {
            order.receiver = Some(receiver);
        } else if !matches!(
            stage,
            GatherStage::MovingToReceiver | GatherStage::Unloading
        ) {
            order.receiver = None;
        }
        changed
    };
    if (changed || matches!(stage, GatherStage::Waiting { .. } | GatherStage::Idle))
        && let Some(entity) = unit_entity(world, unit)
    {
        world.entity_mut(entity).remove::<MoveTarget>();
    }
}
fn set_deposit(world: &mut World, unit: u32, deposit: NodeId) {
    if let Some(order) = world.resource_mut::<EconomyOrders>().0.get_mut(&unit) {
        order.deposit = Some(deposit);
    }
    if let Some(entity) = unit_entity(world, unit) {
        world.entity_mut(entity).remove::<MoveTarget>();
    }
}
pub(super) fn set_target(
    world: &mut World,
    unit: u32,
    target: Vec2,
    goal: crate::movement::PlainGatherGoal,
) {
    if let Some(entity) = unit_entity(world, unit) {
        if let Some(mut progress) = world.get_mut::<crate::movement::PlainMoveProgress>(entity) {
            match progress.gather_goal {
                None => {
                    progress.gather_goal = Some(goal);
                    return;
                }
                Some(existing) if existing == goal => return,
                Some(_) => {}
            }
        }
        if let Some(mut current) = world.get_mut::<MoveTarget>(entity) {
            current.0 = target;
        } else {
            world.entity_mut(entity).insert(MoveTarget(target));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::economy::GatherOrder;

    #[test]
    fn the_owner_lookup_reads_the_unit_index_and_does_not_scan() {
        use crate::unit_index::index_entry_for_test;
        let mut app = crate::headless_app(20);
        app.world_mut().spawn((UnitId(5), Owner(SlotId(2))));
        assert_eq!(owner_of(app.world(), 5), Ok(SlotId(2)));
        // An entry that points at a bare entity: a scan still finds the real unit.
        index_entry_for_test(app.world_mut(), 5);
        assert_eq!(
            owner_of(app.world(), 5),
            Err(RejectReason::UnknownUnit),
            "the gather lookup scanned the world"
        );
    }

    #[test]
    fn carry_accumulates_fractional_budget_at_each_rate() {
        for hz in [10, 20, 30] {
            let mut carry = RateCarry::default();
            let total: u64 = (0..hz).map(|_| carry.take_budget(5, hz).unwrap()).sum();
            assert_eq!(total, 5);
            assert_eq!(carry, RateCarry::default());
        }
    }

    #[test]
    fn approach_is_stable_when_centers_coincide_and_clips_to_map_edges() {
        let coincident = approach_position(
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 10.0),
            2.0,
            0.5,
            Some(Vec2::splat(64.0)),
        );
        assert_eq!(coincident, Vec2::new(12.0, 10.0));
        let clipped = approach_position(
            Vec2::new(0.0, 5.0),
            Vec2::new(5.0, 5.0),
            10.0,
            1.0,
            Some(Vec2::splat(10.0)),
        );
        assert_eq!(clipped, Vec2::new(1.0, 5.0));
    }

    #[test]
    fn unused_whole_budget_is_not_carried_forward() {
        let mut carry = RateCarry::default();
        assert_eq!(carry.take_budget(25, 10), Ok(2));
        assert_eq!(carry.take_budget(25, 10), Ok(3));
        assert_eq!(carry.take_budget(25, 10), Ok(2));
    }

    #[test]
    fn phase_transition_resets_fractional_carry() {
        let mut carry = RateCarry::default();
        assert_eq!(carry.take_budget(1, 10), Ok(0));
        let mut world = World::new();
        let mut orders = BTreeMap::new();
        orders.insert(
            1,
            GatherOrder {
                node: Some(NodeId(1)),
                deposit: Some(NodeId(1)),
                receiver: None,
                stage: GatherStage::Gathering,
                carry,
            },
        );
        world.insert_resource(EconomyOrders(orders));
        set_stage(&mut world, 1, GatherStage::MovingToReceiver, Some(2));
        assert_eq!(
            world.resource::<EconomyOrders>().0[&1].carry,
            RateCarry::default()
        );
    }

    #[test]
    fn carry_rejects_zero_rate_clock_and_overflow() {
        let mut carry = RateCarry::default();
        assert_eq!(carry.take_budget(1, 0), Err(RejectReason::InvalidAmount));
        assert_eq!(carry.take_budget(1, 2), Ok(0));
        assert_eq!(carry.take_budget(u64::MAX, 2), Ok(1u64 << 63));
        assert_eq!(carry, RateCarry::default());
        let mut carry = RateCarry::default();
        assert_eq!(carry.take_budget(u64::MAX, 2), Ok(u64::MAX / 2));
        assert_eq!(carry.take_budget(u64::MAX, 2), Ok(1u64 << 63));
    }
}
