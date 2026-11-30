//! Repair orders and the walk of a repairer (API 0.2.4 R1; the engine is `turts_sim::economy::repair`).
//!
//! The audit derives each of these from the state of the operation (the catalog, the positions, the
//! health rows and the research table), never from the engine:
//!
//! | rule | where |
//! |---|---|
//! | a repair order is refused for a unit without the capability, for a target that is absent, not completed, outside the slot filter or the class filter, dead, or at its maximum health; else accepted | `refusal` (admission, `replay.rs`) |
//! | an accepted repair order takes the place of the work of the unit (or waits in its queue) | `replay.rs`, the arm of terrain work |
//! | each tick of a current repair order is one approach: out of reach the unit walks to the stand-off point of the target, in reach it stops, a full or ineligible target ends the order | `run_order_approach`, `validate_order_operation` |
//! | an automatic repair walks to the stand-off point of an eligible target within its auto range | `validate_walk_operation` |
//! | an action of a repairer names an eligible target, is `Working` only in reach, and counts its clock from 0 for a new action | `validate_action_changes` |
//! | the heal itself: in reach, at the rate of the research table, paid as the package says | `paid.rs` (`validate_repair_operation`) |
//!
//! Limits (open): which of several eligible targets an automatic repair takes is not checked (the engine
//! ranks them by distance); the sight of the slot is not read (a target that the slot does not see is
//! treated as seen, like the other orders in `replay.rs`).

use bevy::math::Vec2;
use turts_mod_api::{Behaviour, WorldPos};
use turts_sim::economy::repair::{RepairAction, RepairAuditRow, RepairRow, RepairStatus};
use turts_sim::economy::views::CatalogUnitAudit;
use turts_sim::{AuditState, OperationAudit, RejectReason as R};

use crate::ContentText;
use crate::replay::{
    audit_stand_off, audit_unit_radius, raw_move_target, set_audit_move_target,
    start_next_audited_order_if_not_pending, store_audited_unit_orders, unit_orders_for,
};

/// The result of one approach of a repair order (`repair::RepairOrderProgress`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Progress {
    Active,
    Complete,
    Failed(R),
}

fn raw_unit(state: &AuditState, unit: u32) -> Option<&turts_sim::economy::views::RawUnitAudit> {
    state.raw_units.iter().find(|row| row.unit_id == unit)
}

fn definition(state: &AuditState, unit: u32) -> Option<&CatalogUnitAudit> {
    let row = raw_unit(state, unit)?;
    let content = &state
        .unit_types
        .iter()
        .find(|kind| kind.type_id == row.unit_type)?
        .content_id;
    state
        .catalog
        .as_ref()?
        .units
        .iter()
        .find(|definition| definition.id.is_text(content))
}

fn repairer(state: &AuditState, unit: u32) -> Option<&turts_mod_api::RepairerDef> {
    definition(state, unit)?.repairer.as_ref()
}

fn health_of(state: &AuditState, unit: u32) -> Option<u64> {
    state
        .raw_healths
        .iter()
        .find(|row| row.unit == unit)
        .map(|row| row.current)
}

fn position(state: &AuditState, unit: u32) -> Option<Vec2> {
    raw_unit(state, unit).map(|row| Vec2::new(row.pos.x, row.pos.y))
}

/// The unit is in the world and not dead (`repair::alive`).
fn alive(state: &AuditState, unit: u32) -> bool {
    raw_unit(state, unit).is_some() && health_of(state, unit) != Some(0)
}

fn completed(state: &AuditState, unit: u32) -> bool {
    !state.economy.construction.sites.contains_key(&unit)
}

/// `source` may repair `target` now: the health and the maximum of the target, or the reason (`repair::eligible_target`).
pub(crate) fn eligible(state: &AuditState, source: u32, target: u32) -> Result<(u64, u64), R> {
    let own = raw_unit(state, source).ok_or(R::UnknownUnit)?.owner_slot;
    let filter = repairer(state, source).ok_or(R::MissingCapability)?;
    // Under restricted sight the engine asks first whether the slot may see the target; a unit that does not
    // exist is not seen (`repair::eligible_target`).
    let other = raw_unit(state, target)
        .ok_or(if state.raw_sight.is_some() {
            R::TargetInvalid
        } else {
            R::TargetGone
        })?
        .owner_slot;
    if !completed(state, target) {
        return Err(R::TargetInvalid);
    }
    if !turts_sim::rules_adapter::holds_own_team(filter.targets.slots, own, other) {
        return Err(R::TargetInvalid);
    }
    let target_definition = definition(state, target).ok_or(R::TargetInvalid)?;
    if !filter.classes.is_empty()
        && !target_definition
            .armour
            .as_ref()
            .is_some_and(|armour| filter.classes.contains(&armour.class))
    {
        return Err(R::TargetInvalid);
    }
    let base = target_definition.health_max.ok_or(R::TargetInvalid)?;
    let max = crate::stats::max_health(&crate::stats::Tables::of(state), state, target, base);
    let health = health_of(state, target).ok_or(R::TargetInvalid)?;
    if health == 0 {
        return Err(R::TargetInvalid);
    }
    Ok((health, max))
}

