//! The connection state of the human slots (design 6.7.8, "the connection of each slot").
//!
//! The host (not the simulation) knows which sessions are live, so the host writes this resource
//! (`turts_server::disconnect::watch_connections`). The simulation only carries it: the completed
//! world view holds it, and the per-slot export sends it in `MatchState.connections`. It is public:
//! each client may see whether another human is away. It is not audited state and no rule reads it.

use bevy_ecs::prelude::Resource;

/// One human slot of a match with two or more humans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectionRow {
    pub slot: u8,
    pub connected: bool,
    /// The tick of the last change: the tick the slot went away, or the tick it came back.
    pub since_tick: u32,
    /// The tick at which the host defeats the slot if it is still away. `None` when connected, or
    /// when the slot already has a result.
    pub forfeit_tick: Option<u32>,
}

/// The rows of the human slots, in slot order. Empty in a match with fewer than two humans: a
/// match against the computer has no opponent who can leave.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchConnections {
    pub rows: Vec<ConnectionRow>,
    /// The last tick in which `rows` changed. The delta of that tick carries the match state.
    pub changed_at: u32,
}

impl MatchConnections {
    /// Replace the rows. `changed_at` moves only when the rows differ.
    pub fn set(&mut self, rows: Vec<ConnectionRow>, tick: u32) {
        if self.rows != rows {
            self.rows = rows;
            self.changed_at = tick;
        }
    }
}
