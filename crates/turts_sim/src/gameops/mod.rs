//! Game operations: the engine side of the mod script runtime (design
//! `docs/superpowers/specs/2026-11-29-script-runtime-design.md`, sections 5, 6, 7, 14).
//!
//! A game operation is plain data. A host (the script host of the server, or a test) queues
//! operations in `GameOpQueue`. The system `run_game_ops` applies them in `SimSet::GameOps`,
//! after `Construction` and before `Commands`. Each operation is validated in Rust, applied in
//! one transaction (or in the existing order path), and answered by one `GameOpResult`. A
//! refused operation changes nothing. The engine knows no resource name and no unit name: the
//! operations take content ids from the caller.
//!
//! This module does not know a script language. It does not depend on `turts_script` or on
//! `turts_mod_runtime`.

mod apply;
pub mod events;
mod filter;
pub mod notices;
pub mod triggers;

#[cfg(test)]
mod tests;

use bevy_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use turts_mod_api::ContentId;

pub(crate) use apply::convert_unit;
pub use apply::script_fault;
pub use filter::{AreaShape, UnitFilter};
pub use notices::ObjectiveState;

use crate::{
    command::{CommandResult, RejectReason},
    orders::OrderCommand,
    outcome::Outcome,
};

/// The most operations that one batch (one script call) may hold. More are refused with
/// `over_cap`. This is not a fault.
pub const MAX_OPS_PER_BATCH: usize = 256;
/// The most timers that one match may hold.
pub const MAX_TIMERS: usize = 256;
/// The most areas that one match may hold. The engine tests each area every tick.
pub const MAX_AREAS: usize = 64;
/// The most characters of a message or an objective text.
pub const MAX_TEXT_CHARS: usize = 200;
/// The most characters of a timer, area or objective id.
pub const MAX_ID_CHARS: usize = 64;
/// The most objectives that one slot may hold.
pub const MAX_OBJECTIVES_PER_SLOT: usize = 8;
/// The most units that one filter form or one `change_owner` may touch.
pub const MAX_FILTER_ROWS: usize = 1024;
/// A spawned unit appears at the requested point, or at the nearest free point within this
/// distance (world units).
pub const SPAWN_REACH: f32 = 8.0;
/// The most `spawn_unit` operations that the engine accepts in one tick. The next ones are refused
/// with `too_many_spawns_this_tick`. `server.ron` can lower it; a package cannot raise it.
pub const MAX_SPAWNS_PER_TICK: u32 = 16;
/// The most living units that a script spawned in one match. A spawn over it is refused with
/// `too_many_script_units`. `server.ron` can lower it; a package cannot raise it.
pub const MAX_SCRIPT_UNITS: u32 = 600;
/// The most seconds of a message.
pub const MAX_MESSAGE_SECONDS: u32 = 3600;
/// The text that every slot gets when the script faults too often (design section 8).
pub const SCRIPT_FAULT_MESSAGE: &str = "The game rules stopped: script error";

/// One game operation (design section 7 and 14.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GameOp {
    /// A unit appears as if produced, with no cost.
    SpawnUnit {
        unit_type: ContentId,
        owner: u8,
        pos: [f32; 2],
    },
    RemoveUnit {
        unit: u32,
    },
    /// Damage with no killer. A unit with no health left is destroyed (cause Killed).
    Damage {
        unit: u32,
        amount: u64,
    },
    /// Health up to the maximum of the unit type.
    Heal {
        unit: u32,
        amount: u64,
    },
    /// A positive amount credits the slot. A negative amount debits it, never below zero and
    /// never into a reservation.
    AddBalance {
        slot: u8,
        resource: ContentId,
        amount: i64,
    },
    ChangeOwner {
        units: Vec<u32>,
        slot: u8,
    },
    DamageArea {
        filter: UnitFilter,
        amount: u64,
    },
    RemoveUnits {
        filter: UnitFilter,
    },
    /// An order of one owner slot. The host resolves the order with the same resolver as a
    /// session. The order obeys the fog of the owner (design 14.5).
    Order {
        slot: u8,
        order: Box<OrderCommand>,
    },
    /// An order for each owner slot of the units that match the filter. `order.units` is
    /// ignored.
    OrderUnits {
        filter: UnitFilter,
        order: Box<OrderCommand>,
    },
    SetOutcome {
        slot: u8,
        outcome: Outcome,
        reason: String,
    },
    /// Victory for each participant of the team, Defeat for each other undecided participant.
    /// `reason` is the reason key of the outcomes; `None` gives the key `end_match`.
    EndMatch {
        team: u8,
        #[serde(default)]
        reason: Option<String>,
    },
    EndMatchDraw,
    /// The script stopped for good (three faults). See `outcome::script_fault`.
    ScriptFault,
    SetTimer {
        id: String,
        ticks: u32,
        repeat: bool,
    },
    CancelTimer {
        id: String,
    },
    RegisterArea {
        id: String,
        shape: AreaShape,
    },
    RemoveArea {
        id: String,
    },
    Message {
        slots: Vec<u8>,
        text: String,
        seconds: u32,
    },
    SetObjective {
        slots: Vec<u8>,
        id: String,
        text: String,
        state: ObjectiveState,
    },
}