/// The refusal of a repair order for `source` on `target`, or `None` when the order is accepted
/// (`repair::validate_order`).
pub(crate) fn refusal(state: &AuditState, source: u32, target: u32) -> Option<R> {
    if !alive(state, source) || !completed(state, source) {
        return Some(R::UnknownUnit);
    }
    match eligible(state, source, target) {
        Err(reason) => Some(reason),
        Ok((health, max)) => (health >= max).then_some(R::TargetInvalid),
    }
}

/// The distance from the target at which a repair works: the reach of the capability and the two radii.
fn total_reach(state: &AuditState, source: u32, target: u32, reach: f32) -> f32 {
    reach + (audit_unit_radius(state, source) + audit_unit_radius(state, target))
}

fn in_reach(state: &AuditState, source: u32, target: u32, reach: f32) -> bool {
    let (Some(from), Some(to)) = (position(state, source), position(state, target)) else {
        return false;
    };
    let total = total_reach(state, source, target, reach);
    from.distance_squared(to) <= total * total
}

fn can_move(state: &AuditState, source: u32) -> bool {
    raw_unit(state, source)
        .and_then(|row| {
            state
                .unit_types
                .iter()
                .find(|kind| kind.type_id == row.unit_type)
        })
        .is_some_and(|kind| kind.movement_speed.is_some())
}

/// The stand-off point of a walk to `target` (`repair::approach`).
fn goal(state: &AuditState, source: u32, target: u32, reach: f32) -> Option<WorldPos> {
    Some(audit_stand_off(
        state,
        source,
        position(state, source)?,
        position(state, target)?,
        total_reach(state, source, target, reach),
    ))
}

fn row_mut(state: &mut AuditState, unit: u32) -> &mut RepairAuditRow {
    let index = match state
        .raw_repairs
        .binary_search_by_key(&unit, |row| row.repairer)
    {
        Ok(index) => index,
        Err(index) => {
            state.raw_repairs.insert(
                index,
                RepairAuditRow {
                    repairer: unit,
                    action: None,
                    remainders: Vec::new(),
                    hold: None,
                },
            );
            index
        }
    };
    &mut state.raw_repairs[index]
}

/// `repair::order_changed`: the action and the hold go, the cost debt stays. The row stays too, empty or not:
/// the engine keeps the state of a repairer that it has written once (`transaction.rs`, the commit of
/// `writes.repairs`), and it writes nothing for a repairer that has no state and none to change.
fn order_changed(state: &mut AuditState, unit: u32) {
    if let Some(row) = state
        .raw_repairs
        .iter_mut()
        .find(|row| row.repairer == unit)
    {
        row.action = None;
        row.hold = None;
    }
}

/// `repair::clear_motion`: the walk stops.
fn clear_motion(state: &mut AuditState, unit: u32) -> Result<(), String> {
    if raw_move_target(state, unit).is_none() {
        return Ok(());
    }
    set_audit_move_target(state, unit, None)?;
    state.movement_progress.retain(|row| row.unit_id != unit);
    state
        .plain_movement_progress
        .retain(|row| row.unit_id != unit);
    Ok(())
}

/// `repair::begin_action`.
fn begin_action(
    state: &mut AuditState,
    unit: u32,
    target: u32,
    automatic: bool,
    status: RepairStatus,
) {
    let row = row_mut(state, unit);
    let same = row
        .action
        .as_ref()
        .filter(|action| action.target == target && action.automatic == automatic);
    let elapsed = same.map_or(0, |action| action.elapsed);
    let status = match same {
        Some(action)
            if status == RepairStatus::Working
                && matches!(action.state, RepairStatus::WaitingForFunds(_)) =>
        {
            action.state.clone()
        }
        _ => status,
    };
    row.action = Some(RepairAction {
        target,
        automatic,
        elapsed,
        state: status,
    });
}

