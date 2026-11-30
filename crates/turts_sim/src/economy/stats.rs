//! API 0.2.31: research effects on stats (`EffectDef::StatModifier`).
//!
//! The stat table of a slot (`turts_mod_api::stats::StatTable`) is built once, when the set of
//! finished technologies of the slot changes (`rebuild`, called from the research commit). A reader
//! asks for the effective value of a stat of a unit type of a slot. The rule of the value is in
//! `turts_mod_api::stats`. A slot with no `StatModifier` has no table, and every reader gives the
//! base value without any arithmetic: a match that uses no `StatModifier` is not changed.
//!
//! What a change does to units that already exist (all other readers read the table in each use):
//! - `MaxHealth`: the current health of each unit of the slot and type moves by the same amount as
//!   the maximum, never above the new maximum; a smaller maximum cuts the current health to it, and
//!   never below 1 for a living unit.
//! - `CarryAmount`: the capacity of the inventory of each unit moves to the new value, never below
//!   what the inventory holds.
//! - `SupplyProvided`: the supply that each finished unit of the type provides moves to the new
//!   value (`power::OperatingResources::retune`).

use std::collections::BTreeSet;
use std::sync::Arc;

use bevy_ecs::world::World;
use turts_mod_api::{ContentId, StatKind, stats::StatTable};

use crate::{
    Owner, UnitId, UnitType,
    bootstrap::InstalledCatalog,
    economy::{combat::Healths, ledger::EconomyLedger, research::ResearchState},
    registry::UnitTypes,
};

/// Move the current health and the carry capacity of one unit from the table `old` to the table `new`
/// (the rule of the module text). A site keeps its health: it ramps up to the maximum of its owner.
fn retune_one(
    world: &mut World,
    catalog: &turts_mod_api::ContentCatalog,
    id: u32,
    content: &ContentId,
    old: &StatTable,
    new: &StatTable,
    site: bool,
) {
    let Some(definition) = catalog.units.get(content) else {
        return;
    };
    let name = content.to_string();
    // MaxHealth: the current health moves by the same amount (never above the new maximum).
    if let Some(health) = definition.health
        && !site
    {
        let before = old.apply_u64(StatKind::MaxHealth, &name, None, None, health.max);
        let after = new.apply_u64(StatKind::MaxHealth, &name, None, None, health.max);
        if before != after
            && let Some(healths) = world.get_resource_mut::<Healths>().as_deref_mut()
            && let Some(current) = healths.0.get_mut(&id)
            && *current > 0
        {
            *current = if after > before {
                current.saturating_add(after - before).min(after)
            } else {
                (*current).min(after).max(1)
            };
        }
    }
    // CarryAmount: the capacity moves, never below what the inventory holds.
    if let Some(inventory) = &definition.inventory {
        let after = new.apply_u64(StatKind::CarryAmount, &name, None, None, inventory.capacity);
        if let Some(ledger) = world.get_resource_mut::<EconomyLedger>().as_deref_mut()
            && let Some(held) = ledger.inventories.get_mut(&id)
        {
            let used: u64 = held
                .items
                .values()
                .map(|account| account.on_hand)
                .fold(0_u64, u64::saturating_add);
            held.capacity = after.max(used);
        }
    }
}

/// A unit changed its owner from `from` to `to` (a conversion or the script operation
/// `change_owner`). Stats follow the owner, as in the shipped RTS games (the Age of Empires 2 and
/// StarCraft 2 upgrades of a player apply to the units that the player owns, also a unit that it
/// took from another player): the current health and the carry capacity move from the table of the
/// old owner to the table of the new owner, with the rule of a change of table (`retune_one`). The
/// supply that the unit provides is moved by the activation of the new owner.
pub(crate) fn retune_owner_change(world: &mut World, unit: u32, from: u8, to: u8) {
    if super::faults::on(world, super::faults::Fault::ConvertKeepsStats) {
        return;
    }
    if !has_any(world) || !world.contains_resource::<InstalledCatalog>() {
        return;
    }
    let Some(content) = crate::unit_entity(world, unit)
        .and_then(|entity| world.get::<UnitType>(entity))
        .and_then(|kind| world.get_resource::<UnitTypes>()?.get(kind.0))
        .and_then(|entry| ContentId::parse(&entry.content_id).ok())
    else {
        return;
    };
    let old = table(world, from).cloned().unwrap_or_default();
    let new = table(world, to).cloned().unwrap_or_default();
    world.resource_scope(|world, catalog: bevy_ecs::prelude::Mut<InstalledCatalog>| {
        retune_one(world, &catalog.0, unit, &content, &old, &new, false);
    });
}

