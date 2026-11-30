//! G15 (API 0.2.25): a unit that needs a source of its owner in range (`powered_by`). The engine
//! rechecks the sources once at the start of each tick, in one pass over the units: it collects the
//! finished, living units that are a source for some unit type, and the units that need one, then
//! tests the distances. A catalog with no `powered_by` pays nothing. The result is a set of unit
//! ids that have no source now. It is derived state, not authoritative state: it is rebuilt each
//! tick from the unit positions, so a restored world gives the same set.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::{prelude::Resource, world::World};
use turts_mod_api::{ContentId, LossEffect};

use crate::{
    Owner, Position, UnitId, UnitType,
    bootstrap::InstalledCatalog,
    economy::{combat::Healths, construction::ConstructionState, power},
    registry::UnitTypes,
};

/// The unit ids that need a source and have none in range on this tick.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Unpowered(pub(crate) BTreeSet<u32>);

/// Recompute the set. Call once at the start of the tick.
pub(crate) fn refresh(world: &mut World) {
    let Some(catalog) = world.get_resource::<InstalledCatalog>() else {
        return;
    };
    if !catalog
        .0
        .units
        .values()
        .any(|unit| unit.powered_by.is_some())
    {
        if world
            .get_resource::<Unpowered>()
            .is_some_and(|set| !set.0.is_empty())
        {
            world.insert_resource(Unpowered::default());
        }
        return;
    }
    let Some(types) = world.get_resource::<UnitTypes>() else {
        return;
    };
    // For each unit type: the source types that it needs and the range, when it needs a source.
    let mut needs = BTreeMap::<u32, (BTreeSet<u32>, f32)>::new();
    let mut source_types = BTreeSet::<u32>::new();
    for (index, entry) in types.entries().iter().enumerate() {
        let Some(rule) = ContentId::parse(&entry.content_id)
            .ok()
            .and_then(|id| catalog.0.units.get(&id))
            .and_then(|unit| unit.powered_by.as_ref())
        else {
            continue;
        };
        let sources = rule
            .sources
            .iter()
            .filter_map(|source| types.find(source))
            .map(|id| id.0)
            .collect::<BTreeSet<_>>();
        source_types.extend(sources.iter().copied());
        needs.insert(index as u32, (sources, rule.range));
    }
    let sites = world.get_resource::<ConstructionState>();
    let healths = world.get_resource::<Healths>();
    let mut sources = Vec::<(u8, u32, bevy_math::Vec2)>::new();
    let mut wanting = Vec::<(u32, u8, u32, bevy_math::Vec2)>::new();
    for entity in world.iter_entities() {
        let (Some(id), Some(kind), Some(owner), Some(position)) = (
            entity.get::<UnitId>(),
            entity.get::<UnitType>(),
            entity.get::<Owner>(),
            entity.get::<Position>(),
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
        if source_types.contains(&kind.0.0) {
            sources.push((owner.0.0, kind.0.0, position.0));
        }
        if needs.contains_key(&kind.0.0) {
            wanting.push((id.0, owner.0.0, kind.0.0, position.0));
        }
    }
    let unpowered = wanting
        .into_iter()
        .filter(|(_, slot, kind, position)| {
            let (types, range) = &needs[kind];
            !sources.iter().any(|(source_slot, source_kind, source)| {
                source_slot == slot
                    && types.contains(source_kind)
                    && source.distance(*position) <= *range
            })
        })
        .map(|(id, ..)| id)
        .collect::<BTreeSet<_>>();
    world.insert_resource(Unpowered(unpowered));
}

/// True when `unit` has no source in range now and its `when_unpowered` list names `effect`.
pub(crate) fn lacks_source_with(world: &World, unit: u32, effect: LossEffect) -> bool {
    use super::faults::{Fault, on};
    if (effect == LossEffect::DisableWeapon && on(world, Fault::UnpoweredWeaponFires))
        || (effect == LossEffect::StopProduction && on(world, Fault::UnpoweredProducerAdvances))
    {
        return false;
    }
    if !world
        .get_resource::<Unpowered>()
        .is_some_and(|set| set.0.contains(&unit))
    {
        return false;
    }
    power::definition(world, unit)
        .and_then(|definition| definition.powered_by.as_ref())
        .is_some_and(|rule| rule.when_unpowered.contains(&effect))
}
