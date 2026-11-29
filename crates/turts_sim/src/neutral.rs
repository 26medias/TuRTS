//! The neutral owner (API 0.2.27, G10).
//!
//! A unit owned by no slot has the owner `turts_mod_api::NEUTRAL_OWNER` (255). Real-time strategy games have it
//! under other names: the "neutral hostile" creeps of Warcraft 3, the critters and the neutral units of StarCraft 2,
//! the wild animals of Age of Empires 2. This module holds the one rule table of the package: which unit
//! types the neutral owner can have, and how each one behaves.
//!
//! What the rules of the engine say about a neutral unit (each one has a test):
//!
//! - It is never a team and never counts for victory: a rule that lists the slots (the outcome, the statistics, the
//!   supply, the balances) never reads it. A neutral unit has no economy (the packer refuses a producer, a
//!   gatherer, a supply and so on on a neutral unit type).
//! - It is an enemy of every slot and of no other neutral unit (`turts_rules::relation`: a slot with no team entry
//!   is allied with itself only).
//! - A hostile neutral unit picks its targets by the normal rules of `acquire` (range, leash, nearest first, back
//!   home when it leaves the leash). It needs no sight of the target: a neutral owner has no fog.
//! - A passive neutral unit picks nothing. A unit of a slot never picks a passive neutral unit by itself (it
//!   would walk into every herd of animals); it can still attack it by an order.
//! - Fog is the normal rule: a slot sees a neutral unit only when its sight covers it.

use std::collections::BTreeMap;

use bevy_ecs::prelude::Resource;
use turts_mod_api::{NEUTRAL_OWNER, NeutralDef, NeutralStance};

/// The unit types of the neutral owner and their stance, by content id.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct NeutralRules {
    stances: BTreeMap<String, NeutralStance>,
}

impl NeutralRules {
    pub fn new(definition: &NeutralDef) -> Self {
        Self {
            stances: definition
                .units
                .iter()
                .map(|unit| (unit.unit.clone(), unit.stance))
                .collect(),
        }
    }

    /// The stance of a unit type, or `None` when the type is not a neutral type.
    pub fn stance_of(&self, content_id: &str) -> Option<NeutralStance> {
        self.stances.get(content_id).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.stances.is_empty()
    }
}

/// True when the unit of `entity` is a passive neutral unit: it never fires by itself, and no unit picks it
/// by itself.
pub(crate) fn is_passive_neutral(
    world: &bevy_ecs::world::World,
    entity: bevy_ecs::entity::Entity,
) -> bool {
    let Some(rules) = world.get_resource::<NeutralRules>() else {
        return false;
    };
    let entity = world.entity(entity);
    entity
        .get::<crate::Owner>()
        .is_some_and(|owner| is_neutral_owner(owner.0.0))
        && entity
            .get::<crate::UnitType>()
            .and_then(|kind| world.resource::<crate::UnitTypes>().get(kind.0))
            .and_then(|kind| rules.stance_of(&kind.content_id))
            == Some(NeutralStance::Passive)
}

/// True for the owner of a neutral unit.
pub const fn is_neutral_owner(owner: u8) -> bool {
    owner == NEUTRAL_OWNER
}
