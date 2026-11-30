//! Slot supply, immutable tick effects, and checked operating-resource admission.
//!
//! Creation callers prepare a grant against live totals, then apply it only after their
//! transaction validates. The Supply phase publishes those totals for the next tick.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::{prelude::Resource, world::World};
use turts_mod_api::{
    ContentCatalog, ContentId, ModError, ResolvedUnit, ResourceKind, ShortEffect, SupplyScope,
    WhenShort,
};
use turts_rules::Ratio;

use crate::{
    Owner, RejectReason, UnitType, bootstrap::InstalledCatalog, registry::UnitTypes,
    unit_index::unit_entity,
};

use super::events::SupplyRow;
#[cfg(test)]
use super::{combat::Healths, construction::ConstructionState};
#[cfg(test)]
use crate::{Slots, UnitId};

type AccountKey = (u8, ContentId);

/// The supply totals of one slot and resource. Equality is sufficient supply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SupplyTotal {
    pub(crate) provided: u64,
    pub(crate) consumed: u64,
}

impl SupplyTotal {
    fn short(self) -> bool {
        turts_rules::supply::is_short(self.provided, self.consumed)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Contribution {
    slot: u8,
    supply: BTreeMap<ContentId, SupplyTotal>,
    income: Option<(ContentId, u64)>,
    /// G13: the upkeep groups that the unit joins, as (unit type, row index).
    upkeep: Vec<(ContentId, u8)>,
}

impl Contribution {
    /// A Network resource never enters slot totals (M6): the utility pass counts it.
    fn of(
        unit: &ResolvedUnit,
        slot: u8,
        network: &BTreeSet<ContentId>,
        stats: Option<&turts_mod_api::stats::StatTable>,
    ) -> Result<Self, RejectReason> {
        let mut contribution = Self {
            slot,
            ..Self::default()
        };
        for (rows, provided) in [(&unit.provides, true), (&unit.consumes, false)] {
            let mut seen = BTreeSet::new();
            for row in rows {
                let id = ContentId::parse(&row.resource)
                    .map_err(|_| RejectReason::IntegrityViolation)?;
                if row.amount == 0 || !seen.insert(id.clone()) {
                    return Err(RejectReason::IntegrityViolation);
                }
                if network.contains(&id) {
                    continue;
                }
                let total = contribution.supply.entry(id).or_default();
                if provided {
                    // API 0.2.31: research changes what a unit type provides (`SupplyProvided`).
                    total.provided = stats.map_or(row.amount, |table| {
                        table.apply_u64(
                            turts_mod_api::StatKind::SupplyProvided,
                            &unit.id.to_string(),
                            None,
                            Some(&row.resource),
                            row.amount,
                        )
                    });
                } else {
                    total.consumed = row.amount;
                }
            }
        }
        if let Some(income) = &unit.income {
            if income.amount == 0 {
                return Err(RejectReason::IntegrityViolation);
            }
            contribution.income = Some((
                ContentId::parse(&income.resource).map_err(|_| RejectReason::IntegrityViolation)?,
                income.amount,
            ));
        }
        contribution.upkeep = unit
            .upkeep
            .iter()
            .enumerate()
            .map(|(index, _)| (unit.id.clone(), index as u8))
            .collect();
        Ok(contribution)
    }

    fn is_empty(&self) -> bool {
        self.supply.is_empty() && self.income.is_none() && self.upkeep.is_empty()
    }
}

/// A creation grant. Apply grants in the same order as their checked preparation.
/// A grant is prepared on either the authoritative state or a tentative fork of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Activation {
    contribution: Contribution,
    supply: Vec<(AccountKey, SupplyTotal)>,
    income: Option<(AccountKey, u64)>,
    expected_supply: Vec<(AccountKey, SupplyTotal)>,
    expected_income: Option<(AccountKey, u64)>,
}

impl Activation {
    pub(crate) fn is_empty(&self) -> bool {
        self.contribution.is_empty()
    }
}

/// Live admission totals are separate from the effect snapshot used during a tick.
/// No resource is installed for a catalog without operating capabilities.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OperatingResources {
    pub(crate) initialized: bool,
    pub(crate) effects: BTreeMap<AccountKey, SupplyTotal>,
    live_supply: BTreeMap<AccountKey, SupplyTotal>,
    live_income: BTreeMap<AccountKey, u64>,
    /// G13: one group for each (slot, unit type, upkeep row). Counts follow creation and removal.
    pub(crate) live_upkeep: BTreeMap<super::upkeep::GroupKey, super::upkeep::UpkeepGroup>,
    active: BTreeMap<u32, Contribution>,
    slot_count: u8,
    /// M6: Supply resources with `SupplyScope::Network`. They have no slot row.
    network_resources: BTreeSet<ContentId>,
    /// API 0.2.31: the stat table of each slot that has one (`SupplyProvided`). The research commit
    /// sets it with `retune`; a fork of this state for a transaction carries it.
    stats: BTreeMap<u8, std::sync::Arc<turts_mod_api::stats::StatTable>>,
}

/// Whether a catalog needs operating state. This keeps legacy worlds on their old path.
pub(crate) fn has_operating_resources(catalog: &ContentCatalog) -> bool {
    catalog
        .resources
        .values()
        .any(|resource| matches!(resource.kind, ResourceKind::Supply { .. }))
        || catalog.units.values().any(|unit| {
            !unit.provides.is_empty()
                || !unit.consumes.is_empty()
                || unit.income.is_some()
                || !unit.upkeep.is_empty()
                || unit.powered_by.is_some()
        })
        || catalog
            .production
            .values()
            .any(|production| production.payment == turts_mod_api::PaymentPolicy::ChargeOverTime)
}

