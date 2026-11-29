//! The events of one tick as one ordered batch (design sections 5 and 14.3).
//!
//! `TickGameEvents` is built in `Collect`, after `CommittedTick`, and is read by a host (the
//! script host of the server). `CommittedTick` does not change. Events of one tick are
//! simultaneous: the order is the category order of the design table, then ascending unit id (or
//! the id of the node, the slot, the timer or the area). The order has no game meaning.

use bevy_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use turts_mod_api::ContentId;

use crate::{
    economy::events::{CommittedTick, EconomyEventKind, RemoveCause},
    outcome::{Outcome, OutcomeReason},
};

/// A fact that the simulation must capture while the unit still exists (design 14.3). A
/// transaction stages it and the commit appends it, so a transaction that fails leaves none.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GameFact {
    Destroyed {
        unit: u32,
        unit_type: String,
        owner: u8,
        cause: RemoveCause,
        killer_unit: Option<u32>,
        killer_slot: Option<u8>,
    },
    ProductionCompleted {
        producer: u32,
        recipe: ContentId,
        output_unit: u32,
        owner: u8,
    },
}

/// The facts of the tick so far. `publish_completed_tick` drains them.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub(crate) struct PendingGameFacts(pub(crate) Vec<GameFact>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DestroyCause {
    /// A game operation or a command removed the unit.
    Removed,
    /// Damage took the last health. `killer_unit` can be absent (a game operation).
    Killed,
    CancelledConstruction,
}

/// One event for a script. A missing unit or slot is `None`. The script host maps it to -1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GameEvent {
    MatchStarted {
        tick: u32,
    },
    UnitSpawned {
        unit: u32,
        unit_type: String,
        owner: u8,
    },
    UnitDestroyed {
        unit: u32,
        unit_type: String,
        owner: u8,
        cause: DestroyCause,
        killer_unit: Option<u32>,
        killer_slot: Option<u8>,
    },
    ProductionCompleted {
        producer: u32,
        recipe: String,
        output_unit: u32,
        owner: u8,
    },
    ConstructionCompleted {
        unit: u32,
        unit_type: String,
        owner: u8,
    },
    ResearchCompleted {
        research: String,
        owner: u8,
    },
    NodeDepleted {
        node: u32,
        node_type: String,
    },
    OutcomeChanged {
        slot: u8,
        outcome: Outcome,
        reason: OutcomeReason,
    },
    Timer {
        id: String,
    },
    AreaEntered {
        area: String,
        unit: u32,
        unit_type: String,
        owner: u8,
    },
    AreaLeft {
        area: String,
        unit: u32,
        unit_type: String,
        owner: u8,
    },
    OperationRefused {
        index: u32,
        tick: u32,
        reason: String,
    },
}

impl GameEvent {
    /// The stable kind name, as the script surface names it.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::MatchStarted { .. } => "match_started",
            Self::UnitSpawned { .. } => "unit_spawned",
            Self::UnitDestroyed { .. } => "unit_destroyed",
            Self::ProductionCompleted { .. } => "production_completed",
            Self::ConstructionCompleted { .. } => "construction_completed",
            Self::ResearchCompleted { .. } => "research_completed",
            Self::NodeDepleted { .. } => "node_depleted",
            Self::OutcomeChanged { .. } => "outcome_changed",
            Self::Timer { .. } => "timer",
            Self::AreaEntered { .. } => "area_entered",
            Self::AreaLeft { .. } => "area_left",
            Self::OperationRefused { .. } => "operation_refused",
        }
    }
}

/// The ordered events of the last committed tick. A new batch replaces the old one.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct TickGameEvents {
    pub tick: u32,
    pub events: Vec<GameEvent>,
}

impl From<RemoveCause> for DestroyCause {
    fn from(cause: RemoveCause) -> Self {
        match cause {
            RemoveCause::Removed => Self::Removed,
            RemoveCause::Killed { .. } | RemoveCause::KilledNoKiller => Self::Killed,
            RemoveCause::CancelledConstruction => Self::CancelledConstruction,
        }
    }
}