/// The table of `slot`, or `None` when the slot has no `StatModifier` (the common case).
pub(crate) fn table(world: &World, slot: u8) -> Option<&StatTable> {
    world
        .get_resource::<ResearchState>()?
        .stats
        .get(&slot)
        .map(Arc::as_ref)
}

/// The slot, the qualified type id and the entry of unit `id`.
fn identity(world: &World, id: u32) -> Option<(u8, String)> {
    let entity = crate::unit_entity(world, id)?;
    let slot = world.get::<Owner>(entity)?.0.0;
    let kind = world.get::<UnitType>(entity)?;
    let entry = world.get_resource::<UnitTypes>()?.get(kind.0)?;
    Some((slot, entry.content_id.clone()))
}

/// The effective value of a whole-number stat of a unit type of a slot.
pub(crate) fn slot_u64(
    world: &World,
    slot: u8,
    stat: StatKind,
    unit: &str,
    recipe: Option<&str>,
    resource: Option<&str>,
    base: u64,
) -> u64 {
    table(world, slot).map_or(base, |table| {
        table.apply_u64(stat, unit, recipe, resource, base)
    })
}

/// The effective value of a length stat (`f32`) of a unit type of a slot.
pub(crate) fn slot_f32(world: &World, slot: u8, stat: StatKind, unit: &str, base: f32) -> f32 {
    table(world, slot).map_or(base, |table| table.apply_f32(stat, unit, base))
}

/// The effective stat of unit `id` (its owner and its type).
pub(crate) fn unit_u64(world: &World, id: u32, stat: StatKind, base: u64) -> u64 {
    if !has_any(world) {
        return base;
    }
    identity(world, id).map_or(base, |(slot, unit)| {
        slot_u64(world, slot, stat, &unit, None, None, base)
    })
}

/// The maximum health of unit `id` now: the maximum of its type with the table of its owner. A unit
/// with no health capability in the catalog gets `current`.
fn max_health_opt(world: &World, id: u32) -> Option<u64> {
    let (slot, name) = identity(world, id)?;
    let base = ContentId::parse(&name).ok().and_then(|content| {
        world
            .get_resource::<InstalledCatalog>()?
            .0
            .units
            .get(&content)?
            .health
            .map(|health| health.max)
    });
    base.map(|base| slot_u64(world, slot, StatKind::MaxHealth, &name, None, None, base))
}

/// `max_health_of` for many units of one pass (the audit state): the maximum depends on the slot and the
/// unit type only, so each pair is worked out once (about 15 percent of the time of an audit state when it
/// was worked out for each health row).
pub(crate) fn max_health_memo(
    world: &World,
    memo: &mut std::collections::BTreeMap<(u8, u32), Option<u64>>,
    id: u32,
    current: u64,
) -> u64 {
    let Some(entity) = crate::unit_entity(world, id) else {
        return current;
    };
    let (Some(owner), Some(kind)) = (world.get::<Owner>(entity), world.get::<UnitType>(entity))
    else {
        return current;
    };
    let cached = *memo
        .entry((owner.0.0, kind.0.0))
        .or_insert_with(|| max_health_opt(world, id));
    cached.unwrap_or(current)
}

/// A unit of `slot` that is created now gets the maximum health and the carry capacity of its type
/// as the slot's table gives them (see the module text).
pub(crate) fn adjust_rows(
    world: &World,
    slot: u8,
    definition: &turts_mod_api::ResolvedUnit,
    rows: &mut crate::boot_m3::PreparedCapabilityRows,
) {
    if let Some(table) = table(world, slot) {
        let name = definition.id.to_string();
        if let (Some(health), Some(current)) = (definition.health, rows.health.as_mut())
            && *current == health.max
        {
            *current = table.apply_u64(StatKind::MaxHealth, &name, None, None, health.max);
        }
        if let (Some(inventory), Some(row)) = (&definition.inventory, rows.inventory.as_mut()) {
            row.capacity =
                table.apply_u64(StatKind::CarryAmount, &name, None, None, inventory.capacity);
        }
    }
    skew_new_unit(world, rows);
}

/// The two spawn faults of the audit tests (`faults::Fault::WrongSpawnHealth`, `WrongSpawnCapacity`):
/// a new unit gets one more than the table gives. A no-op in a build without `test-probes`.
pub(crate) fn skew_new_unit(world: &World, rows: &mut crate::boot_m3::PreparedCapabilityRows) {
    if super::faults::on(world, super::faults::Fault::WrongSpawnHealth)
        && let Some(health) = rows.health.as_mut()
    {
        *health += 1;
    }
    if super::faults::on(world, super::faults::Fault::WrongSpawnCapacity)
        && let Some(row) = rows.inventory.as_mut()
    {
        row.capacity += 1;
    }
}