impl OperatingResources {
    /// Transaction validation checks the grant before any authoritative mutation.
    pub(crate) fn validate_activation(
        &self,
        unit: u32,
        activation: &Activation,
    ) -> Result<(), RejectReason> {
        if activation.is_empty() {
            return Ok(());
        }
        if self.active.contains_key(&unit)
            || activation
                .expected_supply
                .iter()
                .any(|(key, expected)| self.live_supply.get(key) != Some(expected))
            || activation
                .expected_income
                .as_ref()
                .is_some_and(|(key, expected)| {
                    self.live_income.get(key).copied().unwrap_or(0) != *expected
                })
        {
            return Err(RejectReason::IntegrityViolation);
        }
        Ok(())
    }

    /// Build declared zero baselines. Unit activation remains a separate checked operation.
    pub(crate) fn from_catalog(catalog: &ContentCatalog, slot_count: u8) -> Self {
        if !has_operating_resources(catalog) {
            return Self::default();
        }
        let mut state = Self {
            initialized: true,
            slot_count,
            ..Self::default()
        };
        state.network_resources = catalog
            .resources
            .iter()
            .filter(|(_, resource)| {
                matches!(
                    resource.kind,
                    ResourceKind::Supply {
                        scope: SupplyScope::Network,
                        ..
                    }
                )
            })
            .map(|(id, _)| id.clone())
            .collect();
        for slot in 0..slot_count {
            for (id, resource) in &catalog.resources {
                if matches!(resource.kind, ResourceKind::Supply { .. })
                    && !state.network_resources.contains(id)
                {
                    state
                        .live_supply
                        .insert((slot, id.clone()), SupplyTotal::default());
                }
            }
        }
        state.effects.clone_from(&state.live_supply);
        state
    }

    /// Preflight supply and the active-income bound as one decision. This does not mutate state.
    pub(crate) fn prepare_activation(
        &self,
        unit: &ResolvedUnit,
        slot: u8,
    ) -> Result<Activation, RejectReason> {
        let contribution = Contribution::of(
            unit,
            slot,
            &self.network_resources,
            self.stats.get(&slot).map(std::sync::Arc::as_ref),
        )?;
        if !contribution.is_empty() && (!self.initialized || slot >= self.slot_count) {
            return Err(RejectReason::IntegrityViolation);
        }
        let mut supply = Vec::with_capacity(contribution.supply.len());
        let mut expected_supply = Vec::with_capacity(contribution.supply.len());
        for (resource, added) in &contribution.supply {
            let key = (slot, resource.clone());
            let current = self
                .live_supply
                .get(&key)
                .ok_or(RejectReason::IntegrityViolation)?;
            let next = SupplyTotal {
                provided: current
                    .provided
                    .checked_add(added.provided)
                    .ok_or(RejectReason::ArithmeticOverflow)?,
                consumed: current
                    .consumed
                    .checked_add(added.consumed)
                    .ok_or(RejectReason::ArithmeticOverflow)?,
            };
            expected_supply.push((key.clone(), *current));
            supply.push((key, next));
        }
        let income = if let Some((resource, amount)) = &contribution.income {
            let key = (slot, resource.clone());
            let next = self
                .live_income
                .get(&key)
                .copied()
                .unwrap_or(0)
                .checked_add(*amount)
                .ok_or(RejectReason::ArithmeticOverflow)?;
            Some((key, next))
        } else {
            None
        };
        let expected_income = contribution.income.as_ref().map(|(resource, _)| {
            let key = (slot, resource.clone());
            let current = self.live_income.get(&key).copied().unwrap_or(0);
            (key, current)
        });
        Ok(Activation {
            contribution,
            supply,
            income,
            expected_supply,
            expected_income,
        })
    }

    /// Commit a prevalidated grant after the enclosing creation transaction succeeds.
    /// The caller must preserve preparation order and must not activate an already active id.
    pub(crate) fn apply_activation(&mut self, unit: u32, activation: Activation) {
        if activation.contribution.is_empty() {
            return;
        }
        assert!(
            !self.active.contains_key(&unit),
            "duplicate operating activation for unit {unit}"
        );
        // Validate the internal commit-order contract before writing any totals. A stale
        // tentative grant must never overwrite a previously admitted unit's contribution.
        for (key, expected) in &activation.expected_supply {
            assert_eq!(
                self.live_supply.get(key),
                Some(expected),
                "stale supply activation grant"
            );
        }
        if let Some((key, expected)) = &activation.expected_income {
            assert_eq!(
                self.live_income.get(key).copied().unwrap_or(0),
                *expected,
                "stale income activation grant"
            );
        }
        for (key, next) in activation.supply {
            self.live_supply.insert(key, next);
        }
        if let Some((key, next)) = activation.income {
            self.live_income.insert(key, next);
        }
        for (unit_type, index) in &activation.contribution.upkeep {
            self.live_upkeep
                .entry((activation.contribution.slot, unit_type.clone(), *index))
                .or_default()
                .count += 1;
        }
        self.active.insert(unit, activation.contribution);
    }

