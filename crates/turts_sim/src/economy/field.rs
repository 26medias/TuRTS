//! Fields: a bonus that a unit gives to the units near it (API 0.2.26, gap G2).
//!
//! Industry practice: StarCraft (Pylon power, Medic and Science Vessel auras), Age of Empires II
//! (Monastery and Town Center auras, hero buffs) and Command & Conquer (Gap Generator, repair
//! pads) all keep one aura per source TYPE and let different source types add. This module does
//! the same.
//!
//! One pass for each tick, before the combat phase: a spatial query for each field SOURCE (a
//! unit whose type has `field`) over the shared grid. It never visits a pair of units that are not
//! near a source, so the cost is about `sources * units inside a radius`, not `units * units`.
//! The result is the list of source types that reach each unit. The damage rule reads it:
//!
//! - `weapon_damage` adds to the damage of the hits of the unit, like a `WeaponModifier`
//!   (docs/modding/damage.md, step 1).
//! - `armour` rows change the armour of the unit, like an `ArmourModifier`, after the upgrades
//!   of the owner.
//! - `repair` gives health back at the ticks that are a multiple of the period.
use std::collections::BTreeMap;

use bevy_ecs::{prelude::Resource, world::World};
use turts_mod_api::{ArmourDef, ContentId, FieldDef};

use super::{combat::Healths, transaction};
use crate::{
    Owner, Position, RejectReason, UnitId, UnitType, bootstrap::InstalledCatalog,
    registry::UnitTypes,
};

/// The field source types that reach each unit, by unit id. A source type is listed once for a
/// unit, however many sources of that type are near it. The list is sorted by type.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct FieldEffects(pub(crate) BTreeMap<u32, Vec<ContentId>>);

pub(crate) use turts_mod_api::field::{armour_names, matches_names};

/// Compute the fields of this tick and give the repair. A system of the Combat phase, before the
/// weapons.
pub(crate) fn run_fields(world: &mut World) {
    let sources_exist = world
        .get_resource::<InstalledCatalog>()
        .is_some_and(|catalog| catalog.0.units.values().any(|unit| unit.field.is_some()));
    if !sources_exist || !world.contains_resource::<UnitTypes>() {
        if world
            .get_resource::<FieldEffects>()
            .is_some_and(|effects| !effects.0.is_empty())
        {
            world.insert_resource(FieldEffects::default());
        }
        return;
    }
    let catalog = &world.resource::<InstalledCatalog>().0;
    let types = world.resource::<UnitTypes>();
    // Per unit type: its field, and its armour names.
    let by_type: Vec<(Option<&FieldDef>, Vec<String>)> = types
        .entries()
        .iter()
        .map(|entry| {
            let field = ContentId::parse(&entry.content_id)
                .ok()
                .and_then(|id| catalog.units.get(&id))
                .and_then(|unit| unit.field.as_ref());
            (field, armour_names(catalog, &entry.content_id))
        })
        .collect();
    let mut bodies = Vec::new();
    for entity in world.iter_entities() {
        let (Some(id), Some(position), Some(owner), Some(kind)) = (
            entity.get::<UnitId>(),
            entity.get::<Position>(),
            entity.get::<Owner>(),
            entity.get::<UnitType>(),
        ) else {
            continue;
        };
        bodies.push((id.0, position.0, owner.0.0, kind.0.0 as usize));
    }
    bodies.sort_unstable_by_key(|body| body.0);
    let points: Vec<_> = bodies
        .iter()
        .map(|(id, position, ..)| crate::grid::GridPoint {
            id: *id,
            position: *position,
        })
        .collect();
    let cell = by_type
        .iter()
        .filter_map(|(field, _)| field.map(|field| field.radius))
        .fold(1.0_f32, f32::max);
    let grid = crate::grid::UniformGrid::new(&points, cell);
    let mut reach: BTreeMap<u32, Vec<ContentId>> = BTreeMap::new();
    for (_, position, owner, kind) in &bodies {
        let Some(field) = by_type.get(*kind).and_then(|(field, _)| *field) else {
            continue;
        };
        let source_type = &types.entries()[*kind].content_id;
        let Ok(source_type) = ContentId::parse(source_type) else {
            continue;
        };
        for index in grid.within(&points, *position, field.radius) {
            let (target, target_position, target_owner, target_kind) = bodies[index];
            if !turts_mod_api::field::reaches(
                field,
                (position.x, position.y),
                *owner,
                (target_position.x, target_position.y),
                target_owner,
                &by_type[target_kind].1,
                &crate::rules_adapter::holds_own_team,
            ) {
                continue;
            }
            let list = reach.entry(target).or_default();
            if !list.contains(&source_type) {
                list.push(source_type.clone());
            }
        }
    }
    for list in reach.values_mut() {
        list.sort();
    }
    let effects = FieldEffects(reach);
    if world.get_resource::<FieldEffects>() != Some(&effects) {
        world.insert_resource(effects);
    }
    heal(world);
}

