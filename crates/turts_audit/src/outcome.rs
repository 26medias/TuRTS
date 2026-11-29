//! The replay rules of the match outcome of a slot.
//!
//! The match outcome (`economy.match_outcomes`) is audited state. A change of it has one of three
//! causes, and each is one record:
//!
//! - A `Surrender` order (a command with no unit and no target). The command record holds the
//!   result; `validate_surrender` checks the state change against it, exactly.
//! - A forfeit of the host (a human who did not come back, design 6.7.8): one operation of the
//!   phase `Outcome`.
//! - The victory rule of the tick (`turts_sim::outcome::run_outcome_check`): one operation of
//!   the phase `Outcome`, written only when the table changes.
//!
//! The rule of an `Outcome` operation (`validate_outcome_operation`) is the shape of the change:
//! nothing else in the state changes, a result that exists is never changed or removed, each new
//! result and the end tick carry the tick of the operation, and a finished match does not change.
//! The audit does not decide whether the victory predicate holds (which team still has a key
//! unit): the replay of the match (`turts_server --replay`) reproduces that, with a state hash.

use turts_sim::outcome::{MatchOutcomes, Outcome, OutcomeReason, SlotOutcome};
use turts_sim::{AuditState, CommandAudit, OperationAudit, RejectReason};

/// A command-level refusal ("the match is over", "the slot is defeated") has no unit result.
/// Both reasons are checked against the state before the command. `None`: not such a refusal.
pub(crate) fn command_level_refusal(command: &CommandAudit) -> Option<Result<(), String>> {
    let Err(reason @ (RejectReason::MatchOver | RejectReason::SlotDefeated)) =
        command.result.outcome
    else {
        return None;
    };
    if !command.result.units.accepted.is_empty() || !command.result.units.refused.is_empty() {
        return None;
    }
    let outcomes = command.before.economy.match_outcomes.as_ref();
    let over = outcomes.is_some_and(|state| state.end_tick.is_some());
    let defeated = outcomes
        .and_then(|state| state.slots.get(usize::from(command.input.slot.0)))
        .copied()
        .flatten()
        .is_some_and(|result| result.outcome == Outcome::Defeat);
    let expected = if over {
        RejectReason::MatchOver
    } else if defeated {
        RejectReason::SlotDefeated
    } else {
        return Some(Err(format!(
            "command {} is refused as {reason:?} but the match is running and the slot is not defeated",
            command.operation_id
        )));
    };
    Some(if reason == expected {
        Ok(())
    } else {
        Err(format!(
            "command {} is refused as {reason:?}, expected {expected:?}",
            command.operation_id
        ))
    })
}

/// The shape of the result of a `Surrender` order: no unit result, and `Ok` or `NotApplicable`
/// (or one of the command-level refusals, which `command_level_refusal` checks).
pub(crate) fn validate_surrender_result(command: &CommandAudit) -> Result<(), String> {
    if let Some(result) = command_level_refusal(command) {
        return result;
    }
    if !command.result.units.accepted.is_empty() || !command.result.units.refused.is_empty() {
        return Err("a Surrender order has a unit result".into());
    }
    match command.result.outcome {
        Ok(applied) if applied.job_id.is_none() => Ok(()),
        Err(RejectReason::NotApplicable) => Ok(()),
        _ => Err("a Surrender order has a result that the order cannot give".into()),
    }
}

/// The state change of a `Surrender` order. Accepted: the slot has no result and the match runs
/// before, and after it the slot is Defeated with the reason Surrendered at this tick and nothing
/// else changed. Refused: nothing changed.
pub(crate) fn validate_surrender(
    command: &CommandAudit,
    operation: &OperationAudit,
) -> Result<(), String> {
    let turts_sim::CommandKind::Order(order) = &command.input.kind else {
        return Err("surrender check on a command that is not an order".into());
    };
    if let Some(result) = command_level_refusal(command) {
        result?;
        return same_state(operation, "a refused Surrender order");
    }
    match command.result.outcome {
        Err(_) => same_state(operation, "a refused Surrender order"),
        Ok(_) => {
            let slot = usize::from(command.input.slot.0);
            let before = operation.before.economy.match_outcomes.as_ref();
            if !order.units.is_empty()
                || before.is_none_or(|state| {
                    state.end_tick.is_some() || state.slots.get(slot).is_none_or(Option::is_some)
                })
            {
                return Err(
                    "an accepted Surrender order needs no unit, a running match and a slot with no result".into(),
                );
            }
            let mut expected = operation.before.clone();
            set_outcome(
                &mut expected,
                slot,
                SlotOutcome {
                    outcome: Outcome::Defeat,
                    reason: OutcomeReason::Surrendered,
                    tick: operation.before.economy.tick,
                },
            )?;
            if !operation.events.is_empty() || expected != operation.after {
                return Err(
                    "an accepted Surrender order changed more than the slot outcome".into(),
                );
            }
            Ok(())
        }
    }
}

fn same_state(operation: &OperationAudit, what: &str) -> Result<(), String> {
    if operation.events.is_empty() && operation.before == operation.after {
        Ok(())
    } else {
        Err(format!("{what} changed the simulation state"))
    }
}

fn set_outcome(state: &mut AuditState, slot: usize, outcome: SlotOutcome) -> Result<(), String> {
    let outcomes: &mut MatchOutcomes = state
        .economy
        .match_outcomes
        .as_mut()
        .ok_or("the match has no outcome state")?;
    *outcomes
        .slots
        .get_mut(slot)
        .ok_or("the slot is outside the outcome table")? = Some(outcome);
    Ok(())
}

/// The rule of an operation of the phase `Outcome`.
pub(crate) fn validate_outcome_operation(operation: &OperationAudit) -> Result<(), String> {
    let (before, after) = (&operation.before, &operation.after);
    if !operation.events.is_empty() {
        return Err("an Outcome operation has economy events".into());
    }
    let mut expected = before.clone();
    expected.economy.match_outcomes = after.economy.match_outcomes.clone();
    if expected != *after {
        return Err("an Outcome operation changed more than the match outcome".into());
    }
    let tick = before.economy.tick;
    let empty = MatchOutcomes::default();
    let old = before.economy.match_outcomes.as_ref().unwrap_or(&empty);
    let new = after
        .economy
        .match_outcomes
        .as_ref()
        .ok_or("an Outcome operation removed the outcome table")?;
    if old == new {
        return Err("an Outcome operation changed nothing".into());
    }
    if old.end_tick.is_some() {
        return Err("the outcome of a finished match changed".into());
    }
    if new.end_tick.is_some_and(|end| end != tick) {
        return Err("the end tick of the match is not the tick of its operation".into());
    }
    if old.slots.len() != new.slots.len() && before.economy.match_outcomes.is_some() {
        return Err("an Outcome operation changed the size of the outcome table".into());
    }
    for (slot, result) in new.slots.iter().enumerate() {
        let previous = old.slots.get(slot).copied().flatten();
        match (previous, result) {
            (Some(old), Some(new)) if old == *new => {}
            (Some(_), _) => {
                return Err(format!("the result of slot {slot} was changed or removed"));
            }
            (None, Some(new)) if new.tick != tick => {
                return Err(format!(
                    "the new result of slot {slot} has tick {}, not {tick}",
                    new.tick
                ));
            }
            (None, _) => {}
        }
    }
    Ok(())
}