    /// Remove the contribution once. Repeated removal is harmless. The tick snapshot is unchanged.
    pub(crate) fn remove(&mut self, unit: u32) {
        let Some(contribution) = self.active.remove(&unit) else {
            return;
        };
        for (resource, removed) in contribution.supply {
            let key = (contribution.slot, resource);
            if let Some(total) = self.live_supply.get_mut(&key) {
                // Only validated activations populate these totals. A broken subtraction is
                // an engine invariant failure, rather than an input overflow to saturate.
                assert!(total.provided >= removed.provided && total.consumed >= removed.consumed);
                total.provided -= removed.provided;
                total.consumed -= removed.consumed;
            }
        }
        if let Some((resource, amount)) = contribution.income
            && let Some(total) = self.live_income.get_mut(&(contribution.slot, resource))
        {
            assert!(*total >= amount);
            *total -= amount;
        }
        for (unit_type, index) in contribution.upkeep {
            let key = (contribution.slot, unit_type, index);
            if let Some(group) = self.live_upkeep.get_mut(&key) {
                group.count = group.count.saturating_sub(1);
                if group.count == 0 {
                    // The clock starts afresh when a unit joins again.
                    self.live_upkeep.remove(&key);
                }
            }
        }
    }

    /// Publish exactly one immutable snapshot for all effects of this tick.
    pub(crate) fn begin_tick(&mut self) {
        self.effects.clone_from(&self.live_supply);
    }

    #[cfg(test)]
    pub(crate) fn income_amount(&self, slot: u8, resource: &ContentId) -> u64 {
        self.live_income
            .get(&(slot, resource.clone()))
            .copied()
            .unwrap_or(0)
    }
}

/// API 0.2.31: a slot got a new stat table. Keep it for the grants of new units, and move the supply
/// that each finished unit of the slot provides to the new value (`SupplyProvided`).
pub(crate) fn retune(
    world: &mut World,
    catalog: &ContentCatalog,
    slot: u8,
    table: &turts_mod_api::stats::StatTable,
    units: &[(u32, ContentId)],
) {
    let Some(mut state) = world.get_resource_mut::<OperatingResources>() else {
        return;
    };
    let state = &mut *state;
    if table.is_empty() {
        state.stats.remove(&slot);
    } else {
        state.stats.insert(slot, std::sync::Arc::new(table.clone()));
    }
    for (id, content) in units {
        let Some(definition) = catalog.units.get(content) else {
            continue;
        };
        let Some(contribution) = state.active.get_mut(id) else {
            continue;
        };
        for row in &definition.provides {
            let Ok(resource) = ContentId::parse(&row.resource) else {
                continue;
            };
            let Some(held) = contribution.supply.get_mut(&resource) else {
                continue;
            };
            let next = table.apply_u64(
                turts_mod_api::StatKind::SupplyProvided,
                &content.to_string(),
                None,
                Some(&row.resource),
                row.amount,
            );
            let before = std::mem::replace(&mut held.provided, next);
            if let Some(total) = state.live_supply.get_mut(&(slot, resource)) {
                total.provided = total.provided.saturating_sub(before).saturating_add(next);
            }
        }
    }
}

/// Prepare a grant without changing the world or any allocation counter.
pub(crate) fn can_activate(
    world: &World,
    unit: &ResolvedUnit,
    slot: u8,
) -> Result<Activation, RejectReason> {
    if let Some(state) = world.get_resource::<OperatingResources>() {
        state.prepare_activation(unit, slot)
    } else {
        OperatingResources::default().prepare_activation(unit, slot)
    }
}

/// Infallible commit hook. Preparation must occur before the enclosing transaction mutates.
pub(crate) fn commit_activate(world: &mut World, unit: u32, activation: Activation) {
    if activation.contribution.is_empty() {
        return;
    }
    world
        .resource_mut::<OperatingResources>()
        .apply_activation(unit, activation);
}

/// Infallible removal/zero-health hook. It preserves this tick's effect snapshot.
pub(crate) fn remove_active(world: &mut World, unit: u32) {
    if let Some(mut state) = world.get_resource_mut::<OperatingResources>() {
        state.remove(unit);
    }
}

/// Check the merged catalog's exact denominator scale, with source-aware diagnostics.
pub(crate) fn catalog_rate_q(catalog: &ContentCatalog) -> Result<u64, ModError> {
    let mut q = 1_u64;
    for unit in catalog.units.values() {
        for (owner, entries) in [
            (
                "producer",
                unit.producer
                    .as_ref()
                    .map(|value| value.when_short.as_slice()),
            ),
            (
                "constructor",
                unit.constructor
                    .as_ref()
                    .map(|value| value.when_short.as_slice()),
            ),
        ] {
            for (index, entry) in entries.into_iter().flatten().enumerate() {
                let ShortEffect::Rate(ratio) = entry.effect else {
                    continue;
                };
                let fail = |message: &str| {
                    ModError::new(
                        &unit.id.package.0,
                        &format!("{owner}.when_short[{index}].effect"),
                        message,
                    )
                    .with_file(
                        catalog
                            .source_files
                            .get(&unit.id)
                            .map_or("content", String::as_str),
                    )
                };
                if ratio.numerator == 0
                    || ratio.denominator == 0
                    || ratio.numerator > ratio.denominator
                {
                    return Err(fail("Rate needs 0 < numerator <= denominator"));
                }
                let denominator = u64::from(ratio.denominator);
                let mut a = q;
                let mut b = denominator;
                while b != 0 {
                    (a, b) = (b, a % b);
                }
                q = (q / a)
                    .checked_mul(denominator)
                    .ok_or_else(|| fail("Rate denominators overflow; use smaller denominators"))?;
                if q > 65_536 {
                    return Err(fail(
                        "the combined Rate denominator scale exceeds 65,536; use compatible denominators",
                    ));
                }
            }
        }
    }
    Ok(q)
}

