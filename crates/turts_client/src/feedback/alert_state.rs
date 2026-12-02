//! State alerts: the supply transitions, a finished construction, a refused order that lacks
//! funds, and an idle gatherer. Each reads the replica of the owner slot. A snapshot sets a
//! baseline: a state that already holds in the first replica is not a start.

use super::*;
use turts_mod_api::AlertDef;

/// A building that was a site in the previous replica and is a finished unit now (API 0.2.4,
/// row H4). The unit of the event is the building.
pub(super) fn construction_complete(
    current: &Replica,
    previous: Option<&Replica>,
    slot: u8,
    _rule: &AlertDef,
    _runtime: &mut FeedbackRuntime,
) -> Vec<u32> {
    let Some(previous) = previous else {
        return Vec::new();
    };
    let mut done: Vec<u32> = current
        .units
        .iter()
        .filter(|(id, unit)| {
            unit.owner_slot == slot && previous.is_site(**id) && !current.is_site(**id)
        })
        .map(|(id, _)| *id)
        .collect();
    done.sort_unstable();
    done
}

pub(super) fn supply_short(
    current: &Replica,
    previous: Option<&Replica>,
    _slot: u8,
    rule: &AlertDef,
    _runtime: &mut FeedbackRuntime,
) -> Vec<u32> {
    let AlertTrigger::SupplyShort(resource) = &rule.trigger else {
        return Vec::new();
    };
    supply_transition(current, previous, resource, true)
}

pub(super) fn supply_restored(
    current: &Replica,
    previous: Option<&Replica>,
    _slot: u8,
    rule: &AlertDef,
    _runtime: &mut FeedbackRuntime,
) -> Vec<u32> {
    let AlertTrigger::SupplyRestored(resource) = &rule.trigger else {
        return Vec::new();
    };
    supply_transition(current, previous, resource, false)
}

fn supply_transition(
    current: &Replica,
    previous: Option<&Replica>,
    resource: &str,
    short: bool,
) -> Vec<u32> {
    let Some(previous) = previous else {
        return Vec::new();
    };
    // Snapshots establish a baseline. A supply alert represents a later accepted transition.
    if current
        .supply(resource, turts_mod_api::SupplySide::Provided)
        .is_none()
        || previous
            .supply(resource, turts_mod_api::SupplySide::Provided)
            .is_none()
        || current.supply_short(resource) != short
        || previous.supply_short(resource) == short
    {
        return Vec::new();
    }
    // Zero identifies an alert for the whole slot, without an arbitrary unit or map position.
    vec![0]
}

