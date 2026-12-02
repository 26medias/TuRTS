//! Take control (API 0.2.26, gap G6).
//!
//! Industry practice: StarCraft's Mind Control (a spell, kept for good), Red Alert 2's Yuri Master
//! (the unit stays under control while the controller lives) and Generals' Black Lotus (a
//! capture that needs a few seconds in contact, and that damage does not stop) all give the
//! controller a time in range. This module does the channel of Generals and the permanent result
//! of StarCraft: the weapon holds a target for `channel_ms`, and then the target changes owner for
//! good. A package that wants the control to end writes a script (the operation `change_owner`).
//!
//! The channel is state of the weapon only: `(target, ticks, health at the last tick)`. It starts
//! again when the target changes, when the weapon has no legal target in range (the target
//! leaves range, dies, or stops being legal), and, with `break_on_damage`, when the converter
//! lost health since the last tick. The change of owner is the engine's one function
//! (`gameops::apply::change_owner_core`): the same function as the script operation, so supply
//! and income rows, orders, pending movement and fog follow the same rules. It runs as one
//! captured operation, so the audit sees it as one step.
use std::collections::BTreeMap;

use bevy_ecs::{prelude::Resource, world::World};

use super::combat::Healths;

/// One running channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Channel {
    pub(crate) target: u32,
    pub(crate) ticks: u32,
    pub(crate) health: u64,
}

/// The channels of the converter weapons, by unit id of the weapon.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct ConvertChannels(pub(crate) BTreeMap<u32, Channel>);

impl ConvertChannels {
    /// The ticks that the weapon `weapon` has channelled on its target.
    pub fn ticks_of(&self, weapon: u32) -> Option<(u32, u32)> {
        self.0
            .get(&weapon)
            .map(|channel| (channel.target, channel.ticks))
    }
}

/// Run one tick of the channel of `weapon`. `target` is the legal target of this tick, or `None`.
/// Returns the target and the number of ticks of the channel when it is complete. The channel then
/// started `ticks - 1` ticks before this tick (a restart counts as a new start: a new target, or
/// damage with `break_on_damage`, sets the count to 0). `land_conversions` (combat.rs) uses the
/// start tick to decide between two conversions of one unit.
pub(crate) fn advance(
    world: &mut World,
    weapon: u32,
    target: Option<u32>,
    channel_ticks: u32,
    break_on_damage: bool,
) -> Option<(u32, u32)> {
    let health = world
        .get_resource::<Healths>()
        .and_then(|healths| healths.0.get(&weapon).copied())
        .unwrap_or(0);
    let early = super::faults::on(world, super::faults::Fault::EarlyConversion);
    let mut channels = world.get_resource_mut::<ConvertChannels>()?;
    let Some(target) = target else {
        channels.0.remove(&weapon);
        return None;
    };
    let entry = channels.0.entry(weapon).or_insert(Channel {
        target,
        ticks: 0,
        health,
    });
    if entry.target != target {
        *entry = Channel {
            target,
            ticks: 0,
            health,
        };
    } else if break_on_damage && health < entry.health {
        entry.ticks = 0;
    }
    entry.health = health;
    entry.ticks = entry.ticks.saturating_add(1);
    let needed = if early {
        channel_ticks.div_ceil(2)
    } else {
        channel_ticks
    };
    if entry.ticks >= needed {
        let ticks = entry.ticks;
        channels.0.remove(&weapon);
        Some((target, ticks))
    } else {
        None
    }
}

/// Forget the channel of a weapon, and every channel on a unit that changed its owner.
pub(crate) fn forget_channel(world: &mut World, unit: u32) {
    if let Some(mut channels) = world.get_resource_mut::<ConvertChannels>() {
        channels.0.remove(&unit);
        channels.0.retain(|_, channel| channel.target != unit);
    }
}

/// Drop the channels of weapons that no longer exist.
pub(crate) fn retain_live(world: &mut World, live: impl Fn(u32) -> bool) {
    if let Some(mut channels) = world.get_resource_mut::<ConvertChannels>()
        && !channels.0.is_empty()
    {
        channels.0.retain(|weapon, _| live(*weapon));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(health: u64) -> World {
        let mut world = World::new();
        world.insert_resource(ConvertChannels::default());
        world.insert_resource(Healths(BTreeMap::from([(1, health)])));
        world
    }

    #[test]
    fn the_channel_completes_on_the_last_tick_and_only_then() {
        let mut world = world(10);
        for tick in 1..=4 {
            assert_eq!(
                advance(&mut world, 1, Some(9), 5, false),
                None,
                "tick {tick}"
            );
        }
        assert_eq!(advance(&mut world, 1, Some(9), 5, false), Some((9, 5)));
        assert!(world.resource::<ConvertChannels>().0.is_empty());
    }

    #[test]
    fn leaving_range_or_changing_target_starts_again() {
        let mut world = world(10);
        for _ in 0..4 {
            advance(&mut world, 1, Some(9), 5, false);
        }
        advance(&mut world, 1, None, 5, false);
        assert_eq!(
            advance(&mut world, 1, Some(9), 5, false),
            None,
            "no progress kept"
        );
        for _ in 0..3 {
            advance(&mut world, 1, Some(9), 5, false);
        }
        assert_eq!(
            advance(&mut world, 1, Some(8), 5, false),
            None,
            "a new target restarts"
        );
        assert_eq!(
            world.resource::<ConvertChannels>().ticks_of(1),
            Some((8, 1))
        );
    }

    #[test]
    fn damage_breaks_the_channel_only_when_the_package_says_so() {
        for (break_on_damage, expected) in [(true, Some((9, 1))), (false, Some((9, 4)))] {
            let mut world = world(10);
            for _ in 0..3 {
                advance(&mut world, 1, Some(9), 9, break_on_damage);
            }
            world.resource_mut::<Healths>().0.insert(1, 9);
            advance(&mut world, 1, Some(9), 9, break_on_damage);
            assert_eq!(
                world.resource::<ConvertChannels>().ticks_of(1),
                expected,
                "break_on_damage {break_on_damage}"
            );
        }
    }
}