/// Build the batch of the tick that `batch` describes. `previous` is the completed world of
/// the tick before. This drains the facts and the trigger fires.
pub(crate) fn build(
    world: &mut World,
    batch: &CommittedTick,
    units: &[crate::world::UnitState],
) -> TickGameEvents {
    // The completed world of the tick before is still in place: read what needs it first.
    let previous = &world.resource::<crate::economy::events::CompletedWorld>().0;
    let mut depleted: Vec<_> = batch
        .nodes
        .iter()
        .filter(|node| node.remaining == 0)
        .filter(|node| {
            previous
                .nodes
                .iter()
                .any(|old| old.id == node.id && old.remaining > 0)
        })
        .map(|node| (node.id.0, node.content_id.to_string()))
        .collect();
    depleted.sort_unstable_by_key(|row| row.0);
    let mut outcome_events = Vec::new();
    if let Some(now) = &batch.match_outcomes {
        let old = previous.match_outcomes.as_ref();
        for (slot, row) in now.slots.iter().enumerate() {
            let before = old.and_then(|old| old.slots.get(slot)).copied().flatten();
            if let Some(row) = row
                && before != Some(*row)
            {
                outcome_events.push(GameEvent::OutcomeChanged {
                    slot: slot as u8,
                    outcome: row.outcome,
                    reason: row.reason,
                });
            }
        }
    }
    let mut events = Vec::new();
    // 1. match_started: the first tick after the start policy admitted the match.
    if world
        .get_resource::<crate::MatchConfig>()
        .is_some_and(|config| config.start_tick == batch.tick)
    {
        events.push(GameEvent::MatchStarted { tick: batch.tick });
    }
    // 2. unit_spawned, by unit id.
    let mut spawned: Vec<_> = batch.spawned.iter().collect();
    spawned.sort_by_key(|state| state.unit_id);
    events.extend(spawned.into_iter().map(|state| GameEvent::UnitSpawned {
        unit: state.unit_id,
        unit_type: state.content_id.clone(),
        owner: state.owner_slot,
    }));
    // 3 and 4. unit_destroyed and production_completed come from the captured facts.
    let facts = std::mem::take(&mut world.resource_mut::<PendingGameFacts>().0);
    let mut destroyed: Vec<GameEvent> = Vec::new();
    let mut produced: Vec<GameEvent> = Vec::new();
    for fact in facts {
        match fact {
            GameFact::Destroyed {
                unit,
                unit_type,
                owner,
                cause,
                killer_unit,
                killer_slot,
            } => destroyed.push(GameEvent::UnitDestroyed {
                unit,
                unit_type,
                owner,
                cause: cause.into(),
                killer_unit,
                killer_slot,
            }),
            GameFact::ProductionCompleted {
                producer,
                recipe,
                output_unit,
                owner,
            } => produced.push(GameEvent::ProductionCompleted {
                producer,
                recipe: recipe.to_string(),
                output_unit,
                owner,
            }),
        }
    }
    destroyed.sort_by_key(|event| match event {
        GameEvent::UnitDestroyed { unit, .. } => *unit,
        _ => 0,
    });
    produced.sort_by_key(|event| match event {
        GameEvent::ProductionCompleted {
            producer,
            output_unit,
            ..
        } => (*producer, *output_unit),
        _ => (0, 0),
    });
    events.extend(destroyed);
    events.extend(produced);
    // 5. construction_completed, by unit id. A site that the same tick removed has no row.
    let mut sites = batch.sites_completed.clone();
    sites.sort_unstable();
    for site in sites {
        if let Some(state) = units.iter().find(|state| state.unit_id == site) {
            events.push(GameEvent::ConstructionCompleted {
                unit: site,
                unit_type: state.content_id.clone(),
                owner: state.owner_slot,
            });
        }
    }
    // 6. research_completed, by station id, then commit order.
    let mut research: Vec<(u32, u64, String, u8)> = batch
        .events
        .iter()
        .filter_map(|event| match &event.kind {
            EconomyEventKind::ResearchCompleted {
                station,
                slot,
                technology,
                ..
            } => Some((*station, event.ordinal, technology.to_string(), *slot)),
            _ => None,
        })
        .collect();
    research.sort_unstable_by_key(|row| (row.0, row.1));
    events.extend(
        research
            .into_iter()
            .map(|(_, _, research, owner)| GameEvent::ResearchCompleted { research, owner }),
    );
    // 7. node_depleted: a node that held something and now holds nothing, by node id.
    events.extend(
        depleted
            .into_iter()
            .map(|(node, node_type)| GameEvent::NodeDepleted { node, node_type }),
    );
    // 8. outcome_changed, by slot.
    events.extend(outcome_events);
    // 9 and 10. timer, area_entered, area_left.
    let fires = world
        .remove_resource::<super::triggers::TriggerFires>()
        .unwrap_or_default();
    events.extend(fires.timers.into_iter().map(|id| GameEvent::Timer { id }));
    events.extend(
        fires
            .entered
            .into_iter()
            .map(|fire| GameEvent::AreaEntered {
                area: fire.area,
                unit: fire.unit,
                unit_type: fire.unit_type,
                owner: fire.owner,
            }),
    );
    events.extend(fires.left.into_iter().map(|fire| GameEvent::AreaLeft {
        area: fire.area,
        unit: fire.unit,
        unit_type: fire.unit_type,
        owner: fire.owner,
    }));
    // 11. operation_refused, by index. The batch that holds it is read in the next tick.
    for result in &world.resource::<super::GameOpResults>().0 {
        if result.tick != batch.tick {
            continue;
        }
        if let Err(refusal) = result.outcome {
            events.push(GameEvent::OperationRefused {
                index: result.index,
                tick: result.tick,
                reason: refusal.as_str().to_owned(),
            });
        }
    }
    TickGameEvents {
        tick: batch.tick,
        events,
    }
}