/// An own order that the server refused for lack of funds (a refusal `InsufficientBalance` of this
/// frame, see `FeedbackRuntime::funds_refused`), a key or a click on a tile of the build menu that
/// is dim for lack of resources, or an own job or site that waits for the resource (API 0.2.4,
/// row H4). A refusal does not name the resource, so it counts for the rule when the cost of the
/// resource is above what the slot holds now: in the recipe of the tile, or, for a refusal of the
/// server, in a recipe of the refused unit. The unit of the event is the refused unit, or the
/// unit that waits.
pub(super) fn insufficient_funds(
    current: &Replica,
    previous: Option<&Replica>,
    slot: u8,
    content: &crate::content::ClientContent,
    rule: &AlertDef,
    runtime: &mut FeedbackRuntime,
) -> Vec<u32> {
    let AlertTrigger::InsufficientFunds(resource) = &rule.trigger else {
        return Vec::new();
    };
    let available = current
        .economy
        .balances
        .iter()
        .find(|balance| balance.resource == *resource)
        .map(|balance| balance.on_hand.saturating_sub(balance.reserved));
    let mut units = Vec::new();
    for (unit_id, refused_recipe) in &runtime.funds_refused {
        let Some(unit) = current
            .units
            .get(unit_id)
            .filter(|unit| unit.owner_slot == slot)
        else {
            continue;
        };
        let Some(definition) = turts_mod_api::ContentId::parse(&unit.content_id)
            .ok()
            .and_then(|id| content.catalog.units.get(&id))
        else {
            continue;
        };
        let recipes = definition
            .producer
            .iter()
            .flat_map(|producer| producer.recipes.iter())
            .chain(
                definition
                    .constructor
                    .iter()
                    .flat_map(|constructor| constructor.buildings.iter()),
            );
        let short = recipes
            .filter(|id| {
                refused_recipe
                    .as_ref()
                    .is_none_or(|recipe| id.to_string() == *recipe)
            })
            .filter_map(|id| content.catalog.production.get(id))
            .any(|recipe| {
                recipe.costs.iter().any(|cost| {
                    cost.resource.to_string() == *resource
                        && available.is_none_or(|available| cost.amount > available)
                })
            });
        if short {
            units.push(*unit_id);
        }
    }
    // A job or a site that waits for this resource, from the delta before.
    let waiting = |replica: &Replica| -> Vec<u32> {
        let mut waiting = Vec::new();
        for site in replica.sites() {
            if replica.units.get(&site).is_some_and(|unit| unit.owner_slot == slot)
                && replica.site_progress(site).is_some_and(|record| {
                    matches!(&record.state, turts_net_protocol::RecordState::WaitingForFunds(r) if r == resource)
                })
            {
                waiting.push(site);
            }
        }
        for queue in &replica.economy.queues {
            for job in &queue.jobs {
                if replica.units.get(&queue.producer.0).is_some_and(|unit| unit.owner_slot == slot)
                    && replica.job_progress(queue.producer.0, job.id.0).is_some_and(|record| {
                        matches!(&record.state, turts_net_protocol::RecordState::WaitingForFunds(r) if r == resource)
                    })
                {
                    waiting.push(queue.producer.0);
                }
            }
        }
        waiting
    };
    if let Some(previous) = previous {
        let before = waiting(previous);
        units.extend(
            waiting(current)
                .into_iter()
                .filter(|unit| !before.contains(unit)),
        );
    }
    units.sort_unstable();
    units.dedup();
    units
}

/// An own unit with a gatherer capability and no order, for longer than the seconds of the rule
/// (API 0.2.4, row H4). A gatherer that waits is the case of `GathererWaiting`, so a unit with a
/// gather order that is not `Idle` is not idle here.
pub(super) fn gatherer_idle(
    current: &Replica,
    slot: u8,
    content: &crate::content::ClientContent,
    rule: &AlertDef,
    runtime: &mut FeedbackRuntime,
) -> Vec<u32> {
    let AlertTrigger::GathererIdle(seconds) = &rule.trigger else {
        return Vec::new();
    };
    let tick = current.last_applied_tick.unwrap_or_default();
    let mut idle_now = BTreeSet::new();
    let mut units = Vec::new();
    for (&id, unit) in &current.units {
        if unit.owner_slot != slot || current.is_site(id) {
            continue;
        }
        let is_gatherer = turts_mod_api::ContentId::parse(&unit.content_id)
            .ok()
            .and_then(|id| content.catalog.units.get(&id))
            .is_some_and(|definition| definition.gatherer.is_some());
        let no_order = current.unit_orders.get(&id).is_none_or(|record| {
            record.activity == turts_net_protocol::Activity::Idle
                && record.current.is_none()
                && record.queued.is_empty()
        });
        let gathering = current
            .economy
            .orders
            .iter()
            .any(|order| order.unit.0 == id && !matches!(order.stage, GatherStage::Idle));
        if !is_gatherer || !no_order || gathering {
            continue;
        }
        idle_now.insert(id);
        let started = *runtime
            .idle_started
            .entry((rule.id.clone(), id))
            .or_insert(tick);
        let idle_ticks = tick.saturating_sub(started);
        if idle_ticks as f64 / current.tick_hz.max(1) as f64 >= f64::from(*seconds) {
            units.push(id);
        }
    }
    runtime
        .idle_started
        .retain(|(rule_id, unit), _| rule_id != &rule.id || idle_now.contains(unit));
    units
}
