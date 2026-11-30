//! API 0.2.31: research effects (`StatModifier`) in the audit.
//!
//! The engine changes 12 stats of a slot when it finishes a technology (`turts_sim::economy::stats`).
//! The audit follows the research and stays independent of the engine:
//!
//! - It never reads the stat table of the engine. It builds its own table of each slot from two
//!   things only: the technologies of the catalog record of the log, and the set of finished
//!   technologies of the slot. The set is checked here, record by record: it grows only by a
//!   `ResearchCompleted` event that the audit has checked (the station is a unit of the slot, the
//!   technology is in its list, the prerequisites hold, the job is the head of its queue and ends).
//! - It shares one thing with the engine: the pure arithmetic of `turts_mod_api::stats::StatTable`
//!   (additions first, then the summed percents, one rounding, the floor of the stat). The audit does
//!   not call the code of the engine that uses the table (`turts_sim::economy::stats`).
//! - Each rule reads the table of the state in which the engine used it: the state before the
//!   operation. A technology that completes in an operation is not in the table of the operations
//!   before it, and is in the table of the next one. The order of the systems of a tick (`SimSet`)
//!   is the order of the operations: commands, income, orders, movement and gather (old value in the
//!   tick of a completion), then the production step (it completes the research first, then the
//!   producers), then acquire, repair and combat (new value). The time and the cost of a job are
//!   fixed when a command queues it, so a job queued in the tick of a completion keeps the old ones.
//!
//! | Stat | Rule | Where |
//! | --- | --- | --- |
//! | `MoveSpeed` | no unit moves more than its speed in one tick; a slowed unit moves at most its share | `replay.rs` (movement), `combat_rules.rs` |
//! | `SightRadius` | the sources of the Start basis have the radius of their owner | `sight.rs` |
//! | `MaxHealth` | a new unit has the maximum; a research moves the health; a repair, a heal and a field stop at the maximum; a site ramps to it | here, `paid.rs`, `script.rs`, `combat_rules.rs` |
//! | `WeaponRange` | a shot is fired from inside the range; a conversion needs the target in the range | `combat_rules.rs` |
//! | `WeaponCooldown` | after a shot the weapon waits the cooldown of its owner | `combat_rules.rs` |
//! | `ProductionTime` | a new job (a production job or a site) has the duration of its producer | `replay.rs` (Produce, Construct) |
//! | `RecipeCost` | a new job charges the cost of its producer; a refusal for funds uses it | `replay.rs` |
//! | `SupplyProvided` | the supply totals are the sum of the units of each owner | `replay.rs` (`validate_operating_state`) |
//! | `BuildRadius` | a site is inside the build area of a unit of its slot | `replay.rs` |
//! | `GatherRate` | the budget of a gather tick and the carry of the rate | here |
//! | `CarryAmount` | the capacity of a new unit; a research or a change of owner moves it; nothing else does | here |
//! | `RepairRate` | a repair heals the rate of its source | `paid.rs` |
//!
//! A stat that the audit checks by an upper bound (the speed of a move, the range of a shot) cannot
//! find an engine that gives less than the table.

use crate::ContentText;
use std::collections::{BTreeMap, BTreeSet};

use turts_mod_api::{ContentId, PaymentPolicy, ResolvedEffect, StatKind, stats::StatTable};
use turts_sim::economy::gather::GatherStage;
use turts_sim::economy::views::{CatalogRecipeAudit, CatalogUnitAudit};
use turts_sim::economy::views_m3::CatalogEffectAudit;
use turts_sim::{AuditState, CostView, EconomyEventKind, OperationAudit};

use crate::EconomyLogRecord;

/// The registry bound of a speed (`turts_sim::registry::MAX_SPEED`): research never takes a speed above it.
pub(crate) const MAX_SPEED: f32 = 100.0;

/// The stat table of each slot, derived from one audited state.
pub(crate) struct Tables {
    tables: BTreeMap<u8, StatTable>,
}

