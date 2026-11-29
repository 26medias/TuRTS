//! `Value::Connection` and `Predicate::SlotAway` (API 0.2.4, row H7; API 0.2.24). They read the
//! connection rows of `MatchState`, which the server fills only in a match of two or more humans:
//! a match against the computer has no row, so nothing is ever away.

use super::SourceContext;

/// The whole seconds that are left before the host defeats the away human player, `null` when nobody
/// is away or the slot is already defeated.
pub(in crate::widgets) fn value_connection(context: SourceContext<'_>) -> serde_json::Value {
    context
        .replica
        .away_seconds_left()
        .map_or(serde_json::Value::Null, |secs| serde_json::json!(secs))
}

/// True while another human is away and not yet defeated.
pub(in crate::widgets) fn predicate_slot_away(context: &SourceContext<'_>) -> bool {
    context
        .replica
        .away_slots()
        .iter()
        .any(|(_, forfeit)| forfeit.is_some())
}