impl GameOp {
    /// The stable name of the operation, as the script surface names it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::SpawnUnit { .. } => "spawn_unit",
            Self::RemoveUnit { .. } => "remove_unit",
            Self::Damage { .. } => "damage",
            Self::Heal { .. } => "heal",
            Self::AddBalance { .. } => "add_balance",
            Self::ChangeOwner { .. } => "change_owner",
            Self::DamageArea { .. } => "damage_area",
            Self::RemoveUnits { .. } => "remove_units",
            Self::Order { .. } => "order",
            Self::OrderUnits { .. } => "order_units",
            Self::SetOutcome { .. } => "set_outcome",
            Self::EndMatch { .. } => "end_match",
            Self::EndMatchDraw => "end_match_draw",
            Self::ScriptFault => "script_fault",
            Self::SetTimer { .. } => "set_timer",
            Self::CancelTimer { .. } => "cancel_timer",
            Self::RegisterArea { .. } => "register_area",
            Self::RemoveArea { .. } => "remove_area",
            Self::Message { .. } => "message",
            Self::SetObjective { .. } => "set_objective",
        }
    }
}

/// Why an operation was refused. A refusal changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GameOpRefusal {
    OverCap,
    MatchOver,
    UnknownType,
    BadSlot,
    BadPosition,
    NoFreePlace,
    UnknownUnit,
    /// The unit was spawned in this tick. A spawn and a removal of one unit in one tick are
    /// refused (`transaction_m3.rs`, design A19).
    SpawnedThisTick,
    NoHealth,
    UnitBusy,
    AmountOutOfRange,
    UnknownResource,
    Overflow,
    TooManyUnits,
    /// The tick already accepted `MAX_SPAWNS_PER_TICK` spawns (the limit of the match).
    TooManySpawnsThisTick,
    /// The script has `MAX_SCRIPT_UNITS` living units that it spawned (the limit of the match).
    TooManyScriptUnits,
    /// The match has no `Scripted` victory rule: a script cannot decide its outcome.
    NotScripted,
    OutcomeFinal,
    NotParticipant,
    BadReasonKey,
    UnknownTeam,
    TextTooLong,
    TooManyObjectives,
    TooManyTimers,
    TooManyAreas,
    UnknownTimer,
    UnknownArea,
    BadShape,
    BadId,
    EmptyText,
    /// The normal command validation refused the order (design D65).
    Command(RejectReason),
}

impl GameOpRefusal {
    /// The stable name, used in the event `operation_refused`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OverCap => "over_cap",
            Self::MatchOver => "match_over",
            Self::UnknownType => "unknown_type",
            Self::BadSlot => "bad_slot",
            Self::BadPosition => "bad_position",
            Self::NoFreePlace => "no_free_place",
            Self::UnknownUnit => "unknown_unit",
            Self::SpawnedThisTick => "spawned_this_tick",
            Self::NoHealth => "no_health",
            Self::UnitBusy => "unit_busy",
            Self::AmountOutOfRange => "amount_out_of_range",
            Self::UnknownResource => "unknown_resource",
            Self::Overflow => "overflow",
            Self::TooManyUnits => "too_many_units",
            Self::TooManySpawnsThisTick => "too_many_spawns_this_tick",
            Self::TooManyScriptUnits => "too_many_script_units",
            Self::NotScripted => "not_scripted",
            Self::OutcomeFinal => "outcome_final",
            Self::NotParticipant => "not_participant",
            Self::BadReasonKey => "bad_reason_key",
            Self::UnknownTeam => "unknown_team",
            Self::TextTooLong => "text_too_long",
            Self::TooManyObjectives => "too_many_objectives",
            Self::TooManyTimers => "too_many_timers",
            Self::TooManyAreas => "too_many_areas",
            Self::UnknownTimer => "unknown_timer",
            Self::UnknownArea => "unknown_area",
            Self::BadShape => "bad_shape",
            Self::BadId => "bad_id",
            Self::EmptyText => "empty_text",
            Self::Command(reason) => reason.as_str(),
        }
    }
}

