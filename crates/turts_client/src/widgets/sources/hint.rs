//! The hint line (API 0.2.4, row H14; design 7.8). The engine of the rule is
//! `turts_interaction::hints::Engine`; this file gives it the facts of the replica and the interface,
//! keeps its state for the match, and gives the widgets the line that shows (`Value::Hint`,
//! `Predicate::HintShown`).

use super::SourceContext;
use crate::{content::ClientContent, replica::Replica};
use bevy::prelude::Resource;
use turts_interaction::hints::{Engine, Facts, Job, OwnUnit, Shown};
use turts_mod_api::{HintTarget, InterfaceDef, OwnUnitState};
use turts_net_protocol::OrderTarget;

/// What the sources read from the hint engine: the line that shows now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feed {
    pub shown: Option<Shown>,
}

/// The hint part of the feed from the core. The core holds no hint state (see
/// `turts_interaction::hints`), so it gives an empty feed.
pub(in crate::widgets) fn feed(_core: Option<&turts_interaction::Core>) -> Feed {
    Feed::default()
}

/// The engine and its facts for the match in progress.
#[derive(Resource, Default)]
pub(in crate::widgets) struct HintEngine {
    engine: Engine,
    facts: Facts,
    facts_tick: Option<u32>,
    facts_selection: Vec<u32>,
    match_id: Option<u64>,
}

/// Run one update of the hint engine and return the line that shows. The facts are rebuilt once
/// for each applied tick and each selection, not for each frame.
#[allow(clippy::too_many_arguments)]
pub(in crate::widgets) fn update(
    state: &mut HintEngine,
    match_id: u64,
    interface: &InterfaceDef,
    replica: &Replica,
    content: &ClientContent,
    selection: &[u32],
    owner_slot: u8,
    now_secs: f64,
) -> Feed {
    if state.match_id != Some(match_id) {
        *state = HintEngine {
            match_id: Some(match_id),
            ..Default::default()
        };
    }
    if interface.hints.is_empty() {
        return Feed::default();
    }
    if state.facts_tick != replica.last_applied_tick || state.facts_selection != selection {
        state.facts = observe(replica, content, selection, owner_slot);
        state.facts_tick = replica.last_applied_tick;
        state.facts_selection = selection.to_vec();
    }
    Feed {
        shown: state
            .engine
            .update(
                &interface.hints,
                interface.hint_fallback.as_deref(),
                &state.facts,
                now_secs,
            )
            .cloned(),
    }
}

/// The facts of the hint conditions from the replica of the owner slot.
pub(in crate::widgets) fn observe(
    replica: &Replica,
    content: &ClientContent,
    selection: &[u32],
    owner_slot: u8,
) -> Facts {
    let tick = replica.last_applied_tick.unwrap_or_default();
    let tick_hz = f64::from(replica.tick_hz.max(1));
    let held_secs = |record: Option<&turts_net_protocol::RateRecord>| {
        record
            .filter(|record| record.held)
            .map(|record| f64::from(tick.saturating_sub(record.held_since_tick)) / tick_hz)
    };
    let output_of = |recipe: &str| {
        turts_mod_api::ContentId::parse(recipe)
            .ok()
            .and_then(|id| content.catalog.production.get(&id))
            .map(|production| production.output_unit.to_string())
    };
    let mut facts = Facts {
        match_started: replica.last_applied_tick.is_some(),
        slot_options: replica.slot_option_pairs(),
        ..Default::default()
    };
    for (&id, unit) in replica
        .units
        .iter()
        .filter(|(_, unit)| unit.owner_slot == owner_slot)
    {
        let site = replica.is_site(id);
        facts.own_units.push(OwnUnit {
            content: unit.content_id.clone(),
            state: if site {
                OwnUnitState::Site
            } else {
                OwnUnitState::Complete
            },
        });
        if site && let Some(production) = replica.site_production(id) {
            facts.jobs.push(Job {
                production: production.to_owned(),
                held_secs: held_secs(replica.site_progress(id)),
            });
        }
        for held in replica.construction_queue(id) {
            facts.jobs.push(Job {
                production: held.content.clone(),
                held_secs: None,
            });
            if let Some(output) = output_of(&held.content) {
                facts.own_units.push(OwnUnit {
                    content: output,
                    state: OwnUnitState::Pending,
                });
            }
        }
    }
    for queue in &replica.economy.queues {
        if replica
            .units
            .get(&queue.producer.0)
            .is_none_or(|unit| unit.owner_slot != owner_slot)
        {
            continue;
        }
        for job in &queue.jobs {
            facts.jobs.push(Job {
                production: job.recipe.clone(),
                held_secs: held_secs(replica.job_progress(queue.producer.0, job.id.0)),
            });
        }
    }
    for (&id, record) in &replica.unit_orders {
        let Some(unit) = replica
            .units
            .get(&id)
            .filter(|unit| unit.owner_slot == owner_slot)
        else {
            continue;
        };
        if record.rally.is_some() {
            facts.rallies.insert(unit.content_id.clone());
        }
        for summary in record.current.iter().chain(record.queued.iter()) {
            let target = match &summary.target {
                OrderTarget::Point(_) => HintTarget::Point,
                OrderTarget::Unit(_) | OrderTarget::Node(_) => HintTarget::Unit,
                OrderTarget::ContentAtPoint {
                    content: recipe, ..
                } => {
                    if let Some(output) = output_of(recipe) {
                        facts.own_units.push(OwnUnit {
                            content: output,
                            state: OwnUnitState::Pending,
                        });
                    }
                    HintTarget::Point
                }
                _ => HintTarget::Any,
            };
            facts.orders.push((summary.order.clone(), target));
        }
    }
    for resource in content.catalog.resources.keys() {
        let name = resource.to_string();
        if replica.supply_short(&name) {
            facts.supply_short.insert(name);
        }
    }
    for id in selection {
        if let Some(unit) = replica
            .units
            .get(id)
            .filter(|unit| unit.owner_slot == owner_slot)
        {
            facts.selected.insert(unit.content_id.clone());
        }
    }
    facts
}

pub(in crate::widgets) fn value_hint(context: SourceContext<'_>) -> serde_json::Value {
    context
        .core
        .hint
        .shown
        .as_ref()
        .map_or(serde_json::Value::Null, |shown| {
            serde_json::Value::String(shown.text.clone())
        })
}

pub(in crate::widgets) fn predicate_hint_shown(context: &SourceContext<'_>) -> bool {
    context.core.hint.shown.is_some()
}