/// Validate all initial contributions before installing any operating state.
/// Call after package entities and health rows exist, and before the first published snapshot.
#[cfg(test)]
pub(crate) fn initialize(world: &mut World) -> Result<(), RejectReason> {
    let Some(catalog) = world.get_resource::<InstalledCatalog>() else {
        return Ok(());
    };
    if !has_operating_resources(&catalog.0) {
        world.remove_resource::<OperatingResources>();
        return Ok(());
    }
    let slot_count = world
        .get_resource::<Slots>()
        .ok_or(RejectReason::IntegrityViolation)?
        .count();
    let types = world
        .get_resource::<UnitTypes>()
        .ok_or(RejectReason::IntegrityViolation)?;
    let sites = world.get_resource::<ConstructionState>();
    let healths = world.get_resource::<Healths>();
    let mut state = OperatingResources::from_catalog(&catalog.0, slot_count);
    for entity in world.iter_entities() {
        let (Some(id), Some(kind), Some(owner)) = (
            entity.get::<UnitId>(),
            entity.get::<UnitType>(),
            entity.get::<Owner>(),
        ) else {
            continue;
        };
        if sites.is_some_and(|sites| sites.sites.contains_key(&id.0))
            || healths
                .and_then(|healths| healths.0.get(&id.0))
                .is_some_and(|health| *health == 0)
        {
            continue;
        }
        let entry = types.get(kind.0).ok_or(RejectReason::IntegrityViolation)?;
        let content =
            ContentId::parse(&entry.content_id).map_err(|_| RejectReason::IntegrityViolation)?;
        let unit = catalog
            .0
            .units
            .get(&content)
            .ok_or(RejectReason::IntegrityViolation)?;
        let activation = state.prepare_activation(unit, owner.0.0)?;
        state.apply_activation(id.0, activation);
    }
    state.begin_tick();
    world.insert_resource(state);
    Ok(())
}

/// The first phase after tick advance. Creation/removal hooks maintain the live totals.
pub(crate) fn run_supply(world: &mut World) {
    if let Some(mut state) = world.get_resource_mut::<OperatingResources>() {
        state.begin_tick();
    }
    // M6: the network state swap does not depend on the slot totals.
    crate::utilities::begin_tick(world);
    // G15: which units that need a source have none in range on this tick.
    super::powered::refresh(world);
}

/// Complete zero-inclusive effect records, sorted by slot and qualified resource.
pub(crate) fn supply_rows(world: &World) -> Vec<SupplyRow> {
    world
        .get_resource::<OperatingResources>()
        .map_or_else(Vec::new, |state| {
            state
                .effects
                .iter()
                .map(|((slot, resource), total)| SupplyRow {
                    slot: *slot,
                    resource: resource.clone(),
                    provided: total.provided,
                    consumed: total.consumed,
                })
                .collect()
        })
}

/// Complete authoritative admission state, omitted entirely from legacy audit streams.
pub(crate) fn audit_state(world: &World) -> Option<super::views::OperatingAudit> {
    let state = world.get_resource::<OperatingResources>()?;
    let rows = |totals: &BTreeMap<AccountKey, SupplyTotal>| {
        totals
            .iter()
            .map(|((slot, resource), total)| super::views::SupplyView {
                slot: *slot,
                resource: resource.clone(),
                provided: total.provided,
                consumed: total.consumed,
            })
            .collect()
    };
    Some(super::views::OperatingAudit {
        rate_q: rate_q(world),
        effects: rows(&state.effects),
        live_supply: rows(&state.live_supply),
        live_income: state
            .live_income
            .iter()
            .map(|((slot, resource), amount)| (*slot, resource.clone(), *amount))
            .collect(),
        live_upkeep: state
            .live_upkeep
            .iter()
            .map(
                |((slot, unit, index), group)| super::views::UpkeepGroupAudit {
                    slot: *slot,
                    unit: unit.clone(),
                    index: *index,
                    count: group.count,
                    next_due: group.next_due,
                    starved: group.starved,
                },
            )
            .collect(),
        active: state
            .active
            .iter()
            .map(
                |(unit, contribution)| super::views::OperatingContributionAudit {
                    unit: *unit,
                    slot: contribution.slot,
                    supply: contribution
                        .supply
                        .iter()
                        .map(|(id, total)| (id.clone(), total.provided, total.consumed))
                        .collect(),
                    income: contribution.income.clone(),
                    upkeep: contribution.upkeep.clone(),
                },
            )
            .collect(),
    })
}

/// Work rates are attached to capabilities, rather than to a unit as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkCapability {
    Producer,
    Constructor,
    Machine,
    Research,
}

pub(crate) fn definition(world: &World, unit: u32) -> Option<&ResolvedUnit> {
    let entity = unit_entity(world, unit)?;
    let kind = world.get::<UnitType>(entity)?;
    let entry = world.get_resource::<UnitTypes>()?.get(kind.0)?;
    let id = ContentId::parse(&entry.content_id).ok()?;
    world.get_resource::<InstalledCatalog>()?.0.units.get(&id)
}

pub(crate) fn slot_of(world: &World, unit: u32) -> Option<u8> {
    world
        .get::<Owner>(unit_entity(world, unit)?)
        .map(|owner| owner.0.0)
}

/// Whether the resource is short for this reader. A Network resource is short for the
/// network of `unit` (M6, `crate::utilities`); it has no slot total. With no unit a
/// Network resource is never short.
fn shortage(world: &World, unit: Option<u32>, slot: u8, reference: &str) -> bool {
    let Some(state) = world.get_resource::<OperatingResources>() else {
        return false;
    };
    let Ok(resource) = ContentId::parse(reference) else {
        return false;
    };
    if state.network_resources.contains(&resource) {
        return unit.is_some_and(|unit| crate::utilities::network_short(world, unit, &resource));
    }
    state
        .effects
        .get(&(slot, resource))
        .is_some_and(|total| total.short())
}