impl Tables {
    /// The tables of the finished technologies that `state` lists. Empty (and cheap) when no
    /// technology is finished.
    pub(crate) fn of(state: &AuditState) -> Self {
        let mut tables = BTreeMap::new();
        let Some(catalog) = &state.catalog else {
            return Self { tables };
        };
        if state.research.is_empty() {
            return Self { tables };
        }
        let mut effects: BTreeMap<u8, Vec<ResolvedEffect>> = BTreeMap::new();
        for row in &state.research {
            let Some(technology) = catalog
                .technologies
                .iter()
                .find(|technology| technology.id == row.technology)
            else {
                continue;
            };
            for effect in &technology.effects {
                if let CatalogEffectAudit::StatModifier {
                    stat,
                    unit,
                    recipe,
                    resource,
                    op,
                } = effect
                {
                    effects
                        .entry(row.slot)
                        .or_default()
                        .push(ResolvedEffect::StatModifier {
                            stat: *stat,
                            unit: unit.clone(),
                            recipe: recipe.clone(),
                            resource: resource.clone(),
                            op: *op,
                        });
                }
            }
        }
        for (slot, rows) in effects {
            tables.insert(slot, StatTable::from_effects(rows.iter()));
        }
        Self { tables }
    }

    fn table(&self, slot: u8) -> Option<&StatTable> {
        self.tables.get(&slot)
    }

    /// True when the table of `slot` differs from the table of `other` (the engine moves the units of
    /// a slot only when its table changes).
    pub(crate) fn changed(&self, other: &Tables, slot: u8) -> bool {
        self.tables.get(&slot) != other.tables.get(&slot)
    }

    /// A whole-number stat of a unit type of a slot.
    pub(crate) fn u64(
        &self,
        slot: u8,
        stat: StatKind,
        unit: &str,
        recipe: Option<&str>,
        resource: Option<&str>,
        base: u64,
    ) -> u64 {
        self.table(slot).map_or(base, |table| {
            table.apply_u64(stat, unit, recipe, resource, base)
        })
    }

    /// A length stat (`f32`) of a unit type of a slot.
    pub(crate) fn f32(&self, slot: u8, stat: StatKind, unit: &str, base: f32) -> f32 {
        self.table(slot)
            .map_or(base, |table| table.apply_f32(stat, unit, base))
    }

    /// The cost lines that a producer of `slot` (a unit type, `producer`) pays for `recipe` now. A
    /// recipe that pays over time keeps its authored cost; a line that falls to 0 is dropped.
    pub(crate) fn recipe_costs(
        &self,
        slot: u8,
        producer: &str,
        recipe: &CatalogRecipeAudit,
    ) -> Vec<CostView> {
        let Some(table) = self
            .table(slot)
            .filter(|table| table.has_stat(StatKind::RecipeCost))
        else {
            return recipe.costs.clone();
        };
        if recipe.payment == PaymentPolicy::ChargeOverTime {
            return recipe.costs.clone();
        }
        let recipe_id = recipe.id.to_string();
        recipe
            .costs
            .iter()
            .filter_map(|cost| {
                let amount = table.apply_u64(
                    StatKind::RecipeCost,
                    producer,
                    Some(&recipe_id),
                    Some(&cost.resource.to_string()),
                    cost.amount,
                );
                (amount > 0).then(|| CostView {
                    amount,
                    ..cost.clone()
                })
            })
            .collect()
    }

    /// The duration, in ticks, of a job of `recipe` that a producer of `slot` queues now.
    /// `base_ticks` is the authored duration in ticks.
    pub(crate) fn recipe_ticks(
        &self,
        slot: u8,
        producer: &str,
        recipe: &CatalogRecipeAudit,
        base_ticks: u64,
        tick_hz: u32,
    ) -> u64 {
        let Some(table) = self
            .table(slot)
            .filter(|table| table.has_stat(StatKind::ProductionTime))
        else {
            return base_ticks;
        };
        let ms = table.apply_u64(
            StatKind::ProductionTime,
            producer,
            Some(&recipe.id.to_string()),
            None,
            recipe.duration_ms,
        );
        if ms == recipe.duration_ms {
            return base_ticks;
        }
        // The ceiling of ms x hz / 1000, never below 1 tick.
        let ticks = (u128::from(ms) * u128::from(tick_hz)).div_ceil(1000);
        u64::try_from(ticks).map_or(base_ticks, |ticks| ticks.max(1))
    }
}

