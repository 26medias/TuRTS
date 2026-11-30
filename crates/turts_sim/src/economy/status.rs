//! Status effects of a weapon hit (API 0.2.26, gap G5).
//!
//! Industry practice: StarCraft (Lockdown, EMP, Stasis), Command & Conquer (EMP, Slow) and Age of
//! Empires keep a short timer on the unit for each effect, and the timer is refreshed by a new hit.
//! This module does the same, with a closed list of effects (`turts_mod_api::StatusEffect`).
//!
//! Rules (one place, repeated in docs/modding/guide.md):
//!
//! - A unit has at most one effect of each kind. A hit at tick `T` with a duration of `d` ticks
//!   sets the last tick of the effect to `T + d`. The effect is active at the ticks `T + 1` to
//!   `T + d`.
//! - A new hit of a kind that is active keeps the later end (a refresh; the duration does not add
//!   up). `Slow` keeps the lower percent while both are active.
//! - Different kinds are active together. `Stun` includes `DisableWeapon`.
//! - A hit that kills its target applies nothing.
//! - The state is the tick of the end of each effect. Nothing changes when an effect ends: the
//!   unit just stops being affected, so the sim writes the state only when a hit applies.
use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::{prelude::Resource, world::World};
use turts_mod_api::StatusEffect;

/// The effects on one unit. Each field is the LAST tick of the effect, or 0 for none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatusSet {
    pub stun_until: u32,
    pub slow_until: u32,
    /// The percent of the speed while slowed (1 to 99). Only read while `slow_until` is active.
    pub slow_percent: u8,
    pub disable_until: u32,
}

impl StatusSet {
    /// The effect is active at `now`.
    fn active(until: u32, now: u32) -> bool {
        until >= now && until != 0
    }

    pub fn stunned(&self, now: u32) -> bool {
        Self::active(self.stun_until, now)
    }

    /// The weapon cannot fire: a stun or a `DisableWeapon`.
    pub fn weapon_blocked(&self, now: u32) -> bool {
        self.stunned(now) || Self::active(self.disable_until, now)
    }

    /// The percent of the speed, when the unit is slowed.
    pub fn slow(&self, now: u32) -> Option<u8> {
        Self::active(self.slow_until, now).then_some(self.slow_percent)
    }

    /// The set after a hit at `now` that applies `effect` for `ticks` ticks.
    pub fn applied(mut self, effect: StatusEffect, now: u32, ticks: u32) -> Self {
        let until = now.saturating_add(ticks);
        match effect {
            StatusEffect::Stun => self.stun_until = self.stun_until.max(until),
            StatusEffect::DisableWeapon => self.disable_until = self.disable_until.max(until),
            StatusEffect::Slow { percent } => {
                if Self::active(self.slow_until, now) {
                    self.slow_percent = self.slow_percent.min(percent);
                    self.slow_until = self.slow_until.max(until);
                } else {
                    self.slow_percent = percent;
                    self.slow_until = until;
                }
            }
        }
        self
    }

    /// Every effect of this set ended before the tick before `now`: the set can go.
    pub(crate) fn finished(&self, now: u32) -> bool {
        [self.stun_until, self.slow_until, self.disable_until]
            .into_iter()
            .all(|until| until.saturating_add(1) < now)
    }

    /// An effect of this set ended at the tick before `now`.
    fn ended_before(&self, now: u32) -> bool {
        [self.stun_until, self.slow_until, self.disable_until]
            .into_iter()
            .any(|until| until != 0 && until.saturating_add(1) == now)
    }

    /// The effects that are active at `now`, with their last tick.
    pub fn rows(&self, now: u32) -> Vec<(StatusEffect, u32)> {
        let mut rows = Vec::new();
        if Self::active(self.stun_until, now) {
            rows.push((StatusEffect::Stun, self.stun_until));
        }
        if Self::active(self.slow_until, now) {
            rows.push((
                StatusEffect::Slow {
                    percent: self.slow_percent,
                },
                self.slow_until,
            ));
        }
        if Self::active(self.disable_until, now) {
            rows.push((StatusEffect::DisableWeapon, self.disable_until));
        }
        rows
    }
}

/// The effects of every unit. A resource of the world.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusEffects {
    pub(crate) units: BTreeMap<u32, StatusSet>,
    /// The tick of the last hit that applied an effect.
    pub(crate) last_applied: u32,
}

/// Test probe (cargo feature `test-probes`): put the effect on the unit as a hit would, at the
/// tick `now` for `ticks` ticks, with no weapon and no event. A test of the match record uses it.
#[cfg(feature = "test-probes")]
pub fn probe_apply(world: &mut World, unit: u32, effect: StatusEffect, ticks: u32) {
    let now = now(world);
    let mut effects = world.get_resource_or_insert_with(StatusEffects::default);
    let set = effects.units.get(&unit).copied().unwrap_or_default();
    effects.units.insert(unit, set.applied(effect, now, ticks));
}

/// One effect on one unit, for the wire and for the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusRow {
    pub unit: u32,
    pub effect: StatusEffect,
    /// The last tick of the effect.
    pub until: u32,
}

