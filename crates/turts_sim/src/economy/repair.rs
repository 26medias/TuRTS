//! Repair state and exact paid healing, after work payment and before combat.

use super::ledger::{Endpoint, ReservationLine};
use super::{combat::Healths, construction::ConstructionState, transaction};
use crate::bootstrap::InstalledCatalog;
use crate::orders::{OrderTargetSim, UnitOrders};
use crate::registry::UnitTypes;
use crate::unit_index::unit_entity;
use crate::world::MoveTarget;
use crate::{Owner, Position, RejectReason, SimClock, Tick, UnitId, UnitType};
use bevy_ecs::{prelude::Resource, world::World};
use bevy_math::Vec2;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::num::{NonZeroU32, NonZeroU64};
use turts_mod_api::ContentId;
use turts_mod_api::{Behaviour, RepairerDef, ResolvedUnit};

/// The owner's current repair action. Detailed refusal causes remain audit-only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepairStatus {
    Approaching,
    Working,
    WaitingForFunds(ContentId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairRow {
    pub repairer: u32,
    pub target: u32,
    pub owner_slot: u8,
    pub state: RepairStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairAction {
    pub target: u32,
    pub automatic: bool,
    pub elapsed: u64,
    pub state: RepairStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairHold {
    pub reason: RejectReason,
    pub since_tick: u32,
}

/// One source row is staged with its balance and target-health writes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RepairUnitState {
    pub(crate) action: Option<RepairAction>,
    pub(crate) remainders: BTreeMap<ContentId, u64>,
    pub(crate) hold: Option<RepairHold>,
}

#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RepairRuntime {
    pub(crate) units: BTreeMap<u32, RepairUnitState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairRemainder {
    pub resource: ContentId,
    pub remainder: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairAuditRow {
    pub repairer: u32,
    pub action: Option<RepairAction>,
    pub remainders: Vec<RepairRemainder>,
    pub hold: Option<RepairHold>,
}

/// Status from order approach. The common order runner owns completion and queue advancement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RepairOrderProgress {
    Active,
    Complete,
    Failed(RejectReason),
}

fn definition(world: &World, unit: u32) -> Option<&ResolvedUnit> {
    let entity = unit_entity(world, unit)?;
    let kind = world.get::<UnitType>(entity)?;
    let id = &world.get_resource::<UnitTypes>()?.get(kind.0)?.content_id;
    world
        .get_resource::<InstalledCatalog>()?
        .0
        .units
        .get(&ContentId::parse(id).ok()?)
}

fn radius(world: &World, unit: u32) -> Option<f32> {
    let entity = unit_entity(world, unit)?;
    Some(
        world
            .get_resource::<UnitTypes>()?
            .get(world.get::<UnitType>(entity)?.0)?
            .radius,
    )
}

fn completed(world: &World, unit: u32) -> bool {
    !world
        .get_resource::<ConstructionState>()
        .is_some_and(|sites| sites.sites.contains_key(&unit))
}

fn alive(world: &World, unit: u32) -> bool {
    unit_entity(world, unit).is_some()
        && !world
            .get_resource::<Healths>()
            .and_then(|healths| healths.0.get(&unit))
            .is_some_and(|health| *health == 0)
}

fn eligible_target(
    world: &World,
    source: u32,
    target: u32,
    repairer: &RepairerDef,
) -> Result<(u64, u64), RejectReason> {
    let source_entity = unit_entity(world, source).ok_or(RejectReason::UnknownUnit)?;
    let own = world
        .get::<Owner>(source_entity)
        .ok_or(RejectReason::IntegrityViolation)?
        .0
        .0;
    if crate::visibility::active_basis(world)
        .is_some_and(|basis| !basis.unit_permitted(own, target))
    {
        return Err(RejectReason::TargetInvalid);
    }
    let target_entity = unit_entity(world, target).ok_or(RejectReason::TargetGone)?;
    if !completed(world, target) {
        return Err(RejectReason::TargetInvalid);
    }
    let own = world
        .get::<Owner>(source_entity)
        .ok_or(RejectReason::IntegrityViolation)?
        .0
        .0;
    let other = world
        .get::<Owner>(target_entity)
        .ok_or(RejectReason::IntegrityViolation)?
        .0
        .0;
    let ignore_filter = super::faults::on(world, super::faults::Fault::RepairIgnoresFilter);
    if !ignore_filter && !crate::rules_adapter::holds_own_team(repairer.targets.slots, own, other) {
        return Err(RejectReason::TargetInvalid);
    }
    let target_definition = definition(world, target).ok_or(RejectReason::TargetInvalid)?;
    if !ignore_filter
        && !repairer.classes.is_empty()
        && !target_definition
            .armour
            .as_ref()
            .is_some_and(|armour| repairer.classes.contains(&armour.class))
    {
        return Err(RejectReason::TargetInvalid);
    }
    let max = target_definition
        .health
        .as_ref()
        .ok_or(RejectReason::TargetInvalid)?
        .max;
    // API 0.2.31: the maximum health that research gives to the owner of the target.
    let max = super::stats::unit_u64(world, target, turts_mod_api::StatKind::MaxHealth, max);
    let health = world
        .get_resource::<Healths>()
        .and_then(|healths| healths.0.get(&target))
        .copied()
        .ok_or(RejectReason::TargetInvalid)?;
    if health == 0 {
        return Err(RejectReason::TargetInvalid);
    }
    Ok((health, max))
}

pub(crate) fn validate_order(world: &World, source: u32, target: u32) -> Result<(), RejectReason> {
    if !alive(world, source) || !completed(world, source) {
        return Err(RejectReason::UnknownUnit);
    }
    let repairer = definition(world, source)
        .and_then(|definition| definition.repairer.as_ref())
        .ok_or(RejectReason::MissingCapability)?;
    let (health, max) = eligible_target(world, source, target, repairer)?;
    if health >= max {
        return Err(RejectReason::TargetInvalid);
    }
    Ok(())
}

fn source_state(world: &World, source: u32) -> RepairUnitState {
    world
        .get_resource::<RepairRuntime>()
        .and_then(|runtime| runtime.units.get(&source))
        .cloned()
        .unwrap_or_default()
}

fn save_state(world: &mut World, source: u32, state: RepairUnitState) -> Result<(), RejectReason> {
    if source_state(world, source) == state {
        return Ok(());
    }
    transaction::transact(world, |tx| {
        tx.stage_repair_state(source, state);
        Ok(())
    })
}

pub(crate) fn order_changed(world: &mut World, source: u32) {
    let mut state = source_state(world, source);
    state.action = None;
    state.hold = None;
    let _ = save_state(world, source, state);
}

pub(crate) fn remove_unit(world: &mut World, unit: u32) {
    if let Some(mut runtime) = world.get_resource_mut::<RepairRuntime>() {
        runtime.units.remove(&unit);
        for state in runtime.units.values_mut() {
            if state
                .action
                .as_ref()
                .is_some_and(|action| action.target == unit)
            {
                state.action = None;
                state.hold = None;
            }
        }
    }
}

pub(crate) fn active_action(world: &World, source: u32) -> bool {
    world
        .get_resource::<RepairRuntime>()
        .and_then(|runtime| runtime.units.get(&source))
        .is_some_and(|state| state.action.is_some())
}

pub(crate) fn status_rows(world: &World) -> Vec<RepairRow> {
    world
        .get_resource::<RepairRuntime>()
        .into_iter()
        .flat_map(|runtime| runtime.units.iter())
        .filter_map(|(&source, state)| {
            let action = state.action.as_ref()?;
            let entity = unit_entity(world, source)?;
            let repairer = definition(world, source)?.repairer.as_ref()?;
            if !alive(world, source)
                || !eligible_target(world, source, action.target, repairer)
                    .is_ok_and(|(health, max)| health < max)
            {
                return None;
            }
            Some(RepairRow {
                repairer: source,
                target: action.target,
                owner_slot: world.get::<Owner>(entity)?.0.0,
                state: action.state.clone(),
            })
        })
        .collect()
}

pub(crate) fn audit_rows(world: &World) -> Vec<RepairAuditRow> {
    world
        .get_resource::<RepairRuntime>()
        .into_iter()
        .flat_map(|runtime| runtime.units.iter())
        .map(|(&source, state)| RepairAuditRow {
            repairer: source,
            action: state.action.clone(),
            remainders: state
                .remainders
                .iter()
                .map(|(resource, &remainder)| RepairRemainder {
                    resource: resource.clone(),
                    remainder,
                })
                .collect(),
            hold: state.hold.clone(),
        })
        .collect()
}

fn positions(world: &World, source: u32, target: u32) -> Option<(Vec2, Vec2, f32)> {
    let own = world.get::<Owner>(unit_entity(world, source)?)?.0.0;
    if crate::visibility::active_basis(world)
        .is_some_and(|basis| !basis.unit_permitted(own, target))
    {
        return None;
    }
    let from = world.get::<Position>(unit_entity(world, source)?)?.0;
    let to = world.get::<Position>(unit_entity(world, target)?)?.0;
    Some((from, to, radius(world, source)? + radius(world, target)?))
}

fn in_reach(world: &World, source: u32, target: u32, reach: f32) -> bool {
    positions(world, source, target).is_some_and(|(from, to, radii)| {
        super::combat::within_weapon_range(from, to, reach + radii)
    })
}

pub(crate) fn clear_motion(world: &mut World, source: u32) {
    let Some(entity) = unit_entity(world, source) else {
        return;
    };
    if world.get::<MoveTarget>(entity).is_none() {
        return;
    }
    transaction::capture_unit_order_operation(world, source, |world| {
        let mut entity = world.entity_mut(entity);
        entity.remove::<MoveTarget>();
        entity.remove::<crate::movement::MoveProgress>();
        entity.remove::<crate::movement::PlainMoveProgress>();
    });
}

fn approach(
    world: &mut World,
    source: u32,
    target: u32,
    reach: f32,
) -> Result<RepairStatus, RejectReason> {
    let (from, to, radii) = positions(world, source, target).ok_or(RejectReason::TargetGone)?;
    // The fault `RepairReachDoubled` (audit tests): a no-op in a build without `test-probes`.
    let counted = if super::faults::on(world, super::faults::Fault::RepairReachDoubled) {
        reach * 2.0
    } else {
        reach
    };
    if super::combat::within_weapon_range(from, to, counted + radii) {
        clear_motion(world, source);
        return Ok(RepairStatus::Working);
    }
    let entity = unit_entity(world, source).ok_or(RejectReason::UnknownUnit)?;
    if definition(world, source).is_none_or(|definition| definition.movement.is_none()) {
        return Err(RejectReason::OutOfRange);
    }
    let mut goal = super::combat::weapon_stand_off(to, from, reach + radii);
    if let (Some(bounds), Some(radius)) = (
        world.get_resource::<crate::world::MapBounds>(),
        radius(world, source),
    ) {
        goal = goal.clamp(
            Vec2::splat(radius),
            (bounds.size - Vec2::splat(radius)).max(Vec2::splat(radius)),
        );
    }
    if super::faults::on(world, super::faults::Fault::RepairGoalOffset) {
        goal.x += 1.0;
    }
    if world
        .get::<MoveTarget>(entity)
        .is_none_or(|old| old.0 != goal)
    {
        transaction::capture_unit_order_operation(world, source, |world| {
            let mut entity = world.entity_mut(entity);
            entity.remove::<crate::movement::MoveProgress>();
            entity.remove::<crate::movement::PlainMoveProgress>();
            entity.insert(MoveTarget(goal));
        });
    }
    Ok(RepairStatus::Approaching)
}

fn begin_action(
    world: &mut World,
    source: u32,
    target: u32,
    automatic: bool,
    status: RepairStatus,
) -> Result<(), RejectReason> {
    let mut state = source_state(world, source);
    let elapsed = state
        .action
        .as_ref()
        .filter(|action| action.target == target && action.automatic == automatic)
        .map_or(0, |action| action.elapsed);
    let status = state
        .action
        .as_ref()
        .filter(|action| action.target == target && action.automatic == automatic)
        .filter(|action| {
            status == RepairStatus::Working
                && matches!(action.state, RepairStatus::WaitingForFunds(_))
        })
        .map_or(status, |action| action.state.clone());
    state.action = Some(RepairAction {
        target,
        automatic,
        elapsed,
        state: status,
    });
    save_state(world, source, state)
}

pub(crate) fn run_order_approach(world: &mut World, source: u32) -> RepairOrderProgress {
    let Some(entity) = unit_entity(world, source) else {
        return RepairOrderProgress::Failed(RejectReason::UnknownUnit);
    };
    let target = world
        .get::<UnitOrders>(entity)
        .and_then(|orders| orders.current.as_ref())
        .filter(|order| order.behaviour == Behaviour::Repair)
        .and_then(|order| match order.target {
            OrderTargetSim::Unit(target) => Some(target),
            _ => None,
        });
    let Some(target) = target else {
        order_changed(world, source);
        return RepairOrderProgress::Failed(RejectReason::TargetInvalid);
    };
    let Some(repairer) = definition(world, source)
        .and_then(|definition| definition.repairer.as_ref())
        .cloned()
    else {
        return RepairOrderProgress::Failed(RejectReason::MissingCapability);
    };
    let (health, max) = match eligible_target(world, source, target, &repairer) {
        Ok(values) => values,
        Err(reason) => {
            order_changed(world, source);
            clear_motion(world, source);
            return RepairOrderProgress::Failed(reason);
        }
    };
    if health >= max {
        order_changed(world, source);
        clear_motion(world, source);
        return RepairOrderProgress::Complete;
    }
    match approach(world, source, target, repairer.reach)
        .and_then(|status| begin_action(world, source, target, false, status))
    {
        Ok(()) => RepairOrderProgress::Active,
        Err(reason) => {
            order_changed(world, source);
            RepairOrderProgress::Failed(reason)
        }
    }
}

fn hold(world: &mut World, source: u32, reason: RejectReason) {
    let tick = world.get_resource::<Tick>().map_or(0, |tick| tick.0);
    let mut state = source_state(world, source);
    if state.hold.as_ref().is_none_or(|hold| hold.reason != reason) {
        state.hold = Some(RepairHold {
            reason,
            since_tick: tick,
        });
    }
    if let Some(action) = state.action.as_mut()
        && matches!(action.state, RepairStatus::WaitingForFunds(_))
    {
        action.state = RepairStatus::Working;
    }
    let _ = save_state(world, source, state);
}

fn heal_source(world: &mut World, source: u32, repairer: &RepairerDef) {
    let Some(action) = source_state(world, source).action else {
        return;
    };
    if !in_reach(world, source, action.target, repairer.reach) {
        return;
    }
    let (health, max) = match eligible_target(world, source, action.target, repairer) {
        Ok(values) => values,
        Err(_) => {
            order_changed(world, source);
            return;
        }
    };
    if health >= max {
        order_changed(world, source);
        return;
    }
    let Some(hz) = world
        .get_resource::<SimClock>()
        .and_then(|clock| NonZeroU32::new(u32::from(clock.tick_hz)))
    else {
        hold(world, source, RejectReason::IntegrityViolation);
        return;
    };
    let Some(next_elapsed) = action.elapsed.checked_add(1) else {
        hold(world, source, RejectReason::ArithmeticOverflow);
        return;
    };
    // API 0.2.31: research changes the repair rate (`RepairRate`, in thousandths of a health point
    // each second). The base rate is counted in the same unit, so a unit that research does not touch
    // heals exactly as before: floor(rate x 1000 x t / (hz x 1000)) = floor(rate x t / hz).
    let rate_milli = super::stats::unit_u64(
        world,
        source,
        turts_mod_api::StatKind::RepairRate,
        repairer.rate_per_second.saturating_mul(1000),
    );
    let milli_hz = NonZeroU32::new(hz.get().saturating_mul(1000)).unwrap_or(hz);
    let applied = turts_rules::heal::applied_heal(
        turts_rules::heal::heal_difference(rate_milli, next_elapsed, milli_hz),
        max,
        health,
    );
    let owner = unit_entity(world, source)
        .and_then(|entity| world.get::<Owner>(entity))
        .map(|owner| owner.0.0);
    let Some(owner) = owner else {
        return;
    };
    let mut remainders = source_state(world, source).remainders;
    let mut debits = Vec::with_capacity(repairer.cost.len());
    for cost in &repairer.cost {
        let (Ok(resource), Some(per)) = (
            ContentId::parse(&cost.resource),
            NonZeroU64::new(cost.per_health),
        ) else {
            hold(world, source, RejectReason::IntegrityViolation);
            return;
        };
        let remainder = remainders.get(&resource).copied().unwrap_or(0);
        let Some((amount, next)) =
            turts_rules::heal::repair_charge_with_remainder(applied, cost.amount, per, remainder)
        else {
            hold(world, source, RejectReason::ArithmeticOverflow);
            return;
        };
        remainders.insert(resource.clone(), next);
        if amount != 0 {
            debits.push(ReservationLine {
                endpoint: Endpoint::Slot(owner),
                resource,
                amount,
            });
        }
    }
    let mut missing = None;
    let result = transaction::transact(world, |tx| {
        tx.mark_m3();
        for debit in &debits {
            tx.validate_endpoint_legacy(debit.endpoint, &debit.resource)?;
            let account = tx.account(debit.endpoint, &debit.resource);
            let available = account
                .on_hand
                .checked_sub(account.reserved)
                .ok_or(RejectReason::ArithmeticOverflow)?;
            if available < debit.amount {
                missing = Some(debit.resource.clone());
                return Err(RejectReason::InsufficientBalance);
            }
        }
        transaction::charge_costs(tx, &debits)?;
        if applied != 0 {
            tx.stage_health(
                action.target,
                health
                    .checked_add(applied)
                    .ok_or(RejectReason::ArithmeticOverflow)?,
            );
        }
        let mut state = tx.repair_state(source);
        state.remainders = remainders;
        if let Some(action) = state.action.as_mut() {
            action.elapsed = next_elapsed;
            action.state = RepairStatus::Working;
        }
        state.hold = None;
        tx.stage_repair_state(source, state);
        Ok(())
    });
    if let Err(reason) = result {
        if let Some(resource) = missing {
            let mut state = source_state(world, source);
            if let Some(action) = state.action.as_mut() {
                action.state = RepairStatus::WaitingForFunds(resource);
            }
            state.hold = None;
            let _ = save_state(world, source, state);
        } else {
            hold(world, source, reason);
        }
    }
}

fn suppress_acquired(world: &mut World, source: u32) {
    let Some(entity) = unit_entity(world, source) else {
        return;
    };
    if world
        .get::<UnitOrders>(entity)
        .is_some_and(|orders| orders.acquired.is_some())
    {
        transaction::capture_post_movement_order_operation(world, source, |world| {
            crate::orders::writer::edit_unit_orders(world, entity, |orders| orders.acquired = None);
        });
    }
}

pub(crate) fn run_repair(world: &mut World) {
    if !world
        .get_resource::<InstalledCatalog>()
        .is_some_and(|catalog| catalog.0.units.values().any(|unit| unit.repairer.is_some()))
    {
        return;
    }
    let actors = world
        .iter_entities()
        .filter_map(|entity| Some((entity.get::<UnitId>()?.0, entity.get::<Position>()?.0)))
        .collect::<Vec<_>>();
    let points = actors
        .iter()
        .map(|&(id, position)| crate::grid::GridPoint { id, position })
        .collect::<Vec<_>>();
    let max_radius = actors
        .iter()
        .filter_map(|(id, _)| radius(world, *id))
        .fold(0_f32, f32::max);
    let cell_size = world
        .resource::<InstalledCatalog>()
        .0
        .units
        .values()
        .filter_map(|unit| {
            unit.repairer
                .as_ref()
                .and_then(|repairer| repairer.auto_range)
        })
        .fold(1_f32, f32::max);
    let grid = crate::grid::UniformGrid::new(&points, cell_size);
    let mut sources = actors
        .iter()
        .filter_map(|&(id, position)| {
            let repairer = definition(world, id)?.repairer.clone()?;
            (alive(world, id) && completed(world, id)).then_some((id, position, repairer))
        })
        .collect::<Vec<_>>();
    sources.sort_by(|left, right| {
        left.1
            .x
            .total_cmp(&right.1.x)
            .then_with(|| left.1.y.total_cmp(&right.1.y))
    });
    let mut candidates = Vec::new();
    for (source, position, repairer) in sources {
        let Some(entity) = unit_entity(world, source) else {
            continue;
        };
        if world
            .get_resource::<super::research::Disabled>()
            .is_some_and(|disabled| disabled.0.contains(&source))
        {
            continue;
        }
        let orders = world.get::<UnitOrders>(entity);
        if world
            .get_resource::<crate::orders::PendingMovementOrders>()
            .is_some_and(|pending| pending.pending_member_counts.contains_key(&source))
        {
            if active_action(world, source) {
                order_changed(world, source);
            }
            continue;
        }
        if orders
            .and_then(|orders| orders.current.as_ref())
            .is_some_and(|order| order.behaviour == Behaviour::Repair)
        {
            if run_order_approach(world, source) == RepairOrderProgress::Active {
                suppress_acquired(world, source);
                candidates.push((source, position, repairer));
            }
            continue;
        }
        let old = source_state(world, source).action;
        let explicit = (old.is_none() && world.get::<MoveTarget>(entity).is_some())
            || orders.is_some_and(|orders| {
                orders.repair_stopped || orders.current.is_some() || !orders.queue.is_empty()
            })
            || world
                .get_resource::<crate::orders::PendingMovementOrders>()
                .is_some_and(|pending| pending.pending_member_counts.contains_key(&source))
            || world
                .get_resource::<super::EconomyOrders>()
                .and_then(|orders| orders.0.get(&source))
                .is_some_and(|order| {
                    order.node.is_some() || order.deposit.is_some() || order.receiver.is_some()
                })
            || world
                .get_resource::<crate::orders::PlainMoveOrderIdentities>()
                .is_some_and(|orders| orders.0.contains_key(&source));
        if explicit {
            if active_action(world, source) {
                order_changed(world, source);
            }
            continue;
        }
        let target = if let Some(action) = old.as_ref() {
            if !action.automatic
                || !eligible_target(world, source, action.target, &repairer)
                    .is_ok_and(|(health, max)| health < max)
                || !repairer
                    .auto_range
                    .is_some_and(|range| in_reach(world, source, action.target, range))
            {
                order_changed(world, source);
                clear_motion(world, source);
                continue;
            }
            Some(action.target)
        } else {
            let Some(range) = repairer.auto_range else {
                continue;
            };
            let source_radius = radius(world, source).unwrap_or(0.0);
            let mut best: Option<(u32, (f32, f32, f32))> = None;
            let mut tied = false;
            for index in grid.within(&points, position, range + source_radius + max_radius) {
                let (target, target_position) = actors[index];
                if !eligible_target(world, source, target, &repairer)
                    .is_ok_and(|(health, max)| health < max)
                    || !in_reach(world, source, target, range)
                {
                    continue;
                }
                let gap = (position.distance(target_position)
                    - source_radius
                    - radius(world, target).unwrap_or(0.0))
                .max(0.0);
                let rank = (gap, target_position.x, target_position.y);
                let comparison = best.as_ref().map(|(_, old)| {
                    rank.0
                        .total_cmp(&old.0)
                        .then_with(|| rank.1.total_cmp(&old.1))
                        .then_with(|| rank.2.total_cmp(&old.2))
                });
                match comparison {
                    None | Some(std::cmp::Ordering::Less) => {
                        best = Some((target, rank));
                        tied = false;
                    }
                    Some(std::cmp::Ordering::Equal) => tied = true,
                    _ => {}
                }
            }
            (!tied).then(|| best.map(|(target, _)| target)).flatten()
        };
        if let Some(target) = target {
            suppress_acquired(world, source);
            match approach(world, source, target, repairer.reach)
                .and_then(|status| begin_action(world, source, target, true, status))
            {
                Ok(()) => candidates.push((source, position, repairer)),
                Err(_) => {
                    order_changed(world, source);
                    clear_motion(world, source);
                }
            }
        }
    }
    for (index, (source, position, repairer)) in candidates.iter().enumerate() {
        let tied = index
            .checked_sub(1)
            .is_some_and(|previous| candidates[previous].1 == *position)
            || candidates
                .get(index + 1)
                .is_some_and(|next| next.1 == *position);
        if tied {
            hold(world, *source, RejectReason::Blocked);
            continue;
        }
        heal_source(world, *source, repairer);
    }
}

#[cfg(test)]
mod tests {
    use super::super::ledger::{Account, EconomyLedger};
    use super::*;
    use turts_mod_api::{
        ContentCatalog, Footprint, HealthDef, MovementDef, RepairCost, ResourceDef, ResourceKind,
        SlotRelation, TargetFilter,
    };
    fn id(local: &str) -> ContentId {
        ContentId::parse(&format!("test:{local}")).unwrap()
    }
    fn unit(local: &str) -> ResolvedUnit {
        ResolvedUnit {
            upkeep: Vec::new(),
            powered_by: None,
            terrain_class: None,
            terrain_cargo: None,
            terrain_foundation: None,
            terrain_tools: Vec::new(),
            vision: None,
            id: id(local),
            name: local.into(),
            footprint: Footprint::Circle { radius: 0.5 },
            acquire: None,
            armour: None,
            movement: None,
            inventory: None,
            gatherer: None,
            drop_off: None,
            producer: None,
            constructor: None,
            repairer: None,
            placement: None,
            build_area: None,
            output_inventory: None,
            extractor: None,
            conveyor: None,
            inserter: None,
            machine: None,
            research: None,
            health: None,
            weapon: None,
            removal: None,
            provides: vec![],
            consumes: vec![],
            income: None,
            field: None,
        }
    }
    fn app(placements: &[(u32, &str, u8, Vec2)], funds: u64) -> bevy_app::App {
        let mut source = unit("repairer");
        source.movement = Some(MovementDef::ground(4.0));
        source.repairer = Some(RepairerDef {
            rate_per_second: 20,
            reach: 3.0,
            cost: vec![RepairCost {
                resource: id("credits").to_string(),
                amount: 1,
                per_health: 1,
            }],
            targets: TargetFilter::new(SlotRelation::Same),
            classes: vec![],
            auto_range: Some(12.0),
        });
        let mut target = unit("target");
        target.health = Some(HealthDef { max: 100 });
        let catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_movement_classes: Default::default(),
            terrain_tools: Default::default(),
            bots: Default::default(),

            combat: None,
            resources: [(
                id("credits"),
                ResourceDef {
                    id: "credits".into(),
                    name: "credits".into(),
                    unit_name: String::new(),
                    kind: ResourceKind::Balance,
                },
            )]
            .into(),
            units: [source, target]
                .into_iter()
                .map(|unit| (unit.id.clone(), unit))
                .collect(),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::new(),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        let types = UnitTypes::from_catalog(&catalog, &UnitTypes::default()).unwrap();
        let mut app = crate::headless_app(20);
        let world = app.world_mut();
        let mut healths = Healths::default();
        for &(unit_id, kind, owner, position) in placements {
            let type_id = types.find(&id(kind).to_string()).unwrap();
            world.spawn((
                UnitId(unit_id),
                UnitType(type_id),
                Owner(crate::SlotId(owner)),
                Position(position),
                UnitOrders::default(),
            ));
            if kind == "target" {
                healths.0.insert(unit_id, 10);
            }
        }
        world.insert_resource(types);
        world.insert_resource(InstalledCatalog(catalog));
        world.insert_resource(healths);
        world.insert_resource(ConstructionState::default());
        world.insert_resource(crate::world::MapBounds {
            size: Vec2::splat(64.0),
        });
        let mut ledger = EconomyLedger::default();
        ledger.balances.insert(
            (0, id("credits")),
            Account {
                on_hand: funds,
                reserved: 0,
            },
        );
        world.insert_resource(ledger);
        app
    }
    fn hp(app: &bevy_app::App, target: u32) -> u64 {
        app.world().resource::<Healths>().0[&target]
    }
    fn funds(app: &bevy_app::App) -> u64 {
        app.world().resource::<EconomyLedger>().balances[&(0, id("credits"))].on_hand
    }

    #[test]
    fn physical_source_priority_survives_reversed_id_order() {
        for (left, right) in [(1, 2), (2, 1)] {
            let mut app = app(
                &[
                    (left, "repairer", 0, Vec2::new(8.0, 8.0)),
                    (right, "repairer", 0, Vec2::new(10.0, 6.0)),
                    (3, "target", 0, Vec2::new(10.0, 8.0)),
                ],
                1,
            );
            run_repair(app.world_mut());
            assert_eq!(hp(&app, 3), 11);
            assert_eq!(funds(&app), 0);
            let rows = status_rows(app.world());
            assert_eq!(
                rows.iter().find(|row| row.repairer == left).unwrap().state,
                RepairStatus::Working
            );
            assert_eq!(
                rows.iter().find(|row| row.repairer == right).unwrap().state,
                RepairStatus::WaitingForFunds(id("credits"))
            );
        }
    }

    #[test]
    fn coincident_target_tie_does_not_acquire_by_identity() {
        let mut app = app(
            &[
                (1, "repairer", 0, Vec2::new(8.0, 8.0)),
                (3, "target", 0, Vec2::new(10.0, 8.0)),
                (4, "target", 0, Vec2::new(10.0, 8.0)),
            ],
            100,
        );
        run_repair(app.world_mut());
        assert!(!active_action(app.world(), 1));
        assert!(status_rows(app.world()).is_empty());
        assert_eq!((hp(&app, 3), hp(&app, 4), funds(&app)), (10, 10, 100));
    }

    #[test]
    fn coincident_sources_hold_without_payment_and_project_working() {
        let mut app = app(
            &[
                (1, "repairer", 0, Vec2::new(8.0, 8.0)),
                (2, "repairer", 0, Vec2::new(8.0, 8.0)),
                (3, "target", 0, Vec2::new(10.0, 8.0)),
            ],
            100,
        );
        run_repair(app.world_mut());
        assert_eq!((hp(&app, 3), funds(&app)), (10, 100));
        assert!(
            status_rows(app.world())
                .iter()
                .all(|row| row.state == RepairStatus::Working)
        );
        let rows = audit_rows(app.world());
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(
            |row| row.hold.as_ref().unwrap().reason == RejectReason::Blocked
                && row.action.as_ref().unwrap().elapsed == 0
        ));
    }

    #[test]
    fn arithmetic_hold_does_not_mutate_health_clock_or_balance() {
        let mut app = app(
            &[
                (1, "repairer", 0, Vec2::new(8.0, 8.0)),
                (3, "target", 0, Vec2::new(10.0, 8.0)),
            ],
            100,
        );
        let state = RepairUnitState {
            action: Some(RepairAction {
                target: 3,
                automatic: true,
                elapsed: u64::MAX,
                state: RepairStatus::WaitingForFunds(id("credits")),
            }),
            ..Default::default()
        };
        let mut runtime = RepairRuntime::default();
        runtime.units.insert(1, state);
        app.world_mut().insert_resource(runtime);
        run_repair(app.world_mut());
        assert_eq!((hp(&app, 3), funds(&app)), (10, 100));
        let rows = audit_rows(app.world());
        assert_eq!(rows[0].action.as_ref().unwrap().elapsed, u64::MAX);
        assert_eq!(
            rows[0].hold.as_ref().unwrap().reason,
            RejectReason::ArithmeticOverflow
        );
        assert_eq!(status_rows(app.world())[0].state, RepairStatus::Working);
    }

    #[test]
    fn manual_validation_rejects_foreign_full_dead_missing_and_unfinished_targets() {
        let mut app = app(
            &[
                (1, "repairer", 0, Vec2::new(8.0, 8.0)),
                (3, "target", 0, Vec2::new(10.0, 8.0)),
                (4, "target", 1, Vec2::new(20.0, 8.0)),
            ],
            100,
        );
        assert!(validate_order(app.world(), 1, 3).is_ok());
        assert_eq!(
            validate_order(app.world(), 1, 4),
            Err(RejectReason::TargetInvalid)
        );
        assert_eq!(
            validate_order(app.world(), 1, 999),
            Err(RejectReason::TargetGone)
        );
        app.world_mut().resource_mut::<Healths>().0.insert(3, 100);
        assert_eq!(
            validate_order(app.world(), 1, 3),
            Err(RejectReason::TargetInvalid)
        );
        app.world_mut().resource_mut::<Healths>().0.insert(3, 0);
        assert_eq!(
            validate_order(app.world(), 1, 3),
            Err(RejectReason::TargetInvalid)
        );
        app.world_mut().resource_mut::<Healths>().0.insert(3, 10);
        let site = serde_json::from_value(serde_json::json!({ "constructor": 1, "owner_slot": 0, "recipe": id("site"), "job": 1, "done": 0, "total": 10, "charged": [] })).unwrap();
        app.world_mut()
            .resource_mut::<ConstructionState>()
            .sites
            .insert(3, site);
        assert_eq!(
            validate_order(app.world(), 1, 3),
            Err(RejectReason::TargetInvalid)
        );
    }

    #[test]
    fn replacing_an_action_preserves_debt_and_removal_clears_only_its_sources() {
        let mut app = app(
            &[
                (1, "repairer", 0, Vec2::new(8.0, 8.0)),
                (3, "target", 0, Vec2::new(10.0, 8.0)),
            ],
            100,
        );
        app.world_mut()
            .resource_mut::<InstalledCatalog>()
            .0
            .units
            .get_mut(&id("repairer"))
            .unwrap()
            .repairer
            .as_mut()
            .unwrap()
            .cost[0]
            .per_health = 4;
        run_repair(app.world_mut());
        app.world_mut()
            .resource_mut::<RepairRuntime>()
            .units
            .get_mut(&1)
            .unwrap()
            .remainders
            .insert(id("credits"), 3);
        order_changed(app.world_mut(), 1);
        let state = source_state(app.world(), 1);
        assert!(state.action.is_none());
        assert_eq!(state.remainders[&id("credits")], 3);
        begin_action(app.world_mut(), 1, 3, true, RepairStatus::Working).unwrap();
        remove_unit(app.world_mut(), 3);
        assert!(!active_action(app.world(), 1));
        assert_eq!(source_state(app.world(), 1).remainders[&id("credits")], 3);
        remove_unit(app.world_mut(), 1);
        assert!(audit_rows(app.world()).is_empty());
    }
    #[test]
    fn authored_armour_class_filter_is_exact() {
        let mut app = app(
            &[
                (1, "repairer", 0, Vec2::new(8.0, 8.0)),
                (3, "target", 0, Vec2::new(10.0, 8.0)),
            ],
            100,
        );
        app.world_mut()
            .resource_mut::<InstalledCatalog>()
            .0
            .units
            .get_mut(&id("repairer"))
            .unwrap()
            .repairer
            .as_mut()
            .unwrap()
            .classes = vec![id("metal").to_string()];
        assert_eq!(
            validate_order(app.world(), 1, 3),
            Err(RejectReason::TargetInvalid)
        );
        app.world_mut()
            .resource_mut::<InstalledCatalog>()
            .0
            .units
            .get_mut(&id("target"))
            .unwrap()
            .armour = Some(turts_mod_api::ArmourDef {
            class: id("metal").to_string(),
            flat: 0,
            tags: vec![],
            points: 0,
            flat_by_type: vec![],
        });
        assert!(validate_order(app.world(), 1, 3).is_ok());
        app.world_mut()
            .resource_mut::<InstalledCatalog>()
            .0
            .units
            .get_mut(&id("repairer"))
            .unwrap()
            .repairer
            .as_mut()
            .unwrap()
            .classes = vec![id("wood").to_string()];
        assert_eq!(
            validate_order(app.world(), 1, 3),
            Err(RejectReason::TargetInvalid)
        );
    }

    #[test]
    fn real_supply_shortage_does_not_slow_repair() {
        use turts_mod_api::{
            ResolvedProducer, ResolvedWeapon, ShortEffect, SupplyAmount, SupplyCounts, SupplyScope,
            WeaponRangeMode, WhenShort,
        };
        let mut app = app(
            &[
                (1, "repairer", 0, Vec2::new(8.0, 8.0)),
                (3, "target", 0, Vec2::new(10.0, 8.0)),
            ],
            100,
        );
        {
            let mut catalog = app.world_mut().resource_mut::<InstalledCatalog>();
            catalog.0.resources.insert(
                id("power"),
                ResourceDef {
                    id: "power".into(),
                    name: "power".into(),
                    unit_name: String::new(),
                    kind: ResourceKind::Supply {
                        scope: SupplyScope::Slot,
                        counts: SupplyCounts::Completed,
                    },
                },
            );
            let source = catalog.0.units.get_mut(&id("repairer")).unwrap();
            source.consumes = vec![SupplyAmount {
                resource: id("power").to_string(),
                amount: 1,
            }];
            source.producer = Some(ResolvedProducer {
                recipes: vec![],
                queue_capacity: 1,
                spawn_offsets: vec![],
                when_short: vec![WhenShort {
                    resource: id("power").to_string(),
                    effect: ShortEffect::Rate(turts_mod_api::Ratio {
                        numerator: 1,
                        denominator: 2,
                    }),
                }],
            });
            source.weapon = Some(ResolvedWeapon {
                damage_type: None,
                bonus: vec![],
                range: 10.0,
                range_mode: WeaponRangeMode::Centre,
                cooldown_ms: 1000,
                damage: 1,
                ammo: None,
                targets: TargetFilter::new(SlotRelation::Other),
                when_short: vec![WhenShort {
                    resource: id("power").to_string(),
                    effect: ShortEffect::Disable,
                }],
                convert: None,
                on_hit: Vec::new(),
            });
        }
        super::super::power::initialize(app.world_mut()).unwrap();
        assert!(!super::super::power::weapon_enabled(app.world(), 1));
        assert_eq!(
            super::super::power::rate_factor(app.world(), 1),
            turts_rules::Ratio::new(1, 2).unwrap()
        );
        for _ in 0..5 {
            run_repair(app.world_mut());
        }
        assert_eq!(hp(&app, 3), 15);
        assert_eq!(funds(&app), 95);
    }

    #[test]
    fn last_repair_tick_suppresses_auto_fire_and_replacement_restores_it() {
        let mut app = app(
            &[
                (1, "repairer", 0, Vec2::new(8.0, 8.0)),
                (3, "target", 0, Vec2::new(10.0, 8.0)),
                (4, "target", 1, Vec2::new(12.0, 8.0)),
            ],
            100,
        );
        app.world_mut().resource_mut::<Healths>().0.insert(3, 99);
        app.world_mut()
            .resource_mut::<InstalledCatalog>()
            .0
            .units
            .get_mut(&id("repairer"))
            .unwrap()
            .weapon = Some(turts_mod_api::ResolvedWeapon {
            damage_type: None,
            bonus: vec![],
            range: 10.0,
            range_mode: turts_mod_api::WeaponRangeMode::Centre,
            cooldown_ms: 1,
            damage: 1,
            ammo: None,
            targets: TargetFilter::new(SlotRelation::Other),
            when_short: vec![],
            convert: None,
            on_hit: Vec::new(),
        });
        let mut weapons = super::super::combat::Weapons::default();
        weapons.0.insert(1, Default::default());
        app.world_mut().insert_resource(weapons);
        run_repair(app.world_mut());
        assert_eq!(hp(&app, 3), 100);
        assert!(
            status_rows(app.world()).is_empty(),
            "full target clears owner status immediately"
        );
        super::super::combat::run_combat(app.world_mut());
        assert_eq!(
            hp(&app, 4),
            10,
            "no automatic shot on the final healing tick"
        );
        order_changed(app.world_mut(), 1);
        super::super::combat::run_combat(app.world_mut());
        assert_eq!(hp(&app, 4), 9, "replacement clears repair suppression");
    }
    #[test]
    fn a_preexisting_move_target_suppresses_idle_auto_repair() {
        let mut app = app(
            &[
                (1, "repairer", 0, Vec2::new(8.0, 8.0)),
                (3, "target", 0, Vec2::new(10.0, 8.0)),
            ],
            100,
        );
        let source = unit_entity(app.world(), 1).unwrap();
        app.world_mut()
            .entity_mut(source)
            .insert(MoveTarget(Vec2::new(4.0, 12.0)));
        run_repair(app.world_mut());
        assert_eq!(hp(&app, 3), 10);
        assert!(!active_action(app.world(), 1));
        assert_eq!(
            app.world().get::<MoveTarget>(source).unwrap().0,
            Vec2::new(4.0, 12.0)
        );
    }
    #[test]
    fn independent_review_clock_and_charge_overflow_hold_without_mutation() {
        for clock_overflow in [true, false] {
            let mut app = app(
                &[
                    (1, "repairer", 0, Vec2::new(8.0, 8.0)),
                    (3, "target", 0, Vec2::new(10.0, 8.0)),
                ],
                u64::MAX,
            );
            if !clock_overflow {
                let mut catalog = app.world_mut().resource_mut::<InstalledCatalog>();
                let repair = catalog
                    .0
                    .units
                    .get_mut(&id("repairer"))
                    .unwrap()
                    .repairer
                    .as_mut()
                    .unwrap();
                repair.rate_per_second = u64::MAX;
                repair.cost[0].amount = u64::MAX;
            }
            begin_action(app.world_mut(), 1, 3, true, RepairStatus::Working).unwrap();
            let mut before = source_state(app.world(), 1);
            if clock_overflow {
                before.action.as_mut().unwrap().elapsed = u64::MAX;
                save_state(app.world_mut(), 1, before.clone()).unwrap();
            }
            run_repair(app.world_mut());
            let after = source_state(app.world(), 1);
            assert_eq!(after.action, before.action);
            assert_eq!(after.remainders, before.remainders);
            assert_eq!(hp(&app, 3), 10);
            assert_eq!(funds(&app), u64::MAX);
            assert_eq!(
                after.hold.as_ref().unwrap().reason,
                RejectReason::ArithmeticOverflow
            );
            assert_eq!(status_rows(app.world())[0].state, RepairStatus::Working);
        }
    }
}