/// `repair::approach`: in reach the walk stops and the repair works; else the unit walks to the stand-off
/// point (a unit that cannot walk fails with `OutOfRange`).
fn approach(
    state: &mut AuditState,
    source: u32,
    target: u32,
    reach: f32,
) -> Result<Result<RepairStatus, R>, String> {
    if in_reach(state, source, target, reach) {
        clear_motion(state, source)?;
        return Ok(Ok(RepairStatus::Working));
    }
    if !can_move(state, source) {
        return Ok(Err(R::OutOfRange));
    }
    let Some(point) = goal(state, source, target, reach) else {
        return Ok(Err(R::TargetGone));
    };
    if raw_move_target(state, source) != Some(point) {
        state.movement_progress.retain(|row| row.unit_id != source);
        state
            .plain_movement_progress
            .retain(|row| row.unit_id != source);
        set_audit_move_target(state, source, Some(point))?;
    }
    Ok(Ok(RepairStatus::Approaching))
}

/// The status rows of the repairs (`repair::status_rows`): the actions whose source is alive and whose
/// target is eligible and not full.
fn status_rows(state: &AuditState) -> Vec<RepairRow> {
    state
        .raw_repairs
        .iter()
        .filter_map(|row| {
            let action = row.action.as_ref()?;
            let owner = raw_unit(state, row.repairer)?.owner_slot;
            let (health, max) = eligible(state, row.repairer, action.target).ok()?;
            (alive(state, row.repairer) && health < max).then(|| RepairRow {
                repairer: row.repairer,
                target: action.target,
                owner_slot: owner,
                state: action.state.clone(),
            })
        })
        .collect()
}

/// `repair::run_order_approach` on the state: one approach of the current repair order `order` of `unit`.
pub(crate) fn run_order_approach(
    state: &mut AuditState,
    unit: u32,
    order: &turts_sim::Order,
) -> Result<Progress, String> {
    let turts_sim::OrderTargetSim::Unit(target) = order.target else {
        order_changed(state, unit);
        return Ok(Progress::Failed(R::TargetInvalid));
    };
    let Some(reach) = repairer(state, unit).map(|repairer| repairer.reach) else {
        return Ok(Progress::Failed(R::MissingCapability));
    };
    let (health, max) = match eligible(state, unit, target) {
        Ok(values) => values,
        Err(reason) => {
            order_changed(state, unit);
            clear_motion(state, unit)?;
            return Ok(Progress::Failed(reason));
        }
    };
    if health >= max {
        order_changed(state, unit);
        clear_motion(state, unit)?;
        return Ok(Progress::Complete);
    }
    match approach(state, unit, target, reach)? {
        Ok(status) => {
            begin_action(state, unit, target, false, status);
            Ok(Progress::Active)
        }
        Err(reason) => {
            order_changed(state, unit);
            Ok(Progress::Failed(reason))
        }
    }
}

/// A move of the unit that ended in a block belongs to the rules of the movement, not to the repair.
fn movement_blocked(state: &AuditState, unit: u32) -> bool {
    state.movement_progress.iter().any(|row| {
        row.unit_id == unit
            && row.progress.activity == turts_sim::movement::MovementActivity::Blocked
    }) || state.plain_movement_progress.iter().any(|row| {
        row.unit_id == unit
            && row.progress.activity == turts_sim::movement::MovementActivity::Blocked
    })
}

fn differences(expected: &AuditState, actual: &AuditState) -> String {
    match (serde_json::to_value(expected), serde_json::to_value(actual)) {
        (Ok(left), Ok(right)) => {
            format!("{:?}", crate::replay::audit_differences(&left, &right, ""))
        }
        _ => String::from("the states cannot be encoded"),
    }
}

/// The operation of the orders phase of a unit whose current order is a repair order (`run.rs`: one
/// approach each tick; an order that is not active ends, the next queued order starts). `None` when the
/// movement of the unit ended in a block (the rules of the movement handle that).
pub(crate) fn validate_order_operation(
    operation: &OperationAudit,
    unit: u32,
    order: &turts_sim::Order,
) -> Option<Result<(), String>> {
    if movement_blocked(&operation.before, unit) {
        return None;
    }
    let mut expected = operation.before.clone();
    let mut orders = unit_orders_for(&expected, unit);
    let progress = match run_order_approach(&mut expected, unit, order) {
        Ok(progress) => progress,
        Err(error) => return Some(Err(error)),
    };
    if progress != Progress::Active {
        orders.current = None;
        if let Progress::Failed(reason) = progress {
            orders.last_failure = Some(turts_sim::OrderFailure {
                order: order.order.clone(),
                reason,
                tick: operation.before.economy.tick,
            });
        }
        order_changed(&mut expected, unit);
        if let Err(error) = clear_motion(&mut expected, unit) {
            return Some(Err(error));
        }
        if let Err(error) =
            start_next_audited_order_if_not_pending(&mut expected, unit, &mut orders)
        {
            return Some(Err(error));
        }
    }
    store_audited_unit_orders(&mut expected, unit, orders);
    expected.economy.repairs = status_rows(&expected);
    if !operation.events.is_empty() || expected != operation.after {
        return Some(Err(format!(
            "repair order operation {} for unit {unit} differs from one approach of its order ({progress:?}; differing paths {})",
            operation.operation_id,
            differences(&expected, &operation.after)
        )));
    }
    Some(Ok(()))
}