/// The owner, the content id and the catalog row of a unit of `state`.
pub(crate) fn unit_info(state: &AuditState, unit: u32) -> Option<(u8, &str, &CatalogUnitAudit)> {
    let raw = state.raw_units.iter().find(|row| row.unit_id == unit)?;
    let content = state
        .unit_types
        .iter()
        .find(|kind| kind.type_id == raw.unit_type)?
        .content_id
        .as_str();
    let definition = state
        .catalog
        .as_ref()?
        .units
        .iter()
        .find(|definition| definition.id.is_text(content))?;
    Some((raw.owner_slot, content, definition))
}

/// The duration, in ticks, of a job of `recipe` that `producer` queues in `state` (a unit recipe;
/// any other job keeps `base`).
pub(crate) fn job_ticks(state: &AuditState, producer: u32, recipe: &ContentId, base: u64) -> u64 {
    let (Some((owner, content, _)), Some(hz)) = (
        unit_info(state, producer),
        state.tick_hz.filter(|hz| *hz > 0),
    ) else {
        return base;
    };
    let Some(row) = state
        .catalog
        .as_ref()
        .and_then(|catalog| catalog.recipes.iter().find(|row| row.id == *recipe))
    else {
        return base;
    };
    Tables::of(state).recipe_ticks(owner, content, row, base, u32::from(hz))
}

/// The cost lines that `producer` pays in `state` for `recipe`.
pub(crate) fn job_costs(
    state: &AuditState,
    producer: u32,
    recipe: &CatalogRecipeAudit,
) -> Vec<CostView> {
    unit_info(state, producer).map_or_else(
        || recipe.costs.clone(),
        |(owner, content, _)| Tables::of(state).recipe_costs(owner, content, recipe),
    )
}

/// The maximum health that the owner of `unit` has now, from the base maximum `base`.
pub(crate) fn max_health(tables: &Tables, state: &AuditState, unit: u32, base: u64) -> u64 {
    unit_info(state, unit).map_or(base, |(owner, content, _)| {
        tables.u64(owner, StatKind::MaxHealth, content, None, None, base)
    })
}

/// The health of a unit when its owner changes from `from` to `to` (the rule of a change of table:
/// the health moves by the change of the maximum, never above the new maximum, never below 1).
pub(crate) fn retuned_health(
    tables: &Tables,
    from: u8,
    to: u8,
    content: &str,
    base_max: u64,
    current: u64,
) -> u64 {
    let before = tables.u64(from, StatKind::MaxHealth, content, None, None, base_max);
    let after = tables.u64(to, StatKind::MaxHealth, content, None, None, base_max);
    retune(before, after, current)
}

fn retune(before: u64, after: u64, current: u64) -> u64 {
    if before == after || current == 0 {
        current
    } else if after > before {
        current.saturating_add(after - before).min(after)
    } else {
        current.min(after).max(1)
    }
}

fn research_set(state: &AuditState) -> BTreeSet<(u8, &ContentId)> {
    state
        .research
        .iter()
        .map(|row| (row.slot, &row.technology))
        .collect()
}

/// Check one record. `previous` is the state that the earlier records left.
pub(crate) fn observe(record: &EconomyLogRecord, previous: &AuditState) -> Result<(), String> {
    match record {
        EconomyLogRecord::Operation(operation) => {
            if research_set(&operation.before) != research_set(previous) {
                return Err(format!(
                    "operation {} starts with a set of finished technologies that differs from the state before it",
                    operation.operation_id
                ));
            }
            validate_operation(operation)
        }
        EconomyLogRecord::Tick { state, .. } => {
            if research_set(state) != research_set(previous) {
                return Err(format!(
                    "tick {} changed the set of finished technologies outside an operation",
                    state.economy.tick
                ));
            }
            Ok(())
        }
        EconomyLogRecord::CommandBoundary(command) => {
            if research_set(&command.after) != research_set(&command.before) {
                return Err("a command changed the set of finished technologies".into());
            }
            Ok(())
        }
        EconomyLogRecord::Admission { before, after, .. } => {
            if research_set(before) != research_set(after) {
                return Err("an admission changed the set of finished technologies".into());
            }
            Ok(())
        }
        EconomyLogRecord::Initial(_)
        | EconomyLogRecord::Actor(_)
        | EconomyLogRecord::Claim { .. } => Ok(()),
    }
}

