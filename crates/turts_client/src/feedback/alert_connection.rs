//! The alert triggers `SlotDisconnected` and `SlotReconnected` (API 0.2.4, row H4): another human
//! of the match lost the connection, or came back. They read `MatchState.connections`, which the
//! server fills only in a match of two or more humans, so a match against the computer raises
//! nothing. The event is for the whole slot: the unit of the event is 0 (like the supply alerts).
//!
//! A rule with `kind: Event` raises one alert at the start (the first replica that shows the
//! change). A rule with `kind: State` holds while the slot is away, so its row stays on the list
//! until the player comes back (then `clear_after` seconds).

use super::*;
use turts_mod_api::{AlertDef, AlertKind};

pub(super) fn slot_disconnected(
    current: &Replica,
    previous: Option<&Replica>,
    _slot: u8,
    rule: &AlertDef,
    _runtime: &mut FeedbackRuntime,
) -> Vec<u32> {
    let away_now = !current.away_slots().is_empty();
    if rule.kind == AlertKind::State {
        return if away_now { vec![0] } else { Vec::new() };
    }
    let Some(previous) = previous else {
        return Vec::new();
    };
    if away_now && previous.away_slots().is_empty() {
        vec![0]
    } else {
        Vec::new()
    }
}

pub(super) fn slot_reconnected(
    current: &Replica,
    previous: Option<&Replica>,
    _slot: u8,
    _rule: &AlertDef,
    _runtime: &mut FeedbackRuntime,
) -> Vec<u32> {
    let Some(previous) = previous else {
        return Vec::new();
    };
    // A slot that was away and now has a connected row: it came back. A forfeited slot stays away.
    let back = previous.away_slots().iter().any(|(slot, _)| {
        current
            .match_state()
            .connections
            .iter()
            .any(|row| row.slot.0 == *slot && row.connected)
    });
    if back { vec![0] } else { Vec::new() }
}