/// The walk of an automatic repair: an operation of the orders phase of a repairer that has an auto
/// range, whose only change is its move target (and the move rows that go with it). A new target must be the
/// stand-off point of an eligible target within the auto range (of the action target, when the unit has an
/// automatic action); the end of a walk needs an automatic action. `None` for any other operation.
pub(crate) fn validate_walk_operation(
    operation: &OperationAudit,
    unit: u32,
) -> Option<Result<(), String>> {
    let before = &operation.before;
    let reach = repairer(before, unit)?.reach;
    let auto = repairer(before, unit)?.auto_range?;
    let (old, new) = (
        raw_move_target(before, unit),
        raw_move_target(&operation.after, unit),
    );
    if old == new || !operation.events.is_empty() {
        return None;
    }
    let mut expected = before.clone();
    set_audit_move_target(&mut expected, unit, new).ok()?;
    expected.movement_progress.retain(|row| row.unit_id != unit);
    expected
        .plain_movement_progress
        .retain(|row| row.unit_id != unit);
    if expected != operation.after {
        return None;
    }
    let action = before
        .raw_repairs
        .iter()
        .find(|row| row.repairer == unit)
        .and_then(|row| row.action.as_ref())
        .filter(|action| action.automatic);
    let reason = match new {
        None if action.is_some() => return Some(Ok(())),
        None => "the walk of a repairer ends with no automatic repair".to_string(),
        Some(point) => {
            let targets: Vec<u32> = match action {
                Some(action) => vec![action.target],
                None => before.raw_units.iter().map(|row| row.unit_id).collect(),
            };
            let reaches = targets.into_iter().any(|target| {
                target != unit
                    && eligible(before, unit, target).is_ok_and(|(health, max)| health < max)
                    && in_reach(before, unit, target, auto)
                    && goal(before, unit, target, reach) == Some(point)
            });
            if reaches {
                return Some(Ok(()));
            }
            format!(
                "the walk of a repairer to {point:?} is not the stand-off point of an eligible target within its auto range"
            )
        }
    };
    Some(Err(format!(
        "repair walk operation {} for unit {unit}: {reason}",
        operation.operation_id
    )))
}

/// A change of the action of a repairer (not a heal tick: `paid.rs` checks those): the target is eligible, an
/// automatic action is within the auto range and a manual one follows the current repair order, the status
/// is `Working` only in reach, and the clock of a new action is 0.
pub(crate) fn validate_action_changes(operation: &OperationAudit) -> Result<(), String> {
    let (before, after) = (&operation.before, &operation.after);
    for next in &after.raw_repairs {
        let Some(action) = &next.action else {
            continue;
        };
        let previous = before
            .raw_repairs
            .iter()
            .find(|row| row.repairer == next.repairer)
            .and_then(|row| row.action.as_ref());
        let same =
            previous.filter(|old| old.target == action.target && old.automatic == action.automatic);
        if previous == Some(action) || same.is_some_and(|old| old.elapsed != action.elapsed) {
            continue;
        }
        let unit = next.repairer;
        let fail = |what: &str| {
            Err(format!(
                "operation {}: the repair action of unit {unit} on unit {} {what}",
                operation.operation_id, action.target
            ))
        };
        let Some(definition) = repairer(after, unit) else {
            return fail("belongs to a unit without the capability");
        };
        match eligible(after, unit, action.target) {
            Ok((health, max)) if health < max => {}
            _ => return fail("names a target that is not eligible or not damaged"),
        }
        if action.automatic {
            if !definition
                .auto_range
                .is_some_and(|range| in_reach(after, unit, action.target, range))
            {
                return fail("is automatic but the target is outside the auto range");
            }
        } else if !unit_orders_for(after, unit).current.is_some_and(|order| {
            order.behaviour == Behaviour::Repair
                && order.target == turts_sim::OrderTargetSim::Unit(action.target)
        }) {
            return fail("is a repair order but the unit has no such current order");
        }
        if same.is_none() && action.elapsed != 0 {
            return fail("is new but its clock is not 0");
        }
        let reached = in_reach(after, unit, action.target, definition.reach);
        match &action.state {
            RepairStatus::WaitingForFunds(_) => {}
            RepairStatus::Working if !reached => return fail("works out of reach"),
            RepairStatus::Approaching if reached => return fail("walks to a target in reach"),
            _ => {}
        }
    }
    Ok(())
}