/// Shortage does not change manual enable state. Existing callers enforce that state separately.
pub(crate) fn weapon_enabled(world: &World, unit: u32) -> bool {
    #[cfg(test)]
    if let Some(probe) = world.get_resource::<PowerProbe>() {
        return probe.weapon_enabled;
    }
    if !world.contains_resource::<OperatingResources>() {
        return true;
    }
    let Some(slot) = slot_of(world, unit) else {
        return true;
    };
    let Some(def) = definition(world, unit) else {
        return true;
    };
    def.weapon.as_ref().is_none_or(|weapon| {
        !weapon.when_short.iter().any(|entry| {
            entry.effect == ShortEffect::Disable
                && shortage(world, Some(unit), slot, &entry.resource)
        })
    }) && !super::upkeep::short_with(world, slot, def, turts_mod_api::LossEffect::DisableWeapon)
        && !super::powered::lacks_source_with(world, unit, turts_mod_api::LossEffect::DisableWeapon)
}

pub(crate) fn full_rate() -> Ratio {
    Ratio::ONE
}

fn constrained_rate(entries: &[WhenShort], short: impl Fn(&str) -> bool) -> Ratio {
    entries.iter().fold(full_rate(), |rate, entry| {
        if let ShortEffect::Rate(other) = entry.effect
            && short(&entry.resource)
        {
            let Some(other) = Ratio::new(u64::from(other.numerator), u64::from(other.denominator))
            else {
                return rate;
            };
            turts_rules::supply::minimum_rate(rate, other)
        } else {
            rate
        }
    })
}

/// Site progress retains its constructor's rules even after that source unit is removed.
pub(crate) fn rate_for_rules(world: &World, slot: u8, entries: &[WhenShort]) -> Ratio {
    rate_for_rules_of(world, None, slot, entries)
}

/// The same rule for the work of one unit. A Network resource follows the network of `unit`.
fn rate_for_rules_of(world: &World, unit: Option<u32>, slot: u8, entries: &[WhenShort]) -> Ratio {
    #[cfg(test)]
    if let Some(probe) = world.get_resource::<PowerProbe>() {
        return probe.rate;
    }
    constrained_rate(entries, |resource| shortage(world, unit, slot, resource))
}

/// The same rule applied to an immutable, completed view for published progress records.
pub(crate) fn rate_for_rules_in_view(
    view: &super::views::WorldView,
    slot: u8,
    entries: &[WhenShort],
) -> Ratio {
    let Some(operating) = &view.operating else {
        return full_rate();
    };
    constrained_rate(entries, |reference| {
        let Ok(resource) = ContentId::parse(reference) else {
            return false;
        };
        operating
            .supply
            .iter()
            .find(|row| row.slot == slot && row.resource == resource)
            .is_some_and(|row| turts_rules::supply::is_short(row.provided, row.consumed))
    })
}

pub(crate) fn rate_for(world: &World, unit: u32, capability: WorkCapability) -> Ratio {
    if matches!(
        capability,
        WorkCapability::Machine | WorkCapability::Research
    ) {
        return full_rate();
    }
    #[cfg(test)]
    if let Some(probe) = world.get_resource::<PowerProbe>() {
        return probe.rate;
    }
    if !world.contains_resource::<OperatingResources>() {
        return full_rate();
    }
    let Some(definition) = definition(world, unit) else {
        return full_rate();
    };
    let entries = match capability {
        WorkCapability::Producer => definition
            .producer
            .as_ref()
            .map(|value| value.when_short.as_slice()),
        WorkCapability::Constructor => definition
            .constructor
            .as_ref()
            .map(|value| value.when_short.as_slice()),
        WorkCapability::Machine | WorkCapability::Research => None,
    };
    let Some(slot) = slot_of(world, unit) else {
        return full_rate();
    };
    rate_for_rules_of(world, Some(unit), slot, entries.unwrap_or_default())
}

/// G3 (API 0.2.25): the supply resource whose `BlockStart` rule stops `producer` from starting
/// a job of `recipe` now. Mechanism: a hard limit. The start is refused when the output would
/// push the slot over what it provides, counting the units that already running jobs of the
/// slot will make. A recipe whose output does not use the resource is never blocked, so a
/// producer that also makes the provider (a farm) cannot lock itself.
///
/// It reads the live totals (the admission totals of the tick), not the tick snapshot, so two
/// producers of one slot cannot both start into the last free place. The order between producers
/// is the physical source order of `run_production`; the unit id never decides.
pub(crate) fn start_blocked(world: &World, producer: u32, recipe: &ContentId) -> Option<ContentId> {
    let state = world.get_resource::<OperatingResources>()?;
    let definition = definition(world, producer)?;
    let rules = &definition.producer.as_ref()?.when_short;
    if !rules
        .iter()
        .any(|rule| rule.effect == ShortEffect::BlockStart)
    {
        return None;
    }
    let slot = slot_of(world, producer)?;
    let catalog = &world.get_resource::<InstalledCatalog>()?.0;
    let output = catalog
        .production
        .get(recipe)
        .and_then(|row| catalog.units.get(&row.output_unit))?;
    let uses = |unit: &ResolvedUnit, resource: &ContentId| -> u64 {
        unit.consumes
            .iter()
            .filter(|row| ContentId::parse(&row.resource).ok().as_ref() == Some(resource))
            .map(|row| row.amount)
            .sum()
    };
    for rule in rules
        .iter()
        .filter(|rule| rule.effect == ShortEffect::BlockStart)
    {
        let Ok(resource) = ContentId::parse(&rule.resource) else {
            continue;
        };
        let added = uses(output, &resource);
        if added == 0 {
            continue;
        }
        if state.network_resources.contains(&resource) {
            if crate::utilities::network_short(world, producer, &resource) {
                return Some(resource);
            }
            continue;
        }
        let Some(total) = state.live_supply.get(&(slot, resource.clone())) else {
            continue;
        };
        let pending = pending_use(world, slot, producer, &resource);
        let after = u128::from(total.consumed) + u128::from(pending) + u128::from(added);
        if after > u128::from(total.provided) {
            return Some(resource);
        }
    }
    None
}