/// What an accepted operation did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameOpApplied {
    /// The unit that `spawn_unit` made.
    pub unit: Option<u32>,
    /// The units that a unit, area or filter form changed. 0 for a form with no unit.
    pub affected: u32,
}

/// The answer to one operation. `index` is the place of the operation in its batch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameOpResult {
    pub index: u32,
    pub tick: u32,
    pub outcome: Result<GameOpApplied, GameOpRefusal>,
    /// The command results of an `order` or `order_units`: one for each owner slot. They are
    /// here and never in `CommandResults`, so a script order never merges with the result of a
    /// player command that has the same slot and sequence (design 14.5, A16).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orders: Vec<CommandResult>,
}

/// The limits of the spawns of a script (design 14.14). The engine counts them, so a script cannot
/// load the match with units: each spawn costs a search for a free place and then the cost of the
/// new unit in every tick after it.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptSpawnLimits {
    /// The most accepted `spawn_unit` operations in one tick.
    pub per_tick: u32,
    /// The most living units that the script spawned in the match.
    pub living: u32,
}

impl Default for ScriptSpawnLimits {
    fn default() -> Self {
        Self {
            per_tick: MAX_SPAWNS_PER_TICK,
            living: MAX_SCRIPT_UNITS,
        }
    }
}

impl ScriptSpawnLimits {
    /// The limits of the match for the values of `server.ron`. A value can only lower a limit.
    pub fn lowered(per_tick: Option<u32>, living: Option<u32>) -> Self {
        let default = Self::default();
        Self {
            per_tick: per_tick.map_or(default.per_tick, |value| value.min(default.per_tick)),
            living: living.map_or(default.living, |value| value.min(default.living)),
        }
    }
}

/// What the engine counts for the limits: the units that a script spawned and that still live,
/// and the spawns that the tick accepted.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct ScriptSpawns {
    living: std::collections::BTreeSet<u32>,
    tick: u32,
    accepted_this_tick: u32,
}

/// The operations that wait for `SimSet::GameOps` of the next tick.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct GameOpQueue(pub Vec<GameOp>);

/// The results of the batch that the last `GameOps` step applied. The next step clears them.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct GameOpResults(pub Vec<GameOpResult>);

/// Who made a command. The audit records it. A command of a script is applied in `GameOps` and
/// its result goes to `GameOpResults`. An order that the engine gives with no player input (a
/// start order, a spawn order, the order of a rally on a resource node) has the origin `Engine`:
/// its slot is the owner of the unit and its sequence is 0, so it never replaces the command of
/// a player with the same slot and sequence (`turts_audit` does not ask for a witness).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandOrigin {
    #[default]
    Player,
    Script,
    Engine,
}

impl CommandOrigin {
    pub fn is_player(&self) -> bool {
        *self == Self::Player
    }
}

/// Apply the queued operations. It runs in `SimSet::GameOps`.
pub(crate) fn run_game_ops(world: &mut World) {
    world.resource_mut::<GameOpResults>().0.clear();
    let batch = std::mem::take(&mut world.resource_mut::<GameOpQueue>().0);
    if batch.is_empty() {
        return;
    }
    let tick = world.resource::<crate::world::Tick>().0;
    for (index, op) in batch.into_iter().enumerate() {
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        let result = if index as usize >= MAX_OPS_PER_BATCH {
            GameOpResult {
                index,
                tick,
                outcome: Err(GameOpRefusal::OverCap),
                orders: Vec::new(),
            }
        } else {
            apply::apply(world, index, tick, op)
        };
        world.resource_mut::<GameOpResults>().0.push(result);
    }
}
