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
//!
//! The stalemate rule (API 0.2.36, `validate_stalemate_tick`) is the exception: its predicate is plain
//! arithmetic on the events of the tick, so the audit decides it. It checks, at the end of each tick,
//! the last damage tick, the warning flag and the draw against the events of the tick: a draw
//! before its time, a draw that does not come, a clock that stands still after damage, and a
//! clock that moves with no damage are each a violation.

use turts_sim::outcome::{MatchOutcomes, Outcome, OutcomeReason, SlotOutcome};
use turts_sim::{AuditState, CommandAudit, EconomyEvent, OperationAudit, RejectReason};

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
    // The stalemate clock moves in an Outcome operation too (`validate_stalemate_tick` checks how).
    expected.economy.stalemate = after.economy.stalemate.clone();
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
    if old == new && before.economy.stalemate == after.economy.stalemate {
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

/// True when the event took health from a unit or a building of a slot: a hit that took health, or a
/// script damage. The owner is the owner at the end of the tick, else the owner at its start. A neutral
/// owner does not count.
fn damages_a_slot(event: &EconomyEvent, before: &AuditState, after: &AuditState) -> bool {
    use turts_sim::EconomyEventKind::{Fired, ScriptDamaged};
    let target = match &event.kind {
        Fired {
            target, applied, ..
        } if *applied > 0 => *target,
        ScriptDamaged { unit, applied, .. } if *applied > 0 => *unit,
        _ => return false,
    };
    let find = |state: &AuditState| {
        state
            .economy
            .units
            .iter()
            .find(|unit| unit.unit_id == target)
            .map(|unit| unit.owner_slot)
    };
    find(after)
        .or_else(|| find(before))
        .is_some_and(|owner| owner != turts_mod_api::NEUTRAL_OWNER)
}

/// The stalemate rule at the end of a tick (API 0.2.36). `before` is the state at the start of the
/// tick, `state` the state that the tick published, `events` all the events of the tick.
///
/// - The rule never changes during the match, and a finished match does not change.
/// - A match that another rule ended in this tick has a frozen clock and no warning.
/// - Else the last damage tick is this tick when the events hold damage on a slot, and unchanged
///   when they do not.
/// - A draw (a slot that got `Draw` with the reason key of the rule in this tick) comes exactly when
///   the ticks since the last damage reach the limit, ends the match in this tick, and leaves no
///   warning. A running match with the limit reached has a missing draw.
/// - The warning shows exactly when the warning time is on and the ticks since the last damage reach
///   the limit less the warning time.
pub(crate) fn validate_stalemate_tick(
    before: &AuditState,
    state: &AuditState,
    events: &[EconomyEvent],
) -> Result<(), String> {
    let (old, new) = match (&before.economy.stalemate, &state.economy.stalemate) {
        (None, None) => return Ok(()),
        (Some(old), Some(new)) => (old, new),
        _ => return Err("the stalemate rule appeared or went away during the match".into()),
    };
    let tick = state.economy.tick;
    if (old.idle_ticks, old.warn_ticks, old.reason, &old.warning)
        != (new.idle_ticks, new.warn_ticks, new.reason, &new.warning)
    {
        return Err("the stalemate rule changed during the match".into());
    }
    let outcomes_before = before.economy.match_outcomes.as_ref();
    let outcomes_after = state.economy.match_outcomes.as_ref();
    if outcomes_before.is_some_and(|outcomes| outcomes.end_tick.is_some()) {
        return if old == new {
            Ok(())
        } else {
            Err("the stalemate clock of a finished match changed".into())
        };
    }
    let key = turts_sim::outcome::OutcomeReason::Scripted(old.reason);
    let drawn = outcomes_after.is_some_and(|after| {
        after.slots.iter().enumerate().any(|(slot, result)| {
            let was_open = outcomes_before
                .and_then(|outcomes| outcomes.slots.get(slot))
                .is_none_or(Option::is_none);
            was_open
                && result
                    .is_some_and(|result| result.outcome == Outcome::Draw && result.reason == key)
        })
    });
    let end_now = outcomes_after.and_then(|outcomes| outcomes.end_tick);
    if end_now == Some(tick) && !drawn {
        let expected = turts_sim::outcome::Stalemate {
            warned: false,
            ..old.clone()
        };
        return if *new == expected {
            Ok(())
        } else {
            Err("the match ended by another rule, but the stalemate clock moved or the warning stayed".into())
        };
    }
    let damaged = events
        .iter()
        .any(|event| damages_a_slot(event, before, state));
    let last = if damaged { tick } else { old.last_damage_tick };
    if new.last_damage_tick != last {
        return Err(format!(
            "tick {tick}: the last damage tick is {}, expected {last} ({})",
            new.last_damage_tick,
            if damaged {
                "a unit of a slot took damage"
            } else {
                "no unit of a slot took damage"
            }
        ));
    }
    let idle = tick
        .checked_sub(last)
        .ok_or("the last damage tick is after the tick")?;
    let due = idle >= old.idle_ticks;
    if drawn {
        if !due {
            return Err(format!(
                "tick {tick}: a stalemate draw after {idle} ticks with no damage, before the limit {}",
                old.idle_ticks
            ));
        }
        if end_now != Some(tick) || new.warned {
            return Err(
                "a stalemate draw must end the match in its tick and leave no warning".into(),
            );
        }
        return Ok(());
    }
    if due {
        return Err(format!(
            "tick {tick}: the stalemate draw is missing: {idle} ticks with no damage reach the limit {}",
            old.idle_ticks
        ));
    }
    let warning = old.warn_ticks > 0 && idle >= old.idle_ticks.saturating_sub(old.warn_ticks);
    if new.warned != warning {
        return Err(format!(
            "tick {tick}: the stalemate warning is {}, expected {warning} ({idle} ticks with no damage)",
            new.warned
        ));
    }
    Ok(())
}