fn validate_operation(operation: &OperationAudit) -> Result<(), String> {
    let (before, after) = (&operation.before, &operation.after);
    let finished = validate_completions(operation)?;
    // Nothing else adds a technology, and nothing removes one.
    let mut expected = research_set(before);
    expected.extend(
        finished
            .iter()
            .map(|(slot, technology)| (*slot, technology)),
    );
    if research_set(after) != expected {
        return Err(format!(
            "operation {} changed the set of finished technologies without a ResearchCompleted event",
            operation.operation_id
        ));
    }
    let Some(catalog) = &before.catalog else {
        return Ok(());
    };
    let has_stats = catalog.technologies.iter().any(|technology| {
        technology
            .effects
            .iter()
            .any(|effect| matches!(effect, CatalogEffectAudit::StatModifier { .. }))
    });
    if !has_stats {
        return Ok(());
    }
    let (old, new) = (Tables::of(before), Tables::of(after));
    let touched: BTreeSet<u8> = finished
        .iter()
        .map(|(slot, _)| *slot)
        .filter(|slot| old.changed(&new, *slot))
        .collect();
    let converted: BTreeMap<u32, (u8, u8)> = operation
        .events
        .iter()
        .filter_map(|event| match &event.kind {
            EconomyEventKind::UnitConverted { unit, from, to, .. }
            | EconomyEventKind::ScriptOwnerChanged { unit, from, to } => {
                Some((*unit, (*from, *to)))
            }
            _ => None,
        })
        .collect();
    validate_health(operation, &old, &new, &touched, &converted)?;
    validate_capacity(operation, &old, &new, &touched, &converted)?;
    validate_gather(operation, &old)?;
    Ok(())
}

/// The `ResearchCompleted` events of the operation, each checked against the state before.
fn validate_completions(operation: &OperationAudit) -> Result<Vec<(u8, ContentId)>, String> {
    let before = &operation.before;
    let mut finished = Vec::new();
    for event in &operation.events {
        let EconomyEventKind::ResearchCompleted {
            station,
            job,
            slot,
            technology,
        } = &event.kind
        else {
            continue;
        };
        let fail = |why: &str| {
            Err(format!(
                "research of {technology} completed by station {station} for slot {slot}: {why}"
            ))
        };
        let Some((owner, _, definition)) = unit_info(before, *station) else {
            return fail("the station is not a unit");
        };
        if owner != *slot || event.owner_slot != *slot {
            return fail("the station belongs to another slot");
        }
        let Some((listed, _)) = &definition.research else {
            return fail("the unit is not a research station");
        };
        let Some(definition) = before.catalog.as_ref().and_then(|catalog| {
            catalog
                .technologies
                .iter()
                .find(|definition| definition.id == *technology)
        }) else {
            return fail("the technology is not in the catalog");
        };
        if !listed.contains(technology) {
            return fail("the station does not list the technology");
        }
        let held = |id: &ContentId| {
            before
                .research
                .iter()
                .any(|row| row.slot == *slot && row.technology == *id)
                || finished
                    .iter()
                    .any(|(done, row): &(u8, ContentId)| done == slot && row == id)
        };
        if held(technology) {
            return fail("the slot had finished it already");
        }
        if definition.prerequisites.iter().any(|row| !held(row)) {
            return fail("a prerequisite is not finished");
        }
        let head = before
            .raw_queues
            .iter()
            .find(|queue| queue.producer == *station)
            .and_then(|queue| queue.jobs.first());
        if head.is_none_or(|head| head.id != *job || head.recipe != *technology) {
            return fail("the job is not the head of the queue of the station");
        }
        if operation
            .after
            .raw_queues
            .iter()
            .any(|queue| queue.producer == *station && queue.jobs.iter().any(|row| row.id == *job))
        {
            return fail("the job is still in the queue");
        }
        finished.push((*slot, technology.clone()));
    }
    Ok(finished)
}

fn base_health(definition: &CatalogUnitAudit) -> Option<u64> {
    definition.health_max
}