/// The use of `resource` by the units that the running jobs of `slot` will make. Another
/// producer counts when its head job runs or waits for an exit: it has taken a place.
fn pending_use(world: &World, slot: u8, except: u32, resource: &ContentId) -> u64 {
    use super::production::{JobStage, ProductionQueues};
    let Some(queues) = world.get_resource::<ProductionQueues>() else {
        return 0;
    };
    let Some(catalog) = world.get_resource::<InstalledCatalog>().map(|c| &c.0) else {
        return 0;
    };
    queues
        .0
        .iter()
        .filter(|(id, _)| **id != except)
        .filter_map(|(id, queue)| {
            let job = queue.first()?;
            (job.stage != JobStage::Queued && slot_of(world, *id) == Some(slot)).then_some(job)
        })
        .filter_map(|job| {
            let output = catalog
                .units
                .get(&catalog.production.get(&job.recipe)?.output_unit)?;
            Some(
                output
                    .consumes
                    .iter()
                    .filter(|row| ContentId::parse(&row.resource).ok().as_ref() == Some(resource))
                    .map(|row| row.amount)
                    .sum::<u64>(),
            )
        })
        .sum()
}

/// Compatibility accessor for existing producer callers. Constructor callers use `rate_for`.
pub(crate) fn rate_factor(world: &World, unit: u32) -> Ratio {
    rate_for(world, unit, WorkCapability::Producer)
}

/// One raw progress unit is 1/Q of a simulation tick.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RateQ(pub(crate) u64);

impl Default for RateQ {
    fn default() -> Self {
        Self(1)
    }
}

pub(crate) fn rate_q(world: &World) -> u64 {
    world.get_resource::<RateQ>().map_or(1, |q| q.0)
}

/// Existing focused callers can still override the seam without constructing a whole catalog.
#[cfg(test)]
#[derive(Resource, Debug, Clone, Copy)]
pub(crate) struct PowerProbe {
    pub(crate) weapon_enabled: bool,
    pub(crate) rate: Ratio,
}

#[cfg(test)]
mod tests {
    use super::*;
    use turts_mod_api::{
        ConstructProgress, Footprint, IncomeDef, ResolvedConstructor, ResolvedProducer,
        ResolvedWeapon, ResourceDef, SupplyAmount, SupplyCounts, SupplyScope, TargetFilter,
        WeaponRangeMode, WhenShort,
    };