/// The fields that reach `unit`, from the definitions of their source types.
fn fields_of<'a>(world: &'a World, unit: u32) -> impl Iterator<Item = &'a FieldDef> + use<'a> {
    let catalog = world.get_resource::<InstalledCatalog>();
    world
        .get_resource::<FieldEffects>()
        .and_then(|effects| effects.0.get(&unit))
        .into_iter()
        .flatten()
        .filter_map(move |source| catalog?.0.units.get(source)?.field.as_ref())
}

/// The damage that the fields add to each hit of `unit`.
pub(crate) fn weapon_damage(world: &World, unit: u32) -> Result<u64, RejectReason> {
    fields_of(world, unit).try_fold(0_u64, |sum, field| {
        sum.checked_add(field.weapon_damage)
            .ok_or(RejectReason::ArithmeticOverflow)
    })
}

/// The armour of `unit` after the fields that reach it.
pub(crate) fn overlay_armour(
    world: &World,
    unit: u32,
    armour: Option<ArmourDef>,
) -> Result<Option<ArmourDef>, RejectReason> {
    let Some(mut armour) = armour else {
        return Ok(None);
    };
    for field in fields_of(world, unit) {
        for row in &field.armour {
            turts_mod_api::armour::apply_stat(&mut armour, &row.stat, row.add)
                .map_err(|_| RejectReason::ArithmeticOverflow)?;
        }
    }
    armour
        .flat_by_type
        .sort_by(|left, right| left.0.cmp(&right.0));
    Ok(Some(armour))
}

/// Give the repair of this tick, in one transaction: a unit with less than its largest health
/// inside a field that repairs gets back `amount` of each field whose period divides the tick.
fn heal(world: &mut World) {
    let tick = world.resource::<crate::Tick>().0;
    let hz = u64::from(world.resource::<crate::SimClock>().tick_hz);
    let mut rows: Vec<(u32, u64, u8)> = Vec::new();
    {
        let Some(effects) = world.get_resource::<FieldEffects>() else {
            return;
        };
        let Some(healths) = world.get_resource::<Healths>() else {
            return;
        };
        let catalog = &world.resource::<InstalledCatalog>().0;
        let types = world.resource::<UnitTypes>();
        for (&unit, sources) in &effects.0 {
            let mut gain = 0_u64;
            for source in sources {
                let Some(repair) = catalog
                    .units
                    .get(source)
                    .and_then(|u| u.field.as_ref()?.repair)
                else {
                    continue;
                };
                let period = (repair.period_ms.saturating_mul(hz)).div_ceil(1000).max(1);
                if u64::from(tick) % period == 0 {
                    gain = gain.saturating_add(repair.amount);
                }
            }
            if gain == 0 {
                continue;
            }
            let Some(&current) = healths.0.get(&unit) else {
                continue;
            };
            let max = crate::unit_entity(world, unit)
                .and_then(|entity| world.get::<UnitType>(entity))
                .and_then(|kind| types.get(kind.0))
                .and_then(|entry| ContentId::parse(&entry.content_id).ok())
                .and_then(|id| catalog.units.get(&id))
                .and_then(|unit| unit.health)
                .map_or(0, |health| health.max);
            // API 0.2.31: the maximum health that research gives to the owner of the unit.
            let max = super::stats::unit_u64(world, unit, turts_mod_api::StatKind::MaxHealth, max);
            let owner = crate::unit_entity(world, unit)
                .and_then(|entity| world.get::<Owner>(entity))
                .map_or(0, |owner| owner.0.0);
            if current > 0 && current < max {
                let healed = current.saturating_add(gain);
                let healed = if super::faults::on(world, super::faults::Fault::OverRepair) {
                    healed
                } else {
                    healed.min(max)
                };
                rows.push((unit, healed, owner));
            }
        }
    }
    if rows.is_empty() {
        return;
    }
    let _ = transaction::transact(world, |tx| {
        tx.mark_m3();
        for (unit, health, owner) in &rows {
            let current = tx.health(*unit)?;
            tx.stage_health(*unit, *health);
            tx.stage_event(
                *owner,
                super::events::EconomyEventKind::FieldRepaired {
                    unit: *unit,
                    amount: health.saturating_sub(current),
                },
            )?;
        }
        Ok(())
    });
}
