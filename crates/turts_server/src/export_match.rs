//! The public match state of one delta (design 6.7.13): the connection of each slot and the
//! outcome of each slot, sent whole on change. A change is a new outcome, or a new connection row
//! (`turts_sim::connections::MatchConnections`, written by `disconnect::watch_connections`).
//! The statistics are not here: they ride `MatchResult` after the end tick (design 6.7.9).
//!
//! This file reads only `CommittedTick` fields (the scan `order_writers.rs`). `MatchState`
//! names slots, never units.

use turts_net_protocol::messages as wire;
use turts_sim::{CommittedTick, WorldView};

pub(super) fn match_state(batch: &CommittedTick, view: &WorldView) -> Option<wire::MatchState> {
    let connections_changed = view
        .connections
        .as_ref()
        .is_some_and(|connections| connections.changed_at == batch.tick);
    (batch.match_outcomes.is_some() || connections_changed).then(|| snapshot_state(view))
}

/// The whole public match state of a completed world view: the `Snapshot` holds it, and a delta
/// carries it whole when either part changed.
pub(super) fn snapshot_state(view: &WorldView) -> wire::MatchState {
    let mut state = view.match_outcomes.as_ref().map(state).unwrap_or_default();
    state.connections = view
        .connections
        .as_ref()
        .map_or_else(Vec::new, |connections| {
            connections
                .rows
                .iter()
                .map(|row| wire::SlotConnection {
                    slot: wire::SlotId(row.slot),
                    connected: row.connected,
                    since_tick: row.since_tick,
                    forfeit_tick: row.forfeit_tick,
                })
                .collect()
        });
    state
}

pub(super) fn state(outcomes: &turts_sim::outcome::MatchOutcomes) -> wire::MatchState {
    use turts_sim::outcome::{Outcome, OutcomeReason};
    wire::MatchState {
        connections: Vec::new(),
        outcomes: outcomes
            .slots
            .iter()
            .map(|result| {
                result.map(|result| wire::SlotOutcome {
                    outcome: match result.outcome {
                        Outcome::Victory => wire::Outcome::Victory,
                        Outcome::Defeat => wire::Outcome::Defeat,
                        Outcome::Draw => wire::Outcome::Draw,
                    },
                    reason: match result.reason {
                        OutcomeReason::KeyUnitsLost => wire::OutcomeReason::KeyUnitsLost,
                        OutcomeReason::OpponentsDefeated => wire::OutcomeReason::OpponentsDefeated,
                        OutcomeReason::Surrendered => wire::OutcomeReason::Surrendered,
                        OutcomeReason::Disconnected => wire::OutcomeReason::Disconnected,
                        OutcomeReason::Scripted(key) => wire::OutcomeReason::Scripted(key),
                        OutcomeReason::ScriptFault => wire::OutcomeReason::ScriptFault,
                    },
                    tick: result.tick,
                })
            })
            .collect(),
    }
}