/// `MaxHealth`: the health rows of an operation that finishes a technology or converts a unit, and
/// the health of a new unit.
fn validate_health(
    operation: &OperationAudit,
    old: &Tables,
    new: &Tables,
    touched: &BTreeSet<u8>,
    converted: &BTreeMap<u32, (u8, u8)>,
) -> Result<(), String> {
    let (before, after) = (&operation.before, &operation.after);
    let research_op = !touched.is_empty();
    let conversion_op = operation
        .events
        .iter()
        .any(|event| matches!(event.kind, EconomyEventKind::UnitConverted { .. }));
    for row in &after.raw_healths {
        let previous = before.raw_healths.iter().find(|old| old.unit == row.unit);
        let Some((owner, content, definition)) = unit_info(after, row.unit) else {
            continue;
        };
        let Some(base) = base_health(definition) else {
            continue;
        };
        let site = after.economy.construction.sites.contains_key(&row.unit);
        let Some(previous) = previous else {
            // A new unit has the maximum of its owner (a site ramps up: `validate_site_health`).
            if !site && !before.economy.construction.sites.contains_key(&row.unit) {
                let want = old.u64(owner, StatKind::MaxHealth, content, None, None, base);
                if row.current != want {
                    return Err(format!(
                        "new unit {} ({content}) of slot {owner} has health {} but its maximum is {want}",
                        row.unit, row.current
                    ));
                }
            }
            continue;
        };
        if site {
            continue;
        }
        let want = if research_op && touched.contains(&owner) {
            let before_max = old.u64(owner, StatKind::MaxHealth, content, None, None, base);
            let after_max = new.u64(owner, StatKind::MaxHealth, content, None, None, base);
            retune(before_max, after_max, previous.current)
        } else if conversion_op && let Some((from, to)) = converted.get(&row.unit) {
            retuned_health(old, *from, *to, content, base, previous.current)
        } else {
            continue;
        };
        if row.current != want {
            return Err(format!(
                "unit {} ({content}) of slot {owner} has health {} after a change of its table; the rule gives {want} (before: {})",
                row.unit, row.current, previous.current
            ));
        }
    }
    Ok(())
}

/// `CarryAmount`: the capacity of a new inventory, and every change of a capacity.
fn validate_capacity(
    operation: &OperationAudit,
    old: &Tables,
    new: &Tables,
    touched: &BTreeSet<u8>,
    converted: &BTreeMap<u32, (u8, u8)>,
) -> Result<(), String> {
    let (before, after) = (&operation.before, &operation.after);
    for row in &after.raw_inventories {
        let Some((owner, content, definition)) = unit_info(after, row.unit) else {
            continue;
        };
        let Some((base, _)) = &definition.inventory else {
            continue;
        };
        let previous = before
            .raw_inventories
            .iter()
            .find(|old| old.unit == row.unit);
        let want = match previous {
            // A new inventory (a new unit, or a finished building) has the capacity of its owner.
            None => old.u64(owner, StatKind::CarryAmount, content, None, None, *base),
            Some(previous) => {
                if touched.contains(&owner) || converted.contains_key(&row.unit) {
                    // A change of table moves the capacity, never below what the inventory holds.
                    let used: u64 = before
                        .economy
                        .inventories
                        .iter()
                        .find(|inventory| inventory.unit == row.unit)
                        .map_or(0, |inventory| {
                            inventory
                                .items
                                .iter()
                                .fold(0_u64, |sum, item| sum.saturating_add(item.on_hand))
                        });
                    new.u64(owner, StatKind::CarryAmount, content, None, None, *base)
                        .max(used)
                } else {
                    previous.capacity
                }
            }
        };
        if row.capacity != want {
            return Err(format!(
                "unit {} ({content}) of slot {owner} has the carry capacity {} but the rule gives {want}",
                row.unit, row.capacity
            ));
        }
    }
    Ok(())
}

