//! G11 (API 0.2.25): the `requires` list of a recipe. The server refuses to queue or to place a
//! recipe whose owner lacks a required unit or technology. A queued job is not rechecked: it
//! keeps its place when the required building dies later.

use bevy_ecs::world::World;
use turts_mod_api::{ContentId, ResolvedProduction};

use crate::{
    Owner, UnitId, UnitType,
    bootstrap::InstalledCatalog,
    economy::{combat::Healths, construction::ConstructionState, research::ResearchState},
    registry::UnitTypes,
};

/// The first required unit or technology that `slot` lacks, or `None` when it has all of them.
/// A unit counts while the slot owns a finished one that is alive (not a site, health above 0).
/// A technology counts when the slot has researched it.
pub(crate) fn missing(world: &World, slot: u8, recipe: &ResolvedProduction) -> Option<ContentId> {
    if recipe.requires.is_empty() {
        return None;
    }
    let catalog = &world.get_resource::<InstalledCatalog>()?.0;
    recipe
        .requires
        .iter()
        .find(|required| {
            if catalog.technologies.contains_key(*required) {
                !world
                    .get_resource::<ResearchState>()
                    .is_some_and(|state| state.completed.contains(&(slot, (*required).clone())))
            } else {
                !owns_alive(world, slot, required)
            }
        })
        .cloned()
}

fn owns_alive(world: &World, slot: u8, unit_type: &ContentId) -> bool {
    let Some(kind) = world
        .get_resource::<UnitTypes>()
        .and_then(|types| types.find(&unit_type.to_string()))
    else {
        return false;
    };
    let sites = world.get_resource::<ConstructionState>();
    let healths = world.get_resource::<Healths>();
    world.iter_entities().any(|entity| {
        let (Some(id), Some(entity_kind), Some(owner)) = (
            entity.get::<UnitId>(),
            entity.get::<UnitType>(),
            entity.get::<Owner>(),
        ) else {
            return false;
        };
        entity_kind.0 == kind
            && owner.0.0 == slot
            && !sites.is_some_and(|sites| sites.sites.contains_key(&id.0))
            && healths
                .and_then(|healths| healths.0.get(&id.0))
                .is_none_or(|health| *health > 0)
    })
}
