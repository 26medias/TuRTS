//! API 0.2.31: the stat table of a slot, built from the technologies that the slot finished.
//!
//! The engine builds one table for each slot when a technology completes (not for each unit and
//! tick). A reader asks the table for the effective value of a stat of a unit type. The rule is
//! the same for every stat and does not depend on the order of the research:
//!
//! 1. add all `Add` numbers to the base value;
//! 2. sum all `Percent` numbers;
//! 3. multiply by `100 + sum` (never below 0) and divide by 100, with one rounding (half up);
//! 4. do not go below the floor of the stat (`StatKind::floor`).
//!
//! The arithmetic is exact (`i128`). A stat that is a length (`f32` in the schema) is counted in
//! thousandths of a unit: the base is converted once, and the result is converted back once. A
//! unit type with no row in the table keeps its base value, bit for bit.
//!
//! The module has no world access. The server and the client both use it, so a player sees the
//! value that the simulation uses.

use std::collections::BTreeMap;

use crate::content::{ResolvedCost, ResolvedProduction};
use crate::{ContentCatalog, ContentId, PaymentPolicy, ResolvedEffect, StatKind, StatOp};

impl StatKind {
    /// Every stat, in a fixed order.
    pub const ALL: [StatKind; 12] = [
        StatKind::MoveSpeed,
        StatKind::SightRadius,
        StatKind::MaxHealth,
        StatKind::WeaponRange,
        StatKind::WeaponCooldown,
        StatKind::ProductionTime,
        StatKind::SupplyProvided,
        StatKind::BuildRadius,
        StatKind::RecipeCost,
        StatKind::GatherRate,
        StatKind::CarryAmount,
        StatKind::RepairRate,
    ];

    /// The smallest result, in the unit of the stat. A stat that must stay above 0 for the rules
    /// to work (a speed, a range, a cooldown, a time, a rate) has the floor 1.
    pub const fn floor(self) -> i128 {
        match self {
            StatKind::SightRadius
            | StatKind::SupplyProvided
            | StatKind::BuildRadius
            | StatKind::RecipeCost => 0,
            StatKind::MoveSpeed
            | StatKind::MaxHealth
            | StatKind::WeaponRange
            | StatKind::WeaponCooldown
            | StatKind::ProductionTime
            | StatKind::GatherRate
            | StatKind::CarryAmount
            | StatKind::RepairRate => 1,
        }
    }

    /// True when only `ProductionTime` and `RecipeCost` may name a `recipe`.
    pub const fn takes_recipe(self) -> bool {
        matches!(self, StatKind::ProductionTime | StatKind::RecipeCost)
    }

    /// True when only `SupplyProvided` and `RecipeCost` may name a `resource`.
    pub const fn takes_resource(self) -> bool {
        matches!(self, StatKind::SupplyProvided | StatKind::RecipeCost)
    }
}

/// The sums of the rows that apply to one query.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Adjust {
    pub add: i128,
    pub percent: i128,
}

impl Adjust {
    /// True when no row applies, or the rows cancel out.
    pub fn is_identity(self) -> bool {
        self.add == 0 && self.percent == 0
    }

    /// The effective value of `base` (the rule of the module).
    pub fn apply(self, base: i128, floor: i128) -> i128 {
        let basis = base.saturating_add(self.add);
        let factor = 100_i128.saturating_add(self.percent).max(0);
        let scaled = basis.saturating_mul(factor);
        // Round half up: floor((scaled + 50) / 100), also for a negative `scaled`.
        scaled.saturating_add(50).div_euclid(100).max(floor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    recipe: Option<String>,
    resource: Option<String>,
    add: i128,
    percent: i128,
}

/// The effective-stat table of one slot. Empty when the slot has no `StatModifier`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatTable {
    rows: BTreeMap<StatKind, BTreeMap<String, Vec<Row>>>,
}

impl StatTable {
    /// Build the table from the technologies in `completed`. The result does not depend on the
    /// order of `completed`: rows that name the same target are summed.
    pub fn build<'a>(
        catalog: &ContentCatalog,
        completed: impl IntoIterator<Item = &'a ContentId>,
    ) -> Self {
        Self::from_effects(
            completed
                .into_iter()
                .filter_map(|technology| {
                    catalog
                        .technologies
                        .get(technology)
                        .map(|definition| definition.effects.iter())
                })
                .flatten(),
        )
    }