    fn id(value: &str) -> ContentId {
        ContentId::parse(value).unwrap()
    }
    fn amount(resource: &str, amount: u64) -> SupplyAmount {
        SupplyAmount {
            resource: resource.into(),
            amount,
        }
    }
    fn rate(resource: &str, numerator: u32, denominator: u32) -> WhenShort {
        WhenShort {
            resource: resource.into(),
            effect: ShortEffect::Rate(turts_mod_api::Ratio {
                numerator,
                denominator,
            }),
        }
    }
    fn unit(name: &str) -> ResolvedUnit {
        ResolvedUnit {
            upkeep: Vec::new(),
            powered_by: None,
            terrain_class: None,
            terrain_cargo: None,
            terrain_foundation: None,
            terrain_tools: Vec::new(),
            vision: None,
            repairer: None,

            acquire: None,
            armour: None,
            id: id(name),
            name: name.into(),
            footprint: Footprint::Circle { radius: 0.5 },
            movement: None,
            inventory: None,
            gatherer: None,
            drop_off: None,
            producer: None,
            constructor: None,
            placement: None,
            build_area: None,
            output_inventory: None,
            extractor: None,
            conveyor: None,
            inserter: None,
            machine: None,
            research: None,
            health: None,
            weapon: None,
            removal: None,
            provides: vec![],
            consumes: vec![],
            income: None,
            field: None,
        }
    }
    fn catalog(units: Vec<ResolvedUnit>) -> ContentCatalog {
        let supply = ResourceKind::Supply {
            scope: SupplyScope::Slot,
            counts: SupplyCounts::Completed,
        };
        let resources = [
            ("test:power", supply),
            ("test:capacity", supply),
            ("test:credits", ResourceKind::Balance),
        ]
        .into_iter()
        .map(|(name, kind)| {
            (
                id(name),
                ResourceDef {
                    id: name.rsplit(':').next().unwrap().into(),
                    name: name.into(),
                    unit_name: String::new(),
                    kind,
                },
            )
        })
        .collect();
        ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_movement_classes: Default::default(),
            terrain_tools: Default::default(),
            bots: Default::default(),

            combat: None,
            resources,
            units: units
                .into_iter()
                .map(|unit| (unit.id.clone(), unit))
                .collect(),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::new(),
            order_queue_depths: BTreeMap::new(),
            smart_orders: BTreeMap::new(),
            source_files: BTreeMap::new(),
        }
    }
    fn world(catalog: ContentCatalog, placements: &[(u32, &str, u8)]) -> World {
        let types = UnitTypes::from_catalog(&catalog, &UnitTypes::default()).unwrap();
        let mut world = World::new();
        for (unit, name, slot) in placements {
            let kind = types.find(name).unwrap();
            world.spawn((UnitId(*unit), UnitType(kind), Owner(crate::SlotId(*slot))));
        }
        world.insert_resource(types);
        world.insert_resource(InstalledCatalog(catalog));
        world.insert_resource(Slots::new(2));
        world.insert_resource(ConstructionState::default());
        world.insert_resource(Healths::default());
        world
    }

    #[test]
    fn declared_resources_have_zero_baselines_for_every_slot() {
        let mut world = world(catalog(vec![]), &[]);
        initialize(&mut world).unwrap();
        let rows = supply_rows(&world);
        assert_eq!(rows.len(), 4);
        assert!(
            rows.iter()
                .all(|row| row.provided == 0 && row.consumed == 0)
        );
        assert_eq!(
            rows.iter().map(|row| row.slot).collect::<Vec<_>>(),
            vec![0, 0, 1, 1]
        );
    }

    #[test]
    fn live_removal_waits_for_next_snapshot_and_manual_disable_keeps_totals() {
        let mut provider = unit("test:provider");
        provider.provides = vec![amount("test:power", 10)];
        let mut consumer = unit("test:consumer");
        consumer.consumes = vec![amount("test:power", 12)];
        let mut world = world(
            catalog(vec![provider, consumer]),
            &[
                (10, "test:provider", 0),
                (20, "test:consumer", 0),
                (30, "test:consumer", 1),
            ],
        );
        world.insert_resource(super::super::research::Disabled(BTreeSet::from([20])));
        initialize(&mut world).unwrap();
        let key = (0, id("test:power"));
        assert_eq!(
            world.resource::<OperatingResources>().effects[&key],
            SupplyTotal {
                provided: 10,
                consumed: 12
            }
        );
        assert_eq!(
            world.resource::<OperatingResources>().effects[&(1, id("test:power"))].provided,
            0
        );
        remove_active(&mut world, 10);
        remove_active(&mut world, 10);
        assert_eq!(
            world.resource::<OperatingResources>().effects[&key].provided,
            10
        );
        run_supply(&mut world);
        assert_eq!(
            world.resource::<OperatingResources>().effects[&key],
            SupplyTotal {
                provided: 0,
                consumed: 12
            }
        );
        assert!(
            world
                .resource::<super::super::research::Disabled>()
                .0
                .contains(&20)
        );
    }

    #[test]
    fn boot_excludes_sites_and_dead_units_but_counts_unarmoured_healthless_providers() {
        let mut provider = unit("test:provider");
        provider.provides = vec![amount("test:power", 10)];
        let mut world = world(
            catalog(vec![provider]),
            &[
                (1, "test:provider", 0),
                (2, "test:provider", 0),
                (3, "test:provider", 0),
            ],
        );
        world.resource_mut::<Healths>().0.insert(2, 0);
        world.resource_mut::<ConstructionState>().sites.insert(
            3,
            super::super::construction::Site {
                facing: None,
                origin: None,

                funding: None,

                constructor_when_short: Vec::new(),

                constructor: 1,
                owner_slot: 0,
                recipe: id("test:build"),
                job: crate::JobId(1),
                done: 0,
                total: 10,
                charged: vec![],
            },
        );
        initialize(&mut world).unwrap();
        assert_eq!(
            world.resource::<OperatingResources>().effects[&(0, id("test:power"))].provided,
            10
        );
    }

    #[test]
    fn boot_overflow_refuses_without_installing_partial_state() {
        let mut full = unit("test:full");
        full.provides = vec![amount("test:power", u64::MAX)];
        let mut extra = unit("test:extra");
        extra.provides = vec![amount("test:power", 1)];
        let mut world = world(
            catalog(vec![full, extra]),
            &[(1, "test:full", 0), (2, "test:extra", 0)],
        );
        let before_entities = world.iter_entities().count();
        assert_eq!(
            initialize(&mut world),
            Err(RejectReason::ArithmeticOverflow)
        );
        assert!(!world.contains_resource::<OperatingResources>());
        assert_eq!(world.iter_entities().count(), before_entities);
    }

    #[test]
    fn supply_and_income_preflight_is_atomic_and_removal_releases_both_bounds() {
        let mut full = unit("test:full");
        full.provides = vec![amount("test:power", u64::MAX - 1)];
        full.income = Some(IncomeDef {
            resource: "test:credits".into(),
            amount: u64::MAX,
            period_ms: 1000,
        });
        let mut extra = unit("test:extra");
        extra.provides = vec![amount("test:power", 1)];
        extra.income = Some(IncomeDef {
            resource: "test:credits".into(),
            amount: 1,
            period_ms: 1000,
        });
        let catalog = catalog(vec![full.clone(), extra.clone()]);
        let mut state = OperatingResources::from_catalog(&catalog, 2);
        state.apply_activation(100, state.prepare_activation(&full, 0).unwrap());
        let before = state.clone();
        assert_eq!(
            state.prepare_activation(&extra, 0),
            Err(RejectReason::ArithmeticOverflow)
        );
        assert_eq!(state, before);
        assert!(state.prepare_activation(&extra, 1).is_ok());
        state.remove(100);
        state.apply_activation(101, state.prepare_activation(&extra, 0).unwrap());
        assert_eq!(state.income_amount(0, &id("test:credits")), 1);
        state.begin_tick();
        assert_eq!(state.effects[&(0, id("test:power"))].provided, 1);
    }

    #[test]
    fn tentative_forks_do_not_change_live_or_effect_state_until_committed() {
        let mut provider = unit("test:provider");
        provider.provides = vec![amount("test:power", 5)];
        let mut world = world(catalog(vec![provider.clone()]), &[]);
        initialize(&mut world).unwrap();
        let before = world.resource::<OperatingResources>().clone();
        let mut fork = before.clone();
        fork.apply_activation(5, fork.prepare_activation(&provider, 0).unwrap());
        assert_eq!(world.resource::<OperatingResources>(), &before);
        assert_eq!(fork.effects, before.effects);
        let grant = can_activate(&world, &provider, 0).unwrap();
        commit_activate(&mut world, 5, grant);
        assert_eq!(
            world.resource::<OperatingResources>().effects,
            before.effects
        );
        run_supply(&mut world);
        assert_eq!(
            world.resource::<OperatingResources>().effects[&(0, id("test:power"))].provided,
            5
        );
    }

    #[test]
    fn hybrid_capabilities_use_independent_minimum_rates_and_weapons_keep_manual_state() {
        let mut hybrid = unit("test:hybrid");
        hybrid.consumes = vec![amount("test:power", 10), amount("test:capacity", 10)];
        hybrid.producer = Some(ResolvedProducer {
            recipes: vec![],
            queue_capacity: 1,
            spawn_offsets: vec![],
            when_short: vec![rate("test:power", 1, 2), rate("test:capacity", 1, 3)],
        });
        hybrid.constructor = Some(ResolvedConstructor {
            buildings: vec![],
            concurrent_sites: 1,
            queue_capacity: 1,
            progress: ConstructProgress::Autonomous,
            when_short: vec![rate("test:power", 3, 4)],
        });
        hybrid.weapon = Some(ResolvedWeapon {
            damage_type: None,
            bonus: vec![],
            range: 5.0,
            range_mode: WeaponRangeMode::Centre,
            cooldown_ms: 1000,
            damage: 10,
            ammo: None,
            targets: TargetFilter::new(turts_mod_api::SlotRelation::Enemy),
            when_short: vec![WhenShort {
                resource: "test:power".into(),
                effect: ShortEffect::Disable,
            }],
            convert: None,
            on_hit: Vec::new(),
        });
        let mut provider = unit("test:provider");
        provider.provides = vec![amount("test:power", 10), amount("test:capacity", 10)];
        let mut world = world(
            catalog(vec![hybrid, provider.clone()]),
            &[(1, "test:hybrid", 0)],
        );
        world.insert_resource(super::super::research::Disabled(BTreeSet::from([1])));
        initialize(&mut world).unwrap();
        assert_eq!(
            rate_for(&world, 1, WorkCapability::Producer),
            Ratio::new(1, 3).unwrap()
        );
        assert_eq!(
            rate_for(&world, 1, WorkCapability::Constructor),
            Ratio::new(3, 4).unwrap()
        );
        assert_eq!(rate_for(&world, 1, WorkCapability::Machine), Ratio::ONE);
        assert_eq!(rate_for(&world, 1, WorkCapability::Research), Ratio::ONE);
        assert!(!weapon_enabled(&world, 1));
        let grant = can_activate(&world, &provider, 0).unwrap();
        commit_activate(&mut world, 2, grant);
        assert!(!weapon_enabled(&world, 1));
        run_supply(&mut world);
        assert_eq!(rate_factor(&world, 1), Ratio::ONE);
        assert_eq!(rate_for(&world, 1, WorkCapability::Constructor), Ratio::ONE);
        assert!(weapon_enabled(&world, 1));
        assert!(
            world
                .resource::<super::super::research::Disabled>()
                .0
                .contains(&1)
        );
    }

    #[test]
    fn merged_catalog_scale_is_exact_and_rejects_cross_package_lcm_over_the_limit() {
        let mut first = unit("first:unit");
        first.producer = Some(ResolvedProducer {
            recipes: vec![],
            queue_capacity: 1,
            spawn_offsets: vec![],
            when_short: vec![rate("test:power", 1, 6)],
        });
        let mut second = unit("second:unit");
        second.constructor = Some(ResolvedConstructor {
            buildings: vec![],
            concurrent_sites: 1,
            queue_capacity: 1,
            progress: ConstructProgress::Autonomous,
            when_short: vec![rate("test:power", 1, 10)],
        });
        let mut catalog = catalog(vec![first, second]);
        assert_eq!(catalog_rate_q(&catalog).unwrap(), 30);
        catalog
            .units
            .get_mut(&id("first:unit"))
            .unwrap()
            .producer
            .as_mut()
            .unwrap()
            .when_short = vec![rate("test:power", 1, 257)];
        catalog
            .units
            .get_mut(&id("second:unit"))
            .unwrap()
            .constructor
            .as_mut()
            .unwrap()
            .when_short = vec![rate("test:power", 1, 263)];
        catalog
            .source_files
            .insert(id("second:unit"), "units/unit.ron".into());
        let error = catalog_rate_q(&catalog).unwrap_err();
        assert_eq!(error.package, "second");
        assert_eq!(error.file.as_deref(), Some("units/unit.ron"));
        assert_eq!(error.field_path, "constructor.when_short[0].effect");
        assert!(error.message.contains("65,536"));
    }

    #[test]
    fn no_operating_catalog_keeps_q_one_and_installs_no_new_resource() {
        let mut catalog = catalog(vec![unit("test:plain")]);
        catalog.resources.clear();
        let mut world = world(catalog.clone(), &[(1, "test:plain", 0)]);
        initialize(&mut world).unwrap();
        run_supply(&mut world);
        assert!(!world.contains_resource::<OperatingResources>());
        assert!(supply_rows(&world).is_empty());
        assert_eq!(catalog_rate_q(&catalog).unwrap(), 1);
        assert_eq!(rate_q(&world), 1);
        assert_eq!(rate_factor(&world, 1), Ratio::ONE);
        assert!(weapon_enabled(&world, 1));
    }
}
