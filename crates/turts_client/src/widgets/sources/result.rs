//! Result widgets read the reliable server result. They never infer a winner from units.

use super::SourceContext;
use turts_mod_api::{OutcomeKind, OutcomeReasonKind};
use turts_net_protocol::{Outcome, OutcomeReason};

pub(in crate::widgets) fn value_outcome(context: SourceContext<'_>) -> serde_json::Value {
    context
        .replica
        .outcome()
        .map(|outcome| match outcome {
            Outcome::Victory => "Victory",
            Outcome::Defeat => "Defeat",
            Outcome::Draw => "Draw",
        })
        .map_or(serde_json::Value::Null, |text| serde_json::json!(text))
}

pub(in crate::widgets) fn value_outcome_reason(context: SourceContext<'_>) -> serde_json::Value {
    context
        .replica
        .outcome_reason()
        .map(reason_text)
        .map_or(serde_json::Value::Null, |text| serde_json::json!(text))
}

/// The words of a reason (`Value::OutcomeReason`, and the `Body` of a `Source::MatchSlots` row).
pub(in crate::widgets) fn reason_text(reason: OutcomeReason) -> String {
    match reason {
        OutcomeReason::KeyUnitsLost => "Key units lost".to_owned(),
        OutcomeReason::OpponentsDefeated => "Opponents defeated".to_owned(),
        OutcomeReason::Surrendered => "Surrendered".to_owned(),
        OutcomeReason::Disconnected => "Disconnected".to_owned(),
        OutcomeReason::Scripted(key) => script_key_text(key.as_str()),
        OutcomeReason::ScriptFault => "Script error".to_owned(),
    }
}

/// The words of a script reason key: the key with a capital first letter and spaces for
/// underscores (`hill_held` reads `Hill held`).
pub(in crate::widgets) fn script_key_text(key: &str) -> String {
    let mut text = key.replace('_', " ");
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

pub(in crate::widgets) fn value_match_clock(context: SourceContext<'_>) -> serde_json::Value {
    serde_json::json!(
        f64::from(context.replica.match_clock_ticks()) / f64::from(context.replica.tick_hz.max(1))
    )
}

pub(in crate::widgets) fn predicate_match_over(context: &SourceContext<'_>) -> bool {
    context.replica.own_outcome().is_some()
}

pub(in crate::widgets) fn predicate_outcome_is(
    kind: OutcomeKind,
    context: &SourceContext<'_>,
) -> bool {
    context.replica.outcome()
        == Some(match kind {
            OutcomeKind::Victory => Outcome::Victory,
            OutcomeKind::Defeat => Outcome::Defeat,
            OutcomeKind::Draw => Outcome::Draw,
        })
}

pub(in crate::widgets) fn predicate_outcome_reason_is(
    kind: OutcomeReasonKind,
    context: &SourceContext<'_>,
) -> bool {
    context.replica.outcome_reason()
        == Some(match kind {
            OutcomeReasonKind::KeyUnitsLost => OutcomeReason::KeyUnitsLost,
            OutcomeReasonKind::OpponentsDefeated => OutcomeReason::OpponentsDefeated,
            OutcomeReasonKind::Surrendered => OutcomeReason::Surrendered,
            OutcomeReasonKind::Disconnected => OutcomeReason::Disconnected,
            OutcomeReasonKind::ScriptFault => OutcomeReason::ScriptFault,
        })
}

/// `Predicate::OutcomeScriptKeyIs`: the own slot ended by a script with this reason key.
pub(in crate::widgets) fn predicate_outcome_script_key_is(
    key: &str,
    context: &SourceContext<'_>,
) -> bool {
    matches!(
        context.replica.outcome_reason(),
        Some(OutcomeReason::Scripted(own)) if own.as_str() == key
    )
}
