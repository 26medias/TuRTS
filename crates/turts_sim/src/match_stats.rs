//! The match statistics: exact counters of what each slot did (design 6.7.9, decision D-K).
//!
//! The counters are sim state. They are written in one place, `record`, which `publish_completed_tick`
//! calls once for each tick, after the events of the tick are known. Each counter reads an event
//! that already exists (production completed, construction completed, destroyed with its killer
//! slot, delivery credited, cost charged), so no system gets slower and no counter can drift from
//! the events. They are public at the END of the match only: nothing here goes in a delta, a
//! snapshot or the `CommittedTick` (the server sends `MatchResult` after the end tick).
//!
//! Rules, one for each counter:
//!
//! - `units_trained`: a production job that finished with a mobile unit (a unit type with
//!   `movement`). The units that the map starts with, and the units that a script spawns, do not
//!   count.
//! - `structures_completed`: a construction site that completed, and a production job that
//!   finished with a unit type that has no `movement`.
//! - `units_lost` and `structures_lost`: a unit of the slot that damage destroyed (the cause
//!   `Killed`). A removal by an operation or a cancelled construction is not a loss.
//! - `units_destroyed` and `structures_destroyed`: the same destroyed units, counted for the slot
//!   of the killer, when the killer is on another team. Friendly fire counts for no one.
//! - `gathered`: for each `Balance` resource, what the deliveries of gatherers credited to the
//!   slot balance (`Converted.credited`). The free income, the refunds and the credits of a script
//!   do not count.
//! - `spent`: for each `Balance` resource, what the paid work took from the slot balance
//!   (`ProductionStarted` and `ProgressCharged` lines with the source `Slot`). Refunds do not
//!   reduce it: it is what the player paid, as a statistics screen of a shipped RTS shows it.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::economy::events::{CommittedTick, EconomyEventKind, EventSource};
use crate::gameops::events::{DestroyCause, GameEvent};

/// The counters of one slot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotStatistics {
    pub units_trained: u32,
    pub units_lost: u32,
    pub units_destroyed: u32,
    /// API 0.2.27 (G10): units of the neutral owner that this slot killed. They are not in
    /// `units_destroyed` or `structures_destroyed`: a kill of a creature is not a kill of an opponent.
    pub neutral_destroyed: u32,
    pub structures_completed: u32,
    pub structures_lost: u32,
    pub structures_destroyed: u32,
    /// Full content id of a `Balance` resource, and the amount.
    pub gathered: BTreeMap<String, u64>,
    pub spent: BTreeMap<String, u64>,
}

/// The counters of every slot, indexed by slot. A resource of the world (the server path and the
/// headless world both have it).
#[derive(Resource, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchStatistics {
    pub slots: Vec<SlotStatistics>,
}

impl Default for MatchStatistics {
    fn default() -> Self {
        Self {
            slots: vec![SlotStatistics::default(); usize::from(crate::slots::SLOT_COUNT)],
        }
    }
}

impl MatchStatistics {
    fn slot(&mut self, slot: u8) -> Option<&mut SlotStatistics> {
        self.slots.get_mut(usize::from(slot))
    }
}

fn add(map: &mut BTreeMap<String, u64>, resource: &str, amount: u64) {
    let total = map.entry(resource.to_owned()).or_insert(0);
    *total = total.saturating_add(amount);
}

fn is_mobile(types: &crate::registry::UnitTypes, content_id: &str) -> bool {
    types
        .find(content_id)
        .and_then(|id| types.get(id))
        .is_some_and(|entry| entry.movement.is_some())
}

fn team(config: Option<&crate::MatchConfig>, slot: u8) -> u8 {
    config
        .and_then(|config| config.teams.get(usize::from(slot)).copied())
        .unwrap_or(slot)
}

/// Count the cost that a site took from slot balances at its placement (the one payment that no
/// event records).
pub(crate) fn note_spent(world: &mut World, lines: &[crate::economy::ledger::ReservationLine]) {
    let Some(mut stats) = world.get_resource_mut::<MatchStatistics>() else {
        return;
    };
    for line in lines {
        if let crate::economy::ledger::Endpoint::Slot(slot) = line.endpoint
            && let Some(row) = stats.slot(slot)
        {
            add(&mut row.spent, &line.resource.to_string(), line.amount);
        }
    }
}

/// Count the events of one published tick. `events` is the script event batch of the tick (the
/// destroyed facts with their killer slots, the production completions), `batch` is the committed
/// tick (the deliveries, the charges, the completed sites).
pub(crate) fn record(world: &mut World, batch: &CommittedTick, events: &[GameEvent]) {
    let Some(mut stats) = world.remove_resource::<MatchStatistics>() else {
        return;
    };
    let types = world.get_resource::<crate::registry::UnitTypes>();
    let config = world.get_resource::<crate::MatchConfig>();
    let mobile = |content_id: &str| types.is_some_and(|types| is_mobile(types, content_id));
    for event in events {
        match event {
            GameEvent::UnitDestroyed {
                unit_type,
                owner,
                cause: DestroyCause::Killed,
                killer_slot,
                ..
            } => {
                let unit = mobile(unit_type);
                if let Some(row) = stats.slot(*owner) {
                    if unit {
                        row.units_lost += 1;
                    } else {
                        row.structures_lost += 1;
                    }
                }
                if let Some(killer) = killer_slot
                    && crate::neutral::is_neutral_owner(*owner)
                    && let Some(row) = stats.slot(*killer)
                {
                    row.neutral_destroyed += 1;
                } else if let Some(killer) = killer_slot
                    && team(config, *killer) != team(config, *owner)
                    && let Some(row) = stats.slot(*killer)
                {
                    if unit {
                        row.units_destroyed += 1;
                    } else {
                        row.structures_destroyed += 1;
                    }
                }
            }
            GameEvent::ProductionCompleted {
                output_unit, owner, ..
            } => {
                let output = batch
                    .spawned
                    .iter()
                    .find(|state| state.unit_id == *output_unit);
                if let (Some(output), Some(row)) = (output, stats.slot(*owner)) {
                    if mobile(&output.content_id) {
                        row.units_trained += 1;
                    } else {
                        row.structures_completed += 1;
                    }
                }
            }
            GameEvent::ConstructionCompleted { owner, .. } => {
                if let Some(row) = stats.slot(*owner) {
                    row.structures_completed += 1;
                }
            }
            _ => {}
        }
    }
    for event in &batch.events {
        match &event.kind {
            EconomyEventKind::Converted {
                balance, credited, ..
            } => {
                if let Some(row) = stats.slot(event.owner_slot) {
                    add(&mut row.gathered, &balance.to_string(), *credited);
                }
            }
            EconomyEventKind::ProductionStarted { charged, .. }
            | EconomyEventKind::ProgressCharged { charged, .. } => {
                for line in charged {
                    if let EventSource::Slot(slot) = line.source
                        && let Some(row) = stats.slot(slot)
                    {
                        add(&mut row.spent, &line.resource.to_string(), line.amount);
                    }
                }
            }
            _ => {}
        }
    }
    world.insert_resource(stats);
}