/// True when some slot has a table. A reader that has no slot at hand tests this first.
pub(crate) fn has_any(world: &World) -> bool {
    world
        .get_resource::<ResearchState>()
        .is_some_and(|research| !research.stats.is_empty())
}

/// The cost lines of a recipe that a producer or constructor of `slot` pays now (the rule is
/// `StatTable::recipe_costs`).
pub(crate) fn recipe_costs(
    world: &World,
    slot: u8,
    producer: &str,
    recipe: &turts_mod_api::content::ResolvedProduction,
) -> Vec<turts_mod_api::content::ResolvedCost> {
    table(world, slot).map_or_else(
        || recipe.costs.clone(),
        |table| table.recipe_costs(producer, recipe),
    )
}

/// The duration of a job of `recipe` that a producer or constructor of `slot` starts now, in
/// ticks. `base_ticks` is the authored duration in ticks (`ProductionDurations`).
pub(crate) fn recipe_ticks(
    world: &World,
    slot: u8,
    producer: &str,
    recipe: &turts_mod_api::content::ResolvedProduction,
    base_ticks: u64,
) -> u64 {
    let Some(table) = table(world, slot).filter(|table| table.has_stat(StatKind::ProductionTime))
    else {
        return base_ticks;
    };
    let Some(hz) = world
        .get_resource::<crate::SimClock>()
        .map(|clock| u32::from(clock.tick_hz))
    else {
        return base_ticks;
    };
    let ms = table.recipe_ms(producer, recipe);
    if ms == recipe.duration_ms {
        return base_ticks;
    }
    crate::boot_m3::try_ms_to_ticks(ms, hz).map_or(base_ticks, |ticks| ticks.max(1))
}

/// Rebuild the tables of `slots` after their set of finished technologies changed, then move the
/// units that exist (see the module text). The old table is the base of the change.
pub(crate) fn rebuild(world: &mut World, slots: &BTreeSet<u8>) {
    if !world.contains_resource::<InstalledCatalog>() {
        return;
    }
    world.resource_scope(|world, catalog: bevy_ecs::prelude::Mut<InstalledCatalog>| {
        rebuild_with(world, &catalog.0, slots);
    });
}

fn rebuild_with(world: &mut World, catalog: &turts_mod_api::ContentCatalog, slots: &BTreeSet<u8>) {
    for slot in slots {
        let completed: Vec<ContentId> = world
            .resource::<ResearchState>()
            .completed
            .iter()
            .filter(|(owner, _)| owner == slot)
            .map(|(_, technology)| technology.clone())
            .collect();
        // The effects of the finished technologies, and (a test build with a `WrongStat` fault only)
        // the skew of the fault.
        let skew = super::faults::skew_effects(world, catalog);
        let new = StatTable::from_effects(
            completed
                .iter()
                .filter_map(|technology| catalog.technologies.get(technology))
                .flat_map(|definition| definition.effects.iter())
                .chain(skew.iter()),
        );
        let old = world
            .resource::<ResearchState>()
            .stats
            .get(slot)
            .cloned()
            .unwrap_or_default();
        if *old == new {
            continue;
        }
        let research = &mut world.resource_mut::<ResearchState>().stats;
        if new.is_empty() {
            research.remove(slot);
        } else {
            research.insert(*slot, Arc::new(new.clone()));
        }
        retune_existing(world, catalog, *slot, &old, &new);
    }
}

fn retune_existing(
    world: &mut World,
    catalog: &turts_mod_api::ContentCatalog,
    slot: u8,
    old: &StatTable,
    new: &StatTable,
) {
    let units: Vec<(u32, ContentId)> = {
        let Some(types) = world.get_resource::<UnitTypes>() else {
            return;
        };
        let mut query = world.try_query::<(&UnitId, &Owner, &UnitType)>().unwrap();
        let mut rows: Vec<_> = query
            .iter(world)
            .filter(|(_, owner, _)| owner.0.0 == slot)
            .filter_map(|(id, _, kind)| {
                let entry = types.get(kind.0)?;
                Some((id.0, ContentId::parse(&entry.content_id).ok()?))
            })
            .collect();
        rows.sort_unstable();
        rows
    };
    let sites: BTreeSet<u32> = world
        .get_resource::<crate::economy::construction::ConstructionState>()
        .map(|state| state.sites.keys().copied().collect())
        .unwrap_or_default();
    for (id, content) in &units {
        retune_one(world, catalog, *id, content, old, new, sites.contains(id));
    }
    // SupplyProvided: the contribution of each finished unit moves.
    crate::economy::power::retune(world, catalog, slot, new, &units);
}