/// The active effects at one tick, in unit order, and whether they changed in this tick (a hit
/// applied, or an effect ended). A transport cache like `notices`: not audited state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusView {
    pub rows: Vec<StatusRow>,
    pub changed: bool,
}

impl StatusEffects {
    pub fn view(&self, now: u32) -> StatusView {
        let mut rows = Vec::new();
        let mut changed = self.last_applied == now;
        for (&unit, set) in &self.units {
            changed |= set.ended_before(now);
            rows.extend(set.rows(now).into_iter().map(|(effect, until)| StatusRow {
                unit,
                effect,
                until,
            }));
        }
        StatusView { rows, changed }
    }

    pub fn is_empty(&self) -> bool {
        self.units.is_empty()
    }
}

fn now(world: &World) -> u32 {
    world.get_resource::<crate::Tick>().map_or(0, |tick| tick.0)
}

/// The unit's weapon cannot act now because of a status effect (a stun or a disabled weapon).
pub(crate) fn weapon_blocked(world: &World, unit: u32) -> bool {
    world
        .get_resource::<StatusEffects>()
        .and_then(|effects| effects.units.get(&unit))
        .is_some_and(|set| set.weapon_blocked(now(world)))
}

/// The effect set of a unit (empty for a unit with none).
pub(crate) fn set_of(world: &World, unit: u32) -> StatusSet {
    world
        .get_resource::<StatusEffects>()
        .and_then(|effects| effects.units.get(&unit))
        .copied()
        .unwrap_or_default()
}

/// The stunned units and the percent of the speed of the slowed units, at this tick.
pub(crate) fn movement_effects(world: &World) -> (BTreeSet<u32>, BTreeMap<u32, u8>) {
    let mut stunned = BTreeSet::new();
    let mut slowed = BTreeMap::new();
    let Some(effects) = world.get_resource::<StatusEffects>() else {
        return (stunned, slowed);
    };
    if super::faults::on(world, super::faults::Fault::StunnedUnitMoves) {
        return (stunned, slowed);
    }
    let now = now(world);
    for (&unit, set) in &effects.units {
        if set.stunned(now) {
            stunned.insert(unit);
        } else if let Some(percent) = set.slow(now) {
            slowed.insert(unit, percent);
        }
    }
    (stunned, slowed)
}

/// Forget a unit that left the world.
pub(crate) fn remove_unit(world: &mut World, unit: u32) {
    if let Some(mut effects) = world.get_resource_mut::<StatusEffects>() {
        effects.units.remove(&unit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_is_active_for_exactly_its_duration() {
        let set = StatusSet::default().applied(StatusEffect::Stun, 10, 5);
        for tick in 11..=15 {
            assert!(set.stunned(tick), "tick {tick}");
        }
        assert!(!set.stunned(16));
    }

    #[test]
    fn a_second_hit_refreshes_and_does_not_add_up() {
        let set = StatusSet::default()
            .applied(StatusEffect::Stun, 10, 5)
            .applied(StatusEffect::Stun, 12, 5);
        assert_eq!(set.stun_until, 17, "the later end, not 15 + 5");
        let shorter = set.applied(StatusEffect::Stun, 13, 1);
        assert_eq!(
            shorter.stun_until, 17,
            "a shorter hit never shortens the effect"
        );
    }

    #[test]
    fn slow_keeps_the_stronger_percent_while_both_are_active() {
        let set = StatusSet::default()
            .applied(StatusEffect::Slow { percent: 50 }, 10, 10)
            .applied(StatusEffect::Slow { percent: 70 }, 12, 10);
        assert_eq!(set.slow(13), Some(50));
        assert_eq!(set.slow_until, 22);
        // When the old slow has ended, the new one starts fresh.
        let later = set.applied(StatusEffect::Slow { percent: 80 }, 30, 5);
        assert_eq!(later.slow(31), Some(80));
    }

    #[test]
    fn kinds_are_independent_and_stun_blocks_the_weapon() {
        let set = StatusSet::default().applied(StatusEffect::DisableWeapon, 1, 3);
        assert!(set.weapon_blocked(2));
        assert!(!set.stunned(2));
        let set = StatusSet::default().applied(StatusEffect::Stun, 1, 3);
        assert!(set.weapon_blocked(2));
    }

    #[test]
    fn a_finished_set_can_go_one_tick_after_its_end_is_reported() {
        let set = StatusSet::default().applied(StatusEffect::Stun, 10, 3);
        assert!(!set.finished(14), "the end is reported at tick 14");
        assert!(set.finished(15));
    }

    #[test]
    fn the_view_reports_a_change_at_the_hit_and_at_the_end() {
        let mut effects = StatusEffects::default();
        let set = StatusSet::default().applied(StatusEffect::Stun, 10, 3);
        effects.units.insert(7, set);
        effects.last_applied = 10;
        assert!(effects.view(10).changed);
        assert!(!effects.view(11).changed);
        assert!(!effects.view(13).changed);
        let ended = effects.view(14);
        assert!(
            ended.changed && ended.rows.is_empty(),
            "the end of an effect is a change"
        );
        assert!(!effects.view(15).changed);
    }
}