/// `GatherRate`: one tick of a gatherer in the stage Gathering takes the budget of the rate of its
/// owner (`floor((carry + rate) / (scale x hz))`, the rest is the new carry); an extraction is that budget,
/// no more than the node holds and the room of the inventory.
fn validate_gather(operation: &OperationAudit, tables: &Tables) -> Result<(), String> {
    let (before, after) = (&operation.before, &operation.after);
    let Some(hz) = before.tick_hz.filter(|hz| *hz > 0) else {
        return Ok(());
    };
    let extracted: BTreeMap<u32, (u32, u64)> = operation
        .events
        .iter()
        .filter_map(|event| match &event.kind {
            EconomyEventKind::Extracted {
                node,
                cargo,
                amount,
                ..
            } => Some((*cargo, (*node, *amount))),
            _ => None,
        })
        .collect();
    for next in &after.raw_orders {
        let Some(last) = before.raw_orders.iter().find(|row| row.unit == next.unit) else {
            continue;
        };
        let taken = extracted.get(&next.unit);
        if last.rate_carry == next.rate_carry && taken.is_none() {
            continue;
        }
        if last.stage != GatherStage::Gathering || next.stage != GatherStage::Gathering {
            continue;
        }
        let Some((owner, content, definition)) = unit_info(before, next.unit) else {
            continue;
        };
        let Some(gatherer) = &definition.gatherer else {
            continue;
        };
        let base_milli = gatherer
            .gather_per_second_milli
            .unwrap_or_else(|| gatherer.gather_per_second.saturating_mul(1000));
        let effective = tables.u64(owner, StatKind::GatherRate, content, None, None, base_milli);
        // The scale of the carry: a rate that research changed, or an authored fractional rate, counts
        // in thousandths of an item each second; a whole authored rate counts in items.
        let (rate, scale) = if effective != base_milli || gatherer.gather_per_second_milli.is_some()
        {
            (effective, 1000_u128)
        } else {
            (gatherer.gather_per_second, 1)
        };
        let denominator = scale * u128::from(hz);
        let sum = u128::from(rate) + u128::from(last.rate_carry);
        let (budget, carry) = (sum / denominator, sum % denominator);
        if u128::from(next.rate_carry) != carry {
            return Err(format!(
                "gatherer {} ({content}) of slot {owner}: the carry went {} to {} but the rate gives {carry}",
                next.unit, last.rate_carry, next.rate_carry
            ));
        }
        if let Some((node, amount)) = taken {
            let remaining = before
                .nodes
                .iter()
                .find(|row| row.id.0 == *node)
                .map_or(0, |row| u128::from(row.remaining));
            let used: u128 = before
                .economy
                .inventories
                .iter()
                .find(|inventory| inventory.unit == next.unit)
                .map_or(0, |inventory| {
                    inventory
                        .items
                        .iter()
                        .map(|item| u128::from(item.on_hand))
                        .sum()
                });
            let capacity = before
                .raw_inventories
                .iter()
                .find(|row| row.unit == next.unit)
                .map_or(0, |row| u128::from(row.capacity));
            let want = budget.min(remaining).min(capacity.saturating_sub(used));
            if u128::from(*amount) != want {
                return Err(format!(
                    "gatherer {} ({content}) of slot {owner} took {amount} from node {node}; the rate gives {want} (budget {budget}, node {remaining}, room {})",
                    next.unit,
                    capacity.saturating_sub(used)
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use turts_mod_api::{CancelRefunds, CostSource, RefundRatio, StatOp};

    fn id(text: &str) -> ContentId {
        ContentId::parse(text).unwrap()
    }

    fn tables(slot: u8, rows: &[(StatKind, &str, Option<&str>, StatOp)]) -> Tables {
        let effects: Vec<ResolvedEffect> = rows
            .iter()
            .map(|(stat, unit, recipe, op)| ResolvedEffect::StatModifier {
                stat: *stat,
                unit: id(unit),
                recipe: recipe.map(id),
                resource: None,
                op: *op,
            })
            .collect();
        Tables {
            tables: BTreeMap::from([(slot, StatTable::from_effects(effects.iter()))]),
        }
    }

    fn recipe(payment: PaymentPolicy) -> CatalogRecipeAudit {
        let ratio = RefundRatio {
            numerator: 1,
            denominator: 1,
        };
        CatalogRecipeAudit {
            id: id("p:train"),
            output_unit: id("p:unit"),
            duration_ms: 6000,
            costs: vec![CostView {
                source: CostSource::SlotBalance,
                resource: id("p:metal"),
                amount: 50,
            }],
            payment,
            refunds: CancelRefunds {
                queued: ratio,
                running: ratio,
                output_blocked: ratio,
                destroyed: RefundRatio::ZERO,
            },
            requires: Vec::new(),
        }
    }

    /// The time of a job is the ceiling of the changed milliseconds in ticks (never below 1), read for the
    /// producer of the slot only. Red when the audit rounds down, or applies the table of another slot or unit.
    #[test]
    fn a_job_has_the_time_of_its_producer_and_its_slot() {
        let table = tables(
            0,
            &[(
                StatKind::ProductionTime,
                "p:barracks",
                None,
                StatOp::Percent(-30),
            )],
        );
        let train = recipe(PaymentPolicy::ChargeOnQueue);
        // 6000 ms less 30 percent is 4200 ms: 84 ticks at 20 each second.
        assert_eq!(table.recipe_ticks(0, "p:barracks", &train, 120, 20), 84);
        // The slot 1 and another producer keep the authored time.
        assert_eq!(table.recipe_ticks(1, "p:barracks", &train, 120, 20), 120);
        assert_eq!(table.recipe_ticks(0, "p:hq", &train, 120, 20), 120);
        // 4001 ms is 81 ticks (the ceiling).
        let slow = tables(
            0,
            &[(
                StatKind::ProductionTime,
                "p:barracks",
                None,
                StatOp::Add(-1999),
            )],
        );
        assert_eq!(slow.recipe_ticks(0, "p:barracks", &train, 120, 20), 81);
    }

    /// A cost line takes the percent of its producer; a recipe that pays over time keeps its authored cost;
    /// a line that falls to 0 is dropped. Red when the audit applies the table to a recipe that pays over
    /// time, or keeps a line of 0.
    #[test]
    fn a_job_has_the_cost_of_its_producer_and_a_line_of_zero_is_dropped() {
        let table = tables(
            0,
            &[(
                StatKind::RecipeCost,
                "p:barracks",
                None,
                StatOp::Percent(-20),
            )],
        );
        let queued = recipe(PaymentPolicy::ChargeOnQueue);
        assert_eq!(table.recipe_costs(0, "p:barracks", &queued)[0].amount, 40);
        assert_eq!(table.recipe_costs(0, "p:hq", &queued)[0].amount, 50);
        let over_time = recipe(PaymentPolicy::ChargeOverTime);
        assert_eq!(
            table.recipe_costs(0, "p:barracks", &over_time)[0].amount,
            50
        );
        let free = tables(
            0,
            &[(
                StatKind::RecipeCost,
                "p:barracks",
                None,
                StatOp::Percent(-100),
            )],
        );
        assert!(free.recipe_costs(0, "p:barracks", &queued).is_empty());
    }

    /// The health of a unit moves by the change of its maximum, never above the new maximum, never below 1
    /// (the rule of a change of table, for a research and for a change of owner). Red when the audit moves a
    /// damaged unit to the full health, or lets a unit stay above a smaller maximum.
    #[test]
    fn the_health_moves_with_the_maximum() {
        let table = tables(
            0,
            &[(StatKind::MaxHealth, "p:rifle", None, StatOp::Add(20))],
        );
        // Owner 0 has 120, owner 1 has 100: a unit goes from slot 1 to slot 0.
        assert_eq!(retuned_health(&table, 1, 0, "p:rifle", 100, 100), 120);
        assert_eq!(retuned_health(&table, 1, 0, "p:rifle", 100, 50), 70);
        // And back: a smaller maximum only cuts the health to it (it does not take the difference away),
        // and a unit that is nearly dead stays alive.
        assert_eq!(retuned_health(&table, 0, 1, "p:rifle", 100, 120), 100);
        assert_eq!(retuned_health(&table, 0, 1, "p:rifle", 100, 70), 70);
        assert_eq!(retuned_health(&table, 0, 1, "p:rifle", 100, 10), 10);
        assert_eq!(retuned_health(&table, 0, 1, "p:rifle", 100, 1), 1);
        // A dead unit stays dead; a unit whose maximum does not change keeps its health.
        assert_eq!(retuned_health(&table, 1, 0, "p:rifle", 100, 0), 0);
        assert_eq!(retuned_health(&table, 1, 0, "p:other", 100, 77), 77);
    }
}