    /// Build the table from the effects themselves (the other effects are skipped). The result
    /// does not depend on the order of `effects`. The audit uses this form: it has the effects of
    /// the technologies in its own log record, not the catalog of the engine.
    pub fn from_effects<'a>(effects: impl IntoIterator<Item = &'a ResolvedEffect>) -> Self {
        let mut table = Self::default();
        for effect in effects {
            table.add_effect(effect, false);
        }
        table
    }

    /// The table that holds only the increases of every technology of the catalog: a bound that no
    /// slot can pass. The client uses it to check a value of a unit whose owner it cannot see.
    pub fn ceiling(catalog: &ContentCatalog) -> Self {
        let mut table = Self::default();
        for definition in catalog.technologies.values() {
            for effect in &definition.effects {
                table.add_effect(effect, true);
            }
        }
        table
    }

    fn add_effect(&mut self, effect: &ResolvedEffect, only_increase: bool) {
        let ResolvedEffect::StatModifier {
            stat,
            unit,
            recipe,
            resource,
            op,
        } = effect
        else {
            return;
        };
        let (add, percent) = match *op {
            StatOp::Add(value) => (i128::from(value), 0),
            StatOp::Percent(value) => (0, i128::from(value)),
        };
        if only_increase && add <= 0 && percent <= 0 {
            return;
        }
        let rows = self
            .rows
            .entry(*stat)
            .or_default()
            .entry(unit.to_string())
            .or_default();
        let recipe = recipe.as_ref().map(ToString::to_string);
        let resource = resource.as_ref().map(ToString::to_string);
        if let Some(row) = rows
            .iter_mut()
            .find(|row| row.recipe == recipe && row.resource == resource)
        {
            row.add += add;
            row.percent += percent;
        } else {
            rows.push(Row {
                recipe,
                resource,
                add,
                percent,
            });
            rows.sort_by(|a, b| (&a.recipe, &a.resource).cmp(&(&b.recipe, &b.resource)));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// True when some row names this stat and unit type (any recipe or resource).
    pub fn has(&self, stat: StatKind, unit: &str) -> bool {
        self.rows
            .get(&stat)
            .is_some_and(|units| units.contains_key(unit))
    }

    /// True when some row names this stat (any unit type).
    pub fn has_stat(&self, stat: StatKind) -> bool {
        self.rows.contains_key(&stat)
    }

    /// The sums of the rows that apply to the query. A row with no `recipe` applies to every
    /// recipe; a row with no `resource` applies to every resource.
    pub fn adjust(
        &self,
        stat: StatKind,
        unit: &str,
        recipe: Option<&str>,
        resource: Option<&str>,
    ) -> Adjust {
        let mut sum = Adjust::default();
        let Some(rows) = self.rows.get(&stat).and_then(|units| units.get(unit)) else {
            return sum;
        };
        for row in rows {
            let recipe_ok = row.recipe.is_none() || row.recipe.as_deref() == recipe;
            let resource_ok = row.resource.is_none() || row.resource.as_deref() == resource;
            if recipe_ok && resource_ok {
                sum.add += row.add;
                sum.percent += row.percent;
            }
        }
        sum
    }

    /// The effective value of a whole-number stat. A query with no row gives `base` itself.
    pub fn apply_u64(
        &self,
        stat: StatKind,
        unit: &str,
        recipe: Option<&str>,
        resource: Option<&str>,
        base: u64,
    ) -> u64 {
        let adjust = self.adjust(stat, unit, recipe, resource);
        if adjust.is_identity() {
            return base;
        }
        let value = adjust.apply(i128::from(base), stat.floor());
        u64::try_from(value.min(i128::from(u64::MAX))).unwrap_or(base)
    }

    /// The effective value of a stat that the schema writes as `f32`. It is counted in thousandths
    /// of a unit. A query with no row gives `base` itself, with no conversion.
    pub fn apply_f32(&self, stat: StatKind, unit: &str, base: f32) -> f32 {
        let adjust = self.adjust(stat, unit, None, None);
        if adjust.is_identity() {
            return base;
        }
        let milli = (f64::from(base) * 1000.0).round() as i128;
        let value = adjust.apply(milli, stat.floor());
        (value as f64 / 1000.0) as f32
    }

    /// The cost lines of `recipe` that a producer or constructor (`producer`, a qualified unit type)
    /// of this slot pays now. A recipe that pays over time keeps its authored cost: its cost is read
    /// in each tick of the job, so a change in the middle of a job would break the exact accounting.
    /// A line that falls to 0 is dropped.
    pub fn recipe_costs(&self, producer: &str, recipe: &ResolvedProduction) -> Vec<ResolvedCost> {
        if recipe.payment == PaymentPolicy::ChargeOverTime || !self.has_stat(StatKind::RecipeCost) {
            return recipe.costs.clone();
        }
        let recipe_id = recipe.id.to_string();
        recipe
            .costs
            .iter()
            .filter_map(|cost| {
                let amount = self.apply_u64(
                    StatKind::RecipeCost,
                    producer,
                    Some(&recipe_id),
                    Some(&cost.resource.to_string()),
                    cost.amount,
                );
                (amount > 0).then(|| ResolvedCost {
                    amount,
                    ..cost.clone()
                })
            })
            .collect()
    }

    /// The duration of a job of `recipe` that a producer or constructor starts now, in milliseconds.
    pub fn recipe_ms(&self, producer: &str, recipe: &ResolvedProduction) -> u64 {
        self.apply_u64(
            StatKind::ProductionTime,
            producer,
            Some(&recipe.id.to_string()),
            None,
            recipe.duration_ms,
        )
    }
}

/// The base of a whole rate in thousandths: `gather_per_second_milli`, else `gather_per_second` x 1000.
pub fn rate_milli(whole: u64, milli: Option<u64>) -> u64 {
    milli.unwrap_or_else(|| whole.saturating_mul(1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(rows: &[(StatKind, &str, Option<&str>, StatOp)]) -> StatTable {
        let mut table = StatTable::default();
        for (stat, unit, recipe, op) in rows {
            table.add_effect(
                &ResolvedEffect::StatModifier {
                    stat: *stat,
                    unit: ContentId::parse(unit).unwrap(),
                    recipe: recipe.map(|id| ContentId::parse(id).unwrap()),
                    resource: None,
                    op: *op,
                },
                false,
            );
        }
        table
    }

    #[test]
    fn additions_come_first_then_the_summed_percents_then_one_rounding() {
        // (100 + 30) x (100 + 10 - 30) / 100 = 104. A percent before an add would give 103.
        let rows = [
            (StatKind::MaxHealth, "p:u", None, StatOp::Percent(10)),
            (StatKind::MaxHealth, "p:u", None, StatOp::Add(30)),
            (StatKind::MaxHealth, "p:u", None, StatOp::Percent(-30)),
        ];
        let forward = table(&rows);
        let mut reversed = rows;
        reversed.reverse();
        let backward = table(&reversed);
        assert_eq!(forward, backward);
        assert_eq!(
            forward.apply_u64(StatKind::MaxHealth, "p:u", None, None, 100),
            104
        );
    }

    #[test]
    fn the_rounding_is_half_up_and_the_floor_holds() {
        let up = table(&[(StatKind::WeaponCooldown, "p:u", None, StatOp::Percent(-25))]);
        // 10 x 75 / 100 = 7.5 -> 8
        assert_eq!(
            up.apply_u64(StatKind::WeaponCooldown, "p:u", None, None, 10),
            8
        );
        let zero = table(&[(StatKind::WeaponCooldown, "p:u", None, StatOp::Percent(-500))]);
        assert_eq!(
            zero.apply_u64(StatKind::WeaponCooldown, "p:u", None, None, 1000),
            1
        );
    }

    #[test]
    fn a_length_is_counted_in_thousandths_and_an_unnamed_unit_keeps_its_bits() {
        let t = table(&[(StatKind::MoveSpeed, "p:u", None, StatOp::Percent(10))]);
        assert_eq!(t.apply_f32(StatKind::MoveSpeed, "p:u", 4.0), 4.4);
        let other = 3.141_593_7_f32 + 0.000_1;
        assert_eq!(
            t.apply_f32(StatKind::MoveSpeed, "p:other", other).to_bits(),
            other.to_bits()
        );
    }

    #[test]
    fn a_recipe_row_and_an_all_recipes_row_both_apply_to_that_recipe() {
        let t = table(&[
            (StatKind::ProductionTime, "p:b", None, StatOp::Percent(-10)),
            (
                StatKind::ProductionTime,
                "p:b",
                Some("p:r1"),
                StatOp::Percent(-20),
            ),
        ]);
        assert_eq!(
            t.apply_u64(StatKind::ProductionTime, "p:b", Some("p:r1"), None, 1000),
            700
        );
        assert_eq!(
            t.apply_u64(StatKind::ProductionTime, "p:b", Some("p:r2"), None, 1000),
            900
        );
    }
}
