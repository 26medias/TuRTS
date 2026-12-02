//! Weapon and health state, plus the fixed-tick combat phase.
//!
//! # Damage in one tick (simultaneous damage)
//!
//! Industry practice: StarCraft and StarCraft II resolve the attacks of one game loop so that two
//! units can kill each other at the same moment (a unit whose attack has started still deals its
//! damage). A fixed order of units, by map side or by unit id, would let one side win every
//! mirrored fight. The combat phase therefore has two parts, and no order of units can change a
//! result:
//!
//! 1. Shots (`run_combat`, loop over the weapons). Every weapon decides against the state at the
//!    START of the phase: all units that are alive at the start can fire, and a target is chosen
//!    from the health of the start. A shot spends its ammo, starts its cooldown and writes its
//!    `Fired` event (`applied` is the damage against the health of the start: no more than that
//!    health). No health changes in this part.
//! 2. Effects (`land_damage`, `apply_pending_effects`, `land_conversions`). The damage of all shots
//!    is summed for each target and applied at once, then the units with no health left are
//!    removed, then the status effects of the hits, then the conversions.
//!
//! Rules for the corner cases (none depends on a side or on a unit id):
//!
//! - Overkill: every shot at a target is spent, also when other shots already kill it (the
//!   StarCraft rule). `Fired.applied` of each shot is its damage against the health of the start.
//! - Mutual kill: two units that can kill each other in one tick both die in that tick.
//! - Heal and damage: a heal (`field.rs`, `repair.rs`) runs before the combat phase and is capped at
//!   the maximum health. The damage of the tick is applied to the healed health. A heal cannot
//!   keep alive a unit that the damage of the same tick kills after the heal.
//! - A stun, slow or disable that a hit puts on a target does not stop a shot of the same tick
//!   (the shots read the effects of the start). A target that dies in the tick takes no effect.
//! - Conversion and death in the same tick: death wins. A conversion lands only when its target
//!   and its converter are both alive after the damage of the tick.
//! - Two conversions of one target by different slots in the same tick: the channel that started
//!   first wins; only an exact tie (the same start tick) fails, and then both channels start again.
//!   A converter that is the target of another conversion of the same tick does not convert, unless
//!   its own channel started strictly earlier (two converters that convert each other: the earlier
//!   start converts, an exact tie gives neither).
//! - Kill credit: the slot that dealt the most damage to the dead unit in that tick gets it
//!   (a tie: the lower slot); in that slot the weapon with the largest hit (a tie: the lower id).
//!   Only the record of the kill (`Killed { by }`, `killer_slot`) depends on this choice.
//! - A unit that was spawned in this tick is not a target in this tick (the engine refuses to remove
//!   a unit in the tick of its spawn, so a lethal hit could not land). It can be hit from the next
//!   tick.
//! - A hit that cannot land (the engine refuses the health write or the removal of the dead unit) is
//!   a broken invariant of the engine, not a result of the match: the engine stops with a message
//!   (`land_damage`).
//! - The order of the records inside a tick is by unit id. It changes no result.

use std::collections::BTreeMap;

use bevy_app::{App, FixedUpdate};
use bevy_ecs::{prelude::Resource, schedule::IntoScheduleConfigs, world::World};
use turts_mod_api::{ContentId, SlotRelation, WeaponStat};

use super::{
    events::{EconomyEventKind, RemoveCause},
    ledger::Endpoint,
    power,
    research::{Disabled, ResearchState, modifier},
    transaction::{self, Transaction},
};
use crate::{
    Owner, RejectReason, SimClock, UnitId, UnitType, bootstrap::InstalledCatalog,
    registry::UnitTypes, world::Position,
};

/// Current weapon condition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum WeaponStatus {
    #[default]
    Ready,
    Cooling,
    NoTarget,
    OutOfAmmo,
}

/// Cooldown and most recent targeting information for a weapon.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct WeaponState {
    pub(crate) cooldown: u32,
    pub(crate) status: WeaponStatus,
    pub(crate) last_target: Option<u32>,
    pub(crate) ordered_target_fired: Option<u32>,
}

/// Weapon states indexed by unit id.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Weapons(pub(crate) BTreeMap<u32, WeaponState>);

/// Current hit points indexed by unit id.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Healths(pub(crate) BTreeMap<u32, u64>);

/// Install the Combat phase system.
pub(crate) fn install(app: &mut App) {
    app.add_systems(
        FixedUpdate,
        (
            // API 0.2.26: the fields of this tick (and their repair) come before the weapons use them.
            super::field::run_fields
                .in_set(crate::plugin::SimSet::Combat)
                .before(run_combat)
                .run_if(not_stopped),
            run_combat
                .in_set(crate::plugin::SimSet::Combat)
                .run_if(not_stopped),
        ),
    );
}

fn not_stopped(
    stopped: Option<bevy_ecs::prelude::Res<crate::economy::events::MatchStopped>>,
) -> bool {
    stopped.is_none()
}

#[derive(Clone)]
struct WeaponParameters {
    owner: u8,
    range: f32,
    range_mode: turts_mod_api::WeaponRangeMode,
    radius: f32,
    damage: u64,
    damage_type: Option<String>,
    bonus: Vec<turts_mod_api::DamageBonus>,
    modifier: Result<u64, RejectReason>,
    cooldown_ticks: Result<u32, RejectReason>,
    ammo: Option<(ContentId, u64)>,
    targets: SlotRelation,
    /// API 0.2.26: the movement layers that the weapon can hit.
    layers: turts_mod_api::TargetLayers,
    /// API 0.2.26: the effects of a hit, with their duration in ticks (a duration that does not
    /// fit in ticks drops the effect).
    on_hit: Vec<(turts_mod_api::OnHitDef, u32)>,
    /// API 0.2.26: the conversion channel, with its length in ticks.
    convert: Option<(turts_mod_api::ConvertDef, u32)>,
}

#[derive(Clone, Copy)]
struct ObservedOwner {
    slot: u8,
    sight: Option<[bool; turts_mod_api::SLOT_COUNT as usize]>,
    /// A passive neutral unit (API 0.2.27): no unit picks it as an automatic target.
    passive_neutral: bool,
    /// The unit moves in the Air layer (API 0.2.26).
    air: bool,
    /// The unit type (an index of `UnitTypes`), for the armour names.
    kind: usize,
}

struct CombatIndex<'a> {
    grid: &'a crate::grid::UniformGrid,
    points: &'a [crate::grid::GridPoint],
    targets: &'a [(ObservedOwner, bevy_math::Vec2, f32)],
    max_radius: f32,
    /// The armour class and tags of each unit type, when a weapon uses them (`on_hit`, `convert`).
    armour_names: &'a [Vec<String>],
    /// The units that were spawned in this tick, sorted. No weapon picks one of them in this
    /// tick: the removal of a unit that was spawned in the same tick is refused, so a lethal hit
    /// could not land (`land_damage`). They can be hit from the next tick.
    spawned: &'a [u32],
}

impl CombatIndex<'_> {
    /// The target `id` has an armour class or tag in `list` (empty: any).
    fn names_match(&self, id: u32, list: &[String]) -> bool {
        list.is_empty()
            || self
                .points
                .binary_search_by_key(&id, |point| point.id)
                .ok()
                .and_then(|index| self.armour_names.get(self.targets[index].0.kind))
                .is_some_and(|names| super::field::matches_names(names, list))
    }
}

/// Run each enabled weapon once, then apply all damage of the tick together (see the module
/// documentation). The order of the weapons (by unit id) changes no result: the shots read the
/// state of the start of the phase, and the effects of all shots land after the last shot.
pub(crate) fn run_combat(world: &mut World) {
    if !world.contains_resource::<Weapons>()
        || !world.contains_resource::<Healths>()
        || !world.contains_resource::<InstalledCatalog>()
        || !world.contains_resource::<UnitTypes>()
    {
        return;
    }
    let mut entities = BTreeMap::new();
    let mut points = Vec::new();
    let mut owners = BTreeMap::new();
    let mut positions = BTreeMap::new();
    let mut radii = BTreeMap::new();
    let mut max_radius = 0.0_f32;
    let sight = crate::visibility::active_basis_shared(world);
    for entity in world.iter_entities() {
        let (Some(id), Some(position), Some(owner)) = (
            entity.get::<UnitId>(),
            entity.get::<Position>(),
            entity.get::<Owner>(),
        ) else {
            continue;
        };
        let passive_neutral = crate::neutral::is_passive_neutral(world, entity.id());
        let entry = entity
            .get::<UnitType>()
            .and_then(|kind| world.resource::<UnitTypes>().get(kind.0));
        let radius = entry.map_or(0.0, |kind| kind.radius);
        let air = entry.is_some_and(crate::registry::UnitTypeEntry::is_air);
        radii.insert(id.0, radius);
        max_radius = max_radius.max(radius);
        entities.insert(id.0, entity.id());
        points.push(crate::grid::GridPoint {
            id: id.0,
            position: position.0,
        });
        owners.insert(
            id.0,
            ObservedOwner {
                slot: owner.0.0,
                sight: sight.as_ref().map(|basis| {
                    std::array::from_fn(|viewer| basis.unit_permitted(viewer as u8, id.0))
                }),
                passive_neutral,
                air,
                kind: entity.get::<UnitType>().map_or(0, |kind| kind.0.0 as usize),
            },
        );
        positions.insert(id.0, position.0);
    }
    points.sort_unstable_by_key(|point| point.id);
    super::convert::retain_live(world, |weapon| entities.contains_key(&weapon));
    let cell_size = world
        .resource::<InstalledCatalog>()
        .0
        .units
        .values()
        .filter_map(|unit| unit.weapon.as_ref().map(|weapon| weapon.range))
        .fold(f32::EPSILON, f32::max);
    let grid = crate::grid::UniformGrid::new(&points, cell_size);
    // Candidate indices already name a point. Resolve immutable phase metadata
    // once, rather than searching three maps for every weapon/candidate pair.
    // Health does not change during the shots: the damage lands after the last weapon.
    let targets = points
        .iter()
        .map(|point| (owners[&point.id], positions[&point.id], radii[&point.id]))
        .collect::<Vec<_>>();
    let armour_names: Vec<Vec<String>> = {
        let catalog = &world.resource::<InstalledCatalog>().0;
        if catalog.units.values().any(|unit| {
            unit.weapon
                .as_ref()
                .is_some_and(|weapon| !weapon.on_hit.is_empty() || weapon.convert.is_some())
        }) {
            world
                .resource::<UnitTypes>()
                .entries()
                .iter()
                .map(|entry| super::field::armour_names(catalog, &entry.content_id))
                .collect()
        } else {
            Vec::new()
        }
    };
    let mut spawned: Vec<u32> = world
        .get_resource::<crate::economy::events::SpawnedThisTick>()
        .map(|spawned| spawned.0.iter().map(|state| state.unit_id).collect())
        .unwrap_or_default();
    spawned.sort_unstable();
    let combat_index = CombatIndex {
        grid: &grid,
        points: &points,
        targets: &targets,
        max_radius,
        armour_names: &armour_names,
        spawned: &spawned,
    };
    // The keys of a `BTreeMap` are sorted by unit id. The order is the order of the records only.
    let weapon_ids = world
        .resource::<Weapons>()
        .0
        .keys()
        .copied()
        .collect::<Vec<_>>();
    let mut pending_effects: Vec<PendingEffects> = Vec::new();
    let mut landings: Vec<(u32, Landing)> = Vec::new();
    let mut conversions: Vec<Conversion> = Vec::new();
    for weapon in weapon_ids {
        if world.resource::<Disabled>().0.contains(&weapon) {
            continue;
        };
        let Some(entity) = entities.get(&weapon).copied() else {
            continue;
        };
        // No unit is removed during the shots. The check stays as a guard for a unit that
        // another system removed after the index was built.
        if world.get::<UnitId>(entity).is_none() {
            continue;
        }
        let Some(parameters) = weapon_parameters(world, world.entity(entity)) else {
            continue;
        };
        let order = world
            .entity(entity)
            .get::<crate::orders::UnitOrders>()
            .and_then(|orders| orders.current.as_ref())
            .or_else(|| {
                world
                    .get_resource::<crate::orders::PlainMoveOrderIdentities>()
                    .and_then(|orders| orders.0.get(&weapon))
            });
        let order_definition = order.and_then(|order| {
            world
                .resource::<InstalledCatalog>()
                .0
                .orders
                .get(&order.order)
                .filter(|definition| definition.behaviour == order.behaviour)
        });
        // An active authored identity is trusted only when it resolves in the
        // installed match catalog and its behavior agrees with the captured
        // order. Never infer a mutable or missing definition from the order.
        if order.is_some() && order_definition.is_none() {
            continue;
        }
        let fire_policy = order_definition.and_then(|definition| definition.fire);
        let suppressed_by_fire_policy = order.is_some_and(|order| {
            matches!(
                order.behaviour,
                turts_mod_api::Behaviour::Move | turts_mod_api::Behaviour::Hold
            )
        }) && fire_policy == Some(turts_mod_api::FirePolicy::Never);
        let stops_for_engage = order.is_some_and(|order| {
            order.behaviour == turts_mod_api::Behaviour::Attack
                && matches!(order.target, crate::orders::OrderTargetSim::Point(_))
                && order_definition.is_some_and(|definition| {
                    definition.engage == Some(turts_mod_api::EngagePolicy::StopAndFire)
                })
        });
        let suppressed_by_engage = order.is_some_and(|order| {
            order.behaviour == turts_mod_api::Behaviour::Attack
                && matches!(order.target, crate::orders::OrderTargetSim::Point(_))
        }) && !stops_for_engage;
        let origin = positions[&weapon];
        let ordered_attack = order.is_some_and(|order| {
            order.behaviour == turts_mod_api::Behaviour::Attack
                && matches!(order.target, crate::orders::OrderTargetSim::Unit(_))
        });
        let focus = order.and_then(|order| match order.target {
            crate::orders::OrderTargetSim::Unit(target)
                if order.behaviour == turts_mod_api::Behaviour::Attack =>
            {
                Some(target)
            }
            _ => None,
        });
        let focus = focus.or_else(|| {
            world
                .get::<crate::orders::UnitOrders>(entity)
                .and_then(|orders| orders.acquired)
                .filter(|state| !state.returning)
                .map(|state| state.target)
        });
        // A weapon acts only when the supply rule, the repair action and the status effects of
        // the unit (a stun or a disabled weapon, API 0.2.26) all allow it.
        let usable = power::weapon_enabled(world, weapon)
            && (super::faults::on(world, super::faults::Fault::StunnedWeaponFires)
                || !super::status::weapon_blocked(world, weapon));
        let target = if suppressed_by_fire_policy
            || suppressed_by_engage
            // A passive neutral unit never fires by itself (API 0.2.27).
            || crate::neutral::is_passive_neutral(world, entity)
            || !usable
            || super::repair::active_action(world, weapon)
        {
            None
        } else {
            choose_target(world, origin, &parameters, &combat_index, focus)
        };
        if target.is_some()
            && stops_for_engage
            && world
                .entity(entity)
                .get::<crate::world::MoveTarget>()
                .is_some()
        {
            crate::economy::transaction::capture_post_movement_order_operation(
                world,
                weapon,
                |world| {
                    world
                        .entity_mut(entity)
                        .remove::<crate::world::MoveTarget>();
                },
            );
        }
        // API 0.2.26 (take control): a weapon with `convert` does not shoot. It channels.
        if let Some((convert, channel_ticks)) = &parameters.convert {
            if let Some((done, ticks)) = super::convert::advance(
                world,
                weapon,
                target,
                *channel_ticks,
                convert.break_on_damage,
            ) {
                // The conversion lands after the damage of the tick (`land_conversions`). The
                // channel started `ticks - 1` ticks before this tick.
                let now = world.resource::<crate::Tick>().0;
                conversions.push(Conversion {
                    target: done,
                    slot: parameters.owner,
                    weapon,
                    started: now.saturating_sub(ticks.saturating_sub(1)),
                });
            }
            continue;
        }
        let ready = target.filter(|_| {
            world
                .resource::<Weapons>()
                .0
                .get(&weapon)
                .is_some_and(|state| state.cooldown <= 1)
        });
        let resolved = ready.map(|target| resolve_hit(world, target, &parameters));
        let hit = resolved.map(|result| result.map(|(damage, _)| damage));
        let armour = resolved
            .and_then(|result| result.ok())
            .and_then(|(_, armour)| armour);
        // API 0.2.26 (status effects): the effects of this hit that apply to this target.
        let on_hit: Vec<(turts_mod_api::StatusEffect, u32)> = ready
            .map(|target| {
                parameters
                    .on_hit
                    .iter()
                    .filter(|(row, _)| combat_index.names_match(target, &row.against))
                    .map(|(row, ticks)| (row.effect, *ticks))
                    .collect()
            })
            .unwrap_or_default();
        let mut shot = Shot {
            ordered_attack: ordered_attack && target.is_some() && focus == target,
            hit: hit.unwrap_or(Err(RejectReason::UnknownUnit)),
            armour,
            on_hit,
            applies: false,
            landed: None,
        };
        let fire_enabled = usable && !super::repair::active_action(world, weapon);
        let fired = transaction::transact(world, |tx| {
            tx.mark_m3();
            let mut state = tx.weapon_state(weapon)?;
            // Attack-move needs acquisition state even when cooldown or ammo
            // blocks a shot. Keep the legacy M3 weapon history unchanged for
            // units without an authored StopAndFire point order.
            if stops_for_engage {
                state.last_target = target;
            }
            if state.cooldown > 0 {
                state.cooldown -= 1;
            }
            if state.cooldown > 0 {
                state.status = WeaponStatus::Cooling;
                tx.stage_weapon(weapon, state);
                return Ok(());
            }

            let Some(target) = target.filter(|_| fire_enabled) else {
                state.status = WeaponStatus::NoTarget;
                if focus.is_none() || state.last_target != focus {
                    state.last_target = None;
                }
                tx.stage_weapon(weapon, state);
                return Ok(());
            };
            fire(tx, weapon, target, &parameters, &mut state, &mut shot)
        });
        if fired.is_ok()
            && let Some(target) = ready
        {
            if let Some(hit) = shot.landed.filter(|hit| *hit > 0) {
                let landing = (
                    target,
                    Landing {
                        weapon,
                        slot: parameters.owner,
                        hit,
                    },
                );
                if super::faults::on(world, super::faults::Fault::SequentialDamage) {
                    // The fault: the damage lands now, so the next weapon sees it.
                    land_damage(world, vec![landing]);
                } else {
                    landings.push(landing);
                }
            }
            if shot.applies {
                pending_effects.push((target, parameters.owner, shot.on_hit));
            }
        }
    }
    // Part 2: every effect of the tick lands now, after the last shot.
    land_damage(world, landings);
    apply_pending_effects(world, pending_effects);
    land_conversions(world, conversions);
}

/// One shot that fired in this tick: the weapon, its owner slot and the damage of the hit after
/// the table and the armour (the damage that it would do to a target with enough health).
#[derive(Clone, Copy)]
struct Landing {
    weapon: u32,
    slot: u8,
    hit: u64,
}

/// One conversion channel that completed in this tick, and the tick in which it started (a restart
/// of the channel counts as a new start).
#[derive(Clone, Copy)]
struct Conversion {
    target: u32,
    slot: u8,
    weapon: u32,
    started: u32,
}

/// The weapon that gets the credit of a kill (see the module documentation): the slot with the
/// largest total damage on the target (a tie: the lower slot), and in that slot the largest hit
/// (a tie: the lower weapon id). The choice changes the record of the kill and no other result.
fn killer_of(shots: &[Landing]) -> u32 {
    let slot_total = |slot: u8| {
        shots
            .iter()
            .filter(|shot| shot.slot == slot)
            .fold(0_u64, |sum, shot| sum.saturating_add(shot.hit))
    };
    shots
        .iter()
        .min_by_key(|shot| {
            (
                std::cmp::Reverse(slot_total(shot.slot)),
                shot.slot,
                std::cmp::Reverse(shot.hit),
                shot.weapon,
            )
        })
        .map_or(0, |shot| shot.weapon)
}

/// Apply the damage of all shots of the tick (part 2 of the combat phase): the hits on one target
/// are summed and taken from its health once, in one transaction for each target, and a target
/// with no health left is removed. The order of the targets is the order of the records only.
///
/// A hit that cannot land is not an input error. Each target was alive at the start of the phase
/// and its shots are spent, so a refused health write or a refused removal is a broken invariant
/// of the engine, and the engine stops with a message at once. A silent failure would leave a
/// target that cannot die and a shooter that spends ammo on it in each tick.
fn land_damage(world: &mut World, landings: Vec<(u32, Landing)>) {
    let mut by_target: BTreeMap<u32, Vec<Landing>> = BTreeMap::new();
    for (target, landing) in landings {
        by_target.entry(target).or_default().push(landing);
    }
    for (target, shots) in by_target {
        let total = shots
            .iter()
            .fold(0_u64, |sum, shot| sum.saturating_add(shot.hit));
        let landed = transaction::transact(world, |tx| {
            tx.mark_m3();
            let remaining = tx.health(target)?.saturating_sub(total);
            tx.stage_health(target, remaining);
            if remaining == 0 {
                transaction::remove_unit(
                    tx,
                    target,
                    RemoveCause::Killed {
                        by: killer_of(&shots),
                    },
                )?;
            }
            Ok(())
        });
        if let Err(reason) = landed {
            panic!(
                "the damage on unit {target} cannot land in tick {}: {reason:?} (the shots at it \
                 are spent and their damage is lost; a target whose removal fails cannot die)",
                world.resource::<crate::Tick>().0
            );
        }
    }
}

/// Apply the conversions of the tick, after the damage (part 2 of the combat phase). The rules:
///
/// - A conversion lands only when its target and its converter are alive.
/// - Two conversions of one target by different slots in one tick: the channel that STARTED first
///   wins (the player who started first must not lose to a later start). Only an exact tie (the
///   same start tick, and so the same end tick, which is this tick) fails, and then both channels
///   start again. Several converters of one slot on one target convert it once.
/// - A converter that is itself the target of a conversion of this tick does not convert, unless
///   its own channel started strictly before the channel that converts it. Two converters that
///   convert each other follow the same rule: the earlier start converts, an exact tie gives
///   neither. The rule reads the conversions of the tick before any of them lands, so it does not
///   depend on the order.
///
/// The conversions that land are applied in order of their start (then by weapon id, which
/// changes no result), so a converter always converts before it is converted.
fn land_conversions(world: &mut World, conversions: Vec<Conversion>) {
    let alive = |world: &World, unit: u32| {
        world
            .resource::<Healths>()
            .0
            .get(&unit)
            .is_some_and(|health| *health > 0)
    };
    let dead_converts = super::faults::on(world, super::faults::Fault::DeadConverterConverts);
    let converted_converts =
        super::faults::on(world, super::faults::Fault::ConvertedConverterConverts);
    let mut by_target: BTreeMap<u32, Vec<Conversion>> = BTreeMap::new();
    for conversion in conversions {
        if alive(world, conversion.target) && (dead_converts || alive(world, conversion.weapon)) {
            by_target
                .entry(conversion.target)
                .or_default()
                .push(conversion);
        }
    }
    let mut winners: Vec<Conversion> = Vec::new();
    for rows in by_target.values() {
        let first = rows.iter().map(|row| row.started).min().unwrap_or(0);
        let leaders: Vec<&Conversion> = rows.iter().filter(|row| row.started == first).collect();
        if leaders.iter().any(|row| row.slot != leaders[0].slot) {
            continue;
        }
        if let Some(row) = leaders.iter().min_by_key(|row| row.weapon) {
            winners.push(**row);
        }
    }
    let mut kept: Vec<Conversion> = winners
        .iter()
        .filter(|row| {
            converted_converts
                || !winners
                    .iter()
                    .any(|other| other.target == row.weapon && other.started <= row.started)
        })
        .copied()
        .collect();
    kept.sort_by_key(|row| (row.started, row.weapon));
    for row in kept {
        // A refusal (a busy target) changes nothing.
        let _ = crate::gameops::convert_unit(world, row.target, row.slot, row.weapon);
    }
}

/// The effects of one hit, applied at the end of the phase: the target, the owner of the weapon,
/// and the effects with their duration in ticks.
type PendingEffects = (u32, u8, Vec<(turts_mod_api::StatusEffect, u32)>);

/// Put the effects of this tick's hits on their targets, in one transaction each (API 0.2.26).
fn apply_pending_effects(world: &mut World, pending: Vec<PendingEffects>) {
    let now = world.resource::<crate::Tick>().0;
    for (target, source_owner, effects) in pending {
        // A target that died later in the phase takes nothing.
        if !world
            .resource::<Healths>()
            .0
            .get(&target)
            .is_some_and(|health| *health > 0)
        {
            continue;
        }
        let set = effects.iter().fold(
            super::status::set_of(world, target),
            |set, (effect, ticks)| set.applied(*effect, now, *ticks),
        );
        let before = super::status::set_of(world, target);
        let _ = transaction::transact(world, |tx| {
            tx.stage_status(target, set);
            // One event for each effect that the hit changed (a refresh that changes nothing
            // gives none), for the audit log and for tools.
            for (effect, until) in set.rows(now) {
                if !before.rows(now).contains(&(effect, until)) {
                    tx.stage_event(
                        source_owner,
                        EconomyEventKind::StatusApplied {
                            target,
                            effect,
                            until_tick: until,
                        },
                    )?;
                }
            }
            Ok(())
        });
    }
}

fn weapon_parameters(
    world: &World,
    entity: bevy_ecs::world::EntityRef<'_>,
) -> Option<WeaponParameters> {
    let owner = entity.get::<crate::Owner>()?.0.0;
    let unit_type = entity.get::<UnitType>()?.0;
    let type_entry = world.resource::<UnitTypes>().get(unit_type)?;
    let unit_def = ContentId::parse(&type_entry.content_id).ok()?;
    let definition = world
        .resource::<InstalledCatalog>()
        .0
        .units
        .get(&unit_def)?;
    let weapon_def = definition.weapon.as_ref()?;
    let tick_hz = u32::from(world.resource::<SimClock>().tick_hz);
    // API 0.2.31: research changes the cooldown and the range of the weapon of this slot and type.
    let cooldown_ms = super::stats::slot_u64(
        world,
        owner,
        turts_mod_api::StatKind::WeaponCooldown,
        &type_entry.content_id,
        None,
        None,
        weapon_def.cooldown_ms,
    );
    let cooldown_ticks = crate::boot_m3::try_weapon_cooldown_ticks(cooldown_ms, tick_hz)
        .ok_or(RejectReason::ArithmeticOverflow);
    let research = world.resource::<ResearchState>();
    let modifier = modifier(
        research,
        &world.resource::<InstalledCatalog>().0,
        owner,
        &unit_def,
        WeaponStat::Damage,
    )
    // API 0.2.26: the fields that reach the unit add to the damage of its hits.
    .and_then(|research| {
        let unit = entity
            .get::<UnitId>()
            .ok_or(RejectReason::IntegrityViolation)?
            .0;
        let field = super::field::weapon_damage(world, unit)?;
        research
            .checked_add(field)
            .ok_or(RejectReason::ArithmeticOverflow)
    });
    Some(WeaponParameters {
        owner,
        range: super::stats::slot_f32(
            world,
            owner,
            turts_mod_api::StatKind::WeaponRange,
            &type_entry.content_id,
            weapon_def.range,
        ),
        range_mode: weapon_def.range_mode,
        radius: type_entry.radius,
        damage: weapon_def.damage,
        damage_type: weapon_def.damage_type.clone(),
        bonus: weapon_def.bonus.clone(),
        modifier,
        cooldown_ticks,
        ammo: weapon_def
            .ammo
            .as_ref()
            .map(|ammo| (ammo.item.clone(), ammo.per_shot)),
        targets: weapon_def.targets.slots,
        layers: weapon_def.targets.layers,
        on_hit: weapon_def
            .on_hit
            .iter()
            .filter_map(|row| {
                let ticks = crate::boot_m3::try_weapon_cooldown_ticks(row.duration_ms, tick_hz)?;
                Some((row.clone(), ticks))
            })
            .collect(),
        convert: weapon_def.convert.as_ref().and_then(|convert| {
            let ticks = crate::boot_m3::try_weapon_cooldown_ticks(convert.channel_ms, tick_hz)?;
            Some((convert.clone(), ticks.max(1)))
        }),
    })
}

/// The one range rule of a weapon: `point` is in range of a weapon at `origin` when the squared
/// distance is at most the squared range. Target choice (`choose_target`) and the approach of an
/// Attack order (`weapon_stand_off`) both decide with this function, so a unit that ends its
/// approach is in range by the same test that lets its weapon fire.
pub(crate) fn within_weapon_range(
    origin: bevy_math::Vec2,
    point: bevy_math::Vec2,
    range: f32,
) -> bool {
    origin.distance_squared(point) <= range * range
}

/// The point from which a weapon of `range` can fire at `target`, on the line from `target` to
/// `from`: the ring point at distance `range` from `target`.
///
/// The ring point is a real number that `f32` cannot store, so its stored value can lie a few
/// rounding steps outside the range, and `within_weapon_range` then refuses it (a unit that
/// stopped there never fired). A ring point that passes the rule is returned unchanged. A ring
/// point that fails it is moved toward `target`, one step at a time, until the rule holds
/// (`step_toward`). The weapon range is not changed.
///
/// The loop ends, and the result is in range, by construction and not by a tuned margin:
/// - A step moves each coordinate that is not yet the coordinate of `target` toward it, and
///   never past it. So the two offsets from `target` only fall, and a coordinate that has
///   reached the coordinate of `target` stays there.
/// - The rule is monotone in the offsets: the rounded difference, the square and the sum of
///   squares do not fall when an offset grows. So the value that the rule tests only falls
///   from step to step.
/// - A step changes a coordinate by at least one quantum of `step_toward`, or at least half a
///   quantum when it crosses a binade upward (the sum rounds), or it reaches the target
///   coordinate. So after finitely many steps both offsets are 0, and a distance of 0 passes
///   the rule for every range above 0 (`0 <= range * range`, also when the square rounds to 0).
/// - The number of steps is small. The review of `mp1/combat-fixes` bounds the offset that has
///   to go by about `7.5 u r + 1.5 u M` (`u` is `2^-24`, `r` the range, `M` the largest
///   coordinate), and a step removes about `2 u M_c` in a component with a coordinate magnitude
///   `M_c`, where `M_c` is at least half the offset of that component (a half step at a binade
///   crossing removes `u M_c`). That is about 15 steps, and about 30 with half steps, at most.
///   `STAND_OFF_MAX_STEPS` is a hard bound over it, and the test
///   `weapon_stand_off_is_in_range_for_the_reviewed_case_classes` records the largest count.
///   If the bound were ever reached, the result is `target` itself: a distance of 0 passes the
///   rule, so the result is in range in every case (`stand_off_bounded`).
pub(crate) fn weapon_stand_off(
    target: bevy_math::Vec2,
    from: bevy_math::Vec2,
    range: f32,
) -> bevy_math::Vec2 {
    stand_off_steps(target, from, range).0
}

/// The hard bound of the loop of `weapon_stand_off` (about 30 steps by the derivation there).
const STAND_OFF_MAX_STEPS: u32 = 64;

/// `weapon_stand_off` and the number of steps that it took.
fn stand_off_steps(
    target: bevy_math::Vec2,
    from: bevy_math::Vec2,
    range: f32,
) -> (bevy_math::Vec2, u32) {
    let (point, steps, reached) = stand_off_bounded(target, from, range, STAND_OFF_MAX_STEPS);
    debug_assert!(
        reached,
        "the stand-off took {steps} steps and did not reach range {range} of {target:?} (from {from:?})"
    );
    (point, steps)
}

/// The walk of `weapon_stand_off` with a bound of `max_steps`. Returns the point, the number of
/// steps, and whether the walk reached the rule within the bound. When it did not, the point is
/// `target` (a distance of 0 passes the rule), so the point is in range in every case.
fn stand_off_bounded(
    target: bevy_math::Vec2,
    from: bevy_math::Vec2,
    range: f32,
    max_steps: u32,
) -> (bevy_math::Vec2, u32, bool) {
    let direction = (from - target).normalize_or_zero();
    let mut point = target + direction * range;
    let mut steps = 0;
    while steps < max_steps && !within_weapon_range(point, target, range) {
        point = bevy_math::Vec2::new(
            step_toward(point.x, target.x),
            step_toward(point.y, target.y),
        );
        steps += 1;
    }
    if within_weapon_range(point, target, range) {
        (point, steps, true)
    } else {
        (target, steps, false)
    }
}

/// One step of a coordinate toward `target`: one quantum, or the target coordinate itself when it
/// is within one quantum. The quantum is the spacing of `f32` at the larger magnitude of the two
/// coordinates, not at the magnitude of `coordinate`. Near 0 the spacing of `coordinate` is
/// finer than the rounding of the ring point that came from the (large) target coordinate, and
/// steps of that spacing take many more steps (36 in the case classes of the test, 3 with this
/// quantum). A coordinate that is already `target`
/// stays.
fn step_toward(coordinate: f32, target: f32) -> f32 {
    let magnitude = coordinate.abs().max(target.abs());
    let quantum = magnitude.next_up() - magnitude;
    let gap = target - coordinate;
    if gap.abs() <= quantum {
        target
    } else {
        coordinate + quantum.copysign(gap)
    }
}

fn choose_target(
    world: &World,
    origin: bevy_math::Vec2,
    parameters: &WeaponParameters,
    candidates: &CombatIndex<'_>,
    focus: Option<u32>,
) -> Option<u32> {
    let healths = &world.resource::<Healths>().0;
    let matches = |index: usize| {
        let id = candidates.points[index].id;
        let (target, position, radius) = candidates.targets[index];
        let owner = target.slot;
        // One rule for every relation (`turts_rules::relation`); the team of a slot is the slot
        // itself until the match config gives teams.
        let relation_matches =
            crate::rules_adapter::holds_own_team(parameters.targets, parameters.owner, owner);
        // A neutral owner has no fog (API 0.2.27): its units need no sight of a target. A passive
        // neutral unit is never an automatic target (`focus` is an order or an acquired target).
        let sees = crate::neutral::is_neutral_owner(parameters.owner)
            || target.sight.as_ref().is_none_or(|slots| {
                slots
                    .get(usize::from(parameters.owner))
                    .copied()
                    .unwrap_or(false)
            });
        if !relation_matches
            || !parameters.layers.hits(target.air)
            || parameters
                .convert
                .as_ref()
                .is_some_and(|(convert, _)| !candidates.names_match(id, &convert.against))
            || !sees
            || (target.passive_neutral && focus != Some(id))
        {
            return None;
        }
        let health = healths.get(&id)?;
        if *health == 0 || candidates.spawned.binary_search(&id).is_ok() {
            return None;
        }
        let reach = parameters
            .range_mode
            .centre_reach(parameters.range, parameters.radius, radius);
        within_weapon_range(origin, position, reach)
            .then(|| (position.distance_squared(origin), position, id))
    };
    if let Some(focus) = focus
        && candidates
            .points
            .binary_search_by_key(&focus, |point| point.id)
            .ok()
            .and_then(matches)
            .is_some()
    {
        return Some(focus);
    }
    candidates
        .grid
        .within(
            candidates.points,
            origin,
            parameters.range_mode.centre_reach(
                parameters.range,
                parameters.radius,
                candidates.max_radius,
            ),
        )
        .into_iter()
        .filter_map(matches)
        .min_by(|left, right| {
            left.0
                .total_cmp(&right.0)
                .then_with(|| left.1.x.total_cmp(&right.1.x))
                .then_with(|| left.1.y.total_cmp(&right.1.y))
        })
        .map(|(_, _, id)| id)
}

/// The damage of one hit after the table and the armour, and the armour that it met (`points`,
/// `flat` after research and fields; `None` when the package has no damage table). The audit
/// recomputes the damage from the armour (`turts_audit/src/combat_rules.rs`).
fn resolve_hit(
    world: &World,
    target: u32,
    parameters: &WeaponParameters,
) -> Result<(u64, Option<(u64, u64)>), RejectReason> {
    use turts_rules::damage::{Curve, Hit};
    let base = turts_rules::damage::base(parameters.damage, parameters.modifier?)
        .ok_or(RejectReason::ArithmeticOverflow)?;
    let catalog = &world.resource::<InstalledCatalog>().0;
    let Some(table) = &catalog.combat else {
        return Ok((base, None));
    };
    let entity = crate::unit_index::unit_entity(world, target).ok_or(RejectReason::UnknownUnit)?;
    let unit = world
        .get::<UnitType>(entity)
        .and_then(|kind| world.resource::<UnitTypes>().get(kind.0))
        .ok_or(RejectReason::UnknownUnit)?;
    let owner = world
        .get::<Owner>(entity)
        .ok_or(RejectReason::UnknownUnit)?
        .0
        .0;
    let armour = super::research::effective_armour(
        world.resource::<ResearchState>(),
        catalog,
        owner,
        &ContentId::parse(&unit.content_id).map_err(|_| RejectReason::IntegrityViolation)?,
    )?;
    // API 0.2.26: the fields that reach the target change its armour.
    let armour = super::field::overlay_armour(world, target, armour)?;
    let mut bonus = 0_u64;
    for row in &parameters.bonus {
        if armour
            .as_ref()
            .is_some_and(|armour| armour.class == row.against || armour.tags.contains(&row.against))
        {
            bonus = bonus
                .checked_add(row.add)
                .ok_or(RejectReason::ArithmeticOverflow)?;
        }
    }
    let cell = table
        .cells
        .iter()
        .find(|cell| {
            parameters.damage_type.as_ref() == Some(&cell.damage)
                && armour
                    .as_ref()
                    .is_some_and(|armour| armour.class == cell.armour)
        })
        .map_or(Some(turts_rules::Ratio::ONE), |cell| {
            turts_rules::Ratio::new(
                u64::from(cell.ratio.numerator),
                u64::from(cell.ratio.denominator),
            )
        })
        .ok_or(RejectReason::IntegrityViolation)?;
    let ratio = |ratio: turts_mod_api::Ratio| {
        turts_rules::Ratio::new(u64::from(ratio.numerator), u64::from(ratio.denominator))
            .ok_or(RejectReason::IntegrityViolation)
    };
    let curve = match table.curve {
        turts_mod_api::ArmourCurve::None => Curve::None,
        turts_mod_api::ArmourCurve::Ratio { k } => Curve::Ratio { k: ratio(k)? },
        turts_mod_api::ArmourCurve::Percent { per_point, cap } => Curve::Percent {
            per_point: ratio(per_point)?,
            cap: ratio(cap)?,
        },
    };
    let (points, flat) = armour.as_ref().map_or((0, 0), |armour| {
        (
            armour.points,
            parameters
                .damage_type
                .as_ref()
                .and_then(|damage| armour.flat_by_type.iter().find(|(kind, _)| kind == damage))
                .map_or(armour.flat, |(_, value)| *value),
        )
    });
    let hit = Hit {
        base,
        bonus,
        cell,
        curve,
        points,
        flat,
        minimum: table.minimum,
    }
    .resolve()
    .ok_or(RejectReason::ArithmeticOverflow)?;
    let hit = if super::faults::on(world, super::faults::Fault::WrongDamage) {
        hit.saturating_add(1)
    } else {
        hit
    };
    Ok((hit, Some((points, flat))))
}

/// What one shot carries besides its weapon and its target: whether an Attack order named the
/// target, the damage that the hit resolved (or its refusal), the effects that the hit puts on the
/// target (API 0.2.26), whether they apply (the target survives the damage of the tick), and the
/// damage of the hit when the weapon fired.
struct Shot {
    ordered_attack: bool,
    hit: Result<u64, RejectReason>,
    /// The armour that the hit met: `(points, flat)`.
    armour: Option<(u64, u64)>,
    on_hit: Vec<(turts_mod_api::StatusEffect, u32)>,
    applies: bool,
    /// The damage of the hit that the weapon fired, to land at the end of the phase.
    landed: Option<u64>,
}

fn fire(
    tx: &mut Transaction<'_>,
    weapon: u32,
    target: u32,
    parameters: &WeaponParameters,
    state: &mut WeaponState,
    shot: &mut Shot,
) -> Result<(), RejectReason> {
    let Shot {
        ordered_attack,
        hit,
        armour,
        on_hit,
        applies,
        landed,
    } = shot;
    let (ordered_attack, hit, armour) = (*ordered_attack, *hit, *armour);
    let ammo_amount = if let Some((item, per_shot)) = &parameters.ammo {
        tx.inventory(Endpoint::Inventory(weapon))?;
        let mut account = tx.account(Endpoint::Inventory(weapon), item);
        let available = account
            .on_hand
            .checked_sub(account.reserved)
            .ok_or(RejectReason::IntegrityViolation)?;
        if available < *per_shot {
            state.status = WeaponStatus::OutOfAmmo;
            tx.stage_weapon(weapon, state.clone());
            return Ok(());
        }
        account.on_hand = account
            .on_hand
            .checked_sub(*per_shot)
            .ok_or(RejectReason::IntegrityViolation)?;
        tx.stage_account(Endpoint::Inventory(weapon), item.clone(), account);
        *per_shot
    } else {
        0
    };

    let damage = parameters
        .damage
        .checked_add(parameters.modifier?)
        .ok_or(RejectReason::ArithmeticOverflow)?;
    // The health is the health of the start of the phase: no shot changes it (`land_damage`).
    let health = tx.health(target)?;
    let hit = hit?;
    let reduced = hit < damage;
    let applied = turts_rules::damage::applied(hit, health);

    // The damage and the effects land at the end of the phase, so no weapon of this tick reads
    // the damage or an effect that another weapon of this tick caused. A target that dies in the
    // tick takes no effect (`apply_pending_effects`).
    *landed = Some(hit);
    *applies = !on_hit.is_empty();
    state.cooldown = parameters.cooldown_ticks?;
    state.status = if state.cooldown == 0 {
        WeaponStatus::Ready
    } else {
        WeaponStatus::Cooling
    };
    // A target that dies in this tick is removed after the shots, and the removal clears the
    // reference (`remove_unit`), also for an ordered attacker.
    state.last_target = Some(target);
    if ordered_attack {
        state.ordered_target_fired = Some(target);
    }
    tx.stage_weapon(weapon, state.clone());
    tx.stage_event(
        parameters.owner,
        EconomyEventKind::Fired {
            weapon,
            target,
            item: parameters.ammo.as_ref().map(|(item, _)| item.clone()),
            ammo: ammo_amount,
            damage,
            applied,
            reduced,
            armour,
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use turts_mod_api::{
        Behaviour, ContentCatalog, ContentId, EngagePolicy, FirePolicy, Footprint, MapDef, MapSize,
        OrderDef, Placement, ResolvedAmmo, ResolvedInventory, ResolvedUnit, ResolvedWeapon,
        ResourceDef, ResourceKind, SlotRelation, SourceDef, TargetFilter, TargetKind, WorldPos,
    };

    use crate::{
        EconomyLedger, Order, OrderTargetSim, Position, RejectReason, SlotId, UnitId, UnitOrders,
        apply_command,
        bootstrap::InstalledCatalog,
        economy::combat::{Healths, WeaponState, WeaponStatus},
        economy::ledger::Account,
        headless_app, install_package, stage_package,
    };

    const WEAPON: &str = "combat_fixture:weapon";
    const TARGET: &str = "combat_fixture:target";
    const AMMO: &str = "combat_fixture:ammo";

    fn cid(value: &str) -> ContentId {
        ContentId::parse(value).unwrap()
    }

    /// Amended for simultaneous damage (2026-12-01). Two one-shot units that can reach each other
    /// both fire in the tick, so both die, in both spawn orders. The old expectation (the unit of
    /// the smaller x fires first and the other survives) made the map side decide the fight.
    #[test]
    fn combat_visible_firing_priority_does_not_change_when_spawn_ids_swap() {
        for reverse in [false, true] {
            let mut first = weapon(0, 100);
            first.health = Some(turts_mod_api::HealthDef { max: 100 });
            first.weapon.as_mut().unwrap().ammo = None;
            let mut second = first.clone();
            second.id = cid(TARGET);
            let mut placements = vec![placement(WEAPON, 0, 8., 5.), placement(TARGET, 1, 5., 5.)];
            if reverse {
                placements.reverse();
            }
            let mut app = app_with_units(20, vec![first, second], placements, BTreeMap::new());
            app.world_mut().run_schedule(bevy_app::FixedUpdate);
            let survivors = app
                .world()
                .iter_entities()
                .filter_map(|entity| {
                    Some((
                        entity.get::<UnitId>()?.0,
                        entity.get::<crate::Owner>()?.0.0,
                        entity.get::<Position>()?.0,
                    ))
                })
                .collect::<Vec<_>>();
            assert!(
                survivors.is_empty(),
                "both units fire in the tick and both die (reverse spawn order: {reverse}): {survivors:?}"
            );
        }
    }

    /// The units of two sides, one lane each, in a mirrored line along the x axis (`along_x`) or
    /// the y axis. Every unit has one shot that kills any unit.
    fn mirrored_lanes(lanes: u32, along_x: bool, reverse: bool) -> bevy_app::App {
        let mut duelist = weapon(0, 100);
        duelist.weapon.as_mut().unwrap().ammo = None;
        let mut placements = Vec::new();
        for lane in 0..lanes {
            let across = 5.0 + lane as f32;
            let (first, second) = if along_x {
                ((5.0, across), (10.0, across))
            } else {
                ((across, 5.0), (across, 10.0))
            };
            placements.push(placement(WEAPON, 0, first.0, first.1));
            placements.push(placement(WEAPON, 1, second.0, second.1));
        }
        if reverse {
            placements.reverse();
        }
        app_with_units(20, vec![duelist], placements, BTreeMap::new())
    }

    fn survivors_by_slot(app: &bevy_app::App) -> [usize; 2] {
        let mut count = [0; 2];
        for entity in app.world().iter_entities() {
            if let (Some(_), Some(owner)) = (entity.get::<UnitId>(), entity.get::<crate::Owner>()) {
                count[usize::from(owner.0.0)] += 1;
            }
        }
        count
    }

    /// Red on the sequential phase (the base build): the unit of the smaller coordinate fired
    /// first, killed its enemy, and the dead enemy never fired, so one side kept all 4 units
    /// (west 4 and east 0, in both spawn orders; also north 4 and south 0). Green when all damage
    /// of the tick lands together: every unit fires and both sides lose all 4.
    #[test]
    fn a_mirrored_four_against_four_ends_with_equal_survivors_on_both_axes() {
        for along_x in [true, false] {
            for reverse in [false, true] {
                let mut app = mirrored_lanes(4, along_x, reverse);
                assert_eq!(survivors_by_slot(&app), [4, 4]);
                app.update();
                assert_eq!(
                    survivors_by_slot(&app),
                    [0, 0],
                    "along x: {along_x}, reverse spawn order: {reverse}"
                );
            }
        }
    }

    /// Two mirrored one-shot units kill each other in the same tick, and each kill names the other
    /// unit as the killer (the dead killer is still named).
    #[test]
    fn mutual_kills_land_in_the_same_tick_and_name_each_other() {
        let mut app = mirrored_lanes(1, true, false);
        app.update();
        assert_eq!(survivors_by_slot(&app), [0, 0]);
        let mut kills: Vec<(u32, u32)> = app
            .world()
            .resource::<crate::economy::events::CommittedTick>()
            .events
            .iter()
            .filter_map(|event| match event.kind {
                crate::economy::events::EconomyEventKind::Destroyed {
                    unit,
                    cause: crate::economy::events::RemoveCause::Killed { by },
                    ..
                } => Some((unit, by)),
                _ => None,
            })
            .collect();
        kills.sort_unstable();
        assert_eq!(kills, vec![(1, 2), (2, 1)]);
        assert_eq!(fired_events(&app).len(), 2, "both units fired");
    }

    /// Several shooters fire at one target that a single shot kills: every shot is spent (ammo and
    /// `Fired` event), each `applied` is against the health of the start of the tick, and the
    /// target is removed once. Red on the sequential phase: the second and third shooter would
    /// choose another target or hold fire. The kill credit goes to the slot with the most damage
    /// (slot 1: 30 against 10 and 10 of slot 0; the target is a neutral unit), whatever the spawn
    /// order.
    #[test]
    fn overkill_spends_every_shot_and_credits_the_slot_with_the_most_damage() {
        for reverse in [false, true] {
            let mut small = weapon(0, 10);
            small.id = cid("combat_fixture:small");
            let mut big = weapon(0, 30);
            big.id = cid("combat_fixture:big");
            let mut placements = vec![
                placement("combat_fixture:small", 0, 8.8, 10.0),
                placement("combat_fixture:small", 0, 10.0, 8.7),
                placement("combat_fixture:big", 1, 11.25, 10.0),
                placement(TARGET, turts_mod_api::NEUTRAL_OWNER, 10.0, 10.0),
            ];
            if reverse {
                placements.reverse();
            }
            // The fixture gives ammo to unit 1, which can be the target in the reverse order.
            let mut target = unit(TARGET, Some(5));
            target.inventory = Some(ResolvedInventory {
                capacity: 10,
                accepts: vec![cid(AMMO)],
            });
            let mut app = app_with_units(20, vec![small, big, target], placements, BTreeMap::new());
            let shooters: Vec<u32> = app
                .world()
                .iter_entities()
                .filter_map(|entity| {
                    let id = entity.get::<UnitId>()?.0;
                    (entity.get::<crate::Owner>()?.0.0 != turts_mod_api::NEUTRAL_OWNER)
                        .then_some(id)
                })
                .collect();
            for unit in &shooters {
                set_ammo(&mut app, *unit, 10, 0);
            }
            app.update();
            let shots = fired_events(&app);
            assert_eq!(shots.len(), 3, "every shooter fires (reverse: {reverse})");
            assert!(
                shots.iter().all(|shot| shot.3 == 1),
                "each shot spends 1 ammo"
            );
            assert!(
                shots.iter().all(|shot| shot.5 == 5),
                "applied is no more than the health of the start: {shots:?}"
            );
            for unit in &shooters {
                assert_eq!(
                    app.world().resource::<EconomyLedger>().inventories[unit].items[&cid(AMMO)]
                        .on_hand,
                    9
                );
            }
            let kills: Vec<u32> = app
                .world()
                .resource::<crate::economy::events::CommittedTick>()
                .events
                .iter()
                .filter_map(|event| match event.kind {
                    crate::economy::events::EconomyEventKind::Destroyed {
                        cause: crate::economy::events::RemoveCause::Killed { by },
                        ..
                    } => Some(by),
                    _ => None,
                })
                .collect();
            assert_eq!(kills.len(), 1, "the target is removed once");
            assert_eq!(
                owner_of(&app, kills[0]),
                1,
                "the slot with the most damage gets the credit"
            );
        }
    }

    /// Two hits on one target in one tick that do not kill it: the target loses the SUM of the two
    /// hits (100 - 10 - 30 = 60), in both spawn orders, and each `Fired` event has its own
    /// `applied`. The next tick takes the sum again (20). Red when the landing takes only one hit
    /// of the tick from the health (the largest gives 70, the first or the last gives 90 or 70).
    #[test]
    fn two_hits_that_do_not_kill_take_their_sum_from_the_target() {
        for reverse in [false, true] {
            let shooter = |id: &str, damage: u64| {
                let mut result = weapon(0, damage);
                result.id = cid(id);
                result.weapon.as_mut().unwrap().ammo = None;
                result
            };
            let mut placements = vec![
                placement("combat_fixture:small", 0, 8.8, 10.0),
                placement("combat_fixture:big", 0, 11.25, 10.0),
                placement(TARGET, 1, 10.0, 10.0),
            ];
            if reverse {
                placements.reverse();
            }
            // The fixture gives ammo to unit 1, which is the target in the reverse order.
            let mut target = unit(TARGET, Some(100));
            target.inventory = Some(ResolvedInventory {
                capacity: 10,
                accepts: vec![cid(AMMO)],
            });
            let mut app = app_with_units(
                20,
                vec![
                    shooter("combat_fixture:small", 10),
                    shooter("combat_fixture:big", 30),
                    target,
                ],
                placements,
                BTreeMap::new(),
            );
            let target = if reverse { 1 } else { 3 };
            for health_after in [60, 20] {
                app.update();
                let mut applied: Vec<(u32, u64)> = fired_events(&app)
                    .iter()
                    .map(|shot| (shot.1, shot.5))
                    .collect();
                applied.sort_unstable();
                assert_eq!(
                    applied,
                    vec![(target, 10), (target, 30)],
                    "one hit of 10 and one hit of 30 (reverse: {reverse})"
                );
                assert_eq!(
                    app.world().resource::<Healths>().0[&target],
                    health_after,
                    "the health less the sum of the two hits (reverse: {reverse})"
                );
            }
        }
    }

    /// The fixture of the heal tests: a medic of slot 0 repairs 30 health every second (tick 20),
    /// and an enemy shooter fires one shot of 40 at the wounded unit in tick 20 (its cooldown
    /// ends then). Unit 1 is the medic, unit 2 the wounded unit, unit 3 the shooter.
    fn heal_and_damage(wounded_health: u64) -> bevy_app::App {
        let mut medic = field_def(6.0);
        medic.repair = Some(turts_mod_api::FieldRepair {
            amount: 30,
            period_ms: 1000,
        });
        let mut shooter = weapon(50, 40);
        shooter.weapon.as_mut().unwrap().ammo = None;
        shooter.inventory = None;
        let mut app = app_with_units(
            20,
            vec![
                pylon("combat_fixture:medic", medic),
                unit("combat_fixture:wounded", Some(100)),
                shooter,
            ],
            vec![
                placement("combat_fixture:medic", 0, 10.0, 10.0),
                placement("combat_fixture:wounded", 0, 12.0, 10.0),
                placement(WEAPON, 1, 14.0, 10.0),
            ],
            BTreeMap::new(),
        );
        app.world_mut()
            .resource_mut::<Healths>()
            .0
            .insert(2, wounded_health);
        app.world_mut()
            .resource_mut::<crate::economy::combat::Weapons>()
            .0
            .get_mut(&3)
            .unwrap()
            .cooldown = 20;
        for _ in 0..19 {
            tick(&mut app);
        }
        assert_eq!(app.world().resource::<Healths>().0[&2], wounded_health);
        tick(&mut app);
        app
    }

    /// A heal and damage on one unit in the same tick: the heal runs first and is capped at the
    /// maximum health, then the damage of the tick is applied. Only the case of 90 tells the
    /// orders apart: heal then damage gives min(100, 90 + 30) - 40 = 60, damage then heal gives
    /// 90 - 40 + 30 = 80 (red when the damage lands before the heal). A true "sum, then clamp"
    /// would also give 80: see the report (a question for the design session).
    #[test]
    fn a_heal_lands_before_the_damage_of_the_same_tick_and_is_capped_first() {
        for (before, after) in [(50, Some(40)), (90, Some(60)), (5, None)] {
            let app = heal_and_damage(before);
            assert_eq!(
                app.world().resource::<Healths>().0.get(&2).copied(),
                after,
                "wounded unit at {before} health"
            );
        }
    }

    /// A unit that was spawned in this tick is not a target in this tick. The removal of a unit
    /// in the tick of its spawn is refused, so a lethal shot could not land: the shot would be
    /// spent (ammo, cooldown, `Fired` event) and the damage lost. Red on a build that lets the
    /// weapon pick it: a `Fired` event in tick 1 with the target still at 5 health.
    #[test]
    fn a_unit_spawned_in_this_tick_is_hit_from_the_next_tick() {
        let mut app = app_with_units(
            20,
            vec![weapon(0, 10), unit(TARGET, Some(5))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::new(),
        );
        app.world_mut()
            .resource_mut::<crate::economy::events::SpawnedThisTick>()
            .0
            .push(crate::world::UnitState {
                unit_id: 2,
                content_id: TARGET.into(),
                owner_slot: 1,
                facing: None,
                pos: bevy_math::Vec2::new(6.0, 5.0),
            });
        app.update();
        assert!(
            fired_events(&app).is_empty(),
            "no shot in the tick of the spawn"
        );
        assert_eq!(app.world().resource::<Healths>().0[&2], 5);
        app.update();
        assert_eq!(
            fired_events(&app).len(),
            1,
            "the shot comes in the next tick"
        );
        assert!(!app.world().resource::<Healths>().0.contains_key(&2));
    }

    /// A killing hit whose removal fails is an engine error. The removal of a unit with reserved
    /// stock in its inventory is refused (`remove_unit`), so the transaction of the hit fails as a
    /// whole. Red on a build that drops the failure: no panic, the target keeps its 5 health, and
    /// the shooter spends 1 ammo in each tick.
    #[test]
    #[should_panic(expected = "the damage on unit 2 cannot land in tick 1: IntegrityViolation")]
    fn a_killing_hit_whose_removal_fails_stops_the_engine() {
        let mut app = unremovable_target();
        app.update();
    }

    /// A weapon (unit 1) in range of a target (unit 2) that one shot kills. The target holds
    /// reserved stock, so the engine refuses its removal.
    fn unremovable_target() -> bevy_app::App {
        let mut target = unit(TARGET, Some(5));
        target.inventory = Some(ResolvedInventory {
            capacity: 10,
            accepts: vec![cid(AMMO)],
        });
        let mut app = app_with_units(
            20,
            vec![weapon(0, 10), target],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::new(),
        );
        set_ammo(&mut app, 2, 1, 1);
        app
    }

    /// A stun that a hit puts on a target does not stop the shot that the target fires in the same
    /// tick: the shot reads the effects of the start, the effect lands after the last shot.
    #[test]
    fn a_stun_does_not_stop_the_shot_of_the_same_tick() {
        let mut app = status_app(
            vec![row(turts_mod_api::StatusEffect::Stun, 1000, &[])],
            MACHINE,
            1000,
        );
        tick(&mut app);
        assert!(status_of(&app, 2).stunned(2), "the victim is stunned");
        assert_eq!(
            app.world().resource::<Healths>().0[&1],
            99,
            "the stunned victim still fired in the tick of the hit"
        );
    }

    /// The two unit types of the conversion fixtures: a converter with a channel of `channel_ms`
    /// on a machine (it ignores damage: no `break_on_damage`), and a machine that takes 1 health
    /// from an enemy each `victim_cooldown_ms`.
    fn race_units(channel_ms: u64, victim_cooldown_ms: u64) -> (ResolvedUnit, ResolvedUnit) {
        let mut converter = weapon(100, 0);
        converter.weapon.as_mut().unwrap().ammo = None;
        converter.weapon.as_mut().unwrap().convert = Some(turts_mod_api::ConvertDef {
            channel_ms,
            break_on_damage: false,
            against: vec![MACHINE.into()],
        });
        let mut victim = weapon(victim_cooldown_ms, 1);
        victim.id = cid(TARGET);
        victim.armour = Some(armour_of(MACHINE));
        victim.weapon.as_mut().unwrap().ammo = None;
        victim.inventory = None;
        (converter, victim)
    }

    /// The fixture of the conversion races: a converter at (5,5) of slot 0 (unit 1) and the victim
    /// (unit 2) at (8,5). Every channel ends in tick 20. With `rival`, a second converter (unit 3,
    /// at (5,9)) of that slot, and the victim is a neutral unit (the engine has two slots, so the
    /// two converters of different slots need a third owner as the victim). With `ally`, a unit of
    /// slot 0 (unit 3) shoots the victim (slot 1) in every tick.
    fn conversion_race(
        victim_health: u64,
        rival: Option<(u8, u64)>,
        ally: bool,
        main_ms: u64,
    ) -> bevy_app::App {
        let (converter, mut victim) = race_units(main_ms, 100);
        victim.health = Some(turts_mod_api::HealthDef { max: victim_health });
        let mut units = vec![converter, victim];
        let victim_owner = if rival.is_some() {
            turts_mod_api::NEUTRAL_OWNER
        } else {
            1
        };
        let mut placements = vec![
            placement(WEAPON, 0, 5.0, 5.0),
            placement(TARGET, victim_owner, 8.0, 5.0),
        ];
        if let Some((slot, rival_ms)) = rival {
            let mut second = units[0].clone();
            second.id = cid("combat_fixture:rival");
            second
                .weapon
                .as_mut()
                .unwrap()
                .convert
                .as_mut()
                .unwrap()
                .channel_ms = rival_ms;
            units.push(second);
            placements.push(placement("combat_fixture:rival", slot, 5.0, 9.0));
        }
        if ally {
            let mut shooter = weapon(50, 1);
            shooter.id = cid("combat_fixture:ally");
            shooter.weapon.as_mut().unwrap().ammo = None;
            shooter.inventory = None;
            units.push(shooter);
            placements.push(placement("combat_fixture:ally", 0, 5.0, 9.0));
        }
        let mut app = app_with_units(20, units, placements, BTreeMap::new());
        app.world_mut().resource_mut::<Healths>().0.insert(1, 1000);
        app
    }

    fn conversions_in_tick(app: &bevy_app::App) -> usize {
        app.world()
            .resource::<crate::economy::events::CommittedTick>()
            .events
            .iter()
            .filter(|event| {
                matches!(
                    event.kind,
                    crate::economy::events::EconomyEventKind::UnitConverted { .. }
                )
            })
            .count()
    }

    /// Conversion and death in the same tick: death wins. The channel ends in tick 20 and an ally
    /// of the converter kills the victim in the same tick (20 health, 1 damage in each tick). Red
    /// on the sequential phase, where the conversion came first and the ally then had no enemy.
    #[test]
    fn a_conversion_and_a_death_in_the_same_tick_leave_the_death() {
        let mut app = conversion_race(20, None, true, 1000);
        for _ in 0..19 {
            tick(&mut app);
        }
        assert_eq!(owner_of(&app, 2), 1, "alive and not converted at tick 19");
        tick(&mut app);
        assert!(!app.world().resource::<Healths>().0.contains_key(&2));
        assert_eq!(conversions_in_tick(&app), 0);
    }

    /// Stun the weapon of `unit` for `ticks` ticks from now, so that its channel starts later.
    fn delay_channel(app: &mut bevy_app::App, unit: u32, ticks: u32) {
        let now = app.world().resource::<crate::Tick>().0;
        let mut effects = app
            .world_mut()
            .resource_mut::<crate::economy::status::StatusEffects>();
        let set = effects.units.get(&unit).copied().unwrap_or_default();
        effects.units.insert(
            unit,
            set.applied(turts_mod_api::StatusEffect::Stun, now, ticks),
        );
    }

    fn converted_by(app: &bevy_app::App) -> Vec<(u32, u32)> {
        app.world()
            .resource::<crate::economy::events::CommittedTick>()
            .events
            .iter()
            .filter_map(|event| match event.kind {
                crate::economy::events::EconomyEventKind::UnitConverted { unit, by, .. } => {
                    Some((unit, by))
                }
                _ => None,
            })
            .collect()
    }

    /// Two conversions of one neutral unit by two slots end in the same tick (30), and the channel
    /// that started FIRST wins, whichever slot it is. Unit 1 (slot 0) and unit 3 (slot 1) have
    /// channels of `main_ms` and `rival_ms`; the shorter one is delayed by a stun so that both end
    /// in tick 30. Red on 1983e0ae, where two conversions in one tick cancelled each other.
    #[test]
    fn the_channel_that_started_first_wins_a_conversion_race() {
        // (main_ms, rival_ms, ticks of delay for unit 1, for unit 3, the winner, its slot)
        for (main_ms, rival_ms, delay_main, delay_rival, winner) in
            [(1000, 1500, 10, 0, 3), (1500, 1000, 0, 10, 1)]
        {
            let mut app = conversion_race(1000, Some((1, rival_ms)), false, main_ms);
            delay_channel(&mut app, 1, delay_main);
            delay_channel(&mut app, 3, delay_rival);
            for _ in 0..29 {
                tick(&mut app);
            }
            let channels = app
                .world()
                .resource::<crate::economy::convert::ConvertChannels>();
            let ticks = |unit| channels.ticks_of(unit).map(|(_, ticks)| ticks);
            // Both channels end in the next tick, so one started 10 ticks before the other.
            let (first, second) = if winner == 1 { (1, 3) } else { (3, 1) };
            assert_eq!(ticks(first), Some(29), "the winner started in tick 1");
            assert_eq!(ticks(second), Some(19), "the other started in tick 11");
            tick(&mut app);
            assert_eq!(converted_by(&app), vec![(2, winner)]);
            let slot = if winner == 1 { 0 } else { 1 };
            assert_eq!(
                owner_of(&app, 2),
                slot,
                "main {main_ms} ms, rival {rival_ms} ms"
            );
        }
    }

    /// An exact tie (the same start tick) of two slots fails, and both channels start again: in the
    /// next tick each has 1 tick, and at tick 40 the tie fails again.
    #[test]
    fn two_slots_that_start_together_both_fail_and_start_again() {
        let mut app = conversion_race(1000, Some((1, 1000)), false, 1000);
        for _ in 0..20 {
            tick(&mut app);
        }
        assert_eq!(
            owner_of(&app, 2),
            turts_mod_api::NEUTRAL_OWNER,
            "the victim keeps its owner"
        );
        assert_eq!(conversions_in_tick(&app), 0);
        tick(&mut app);
        let channels = app
            .world()
            .resource::<crate::economy::convert::ConvertChannels>();
        assert_eq!(channels.ticks_of(1), Some((2, 1)), "a new start");
        assert_eq!(channels.ticks_of(3), Some((2, 1)), "a new start");
        for _ in 0..19 {
            tick(&mut app);
        }
        assert_eq!(owner_of(&app, 2), turts_mod_api::NEUTRAL_OWNER);
    }

    fn convert_now(app: &mut bevy_app::App, rows: &[(u32, u8, u32, u32)]) {
        let rows = rows
            .iter()
            .map(|&(target, slot, weapon, started)| super::Conversion {
                target,
                slot,
                weapon,
                started,
            })
            .collect();
        super::land_conversions(app.world_mut(), rows);
    }

    /// Two converters that convert each other in one tick (unit 1 of slot 0 converts unit 3, unit
    /// 3 of slot 1 converts unit 1): the earlier start converts, an exact tie gives neither. The
    /// result is the same when the rows come in the other order and when the units swap slots.
    #[test]
    fn converters_that_convert_each_other_follow_the_earlier_start() {
        // (start of 1 converting 3, start of 3 converting 1, owner of 3 after, owner of 1 after)
        for (first, second, owner_3, owner_1) in [(5, 9, 0, 0), (9, 5, 1, 1), (7, 7, 1, 0)] {
            for reverse in [false, true] {
                let mut app = conversion_race(1000, Some((1, 1000)), false, 1000);
                let mut rows = vec![(3, 0, 1, first), (1, 1, 3, second)];
                if reverse {
                    rows.reverse();
                }
                convert_now(&mut app, &rows);
                assert_eq!(
                    (owner_of(&app, 3), owner_of(&app, 1)),
                    (owner_3, owner_1),
                    "starts {first} and {second}, reversed rows: {reverse}"
                );
            }
        }
    }

    /// A converter that is converted in the same tick still converts when its own channel started
    /// strictly earlier (the unit 1 converts 2, the unit 3 converts 1: 1 started first, so 1
    /// converts 2 and then 3 converts 1); it does not when it started later or at the same tick.
    #[test]
    fn a_converter_that_is_converted_converts_only_with_the_earlier_start() {
        for (start_of_1, expect_2, expect_1) in [(4, 0, 1), (6, 1, 1), (5, 1, 1)] {
            let mut app = conversion_race(1000, Some((1, 1000)), false, 1000);
            // Unit 2 is the neutral victim. Unit 1 (slot 0) converts it from start_of_1, and
            // unit 3 (slot 1) converts unit 1 from tick 5.
            convert_now(&mut app, &[(2, 0, 1, start_of_1), (1, 1, 3, 5)]);
            assert_eq!(
                (owner_of(&app, 2), owner_of(&app, 1)),
                (
                    if expect_2 == 0 {
                        0
                    } else {
                        turts_mod_api::NEUTRAL_OWNER
                    },
                    expect_1
                ),
                "unit 1 started at {start_of_1}"
            );
        }
    }

    /// Two converters of one slot on one target: it changes owner once.
    #[test]
    fn two_converters_of_one_slot_convert_the_target_once() {
        let mut app = conversion_race(1000, Some((0, 1000)), false, 1000);
        for _ in 0..20 {
            tick(&mut app);
        }
        assert_eq!(owner_of(&app, 2), 0);
        assert_eq!(conversions_in_tick(&app), 1);
    }

    /// A converter of slot 0 (unit 1, at (5,5)) with `converter_health`, and a machine of slot 1
    /// (unit 2, at (8,5)) that takes 1 health from it in each tick. The channel ends in tick 20.
    fn converter_under_fire(converter_health: u64) -> bevy_app::App {
        let (converter, victim) = race_units(1000, 50);
        let mut app = app_with_units(
            20,
            vec![converter, victim],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 8.0, 5.0),
            ],
            BTreeMap::new(),
        );
        app.world_mut()
            .resource_mut::<Healths>()
            .0
            .insert(1, converter_health);
        app
    }

    /// A dead converter does not convert. The converter has 20 health and loses 1 in each tick, so
    /// it dies in tick 20, the tick in which its channel ends: the victim keeps its owner. The
    /// control has 21 health: it lives, and the same channel converts in tick 20, so the first
    /// case can only be the death. Red when `land_conversions` does not ask that the converter is
    /// alive after the damage of the tick (the victim would go to slot 0 in tick 20).
    #[test]
    fn a_converter_that_dies_in_the_tick_of_its_conversion_does_not_convert() {
        for (health, converts) in [(20, false), (21, true)] {
            let mut app = converter_under_fire(health);
            for _ in 0..19 {
                tick(&mut app);
            }
            assert_eq!(
                app.world().resource::<Healths>().0.get(&1).copied(),
                Some(health - 19),
                "the converter lost 1 health in each of 19 ticks"
            );
            assert_eq!(owner_of(&app, 2), 1, "not converted at tick 19");
            tick(&mut app);
            assert_eq!(
                app.world().resource::<Healths>().0.contains_key(&1),
                converts,
                "the converter with {health} health is alive after tick 20"
            );
            assert_eq!(
                (owner_of(&app, 2), conversions_in_tick(&app)),
                if converts { (0, 1) } else { (1, 0) },
                "a converter with {health} health"
            );
        }
    }

    /// Two converters of one type, of slot 0 (unit 1) and of slot 1 (unit 2), 3 units apart. Each
    /// is the only target of the other, and both channels of 1 second start in tick 1.
    fn mirrored_converters() -> bevy_app::App {
        let (mut converter, _) = race_units(1000, 100);
        converter.armour = Some(armour_of(MACHINE));
        app_with_units(
            20,
            vec![converter],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(WEAPON, 1, 8.0, 5.0),
            ],
            BTreeMap::new(),
        )
    }

    /// A converted converter does not convert, in real ticks. Two mirrored converters end their
    /// channels on each other in the same tick (20), with the same start: neither converts, both
    /// channels start again, and the tie comes back each 20 ticks. Two converters with exactly
    /// equal channels never resolve. Red when a converter that is converted in the tick still
    /// converts (both units would change sides in tick 20).
    #[test]
    fn mirrored_converters_with_equal_channels_never_convert_each_other() {
        let mut app = mirrored_converters();
        for now in 1..=60_u32 {
            tick(&mut app);
            assert_eq!(
                (owner_of(&app, 1), owner_of(&app, 2)),
                (0, 1),
                "the owners at tick {now}"
            );
            assert_eq!(conversions_in_tick(&app), 0, "tick {now}");
            let channels = app
                .world()
                .resource::<crate::economy::convert::ConvertChannels>();
            // Both channels run, with the same count: 19 ticks before each end, 1 tick after it.
            let count = match now % 20 {
                19 => 19,
                1 => 1,
                _ => continue,
            };
            assert_eq!(
                (channels.ticks_of(1), channels.ticks_of(2)),
                (Some((2, count)), Some((1, count))),
                "the channels at tick {now}"
            );
        }
    }

    #[test]
    fn acquisition_yields_to_a_real_player_move_command() {
        let mut app = acquisition_fixture(true, 6., 5.);
        app.update();
        let actor = entity_of(&app, 1);
        assert!(
            app.world()
                .get::<UnitOrders>(actor)
                .unwrap()
                .acquired
                .is_some()
        );
        let result = crate::command::apply_command(
            app.world_mut(),
            &crate::command::Command {
                slot: crate::SlotId(0),
                seq: 1,
                kind: crate::command::CommandKind::MoveTo {
                    unit_ids: vec![1],
                    target: bevy_math::Vec2::new(2., 5.),
                },
            },
        );
        assert!(result.outcome.is_ok(), "{result:?}");
        for _ in 0..5 {
            app.update();
        }
        assert!(app.world().get::<Position>(actor).unwrap().0.x < 5.);
        assert!(
            app.world()
                .get::<UnitOrders>(actor)
                .unwrap()
                .acquired
                .is_none()
        );
        for _ in 0..25 {
            app.update();
        }
        assert!(
            app.world()
                .get::<Position>(actor)
                .unwrap()
                .0
                .distance(bevy_math::Vec2::new(2., 5.))
                < 0.01
        );
    }

    fn acquisition_fixture(mobile: bool, leash: f32, distance: f32) -> bevy_app::App {
        let mut shooter = weapon(100, 10);
        shooter.movement = mobile.then_some(turts_mod_api::MovementDef::ground(4.));
        shooter.acquire = Some(turts_mod_api::AcquireDef { range: 8., leash });
        let def = shooter.weapon.as_mut().unwrap();
        def.range = if mobile { 1.2 } else { 7.5 };
        def.range_mode = turts_mod_api::WeaponRangeMode::TargetSurface;
        def.ammo = None;
        app_with_units(
            20,
            vec![shooter, unit(TARGET, Some(1000))],
            vec![
                placement(WEAPON, 0, 5., 5.),
                placement(TARGET, 1, 5. + distance, 5.),
            ],
            BTreeMap::new(),
        )
    }

    #[test]
    fn acquisition_chases_fires_then_returns_after_target_leaves_the_leash() {
        let mut app = acquisition_fixture(true, 6., 5.);
        for _ in 0..50 {
            app.update();
        }
        let actor = entity_of(&app, 1);
        let position = app.world().get::<Position>(actor).unwrap().0;
        assert!(
            position.x > 5.5 && position.x < 9.,
            "actual chase position {position:?}"
        );
        assert!(app.world().resource::<Healths>().0[&2] < 1000);
        let target = entity_of(&app, 2);
        app.world_mut()
            .entity_mut(target)
            .insert(Position(bevy_math::Vec2::new(25., 5.)));
        app.update();
        assert!(
            app.world()
                .get::<UnitOrders>(actor)
                .unwrap()
                .acquired
                .unwrap()
                .returning
        );
        for _ in 0..60 {
            app.update();
        }
        assert!(
            app.world()
                .get::<Position>(actor)
                .unwrap()
                .0
                .distance(bevy_math::Vec2::new(5., 5.))
                < 0.01
        );
        assert!(
            app.world()
                .get::<UnitOrders>(actor)
                .unwrap()
                .acquired
                .is_none()
        );
    }

    /// A shooter at 5, 5 and a target at 10, 5, with the owners and the neutral stances of the test
    /// (API 0.2.27, G10). The target has health and no weapon.
    fn neutral_fixture(
        shooter_owner: u8,
        target_owner: u8,
        stances: &[(&str, turts_mod_api::NeutralStance)],
    ) -> bevy_app::App {
        let mut shooter = weapon(100, 10);
        shooter.movement = Some(turts_mod_api::MovementDef::ground(4.));
        shooter.acquire = Some(turts_mod_api::AcquireDef {
            range: 8.,
            leash: 6.,
        });
        let def = shooter.weapon.as_mut().unwrap();
        def.range = 1.2;
        def.range_mode = turts_mod_api::WeaponRangeMode::TargetSurface;
        def.ammo = None;
        let mut app = app_with_units(
            20,
            vec![shooter, unit(TARGET, Some(1000))],
            vec![
                placement(WEAPON, shooter_owner, 5., 5.),
                placement(TARGET, target_owner, 10., 5.),
            ],
            BTreeMap::new(),
        );
        app.insert_resource(crate::neutral::NeutralRules::new(
            &turts_mod_api::NeutralDef {
                units: stances
                    .iter()
                    .map(|(unit, stance)| turts_mod_api::NeutralUnitDef {
                        unit: (*unit).into(),
                        stance: *stance,
                    })
                    .collect(),
            },
        ));
        app
    }

    fn target_health_after(mut app: bevy_app::App) -> u64 {
        for _ in 0..80 {
            app.update();
        }
        app.world().resource::<Healths>().0[&2]
    }

    /// Red when a hostile neutral unit does not acquire (the fixture has no fog, so only the owner
    /// rule matters: owner 255 is an enemy of slot 0 by `turts_rules::relation`).
    #[test]
    fn a_hostile_neutral_unit_attacks_the_units_of_a_slot() {
        use turts_mod_api::NeutralStance::Hostile;
        let health = target_health_after(neutral_fixture(255, 0, &[(WEAPON, Hostile)]));
        assert!(health < 1000, "the wolf did not attack: {health}");
    }

    /// Red when the stance is ignored: a passive neutral unit would start a fight.
    #[test]
    fn a_passive_neutral_unit_never_starts_a_fight() {
        use turts_mod_api::NeutralStance::Passive;
        assert_eq!(
            target_health_after(neutral_fixture(255, 0, &[(WEAPON, Passive)])),
            1000
        );
    }

    /// Red when the units of a slot pick a passive neutral unit by themselves (they would walk into
    /// every herd), or when they ignore a hostile one (a camp would never be answered).
    #[test]
    fn a_unit_of_a_slot_picks_a_hostile_neutral_unit_but_not_a_passive_one() {
        use turts_mod_api::NeutralStance::{Hostile, Passive};
        assert!(target_health_after(neutral_fixture(0, 255, &[(TARGET, Hostile)])) < 1000);
        assert_eq!(
            target_health_after(neutral_fixture(0, 255, &[(TARGET, Passive)])),
            1000
        );
    }

    /// Red when two neutral units fight each other: the neutral owner is allied with itself only.
    #[test]
    fn neutral_units_do_not_attack_each_other() {
        use turts_mod_api::NeutralStance::Hostile;
        let health = target_health_after(neutral_fixture(
            255,
            255,
            &[(WEAPON, Hostile), (TARGET, Hostile)],
        ));
        assert_eq!(health, 1000);
    }

    #[test]
    fn acquisition_zero_leash_shoots_in_place_and_does_not_chase() {
        for (distance, fires) in [(1.5, true), (4., false)] {
            let mut app = acquisition_fixture(true, 0., distance);
            for _ in 0..30 {
                app.update();
            }
            let actor = entity_of(&app, 1);
            assert_eq!(
                app.world().get::<Position>(actor).unwrap().0,
                bevy_math::Vec2::new(5., 5.)
            );
            assert_eq!(app.world().resource::<Healths>().0[&2] < 1000, fires);
        }
    }

    #[test]
    fn acquisition_static_tower_fires_without_moving() {
        let mut app = acquisition_fixture(false, 0., 4.);
        for _ in 0..30 {
            app.update();
        }
        assert!(app.world().resource::<Healths>().0[&2] < 1000);
        assert_eq!(
            app.world().get::<Position>(entity_of(&app, 1)).unwrap().0,
            bevy_math::Vec2::new(5., 5.)
        );
    }

    #[test]
    fn acquisition_blocked_chase_selects_an_enemy_already_in_reach() {
        let mut app = acquisition_fixture(true, 6., 5.);
        // Two more bodies use the same target definition: a friend blocks the chase,
        // while a second enemy can be hit beside it.
        let kind = app
            .world()
            .get::<crate::UnitType>(entity_of(&app, 2))
            .unwrap()
            .0;
        app.world_mut().spawn((
            UnitId(3),
            crate::UnitType(kind),
            crate::Owner(crate::SlotId(0)),
            Position(bevy_math::Vec2::new(6.2, 5.)),
        ));
        app.world_mut().spawn((
            UnitId(4),
            crate::UnitType(kind),
            crate::Owner(crate::SlotId(1)),
            Position(bevy_math::Vec2::new(5., 6.5)),
        ));
        app.world_mut()
            .resource_mut::<Healths>()
            .0
            .extend([(3, 1000), (4, 1000)]);
        let actor = entity_of(&app, 1);
        crate::orders::writer::edit_unit_orders(app.world_mut(), actor, |orders| {
            orders.acquired = Some(crate::orders::AcquiredTarget {
                home: bevy_math::Vec2::new(5., 5.),
                target: 2,
                returning: false,
            })
        });
        app.world_mut()
            .entity_mut(actor)
            .insert(crate::world::MoveTarget(bevy_math::Vec2::new(8.3, 5.)));
        app.update();
        assert_eq!(
            app.world()
                .get::<UnitOrders>(actor)
                .unwrap()
                .acquired
                .unwrap()
                .target,
            4
        );
        assert!(app.world().resource::<Healths>().0[&4] < 1000);
        assert_eq!(app.world().resource::<Healths>().0[&2], 1000);
        assert_eq!(app.world().resource::<Healths>().0[&3], 1000);
    }

    fn damage_fixture(damage: u64, damage_type: &str, class: &str, flat: u64) -> bevy_app::App {
        let mut shooter = weapon(0, damage);
        shooter.weapon.as_mut().unwrap().damage_type =
            Some(format!("combat_fixture:{damage_type}"));
        let mut target = unit(TARGET, Some(1000));
        target.armour = Some(turts_mod_api::ArmourDef {
            class: format!("combat_fixture:{class}"),
            flat,
            points: 0,
            tags: vec![],
            flat_by_type: vec![],
        });
        let mut app = app_with_units(
            20,
            vec![shooter, target],
            vec![placement(WEAPON, 0, 5., 5.), placement(TARGET, 1, 8., 5.)],
            BTreeMap::new(),
        );
        let cells = [
            ("pierce", "light", 1, 1),
            ("pierce", "heavy", 3, 4),
            ("pierce", "structure", 1, 4),
            ("blade", "light", 1, 1),
            ("blade", "heavy", 1, 1),
            ("blade", "structure", 3, 4),
        ]
        .into_iter()
        .map(
            |(damage, armour, numerator, denominator)| turts_mod_api::DamageCell {
                damage: format!("combat_fixture:{damage}"),
                armour: format!("combat_fixture:{armour}"),
                ratio: turts_mod_api::Ratio {
                    numerator,
                    denominator,
                },
            },
        )
        .collect();
        app.world_mut().resource_mut::<InstalledCatalog>().0.combat =
            Some(turts_mod_api::CombatDef {
                damage_types: vec!["pierce".into(), "blade".into()],
                armour_classes: vec!["light".into(), "heavy".into(), "structure".into()],
                tags: vec![],
                curve: turts_mod_api::ArmourCurve::None,
                cells,
                minimum: 1,
            });
        app
    }

    #[test]
    fn damage_pipeline_server_uses_the_table_and_default_game_weapon_matrix() {
        for (damage, kind, expected) in [
            (15, "pierce", [15, 9, 3]),
            (20, "blade", [20, 18, 15]),
            (18, "pierce", [18, 11, 4]),
            (25, "blade", [25, 23, 18]),
        ] {
            for (index, class) in ["light", "heavy", "structure"].into_iter().enumerate() {
                let mut app =
                    damage_fixture(damage, kind, class, if class == "heavy" { 2 } else { 0 });
                app.world_mut().run_schedule(bevy_app::FixedUpdate);
                assert_eq!(
                    app.world().resource::<Healths>().0[&2],
                    1000 - expected[index],
                    "{damage} {kind} against {class}"
                );
            }
        }
        let mut app = damage_fixture(15, "pierce", "heavy", 2);
        app.world_mut()
            .resource_mut::<InstalledCatalog>()
            .0
            .combat
            .as_mut()
            .unwrap()
            .cells
            .iter_mut()
            .find(|cell| cell.damage.ends_with(":pierce") && cell.armour.ends_with(":heavy"))
            .unwrap()
            .ratio = turts_mod_api::Ratio {
            numerator: 1,
            denominator: 2,
        };
        app.world_mut().run_schedule(bevy_app::FixedUpdate);
        assert_eq!(app.world().resource::<Healths>().0[&2], 995);
        assert!(
            crate::economy::events::visual_effects(
                &app.world()
                    .resource::<crate::economy::events::PendingEconomyEvents>()
                    .0
            )
            .iter()
            .any(|effect| matches!(
                effect,
                crate::economy::events::EffectRow::Fired { reduced: true, .. }
            ))
        );
    }

    #[test]
    fn damage_pipeline_combines_table_and_curve_with_one_floor_on_the_server() {
        let mut app = damage_fixture(15, "pierce", "heavy", 0);
        let mut catalog = app.world_mut().resource_mut::<InstalledCatalog>();
        let table = catalog.0.combat.as_mut().unwrap();
        table.curve = turts_mod_api::ArmourCurve::Ratio {
            k: turts_mod_api::Ratio {
                numerator: 2,
                denominator: 1,
            },
        };
        table
            .cells
            .iter_mut()
            .find(|cell| cell.damage.ends_with(":pierce") && cell.armour.ends_with(":heavy"))
            .unwrap()
            .ratio = turts_mod_api::Ratio {
            numerator: 1,
            denominator: 2,
        };
        catalog
            .0
            .units
            .get_mut(&cid(TARGET))
            .unwrap()
            .armour
            .as_mut()
            .unwrap()
            .points = 1;
        app.world_mut().run_schedule(bevy_app::FixedUpdate);
        assert_eq!(app.world().resource::<Healths>().0[&2], 995);
    }

    #[test]
    fn damage_pipeline_adds_every_matching_bonus_and_rejects_overflow_atomically() {
        for (bonus, expected) in [(3, Some(22)), (u64::MAX, None)] {
            let mut app = damage_fixture(15, "blade", "heavy", 0);
            let mut catalog = app.world_mut().resource_mut::<InstalledCatalog>();
            catalog
                .0
                .units
                .get_mut(&cid(TARGET))
                .unwrap()
                .armour
                .as_mut()
                .unwrap()
                .tags = vec!["combat_fixture:organic".into()];
            catalog
                .0
                .units
                .get_mut(&cid(WEAPON))
                .unwrap()
                .weapon
                .as_mut()
                .unwrap()
                .bonus = vec![
                turts_mod_api::DamageBonus {
                    against: "combat_fixture:heavy".into(),
                    add: bonus,
                },
                turts_mod_api::DamageBonus {
                    against: "combat_fixture:organic".into(),
                    add: 4,
                },
                turts_mod_api::DamageBonus {
                    against: "combat_fixture:structure".into(),
                    add: 90,
                },
            ];
            app.world_mut().run_schedule(bevy_app::FixedUpdate);
            assert_eq!(
                app.world().resource::<Healths>().0[&2],
                1000 - expected.unwrap_or(0)
            );
            let ammo =
                app.world().resource::<EconomyLedger>().inventories[&1].items[&cid(AMMO)].on_hand;
            assert_eq!(
                ammo,
                if expected.is_some() { 9 } else { 10 },
                "overflow must not consume ammunition"
            );
        }
    }

    #[test]
    fn target_surface_reach_hits_at_two_point_six_but_not_two_point_eight() {
        for (distance, fires) in [(2.6, true), (2.8, false)] {
            let mut shooter = weapon(0, 20);
            let weapon = shooter.weapon.as_mut().unwrap();
            weapon.range = 1.2;
            weapon.range_mode = turts_mod_api::WeaponRangeMode::TargetSurface;
            let mut target = unit(TARGET, Some(100));
            target.footprint = Footprint::Circle { radius: 1.5 };
            let mut app = app_with_units(
                20,
                vec![shooter, target],
                vec![
                    placement(WEAPON, 0, 5., 5.),
                    placement(TARGET, 1, 5. + distance, 5.),
                ],
                BTreeMap::new(),
            );
            app.world_mut().run_schedule(bevy_app::FixedUpdate);
            assert_eq!(
                app.world().resource::<Healths>().0[&2],
                if fires { 80 } else { 100 },
                "distance {distance}"
            );
        }
    }

    #[test]
    fn damage_pipeline_repeats_every_health_value_on_every_tick() {
        let run = || {
            let mut app = damage_fixture(100, "pierce", "heavy", 2);
            let mut catalog = app.world_mut().resource_mut::<InstalledCatalog>();
            catalog.0.combat.as_mut().unwrap().curve = turts_mod_api::ArmourCurve::Ratio {
                k: turts_mod_api::Ratio {
                    numerator: 50,
                    denominator: 3,
                },
            };
            catalog
                .0
                .units
                .get_mut(&cid(TARGET))
                .unwrap()
                .armour
                .as_mut()
                .unwrap()
                .points = 5;
            let technology = cid("combat_fixture:armour_upgrade");
            app.world_mut()
                .resource_mut::<InstalledCatalog>()
                .0
                .technologies
                .insert(
                    technology.clone(),
                    turts_mod_api::ResolvedTechnology {
                        id: technology.clone(),
                        name: "Armour upgrade".into(),
                        prerequisites: vec![],
                        duration_ms: 100,
                        costs: vec![],
                        payment: turts_mod_api::PaymentPolicy::ChargeOnQueue,
                        cancel_refunds: turts_mod_api::CancelRefunds {
                            queued: turts_mod_api::Ratio::ONE,
                            running: turts_mod_api::Ratio::ZERO,
                            output_blocked: turts_mod_api::Ratio::ONE,
                            destroyed: turts_mod_api::Ratio::ZERO,
                        },
                        effects: vec![
                            turts_mod_api::ResolvedEffect::ArmourModifier {
                                unit: cid(TARGET),
                                stat: turts_mod_api::ArmourStat::Points,
                                add: 2,
                            },
                            turts_mod_api::ResolvedEffect::ArmourModifier {
                                unit: cid(TARGET),
                                stat: turts_mod_api::ArmourStat::Flat,
                                add: 1,
                            },
                        ],
                    },
                );
            let mut healths = Vec::new();
            for tick in 0..20 {
                if tick == 5 {
                    crate::economy::transaction::transact(app.world_mut(), |tx| {
                        tx.stage_research_complete(1, technology.clone());
                        Ok(())
                    })
                    .unwrap();
                }
                app.world_mut().run_schedule(bevy_app::FixedUpdate);
                healths.push(app.world().resource::<Healths>().0.clone());
            }
            assert_eq!(healths[4][&2], 725);
            assert_eq!(healths[5][&2], 676);
            healths
        };
        let first = run();
        assert!(first.windows(2).any(|pair| pair[0] != pair[1]));
        assert_eq!(first, run());
    }

    fn unit(id: &str, health: Option<u64>) -> ResolvedUnit {
        ResolvedUnit {
            upkeep: Vec::new(),
            powered_by: None,
            terrain_class: None,
            terrain_cargo: None,
            terrain_foundation: None,
            terrain_tools: Vec::new(),
            vision: None,
            repairer: None,

            consumes: Vec::new(),
            income: None,
            provides: Vec::new(),
            acquire: None,
            armour: None,
            constructor: None,
            placement: None,
            build_area: None,
            id: cid(id),
            name: id.into(),
            footprint: Footprint::Circle { radius: 0.5 },
            movement: None,
            inventory: None,
            gatherer: None,
            drop_off: None,
            producer: None,
            output_inventory: None,
            extractor: None,
            conveyor: None,
            inserter: None,
            machine: None,
            research: None,
            health: health.map(|max| turts_mod_api::HealthDef { max }),
            weapon: None,
            removal: health.map(|_| turts_mod_api::RemovalDef {
                by_command: false,
                contents: turts_mod_api::ContentsPolicy::Destroy,
            }),
            field: None,
        }
    }

    fn weapon(cooldown_ms: u64, damage: u64) -> ResolvedUnit {
        let mut result = unit(WEAPON, Some(100));
        result.inventory = Some(ResolvedInventory {
            capacity: 10,
            accepts: vec![cid(AMMO)],
        });
        result.weapon = Some(ResolvedWeapon {
            when_short: Vec::new(),
            bonus: Vec::new(),
            damage_type: None,
            range: 8.0,
            range_mode: turts_mod_api::WeaponRangeMode::Centre,
            cooldown_ms,
            damage,
            ammo: Some(ResolvedAmmo {
                item: cid(AMMO),
                per_shot: 1,
            }),
            targets: TargetFilter::new(SlotRelation::Other),
            convert: None,
            on_hit: Vec::new(),
        });
        result
    }

    fn app_with(tick_hz: u16, cooldown_ms: u64, damage: u64) -> bevy_app::App {
        app_with_units(
            tick_hz,
            vec![weapon(cooldown_ms, damage), unit(TARGET, Some(200))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::new(),
        )
    }

    fn placement(id: &str, owner_slot: u8, x: f32, y: f32) -> Placement {
        Placement {
            unit: id.into(),
            owner_slot,
            pos: WorldPos { x, y },
            contents: vec![],
            facing: None,
            start_order: None,
        }
    }

    fn app_with_units(
        tick_hz: u16,
        units: Vec<ResolvedUnit>,
        placements: Vec<Placement>,
        technologies: BTreeMap<ContentId, turts_mod_api::ResolvedTechnology>,
    ) -> bevy_app::App {
        let units = units
            .into_iter()
            .map(|definition| (definition.id.clone(), definition))
            .collect();
        let catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_movement_classes: Default::default(),
            terrain_tools: Default::default(),
            bots: Default::default(),

            combat: None,
            resources: BTreeMap::from([(
                cid(AMMO),
                ResourceDef {
                    id: "ammo".into(),
                    name: "Ammo".into(),
                    unit_name: "shot".into(),
                    kind: ResourceKind::Item,
                },
            )]),
            units,
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies,
            orders: BTreeMap::new(),
            order_queue_depths: std::collections::BTreeMap::new(),
            smart_orders: std::collections::BTreeMap::new(),
            source_files: BTreeMap::new(),
        };
        let map = MapDef {
            terrain: None,
            visibility: None,
            environment: None,
            ground: None,
            id: "combat_fixture:map".into(),
            size: MapSize { x: 32.0, y: 32.0 },
            placements,
            nodes: vec![],
            slot_economy: vec![],
            belts: vec![],
        };
        let mut app = headless_app(tick_hz);
        let staged = stage_package(
            app.world(),
            catalog,
            SourceDef {
                file: "maps/combat.ron".into(),
                value: map,
            },
            tick_hz,
        )
        .unwrap();
        install_package(app.world_mut(), staged);
        app.world_mut()
            .resource_mut::<EconomyLedger>()
            .inventories
            .get_mut(&1)
            .unwrap()
            .items
            .insert(
                cid(AMMO),
                Account {
                    on_hand: 10,
                    reserved: 0,
                },
            );
        app
    }

    #[test]
    fn surface_reach_hits_large_buildings_only_within_authored_gap() {
        for (mode, distance, fires) in [
            (turts_mod_api::WeaponRangeMode::Surface, 3.0, true),
            (turts_mod_api::WeaponRangeMode::Surface, 3.25, false),
            (turts_mod_api::WeaponRangeMode::Centre, 3.0, false),
        ] {
            let mut sword = weapon(800, 25);
            sword.footprint = Footprint::Circle { radius: 0.6 };
            let def = sword.weapon.as_mut().unwrap();
            def.range = 0.6;
            def.range_mode = mode;
            def.ammo = None;
            let mut castle = unit(TARGET, Some(1000));
            castle.footprint = Footprint::Circle { radius: 2.0 };
            let mut app = app_with_units(
                20,
                vec![sword, castle],
                vec![
                    placement(WEAPON, 0, 5.0, 5.0),
                    placement(TARGET, 1, 5.0 + distance, 5.0),
                ],
                BTreeMap::new(),
            );
            app.world_mut().run_schedule(bevy_app::FixedUpdate);
            assert_eq!(
                app.world().resource::<Healths>().0[&2],
                if fires { 975 } else { 1000 },
                "mode={mode:?} distance={distance}"
            );
        }
    }

    fn fired_ticks(app: &mut bevy_app::App, through: u32) -> Vec<u32> {
        let mut shots = Vec::new();
        let mut previous_health = app.world().resource::<Healths>().0[&2];
        for tick in 1..=through {
            app.update();
            let current_health = app.world().resource::<Healths>().0[&2];
            if current_health < previous_health {
                shots.push(tick);
            }
            previous_health = current_health;
        }
        shots
    }

    fn fired_events(app: &bevy_app::App) -> Vec<(u32, u32, Option<ContentId>, u64, u64, u64)> {
        app.world()
            .resource::<crate::economy::events::CommittedTick>()
            .events
            .iter()
            .filter_map(|event| match &event.kind {
                crate::economy::events::EconomyEventKind::Fired {
                    weapon,
                    target,
                    item,
                    ammo,
                    damage,
                    applied,
                    ..
                } => Some((*weapon, *target, item.clone(), *ammo, *damage, *applied)),
                _ => None,
            })
            .collect()
    }

    fn install_order(
        app: &mut bevy_app::App,
        id: &str,
        behaviour: Behaviour,
        target: TargetKind,
        fire: Option<FirePolicy>,
        engage: Option<EngagePolicy>,
    ) {
        let content_id = cid(id);
        app.world_mut()
            .resource_mut::<InstalledCatalog>()
            .0
            .orders
            .insert(
                content_id.clone(),
                OrderDef {
                    id: content_id.local.clone(),
                    name: id.into(),
                    behaviour,
                    target,
                    fire,
                    engage,
                    icon: String::new(),
                    hotkey: String::new(),
                    cursor: None,
                    card: None,
                    units: vec![WEAPON.into()],
                    description: String::new(),
                },
            );
    }

    fn set_order(app: &mut bevy_app::App, order: Order) {
        let entity = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap()
            .id();
        crate::orders::writer::set_unit_orders(
            app.world_mut(),
            entity,
            UnitOrders {
                current: Some(order),
                ..Default::default()
            },
        );
    }

    #[test]
    fn move_never_policy_suppresses_mobile_weapon_fire() {
        let mut app = app_with(20, 0, 5);
        install_order(
            &mut app,
            "combat_fixture:move_never",
            Behaviour::Move,
            TargetKind::Point,
            Some(FirePolicy::Never),
            None,
        );
        app.world_mut()
            .insert_resource(crate::orders::PlainMoveOrderIdentities(BTreeMap::from([(
                1,
                Order {
                    order: cid("combat_fixture:move_never"),
                    behaviour: Behaviour::Move,
                    target: OrderTargetSim::Point(bevy_math::Vec2::new(20.0, 20.0)),
                    group: 0,
                },
            )])));
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap()
            .id();
        app.world_mut()
            .entity_mut(actor)
            .insert(crate::MoveTarget(bevy_math::Vec2::new(20.0, 20.0)));
        app.update();
        assert_eq!(app.world().resource::<Healths>().0[&2], 200);
    }

    #[test]
    fn hold_in_range_policy_keeps_a_stationary_weapon_firing() {
        let mut app = app_with(20, 0, 5);
        install_order(
            &mut app,
            "combat_fixture:hold_fire",
            Behaviour::Hold,
            TargetKind::None,
            Some(FirePolicy::InRange),
            None,
        );
        set_order(
            &mut app,
            Order {
                order: cid("combat_fixture:hold_fire"),
                behaviour: Behaviour::Hold,
                target: OrderTargetSim::None,
                group: 0,
            },
        );
        app.update();
        assert_eq!(app.world().resource::<Healths>().0[&2], 195);
    }

    #[test]
    fn unknown_active_order_identity_cannot_fire() {
        let mut app = app_with(20, 0, 5);
        set_order(
            &mut app,
            Order {
                order: cid("combat_fixture:missing_order"),
                behaviour: Behaviour::Move,
                target: OrderTargetSim::Point(bevy_math::Vec2::new(20.0, 20.0)),
                group: 0,
            },
        );

        crate::economy::combat::run_combat(app.world_mut());

        assert_eq!(app.world().resource::<Healths>().0[&2], 200);
    }

    #[test]
    fn active_order_behavior_must_match_its_installed_definition_to_fire() {
        let mut app = app_with(20, 0, 5);
        install_order(
            &mut app,
            "combat_fixture:move_default",
            Behaviour::Move,
            TargetKind::Point,
            None,
            None,
        );
        set_order(
            &mut app,
            Order {
                order: cid("combat_fixture:move_default"),
                behaviour: Behaviour::Hold,
                target: OrderTargetSim::None,
                group: 0,
            },
        );

        crate::economy::combat::run_combat(app.world_mut());

        assert_eq!(app.world().resource::<Healths>().0[&2], 200);
    }

    #[test]
    fn authored_move_with_default_fire_policy_keeps_in_range_fire() {
        let mut app = app_with(20, 0, 5);
        install_order(
            &mut app,
            "combat_fixture:move_default",
            Behaviour::Move,
            TargetKind::Point,
            None,
            None,
        );
        set_order(
            &mut app,
            Order {
                order: cid("combat_fixture:move_default"),
                behaviour: Behaviour::Move,
                target: OrderTargetSim::Point(bevy_math::Vec2::new(20.0, 20.0)),
                group: 0,
            },
        );

        crate::economy::combat::run_combat(app.world_mut());

        assert_eq!(app.world().resource::<Healths>().0[&2], 195);
    }

    #[test]
    fn unit_attack_prefers_its_ordered_target_when_in_range() {
        let mut app = app_with_units(
            20,
            vec![
                weapon(1000, 5),
                unit(TARGET, Some(200)),
                unit(TARGET, Some(200)),
            ],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
                placement(TARGET, 1, 7.0, 5.0),
            ],
            BTreeMap::new(),
        );
        install_order(
            &mut app,
            "combat_fixture:attack",
            Behaviour::Attack,
            TargetKind::Unit,
            None,
            None,
        );
        set_order(
            &mut app,
            Order {
                order: cid("combat_fixture:attack"),
                behaviour: Behaviour::Attack,
                target: OrderTargetSim::Unit(3),
                group: 0,
            },
        );
        app.update();
        let health = &app.world().resource::<Healths>().0;
        assert_eq!(
            health[&2], 200,
            "the nearer non-ordered target stays untouched"
        );
        assert_eq!(health[&3], 195, "the ordered target receives the shot");
    }

    #[test]
    fn mobile_unit_attack_approaches_until_it_can_fire() {
        let mut attacker = weapon(1000, 5);
        attacker.movement = Some(turts_mod_api::MovementDef::ground(3.0));
        let mut app = app_with_units(
            20,
            vec![attacker, unit(TARGET, Some(200))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 20.0, 5.0),
            ],
            BTreeMap::new(),
        );
        install_attack_order(&mut app);
        set_order(&mut app, attack_order(2));
        for _ in 0..80 {
            app.update();
            if app.world().resource::<Healths>().0[&2] < 200 {
                break;
            }
        }
        assert!(app.world().resource::<Healths>().0[&2] < 200);
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        assert!(actor.get::<Position>().unwrap().0.x > 10.0);
        assert_eq!(
            actor
                .get::<UnitOrders>()
                .unwrap()
                .current
                .as_ref()
                .unwrap()
                .target,
            OrderTargetSim::Unit(2),
        );
    }

    /// An app with one mobile attacker (unit 1, radius 0.5, speed 3.0) with a weapon of `range`
    /// (4.0 is the Muster trooper) at `start`, and one target (unit 2, radius 0.5, 200 health) at
    /// `target`. Unit 1 has an Attack order on unit 2.
    fn approach_app(start: bevy_math::Vec2, target: bevy_math::Vec2, range: f32) -> bevy_app::App {
        let mut attacker = weapon(1000, 5);
        attacker.movement = Some(turts_mod_api::MovementDef::ground(3.0));
        attacker.weapon.as_mut().unwrap().range = range;
        let mut app = app_with_units(
            20,
            vec![attacker, unit(TARGET, Some(200))],
            vec![
                placement(WEAPON, 0, start.x, start.y),
                placement(TARGET, 1, target.x, target.y),
            ],
            BTreeMap::new(),
        );
        install_attack_order(&mut app);
        set_order(&mut app, attack_order(2));
        app
    }

    #[test]
    fn surface_attack_and_attack_move_hit_castle_without_overlap() {
        for attack_move in [false, true] {
            for bearing in 0..16 {
                let target = bevy_math::Vec2::new(16.0, 16.0);
                let angle = bearing as f32 * std::f32::consts::TAU / 16.0;
                let start = target + bevy_math::Vec2::new(angle.cos(), angle.sin()) * 9.0;
                let mut sword = weapon(800, 25);
                sword.movement = Some(turts_mod_api::MovementDef::ground(4.5));
                sword.footprint = Footprint::Circle { radius: 0.6 };
                let w = sword.weapon.as_mut().unwrap();
                w.range = 0.6;
                w.range_mode = turts_mod_api::WeaponRangeMode::Surface;
                w.ammo = None;
                let mut castle = unit(TARGET, Some(1000));
                castle.footprint = Footprint::Circle { radius: 2.0 };
                let mut app = app_with_units(
                    20,
                    vec![sword, castle],
                    vec![
                        placement(WEAPON, 0, start.x, start.y),
                        placement(TARGET, 1, target.x, target.y),
                    ],
                    BTreeMap::new(),
                );
                if attack_move {
                    install_attack_move(&mut app);
                    set_order(
                        &mut app,
                        Order {
                            order: cid("combat_fixture:attack_move"),
                            behaviour: Behaviour::Attack,
                            target: OrderTargetSim::Point(target),
                            group: 0,
                        },
                    );
                } else {
                    install_attack_order(&mut app);
                    set_order(&mut app, attack_order(2));
                }
                let mut fired = false;
                for _ in 0..120 {
                    app.update();
                    let actor = app
                        .world()
                        .iter_entities()
                        .find(|e| e.get::<UnitId>().is_some_and(|id| id.0 == 1))
                        .unwrap();
                    let distance = actor.get::<Position>().unwrap().0.distance(target);
                    assert!(
                        distance >= 2.6 - 1e-5,
                        "overlap: attack_move={attack_move}, bearing={bearing}, distance={distance}"
                    );
                    if app.world().resource::<Healths>().0[&2] < 1000 {
                        fired = true;
                        break;
                    }
                }
                assert!(
                    fired,
                    "no shot: attack_move={attack_move}, bearing={bearing}"
                );
            }
        }
    }

    #[test]
    fn mixed_surface_and_centre_attackers_keep_their_separate_reaches() {
        let mut sword = weapon(800, 25);
        sword.movement = Some(turts_mod_api::MovementDef::ground(4.5));
        sword.footprint = Footprint::Circle { radius: 0.6 };
        let w = sword.weapon.as_mut().unwrap();
        w.range = 0.6;
        w.range_mode = turts_mod_api::WeaponRangeMode::Surface;
        w.ammo = None;
        let mut bow = sword.clone();
        bow.id = cid("combat_fixture:bow");
        let w = bow.weapon.as_mut().unwrap();
        w.range = 6.0;
        w.range_mode = turts_mod_api::WeaponRangeMode::Centre;
        let mut castle = unit(TARGET, Some(10000));
        castle.footprint = Footprint::Circle { radius: 2.0 };
        let target = bevy_math::Vec2::new(20.0, 16.0);
        let mut app = app_with_units(
            20,
            vec![sword, bow, castle],
            vec![
                placement(WEAPON, 0, 5.0, 14.0),
                placement("combat_fixture:bow", 0, 5.0, 18.0),
                placement(TARGET, 1, target.x, target.y),
            ],
            BTreeMap::new(),
        );
        install_attack_order(&mut app);
        set_order(&mut app, attack_order(3));
        let bow_entity = app
            .world()
            .iter_entities()
            .find(|e| e.get::<UnitId>().is_some_and(|id| id.0 == 2))
            .unwrap()
            .id();
        app.world_mut().entity_mut(bow_entity).insert(UnitOrders {
            current: Some(attack_order(3)),
            ..Default::default()
        });
        let mut shooters = std::collections::BTreeSet::new();
        for _ in 0..160 {
            app.update();
            for event in fired_events(&app) {
                shooters.insert(event.0);
            }
        }
        assert_eq!(shooters, std::collections::BTreeSet::from([1, 2]));
        let distances: BTreeMap<_, _> = app
            .world()
            .iter_entities()
            .filter_map(|e| {
                Some((
                    e.get::<UnitId>()?.0,
                    e.get::<Position>()?.0.distance(target),
                ))
            })
            .collect();
        assert!(
            (2.6..=3.201).contains(&distances[&1]),
            "sword {:?}",
            distances
        );
        assert!(
            (5.8..=6.001).contains(&distances[&2]),
            "bow {:?}",
            distances
        );
    }

    /// `approach_app`, stepped until the first shot or `ticks`. Returns the tick of the
    /// first shot and the distance between the two units at the end.
    fn approach_and_fire(
        start: bevy_math::Vec2,
        target: bevy_math::Vec2,
        range: f32,
        ticks: u32,
    ) -> (Option<u32>, f32) {
        let mut app = approach_app(start, target, range);
        let mut fired = None;
        for tick in 1..=ticks {
            app.update();
            if app.world().resource::<Healths>().0[&2] < 200 {
                fired = Some(tick);
                break;
            }
        }
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        (fired, actor.get::<Position>().unwrap().0.distance(target))
    }

    #[test]
    fn a_range_below_the_two_radii_never_fires_and_the_unit_rests_beside_the_target() {
        // PINS TODAY'S BEHAVIOUR; it is not a decision (open item X2: is the weapon range measured
        // centre to centre, as today, or edge to edge?). Both radii are 0.5, so the bodies touch
        // at a centre distance of 1.0. A range below 1.0 puts the ring point of `weapon_stand_off`
        // inside the target body. The flock stops the unit at the target body, outside the range.
        // The unit can shift a little along the body (0.5 at most in 200 ticks; 0.25 before the path field
        // took the static bodies out of its nodes, 2026-12-01: the goal is inside the body, and the unit
        // takes the node nearest to it). The order stays
        // current, no failure is recorded, and the weapon never fires. Shipped content cannot
        // reach this (ranges 4.0 and 8.0).
        for range in [0.4_f32, 0.9] {
            let target = bevy_math::Vec2::new(10.0, 5.0);
            let mut app = approach_app(bevy_math::Vec2::new(5.0, 5.0), target, range);
            let position = |app: &bevy_app::App| {
                app.world()
                    .iter_entities()
                    .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
                    .unwrap()
                    .get::<Position>()
                    .unwrap()
                    .0
            };
            for _ in 0..200 {
                app.update();
            }
            let resting_at = position(&app);
            for _ in 0..200 {
                app.update();
            }
            let shift = position(&app).distance(resting_at);
            assert!(
                shift <= 0.5,
                "range {range}: the unit stays at the target body (shift {shift})"
            );
            let gap = resting_at.distance(target);
            assert!(
                gap >= 1.0 - 1.0e-5 && gap > range,
                "range {range}: the unit rests outside the target body and outside its range (gap {gap})"
            );
            assert_eq!(
                app.world().resource::<Healths>().0[&2],
                200,
                "range {range}: the weapon never fires"
            );
            let actor = app
                .world()
                .iter_entities()
                .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
                .unwrap();
            let orders = actor.get::<UnitOrders>().unwrap();
            assert_eq!(
                orders.current.as_ref().map(|order| order.target.clone()),
                Some(OrderTargetSim::Unit(2)),
                "range {range}: the Attack order stays current"
            );
            assert!(
                orders.last_failure.is_none(),
                "range {range}: no failure is recorded"
            );
        }
    }

    #[test]
    fn attack_from_out_of_range_fires_on_every_bearing_and_distance() {
        // The approach and the fire check share one rule: the unit that stops at the end of its
        // approach is in range of its target, on every bearing. The bound is the walk at
        // 3.0 per second at 20 Hz (0.15 a tick) over the longest start distance, plus slack.
        let target = bevy_math::Vec2::new(16.0, 16.0);
        let mut failures = Vec::new();
        for distance in [4.5_f32, 7.3, 10.0, 13.7] {
            for step in 0..64 {
                let angle = step as f32 * std::f32::consts::TAU / 64.0;
                let start = target + bevy_math::Vec2::new(angle.cos(), angle.sin()) * distance;
                let bound = ((distance - 4.0) / 0.15).ceil() as u32 + 20;
                let (fired, stop) = approach_and_fire(start, target, 4.0, bound);
                if fired.is_none() {
                    failures.push((distance, step, start, stop));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} of 256 approaches never fired within the walk bound; first (distance, step, start, \
             stop distance): {:?}",
            failures.len(),
            failures.first()
        );
    }

    /// xorshift64 in `[0, 1)`: a fixed seed, so a run repeats.
    fn xorshift(seed: u64) -> impl FnMut() -> f32 {
        let mut state = seed;
        move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 40) as f32 / (1_u64 << 24) as f32
        }
    }

    /// One stand-off. It is in range by the rule that lets the weapon fire, it is not past the
    /// target, and it is the ring point itself when that passes the rule. Returns the number of
    /// steps of the stand-off (0 when the ring point passes the rule).
    fn check_stand_off(target: bevy_math::Vec2, from: bevy_math::Vec2, range: f32) -> u32 {
        let (point, steps) = super::stand_off_steps(target, from, range);
        assert_eq!(
            point,
            super::weapon_stand_off(target, from, range),
            "weapon_stand_off is the point of stand_off_steps"
        );
        assert!(
            super::within_weapon_range(point, target, range),
            "stand-off {point:?} is out of range {range} of {target:?} (from {from:?})"
        );
        let direction = (from - target).normalize_or_zero();
        assert!(
            (point.x - target.x) * direction.x >= 0.0 && (point.y - target.y) * direction.y >= 0.0,
            "stand-off {point:?} is past the target {target:?} (range {range}, from {from:?})"
        );
        let ring = target + direction * range;
        if super::within_weapon_range(ring, target, range) {
            assert_eq!(point, ring, "a ring point that is in range stays unchanged");
            assert_eq!(steps, 0);
        } else {
            assert!(
                steps > 0 && steps < super::STAND_OFF_MAX_STEPS,
                "the stand-off took {steps} steps"
            );
        }
        steps
    }

    #[test]
    fn weapon_stand_off_is_in_range_for_random_rings() {
        let mut next = xorshift(0x9E37_79B9_7F4A_7C15);
        let mut moved = 0_u32;
        for _ in 0..2_000_000 {
            let target = bevy_math::Vec2::new(next() * 128.0, next() * 128.0);
            let range = 0.25 + next() * 40.0;
            let angle = next() * std::f32::consts::TAU;
            let from = target
                + bevy_math::Vec2::new(angle.cos(), angle.sin()) * (range + 0.01 + next() * 30.0);
            moved += u32::from(check_stand_off(target, from, range) > 0);
        }
        assert!(moved > 0, "setup: the sample has rings that fail the rule");
    }

    #[test]
    fn step_toward_reaches_the_target_coordinate_and_never_passes_it() {
        // Across a binade boundary the gap can be below the quantum (the spacing at the larger
        // magnitude): the step must land on the target and not pass it.
        let below_one = 1.0_f32.next_down();
        assert_eq!(super::step_toward(below_one, 1.0), 1.0);
        assert_eq!(super::step_toward(1.0, below_one), below_one);
        // Across a binade boundary the step can be half a quantum (the sum rounds), and a gap of
        // 1.5 quanta needs the target: a step of 2 quanta would pass it.
        assert_eq!(
            super::step_toward(1.0_f32.next_down(), 1.0 + f32::EPSILON),
            1.0
        );
        // Walks of an even and an odd number of quanta, up and down, end on the target in exactly
        // that number of steps (a step of 2 quanta ends sooner), and are monotone.
        for (start, target, quanta) in [
            (1.0_f32, 1.0 + 100.0 * f32::EPSILON, 100),
            (1.0, 1.0 + 101.0 * f32::EPSILON, 101),
            (-3.0, -3.0 - 100.0 * 2.0 * f32::EPSILON, 100),
            (-3.0, -3.0 - 51.0 * 2.0 * f32::EPSILON, 51),
        ] {
            let mut coordinate = start;
            let mut steps = 0;
            while coordinate != target {
                let next = super::step_toward(coordinate, target);
                assert!(
                    (next - coordinate).abs() > 0.0
                        && (target - next).abs() <= (target - coordinate).abs(),
                    "{coordinate} to {next} does not approach {target}"
                );
                assert!(
                    (next - target) * (coordinate - target) >= 0.0,
                    "{next} is past {target}"
                );
                coordinate = next;
                steps += 1;
                assert!(
                    steps <= 1_000,
                    "the walk from {start} to {target} does not end"
                );
            }
            assert_eq!(
                steps, quanta,
                "the walk from {start} to {target} takes one step per quantum"
            );
        }
        // A coordinate on the target stays.
        assert_eq!(super::step_toward(7.5, 7.5), 7.5);
    }

    #[test]
    fn a_stand_off_walk_that_reaches_its_bound_returns_the_target() {
        // The fallback of `stand_off_bounded`: with a bound of 1 step, a ring point that needs
        // more steps ends on the target, and that point passes the rule. Find such a ring point
        // in a fixed sample first, so the test has a case that needs 2 steps or more.
        let mut next = xorshift(0xA5A5_1234_9876_5432);
        let mut found = 0_u32;
        for _ in 0..200_000 {
            let magnitude = [64.0_f32, 4096.0, 1_048_576.0][(next() * 3.0) as usize % 3];
            let target = bevy_math::Vec2::new(next() * magnitude, next() * magnitude);
            let range = [0.001_f32, 0.05, 1.0, 4.0, 40.0][(next() * 5.0) as usize % 5];
            let angle = next() * std::f32::consts::TAU;
            let from = target
                + bevy_math::Vec2::new(angle.cos(), angle.sin()) * range * (1.0001 + next() * 30.0);
            let (walked, steps) = super::stand_off_steps(target, from, range);
            if steps < 2 {
                continue;
            }
            found += 1;
            let (point, used, reached) = super::stand_off_bounded(target, from, range, 1);
            assert!(
                !reached && used == 1,
                "a bound of 1 is reached ({steps} steps needed)"
            );
            assert_eq!(
                point, target,
                "the bound is reached: the result is the target"
            );
            assert!(
                super::within_weapon_range(point, target, range),
                "the fallback point passes the rule"
            );
            // With the production bound the same case walks and does not fall back.
            let (point, used, reached) =
                super::stand_off_bounded(target, from, range, super::STAND_OFF_MAX_STEPS);
            assert!(reached && used == steps && point == walked);
        }
        assert!(
            found > 0,
            "setup: the sample has a ring point that needs 2 steps or more"
        );
    }

    #[test]
    fn weapon_stand_off_is_in_range_for_a_range_far_below_the_coordinates() {
        // The reproduction of the review of mp1/combat-fixes (performance-architect): a range of
        // 0.001 at a coordinate magnitude of 3960. A pull-in by a fixed factor of the rounding
        // bound crossed the target there, and the unit never fired.
        let target = bevy_math::Vec2::new(3713.1167, 3960.168);
        let from = bevy_math::Vec2::new(3713.114, 3960.1707);
        assert!(check_stand_off(target, from, 0.001) > 0);
    }

    #[test]
    fn weapon_stand_off_is_in_range_for_the_reviewed_case_classes() {
        // The case classes of the review, as fixed seeds: three coordinate magnitudes M, five
        // ranges r (down to r / M of 1e-6), and the bearings that stress the rounding: the four
        // axes, the four diagonals, and random ones.
        let directions = |kind: usize, next: &mut dyn FnMut() -> f32| match kind {
            0 => bevy_math::Vec2::X,
            1 => -bevy_math::Vec2::X,
            2 => bevy_math::Vec2::Y,
            3 => -bevy_math::Vec2::Y,
            4..=7 => {
                let sign = |bit: usize| if (kind >> bit) & 1 == 0 { 1.0 } else { -1.0 };
                bevy_math::Vec2::new(sign(0), sign(1)).normalize()
            }
            _ => {
                let angle = next() * std::f32::consts::TAU;
                bevy_math::Vec2::new(angle.cos(), angle.sin())
            }
        };
        let mut moved = 0_u32;
        let mut most_steps = 0_u32;
        let mut seed = 0xD1B5_4A32_D192_ED03_u64;
        for magnitude in [64.0_f32, 4096.0, 1_048_576.0] {
            for range in [0.001_f32, 0.05, 1.0, 4.0, 40.0] {
                for kind in 0..9 {
                    seed = seed.rotate_left(7) ^ 0x2545_F491_4F6C_DD1D;
                    let mut next = xorshift(seed);
                    for _ in 0..10_000 {
                        let target = bevy_math::Vec2::new(next() * magnitude, next() * magnitude);
                        let from =
                            target + directions(kind, &mut next) * range * (1.0001 + next() * 30.0);
                        let steps = check_stand_off(target, from, range);
                        moved += u32::from(steps > 0);
                        most_steps = most_steps.max(steps);
                    }
                }
            }
        }
        assert!(moved > 0, "setup: the sample has rings that fail the rule");
        println!("most stand-off steps: {most_steps}");
        // The derivation of `weapon_stand_off` gives at most about 30; 3 on the machine of the
        // first run (at most 4 in the 27.85 M cases of the review).
        assert!(most_steps <= 30, "the largest step count is {most_steps}");
    }

    fn attack_order(target: u32) -> Order {
        Order {
            order: cid("combat_fixture:attack"),
            behaviour: Behaviour::Attack,
            target: OrderTargetSim::Unit(target),
            group: 0,
        }
    }

    fn install_attack_order(app: &mut bevy_app::App) {
        install_order(
            app,
            "combat_fixture:attack",
            Behaviour::Attack,
            TargetKind::Unit,
            None,
            None,
        );
    }

    #[test]
    fn static_weapon_records_out_of_range_after_acceptance() {
        let mut app = app_with_units(
            20,
            vec![weapon(1000, 5), unit(TARGET, Some(200))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 20.0, 5.0),
            ],
            BTreeMap::new(),
        );
        install_attack_order(&mut app);
        let command = crate::Command {
            slot: SlotId(0),
            seq: 1,
            kind: crate::CommandKind::Order(Box::new(crate::OrderCommand {
                order: cid("combat_fixture:attack"),
                behaviour: Behaviour::Attack,
                target_kind: TargetKind::Unit,
                policy: None,
                units: vec![1],
                target: OrderTargetSim::Unit(2),
                queue: crate::QueueMode::Replace,
                group: 0,
                allowed_units: vec![WEAPON.into()],
                queue_depth: 16,
            })),
        };
        let accepted = apply_command(app.world_mut(), &command);
        assert_eq!(accepted.units.accepted, vec![1]);
        app.update();
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        assert_eq!(
            actor
                .get::<UnitOrders>()
                .unwrap()
                .last_failure
                .as_ref()
                .unwrap()
                .reason,
            RejectReason::OutOfRange,
        );
    }

    #[test]
    fn attack_target_gone_before_first_shot_is_a_failure() {
        let mut app = app_with(20, 1000, 5);
        install_attack_order(&mut app);
        set_order(&mut app, attack_order(2));
        let target = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 2))
            .unwrap()
            .id();
        app.world_mut().despawn(target);
        app.update();
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        assert_eq!(
            actor
                .get::<UnitOrders>()
                .unwrap()
                .last_failure
                .as_ref()
                .unwrap()
                .reason,
            RejectReason::TargetGone,
        );
    }

    #[test]
    fn attack_target_gone_after_a_shot_completes_normally() {
        let mut app = app_with(20, 0, 250);
        install_attack_order(&mut app);
        set_order(&mut app, attack_order(2));
        app.update();
        app.update();
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        let orders = actor.get::<UnitOrders>().unwrap();
        assert!(orders.current.is_none());
        assert!(orders.last_failure.is_none());
    }

    #[test]
    fn ordered_target_firing_survives_distractor_shots_before_target_loss() {
        let mut attacker = weapon(0, 5);
        attacker.movement = Some(turts_mod_api::MovementDef::ground(3.0));
        let mut app = app_with_units(
            20,
            vec![attacker, unit(TARGET, Some(200)), unit(TARGET, Some(200))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
                placement(TARGET, 1, 7.0, 5.0),
            ],
            BTreeMap::new(),
        );
        install_attack_order(&mut app);
        set_order(&mut app, attack_order(2));
        app.update();
        assert_eq!(app.world().resource::<Healths>().0[&2], 195);

        let target = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 2))
            .unwrap()
            .id();
        app.world_mut()
            .entity_mut(target)
            .get_mut::<Position>()
            .unwrap()
            .0 = bevy_math::Vec2::new(25.0, 25.0);
        app.update();
        assert_eq!(app.world().resource::<Healths>().0[&3], 195);
        assert_eq!(
            app.world().resource::<crate::economy::combat::Weapons>().0[&1].ordered_target_fired,
            Some(2),
            "a distractor shot must not replace direct-order firing evidence",
        );

        app.world_mut().despawn(target);
        app.update();
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        assert!(actor.get::<UnitOrders>().unwrap().current.is_none());
        assert!(actor.get::<UnitOrders>().unwrap().last_failure.is_none());
    }

    /// Amended for simultaneous damage (2026-12-01): the old name was
    /// `combat_skips_a_later_shooter_destroyed_this_phase`. A unit that dies in the tick still
    /// fires in it: both shots are fired against the start of the phase (the second weapon hits
    /// unit 1 for 5), and the second weapon is removed after its shot.
    #[test]
    fn a_shooter_destroyed_this_tick_still_fires_in_it() {
        let mut second_weapon = weapon(0, 5);
        second_weapon.id = cid("combat_fixture:second_weapon");
        let mut app = app_with_units(
            20,
            vec![weapon(0, 1_000), second_weapon, unit(TARGET, Some(200))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement("combat_fixture:second_weapon", 1, 6.0, 5.0),
                placement(TARGET, 1, 20.0, 20.0),
            ],
            BTreeMap::new(),
        );
        set_ammo(&mut app, 2, 10, 0);
        app.update();
        assert!(!app.world().resource::<Healths>().0.contains_key(&2));
        assert_eq!(app.world().resource::<Healths>().0[&1], 95);
        assert_eq!(
            fired_events(&app),
            vec![
                (1, 2, Some(cid(AMMO)), 1, 1_000, 100),
                (2, 1, Some(cid(AMMO)), 1, 5, 5)
            ]
        );
    }

    fn attack_point_order() -> Order {
        Order {
            order: cid("combat_fixture:attack_move"),
            behaviour: Behaviour::Attack,
            target: OrderTargetSim::Point(bevy_math::Vec2::new(20.0, 20.0)),
            group: 0,
        }
    }

    fn install_attack_move(app: &mut bevy_app::App) {
        install_order(
            app,
            "combat_fixture:attack_move",
            Behaviour::Attack,
            TargetKind::Point,
            None,
            Some(EngagePolicy::StopAndFire),
        );
        set_order(app, attack_point_order());
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap()
            .id();
        app.world_mut()
            .entity_mut(actor)
            .insert(crate::MoveTarget(bevy_math::Vec2::new(20.0, 20.0)));
    }

    #[test]
    fn attack_move_stops_to_fire_at_a_nearby_target() {
        let mut app = app_with(20, 1000, 5);
        install_attack_move(&mut app);
        app.update();
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        assert!(actor.get::<crate::MoveTarget>().is_none());
        assert_eq!(app.world().resource::<Healths>().0[&2], 195);
    }

    #[test]
    fn a_weapon_that_the_power_stub_disables_does_not_acquire_and_does_not_fire() {
        use crate::economy::power::PowerProbe;
        let mut app = app_with(20, 1000, 5);
        install_attack_move(&mut app);
        app.world_mut().insert_resource(PowerProbe {
            weapon_enabled: false,
            rate: turts_rules::Ratio::ONE,
        });
        for _ in 0..3 {
            app.update();
        }
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        assert!(
            actor.get::<crate::MoveTarget>().is_some(),
            "the weapon chose a target: acquisition does not call weapon_enabled"
        );
        assert_eq!(
            app.world().resource::<crate::economy::combat::Weapons>().0[&1].last_target,
            None
        );
        assert_eq!(app.world().resource::<Healths>().0[&2], 200);
        // The same world with the probe says "enabled": the weapon acts as in the test above.
        let mut enabled = app_with(20, 1000, 5);
        install_attack_move(&mut enabled);
        enabled.world_mut().insert_resource(PowerProbe {
            weapon_enabled: true,
            rate: turts_rules::Ratio::ONE,
        });
        enabled.update();
        assert_eq!(enabled.world().resource::<Healths>().0[&2], 195);
    }

    #[test]
    fn a_plain_weapon_that_the_power_stub_disables_does_not_fire() {
        use crate::economy::power::PowerProbe;
        let mut app = app_with(20, 0, 5);
        app.world_mut().insert_resource(PowerProbe {
            weapon_enabled: false,
            rate: turts_rules::Ratio::ONE,
        });
        for _ in 0..5 {
            app.update();
        }
        assert_eq!(app.world().resource::<Healths>().0[&2], 200);
        assert!(fired_events(&app).is_empty());
    }

    #[test]
    fn the_outcome_slot_sees_a_unit_that_the_death_path_removed_in_the_same_tick() {
        use bevy_app::FixedUpdate;
        use bevy_ecs::prelude::*;
        #[derive(Resource, Default)]
        struct Seen(Vec<(u32, bool)>);
        fn probe(index: Res<crate::UnitIndex>, tick: Res<crate::Tick>, mut seen: ResMut<Seen>) {
            seen.0.push((tick.0, index.get(2).is_some()));
        }
        // One shot of 200 kills the target (200 health) in tick 1.
        let mut app = app_with(20, 0, 200);
        app.init_resource::<Seen>();
        app.add_systems(FixedUpdate, probe.in_set(crate::SimSet::Outcome));
        app.update();
        assert_eq!(app.world().resource::<Healths>().0.get(&2), None);
        assert_eq!(
            app.world().resource::<Seen>().0,
            [(1, false)],
            "the outcome check ran before the removal of the killed unit"
        );
    }

    #[test]
    fn attack_move_stays_paused_on_acquired_target_without_ammo() {
        let mut attacker = weapon(0, 5);
        attacker.movement = Some(turts_mod_api::MovementDef::ground(10.0));
        let mut app = app_with_units(
            20,
            vec![attacker, unit(TARGET, Some(200))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::new(),
        );
        install_attack_move(&mut app);
        set_ammo(&mut app, 1, 0, 0);

        app.update();
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        assert!(actor.get::<crate::MoveTarget>().is_none());
        assert_eq!(app.world().resource::<Healths>().0[&2], 200);
        assert_eq!(
            app.world().resource::<crate::economy::combat::Weapons>().0[&1].last_target,
            Some(2),
            "target acquisition survives the blocked first shot",
        );
        let acquired_position = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap()
            .get::<Position>()
            .unwrap()
            .0;

        for _ in 0..3 {
            app.update();
            let actor = app
                .world()
                .iter_entities()
                .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
                .unwrap();
            assert!(actor.get::<crate::MoveTarget>().is_none());
            assert_eq!(actor.get::<Position>().unwrap().0, acquired_position);
        }
    }

    #[test]
    fn no_order_no_ammo_keeps_legacy_target_history() {
        for previous_target in [None, Some(2)] {
            let mut app = app_with(20, 0, 5);
            set_ammo(&mut app, 1, 0, 0);
            app.world_mut()
                .resource_mut::<crate::economy::combat::Weapons>()
                .0
                .get_mut(&1)
                .unwrap()
                .last_target = previous_target;

            app.update();

            assert_eq!(
                app.world().resource::<crate::economy::combat::Weapons>().0[&1].last_target,
                previous_target,
                "the un-ordered M3 path keeps prior target history when no ammo is available",
            );
        }
    }

    #[test]
    fn suppressed_authored_policies_advance_cooldown_without_firing() {
        let cases = [
            (
                "combat_fixture:move_never_cooldown",
                Behaviour::Move,
                TargetKind::Point,
                OrderTargetSim::Point(bevy_math::Vec2::new(20.0, 20.0)),
                Some(FirePolicy::Never),
                None,
            ),
            (
                "combat_fixture:hold_never_cooldown",
                Behaviour::Hold,
                TargetKind::None,
                OrderTargetSim::None,
                Some(FirePolicy::Never),
                None,
            ),
            (
                "combat_fixture:attack_no_engage_cooldown",
                Behaviour::Attack,
                TargetKind::Point,
                OrderTargetSim::Point(bevy_math::Vec2::new(20.0, 20.0)),
                None,
                None,
            ),
        ];
        for (id, behaviour, target_kind, target, fire, engage) in cases {
            let mut app = app_with(20, 0, 5);
            install_order(&mut app, id, behaviour, target_kind, fire, engage);
            set_order(
                &mut app,
                Order {
                    order: cid(id),
                    behaviour,
                    target,
                    group: 0,
                },
            );
            app.world_mut()
                .resource_mut::<crate::economy::combat::Weapons>()
                .0
                .get_mut(&1)
                .unwrap()
                .cooldown = 3;

            crate::economy::combat::run_combat(app.world_mut());
            crate::economy::combat::run_combat(app.world_mut());
            assert_eq!(app.world().resource::<Healths>().0[&2], 200, "{id}");
            assert_eq!(
                app.world().resource::<crate::economy::combat::Weapons>().0[&1].cooldown,
                1,
                "{id} advances the enabled weapon timer",
            );

            install_order(
                &mut app,
                "combat_fixture:hold_in_range_after_cooldown",
                Behaviour::Hold,
                TargetKind::None,
                Some(FirePolicy::InRange),
                None,
            );
            set_order(
                &mut app,
                Order {
                    order: cid("combat_fixture:hold_in_range_after_cooldown"),
                    behaviour: Behaviour::Hold,
                    target: OrderTargetSim::None,
                    group: 0,
                },
            );
            crate::economy::combat::run_combat(app.world_mut());
            assert_eq!(app.world().resource::<Healths>().0[&2], 195, "{id}");
        }
    }

    #[test]
    fn attack_move_resumes_its_slot_after_the_engaged_target_is_gone() {
        let mut app = app_with(20, 0, 250);
        install_attack_move(&mut app);
        app.update();
        app.update();
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        assert_eq!(
            actor.get::<crate::MoveTarget>().unwrap().0,
            bevy_math::Vec2::new(20.0, 20.0),
        );
    }

    #[test]
    fn attack_move_stays_paused_when_a_second_target_remains_in_range() {
        let mut attacker = weapon(0, 250);
        attacker.movement = Some(turts_mod_api::MovementDef::ground(3.0));
        let mut app = app_with_units(
            20,
            vec![attacker, unit(TARGET, Some(200)), unit(TARGET, Some(200))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
                placement(TARGET, 1, 7.0, 5.0),
            ],
            BTreeMap::new(),
        );
        install_attack_move(&mut app);

        app.update();
        assert!(!app.world().resource::<Healths>().0.contains_key(&2));
        let paused_position = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap()
            .get::<Position>()
            .unwrap()
            .0;

        app.update();
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        assert_eq!(actor.get::<Position>().unwrap().0, paused_position);
        assert!(actor.get::<crate::MoveTarget>().is_none());
        assert!(!app.world().resource::<Healths>().0.contains_key(&3));

        app.update();
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        assert!(actor.get::<crate::MoveTarget>().is_some());
    }

    fn set_ammo(app: &mut bevy_app::App, unit: u32, amount: u64, reserved: u64) {
        app.world_mut()
            .resource_mut::<EconomyLedger>()
            .inventories
            .get_mut(&unit)
            .unwrap()
            .items
            .insert(
                cid(AMMO),
                Account {
                    on_hand: amount,
                    reserved,
                },
            );
    }

    #[test]
    fn shot_debits_ammo_and_damages_in_one_operation() {
        let mut app = app_with(20, 1_000, 10);
        app.world_mut()
            .resource_mut::<crate::economy::transaction::AuditTrail>()
            .enable();
        app.update();
        assert_eq!(
            app.world().resource::<EconomyLedger>().inventories[&1].items[&cid(AMMO)].on_hand,
            9
        );
        assert_eq!(app.world().resource::<Healths>().0[&2], 190);
        let operations = &app
            .world()
            .resource::<crate::economy::transaction::AuditTrail>()
            .operations;
        // Amended for simultaneous damage: the shot (ammo, cooldown, event) is one operation and
        // the landing of the damage is a second one with no event (the target survives).
        assert_eq!(operations.len(), 2);
        assert_eq!(operations[0].events.len(), 1);
        assert!(matches!(
            operations[0].events[0].kind,
            crate::economy::events::EconomyEventKind::Fired {
                damage: 10,
                applied: 10,
                ..
            }
        ));
        assert_eq!(
            operations[0].before.raw_healths,
            operations[0].after.raw_healths
        );
        assert!(operations[1].events.is_empty());
    }

    #[test]
    fn nearest_target_ties_use_coordinates_when_spawn_ids_swap() {
        for reverse in [false, true] {
            let mut targets = vec![placement(TARGET, 1, 6., 5.), placement(TARGET, 1, 4., 5.)];
            if reverse {
                targets.reverse();
            }
            let mut placements = vec![placement(WEAPON, 0, 5., 5.)];
            placements.extend(targets);
            let mut app = app_with_units(
                20,
                vec![weapon(0, 10), unit(TARGET, Some(100))],
                placements,
                BTreeMap::new(),
            );
            app.update();
            let target = if reverse { 2 } else { 3 };
            assert_eq!(fired_events(&app)[0].1, target);
            assert_eq!(app.world().resource::<Healths>().0[&target], 90);
            assert_eq!(
                app.world()
                    .get::<Position>(entity_of(&app, target))
                    .unwrap()
                    .0,
                bevy_math::Vec2::new(4., 5.)
            );
        }
    }

    #[test]
    fn out_of_ammo_no_shot() {
        let mut app = app_with(20, 1_000, 10);
        set_ammo(&mut app, 1, 1, 1);
        app.update();
        assert!(fired_events(&app).is_empty());
        assert_eq!(
            app.world().resource::<EconomyLedger>().inventories[&1].items[&cid(AMMO)].on_hand,
            1
        );
        assert_eq!(app.world().resource::<Healths>().0[&2], 200);
        assert_eq!(
            app.world().resource::<crate::economy::combat::Weapons>().0[&1].status,
            WeaponStatus::OutOfAmmo
        );
    }

    #[test]
    fn optional_ammo_records_no_item_or_debit() {
        let mut unarmed = weapon(0, 10);
        unarmed.weapon.as_mut().unwrap().ammo = None;
        let mut app = app_with_units(
            20,
            vec![unarmed, unit(TARGET, Some(100))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::new(),
        );
        app.update();
        assert_eq!(app.world().resource::<Healths>().0[&2], 90);
        assert_eq!(fired_events(&app), vec![(1, 2, None, 0, 10, 10)]);
    }

    #[test]
    fn zero_cooldown_fires_at_most_once_per_tick() {
        let mut app = app_with(20, 0, 10);
        assert_eq!(fired_ticks(&mut app, 3), vec![1, 2, 3]);
        assert_eq!(app.world().resource::<Healths>().0[&2], 170);
        assert_eq!(
            app.world().resource::<EconomyLedger>().inventories[&1].items[&cid(AMMO)].on_hand,
            7
        );
    }

    #[test]
    fn target_out_of_range_no_shot() {
        let mut app = app_with(20, 1_000, 10);
        let entity = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 2))
            .unwrap()
            .id();
        app.world_mut()
            .entity_mut(entity)
            .get_mut::<crate::Position>()
            .unwrap()
            .0
            .x = 20.0;
        app.update();
        assert!(fired_events(&app).is_empty());
        assert_eq!(
            app.world().resource::<EconomyLedger>().inventories[&1].items[&cid(AMMO)].on_hand,
            10
        );
        assert_eq!(app.world().resource::<Healths>().0[&2], 200);
        assert_eq!(
            app.world().resource::<crate::economy::combat::Weapons>().0[&1].status,
            WeaponStatus::NoTarget
        );
    }

    #[test]
    fn hostility_other_ignores_same_owner() {
        let mut app = app_with_units(
            20,
            vec![weapon(0, 10), unit(TARGET, Some(100))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 0, 6.1, 5.0),
                placement(TARGET, 1, 7.3, 5.0),
            ],
            BTreeMap::new(),
        );
        app.update();
        assert_eq!(fired_events(&app)[0].1, 3);
        assert_eq!(app.world().resource::<Healths>().0[&2], 100);
        assert_eq!(app.world().resource::<Healths>().0[&3], 90);
    }

    #[test]
    fn overkill_applied_is_min_and_target_removed_once() {
        let mut target = unit(TARGET, Some(5));
        target.inventory = Some(ResolvedInventory {
            capacity: 10,
            accepts: vec![cid(AMMO)],
        });
        let mut app = app_with_units(
            20,
            vec![weapon(1_000, 10), target],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::new(),
        );
        set_ammo(&mut app, 2, 3, 0);
        app.world_mut()
            .resource_mut::<crate::economy::transaction::AuditTrail>()
            .enable();
        app.update();
        assert!(!app.world().resource::<Healths>().0.contains_key(&2));
        assert!(
            !app.world()
                .resource::<EconomyLedger>()
                .inventories
                .contains_key(&2)
        );
        assert_eq!(fired_events(&app), vec![(1, 2, Some(cid(AMMO)), 1, 10, 5)]);
        let destroyed = app
            .world()
            .resource::<crate::economy::events::CommittedTick>()
            .events
            .iter()
            .filter(|event| {
                matches!(
                    event.kind,
                    crate::economy::events::EconomyEventKind::Destroyed { unit: 2, .. }
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(destroyed.len(), 1);
        assert!(
            matches!(destroyed[0].kind, crate::economy::events::EconomyEventKind::Destroyed { ref items, .. }
            if items == &vec![crate::economy::events::DestroyedLine {
                location: crate::economy::events::DestroyedLocation::Inventory(2),
                item: cid(AMMO), amount: 3,
            }])
        );
        // Amended for simultaneous damage: the shot is one operation and the removal is the next.
        let operations = &app
            .world()
            .resource::<crate::economy::transaction::AuditTrail>()
            .operations;
        assert!(matches!(
            operations[0].events[0].kind,
            crate::economy::events::EconomyEventKind::Fired { .. }
        ));
        assert!(matches!(
            operations[1].events[0].kind,
            crate::economy::events::EconomyEventKind::Destroyed { .. }
        ));
    }

    #[test]
    fn retarget_after_kill() {
        let mut app = app_with_units(
            20,
            vec![weapon(1_000, 10), unit(TARGET, Some(5))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
                placement(TARGET, 1, 7.3, 5.0),
            ],
            BTreeMap::new(),
        );
        let mut shots = Vec::new();
        for _ in 0..21 {
            app.update();
            shots.extend(fired_events(&app));
        }
        assert_eq!(
            shots.iter().map(|shot| shot.1).collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert_eq!(
            shots.iter().map(|shot| shot.5).collect::<Vec<_>>(),
            vec![5, 5]
        );
        assert!(!app.world().resource::<Healths>().0.contains_key(&2));
        assert!(!app.world().resource::<Healths>().0.contains_key(&3));
    }

    /// Amended for simultaneous damage (2026-12-01): the old name was
    /// `later_weapon_retargets_after_same_tick_kill`. Both weapons choose from the health of the
    /// start of the tick, so both choose unit 3 (the nearer one for each) and both shots are
    /// spent (overkill); unit 4 is not shot. Old expectation: shots (1, 3) and (2, 4).
    #[test]
    fn later_weapon_does_not_retarget_inside_the_tick_of_a_kill() {
        let mut app = app_with_units(
            20,
            vec![weapon(0, 10), unit(TARGET, Some(5))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(WEAPON, 0, 8.0, 5.0),
                placement(TARGET, 1, 6.2, 5.0),
                placement(TARGET, 1, 8.0, 7.0),
            ],
            BTreeMap::new(),
        );
        set_ammo(&mut app, 2, 10, 0);
        app.update();
        let shots = fired_events(&app);
        assert_eq!(
            shots
                .iter()
                .map(|shot| (shot.0, shot.1))
                .collect::<Vec<_>>(),
            vec![(1, 3), (2, 3)]
        );
        assert!(!app.world().resource::<Healths>().0.contains_key(&3));
        assert!(app.world().resource::<Healths>().0.contains_key(&4));
        assert_eq!(
            app.world().resource::<EconomyLedger>().inventories[&1].items[&cid(AMMO)].on_hand,
            9
        );
        assert_eq!(
            app.world().resource::<EconomyLedger>().inventories[&2].items[&cid(AMMO)].on_hand,
            9
        );
    }

    #[test]
    fn modifier_overflow_rejects_the_whole_shot() {
        let technology = cid("combat_fixture:overflow");
        let mut app = app_with_units(
            20,
            vec![weapon(0, 1), unit(TARGET, Some(100))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::from([(
                technology.clone(),
                turts_mod_api::ResolvedTechnology {
                    id: technology.clone(),
                    name: "Overflow".into(),
                    prerequisites: vec![],
                    duration_ms: 1,
                    costs: vec![],
                    payment: turts_mod_api::PaymentPolicy::ReserveThenCharge,
                    cancel_refunds: turts_mod_api::CancelRefunds {
                        queued: turts_mod_api::RefundRatio {
                            numerator: 1,
                            denominator: 1,
                        },
                        running: turts_mod_api::RefundRatio {
                            numerator: 1,
                            denominator: 1,
                        },
                        output_blocked: turts_mod_api::RefundRatio {
                            numerator: 1,
                            denominator: 1,
                        },
                        destroyed: turts_mod_api::RefundRatio::ZERO,
                    },
                    effects: vec![turts_mod_api::ResolvedEffect::WeaponModifier {
                        unit: cid(WEAPON),
                        stat: turts_mod_api::WeaponStat::Damage,
                        add: u64::MAX,
                    }],
                },
            )]),
        );
        app.world_mut()
            .resource_mut::<crate::economy::research::ResearchState>()
            .completed
            .insert((0, technology));
        app.world_mut()
            .resource_mut::<crate::economy::transaction::AuditTrail>()
            .enable();
        app.update();
        assert_eq!(
            app.world().resource::<EconomyLedger>().inventories[&1].items[&cid(AMMO)].on_hand,
            10
        );
        assert_eq!(app.world().resource::<Healths>().0[&2], 100);
        assert_eq!(
            app.world().resource::<crate::economy::combat::Weapons>().0[&1],
            WeaponState::default()
        );
        let operation = &app
            .world()
            .resource::<crate::economy::transaction::AuditTrail>()
            .operations[0];
        assert_eq!(operation.before, operation.after);
        assert!(operation.events.is_empty());
    }

    #[test]
    fn research_bonus_applies_in_completion_tick() {
        let technology = cid("combat_fixture:reinforced");
        let mut lab = unit("combat_fixture:lab", None);
        lab.inventory = Some(ResolvedInventory {
            capacity: 5,
            accepts: vec![cid(AMMO)],
        });
        lab.research = Some(turts_mod_api::ResolvedResearchStation {
            technologies: vec![technology.clone()],
            queue_capacity: 1,
        });
        let definition = turts_mod_api::ResolvedTechnology {
            id: technology.clone(),
            name: "Reinforced".into(),
            prerequisites: vec![],
            duration_ms: 1_000,
            costs: vec![turts_mod_api::ResolvedCost {
                resource: cid(AMMO),
                amount: 1,
                source: turts_mod_api::CostSource::ProducerInventory,
            }],
            payment: turts_mod_api::PaymentPolicy::ReserveThenCharge,
            cancel_refunds: turts_mod_api::CancelRefunds {
                queued: turts_mod_api::RefundRatio {
                    numerator: 1,
                    denominator: 1,
                },
                running: turts_mod_api::RefundRatio {
                    numerator: 1,
                    denominator: 2,
                },
                output_blocked: turts_mod_api::RefundRatio {
                    numerator: 1,
                    denominator: 2,
                },
                destroyed: turts_mod_api::RefundRatio::ZERO,
            },
            effects: vec![turts_mod_api::ResolvedEffect::WeaponModifier {
                unit: cid(WEAPON),
                stat: turts_mod_api::WeaponStat::Damage,
                add: 10,
            }],
        };
        let mut app = app_with_units(
            20,
            vec![weapon(1_000, 10), lab, unit(TARGET, Some(200))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement("combat_fixture:lab", 0, 15.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::from([(technology.clone(), definition)]),
        );
        app.world_mut()
            .resource_mut::<EconomyLedger>()
            .inventories
            .get_mut(&2)
            .unwrap()
            .items
            .insert(
                cid(AMMO),
                Account {
                    on_hand: 1,
                    reserved: 0,
                },
            );
        crate::economy::production::queue_production(
            app.world_mut(),
            crate::SlotId(0),
            2,
            technology.clone(),
        )
        .unwrap();
        app.update();
        for _ in 0..19 {
            app.update();
        }
        assert!(
            !app.world()
                .resource::<crate::economy::research::ResearchState>()
                .completed
                .contains(&(0, technology.clone()))
        );
        app.update();
        assert!(
            app.world()
                .resource::<crate::economy::research::ResearchState>()
                .completed
                .contains(&(0, technology.clone()))
        );
        let events = &app
            .world()
            .resource::<crate::economy::events::CommittedTick>()
            .events;
        assert!(events.iter().any(|event| matches!(&event.kind,
            crate::economy::events::EconomyEventKind::ResearchCompleted { technology: done, .. }
                if done == &technology)));
        assert!(events.iter().any(|event| matches!(
            event.kind,
            crate::economy::events::EconomyEventKind::Fired {
                target: 3,
                damage: 20,
                applied: 20,
                ..
            }
        )));
        assert_eq!(app.world().resource::<Healths>().0[&3], 170);
    }

    #[test]
    fn removal_clears_live_and_firing_weapon_target_references() {
        let mut app = app_with_units(
            20,
            vec![weapon(1_000, 10), unit(TARGET, Some(5))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(WEAPON, 0, 8.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::new(),
        );
        set_ammo(&mut app, 2, 10, 0);
        app.world_mut()
            .resource_mut::<crate::economy::combat::Weapons>()
            .0
            .insert(
                1,
                WeaponState {
                    cooldown: 2,
                    status: WeaponStatus::Cooling,
                    last_target: Some(3),
                    ordered_target_fired: None,
                },
            );
        app.update();
        assert!(!app.world().resource::<Healths>().0.contains_key(&3));
        assert_eq!(
            app.world().resource::<crate::economy::combat::Weapons>().0[&1].last_target,
            None
        );
        assert_eq!(
            app.world().resource::<crate::economy::combat::Weapons>().0[&2].last_target,
            None
        );
    }

    /// The replicated weapon rows (live view and committed batch) of this tick, as
    /// `(weapon, last_target)`, for every row that names a unit that is not alive.
    fn weapon_rows_naming_absent_units(app: &bevy_app::App) -> Vec<(&'static str, u32, u32)> {
        let live: std::collections::BTreeSet<u32> = app
            .world()
            .iter_entities()
            .filter_map(|entity| entity.get::<UnitId>().map(|id| id.0))
            .collect();
        let view = crate::economy::views_m3::m3_world_view(app.world());
        let committed = app
            .world()
            .resource::<crate::economy::events::CommittedTick>();
        view.raw_weapons
            .iter()
            .map(|row| ("view", row))
            .chain(committed.weapons.iter().map(|row| ("delta", row)))
            .filter_map(|(source, row)| {
                row.last_target
                    .filter(|target| !live.contains(target))
                    .map(|target| (source, row.unit, target))
            })
            .collect()
    }

    #[test]
    fn ordered_attack_kill_replicates_no_reference_to_the_removed_target() {
        // Cooldown 1000 ms at 20 Hz = 20 ticks. One shot kills the target.
        let mut app = app_with(20, 1_000, 250);
        install_attack_order(&mut app);
        set_order(&mut app, attack_order(2));
        for tick in 1..=25 {
            app.update();
            assert_eq!(
                weapon_rows_naming_absent_units(&app),
                vec![],
                "tick {tick}: a replicated weapon row names a removed unit"
            );
        }
        assert!(!app.world().resource::<Healths>().0.contains_key(&2));
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        let orders = actor.get::<UnitOrders>().unwrap();
        assert!(orders.current.is_none(), "the attack order completes");
        assert!(
            orders.last_failure.is_none(),
            "a kill by the ordered attacker is a completion, not TargetGone"
        );
    }

    #[test]
    fn kill_by_another_weapon_clears_the_ordered_attacker_target_reference() {
        let mut app = app_with_units(
            20,
            vec![weapon(1_000, 5), unit(TARGET, Some(10))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(WEAPON, 0, 8.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::new(),
        );
        set_ammo(&mut app, 2, 10, 0);
        install_attack_order(&mut app);
        set_order(&mut app, attack_order(3));
        for tick in 1..=25 {
            app.update();
            assert_eq!(
                weapon_rows_naming_absent_units(&app),
                vec![],
                "tick {tick}: a replicated weapon row names a removed unit"
            );
        }
        assert!(!app.world().resource::<Healths>().0.contains_key(&3));
        let actor = app
            .world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == 1))
            .unwrap();
        let orders = actor.get::<UnitOrders>().unwrap();
        assert!(orders.current.is_none(), "the attack order completes");
        assert!(
            orders.last_failure.is_none(),
            "the ordered attacker fired at its target before the kill"
        );
    }

    #[test]
    fn killed_unit_has_final_health_zero_in_its_removal_tick() {
        let mut app = app_with(20, 0, 200);
        set_ammo(&mut app, 1, 10, 0);
        app.update();
        let committed = app
            .world()
            .resource::<crate::economy::events::CommittedTick>();
        assert_eq!(committed.removed, vec![2]);
        assert!(
            committed
                .healths
                .contains(&crate::economy::views_m3::RawHealthAudit {
                    unit: 2,
                    current: 0,
                    max: 0,
                })
        );
        assert!(!app.world().resource::<Healths>().0.contains_key(&2));
        app.update();
        assert!(
            app.world()
                .resource::<crate::economy::events::CommittedTick>()
                .healths
                .is_empty()
        );
    }

    #[test]
    fn shooter_can_kill_itself_without_resurrecting_removed_rows() {
        let mut armed = weapon(0, 200);
        armed.weapon.as_mut().unwrap().targets.slots = SlotRelation::Any;
        let mut app = app_with_units(
            20,
            vec![armed, unit(TARGET, Some(100))],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::new(),
        );
        app.update();
        assert!(!app.world().resource::<Healths>().0.contains_key(&1));
        assert!(
            !app.world()
                .resource::<crate::economy::combat::Weapons>()
                .0
                .contains_key(&1)
        );
        assert!(
            !app.world()
                .resource::<EconomyLedger>()
                .inventories
                .contains_key(&1)
        );
        let events = &app
            .world()
            .resource::<crate::economy::events::CommittedTick>()
            .events;
        assert!(matches!(
            events[0].kind,
            crate::economy::events::EconomyEventKind::Fired {
                weapon: 1,
                target: 1,
                ..
            }
        ));
        assert!(matches!(
            events[1].kind,
            crate::economy::events::EconomyEventKind::Destroyed { unit: 1, .. }
        ));
    }

    #[test]
    fn removed_gatherer_receiver_is_tolerated() {
        let mut receiver = unit(TARGET, Some(5));
        receiver.inventory = Some(ResolvedInventory {
            capacity: 10,
            accepts: vec![cid(AMMO)],
        });
        receiver.drop_off = Some(turts_mod_api::ResolvedDropOff {
            rules: vec![turts_mod_api::ResolvedDropOffRule {
                item: cid(AMMO),
                effect: turts_mod_api::ResolvedDropOffEffect::Store,
            }],
        });
        let mut gatherer = unit("combat_fixture:gatherer", None);
        gatherer.movement = Some(turts_mod_api::MovementDef::ground(1.0));
        gatherer.inventory = Some(ResolvedInventory {
            capacity: 4,
            accepts: vec![cid(AMMO)],
        });
        gatherer.gatherer = Some(turts_mod_api::ResolvedGatherer {
            items: vec![cid(AMMO)],
            gather_per_second: 1,
            gather_per_second_milli: None,
            pass_own_gatherers: false,
            unload_per_second: 1,
            interaction_range: 1.0,
        });
        let node = cid("combat_fixture:deposit");
        let mut app = app_with_units(
            20,
            vec![weapon(1_000, 10), receiver, gatherer],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.2, 5.0),
                placement("combat_fixture:gatherer", 1, 10.0, 10.0),
            ],
            BTreeMap::new(),
        );
        app.world_mut()
            .resource_mut::<InstalledCatalog>()
            .0
            .nodes
            .insert(
                node.clone(),
                turts_mod_api::ResolvedNode {
                    id: node.clone(),
                    name: "Deposit".into(),
                    item: cid(AMMO),
                    radius: 0.5,
                },
            );
        app.world_mut()
            .resource_mut::<crate::economy::SurfaceNodes>()
            .0
            .push(crate::economy::NodeRecord {
                id: crate::NodeId(1),
                content_id: node,
                position: Position(crate::Vec2::new(10.0, 12.0)),
                remaining: 100,
            });
        app.world_mut()
            .resource_mut::<EconomyLedger>()
            .inventories
            .get_mut(&2)
            .unwrap()
            .items
            .insert(
                cid(AMMO),
                Account {
                    on_hand: 2,
                    reserved: 0,
                },
            );
        app.world_mut()
            .resource_mut::<EconomyLedger>()
            .inventories
            .get_mut(&3)
            .unwrap()
            .items
            .insert(
                cid(AMMO),
                Account {
                    on_hand: 3,
                    reserved: 0,
                },
            );
        crate::economy::gather::assign_gather(
            app.world_mut(),
            crate::SlotId(1),
            3,
            crate::NodeId(1),
        )
        .unwrap();
        {
            let mut orders = app
                .world_mut()
                .resource_mut::<crate::economy::EconomyOrders>();
            let order = orders.0.get_mut(&3).unwrap();
            order.receiver = Some(2);
            order.stage = crate::economy::gather::GatherStage::MovingToReceiver;
        }
        app.update();
        assert!(
            !app.world()
                .resource::<EconomyLedger>()
                .inventories
                .contains_key(&2)
        );
        assert_eq!(
            app.world().resource::<crate::economy::EconomyOrders>().0[&3].receiver,
            None
        );
        for _ in 0..100 {
            app.update();
        }
        assert_eq!(
            app.world().resource::<EconomyLedger>().inventories[&3].items[&cid(AMMO)].on_hand,
            3
        );
        assert_eq!(
            app.world().resource::<crate::economy::EconomyOrders>().0[&3].receiver,
            None
        );
        assert!(matches!(
            app.world().resource::<crate::economy::EconomyOrders>().0[&3].stage,
            crate::economy::gather::GatherStage::Waiting {
                reason: crate::economy::gather::WaitReason::NoReceiver
            }
        ));
        assert_eq!(
            app.world().resource::<crate::economy::SurfaceNodes>().0[0].remaining,
            100
        );
        let remaining_stock = app
            .world()
            .resource::<EconomyLedger>()
            .inventories
            .values()
            .map(|inventory| {
                inventory
                    .items
                    .get(&cid(AMMO))
                    .map_or(0, |account| account.on_hand)
            })
            .sum::<u64>()
            + app.world().resource::<crate::economy::SurfaceNodes>().0[0].remaining;
        assert_eq!(
            remaining_stock, 112,
            "one fired ammo and two destroyed receiver cargo"
        );
    }

    #[test]
    fn cooldown_over_u32_tick_range_is_rejected_with_source() {
        let mut invalid_weapon = weapon(u64::MAX, 10);
        invalid_weapon.weapon.as_mut().unwrap().cooldown_ms = u64::MAX;
        let catalog = ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_movement_classes: Default::default(),
            terrain_tools: Default::default(),
            bots: Default::default(),

            combat: None,
            resources: BTreeMap::from([(
                cid(AMMO),
                ResourceDef {
                    id: "ammo".into(),
                    name: "Ammo".into(),
                    unit_name: "shot".into(),
                    kind: ResourceKind::Item,
                },
            )]),
            units: BTreeMap::from([
                (invalid_weapon.id.clone(), invalid_weapon),
                (cid(TARGET), unit(TARGET, Some(200))),
            ]),
            nodes: BTreeMap::new(),
            production: BTreeMap::new(),
            recipes: BTreeMap::new(),
            technologies: BTreeMap::new(),
            orders: BTreeMap::new(),
            order_queue_depths: std::collections::BTreeMap::new(),
            smart_orders: std::collections::BTreeMap::new(),
            source_files: BTreeMap::from([(cid(WEAPON), "units/weapon.ron".into())]),
        };
        let map = MapDef {
            terrain: None,
            visibility: None,
            environment: None,
            ground: None,
            id: "combat_fixture:map".into(),
            size: MapSize { x: 32.0, y: 32.0 },
            placements: vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            nodes: vec![],
            slot_economy: vec![],
            belts: vec![],
        };
        let app = headless_app(20);
        let result = stage_package(
            app.world(),
            catalog,
            SourceDef {
                file: "maps/combat.ron".into(),
                value: map,
            },
            20,
        );
        let error = match result {
            Ok(_) => panic!("unrepresentable cooldown was accepted"),
            Err(error) => error,
        };
        assert_eq!(error.field_path, "weapon.cooldown_ms");
        assert_eq!(error.file.as_deref(), Some("units/weapon.ron"));
        assert!(error.message.contains("u32 cooldown ticks"));
    }

    #[test]
    fn weapon_period_is_twenty_ticks() {
        for (tick_hz, through, expected) in [
            (10, 21, vec![1, 11, 21]),
            (20, 41, vec![1, 21, 41]),
            (30, 61, vec![1, 31, 61]),
        ] {
            let mut app = app_with(tick_hz, 1_000, 10);
            assert_eq!(fired_ticks(&mut app, through), expected, "{tick_hz} Hz");
            assert_eq!(
                app.world().resource::<EconomyLedger>().inventories[&1].items[&cid(AMMO)].on_hand,
                7,
            );
            assert_eq!(
                app.world().resource::<crate::economy::combat::Healths>().0[&2],
                170
            );
        }
    }

    // ---- L0-WIRE: the order change list (design 6.8, ruling R19) -------------------------------

    fn hold_order() -> Order {
        Order {
            order: cid("combat_fixture:hold"),
            behaviour: Behaviour::Hold,
            target: OrderTargetSim::None,
            group: 0,
        }
    }

    fn entity_of(app: &bevy_app::App, unit: u32) -> bevy_ecs::entity::Entity {
        app.world()
            .iter_entities()
            .find(|entity| entity.get::<UnitId>().is_some_and(|id| id.0 == unit))
            .unwrap()
            .id()
    }

    fn listed(app: &bevy_app::App) -> Vec<u32> {
        app.world()
            .resource::<crate::economy::events::CommittedTick>()
            .unit_orders
            .iter()
            .map(|record| record.unit_id)
            .collect()
    }

    fn cleared(app: &bevy_app::App) -> Vec<(u32, u8)> {
        app.world()
            .resource::<crate::economy::events::CommittedTick>()
            .orders_cleared
            .clone()
    }

    /// A record is listed once, in the tick in which it changes, and not again while it is the
    /// same. Plant: the writer notes nothing (the record is never listed).
    #[test]
    fn a_changed_order_record_is_listed_once() {
        let mut app = app_with(20, 1000, 5);
        app.update();
        let first = entity_of(&app, 1);
        crate::orders::writer::set_unit_orders(
            app.world_mut(),
            first,
            UnitOrders {
                current: Some(hold_order()),
                ..Default::default()
            },
        );
        app.update();
        assert_eq!(
            listed(&app),
            vec![1],
            "the tick of the write lists the record"
        );
        app.update();
        assert!(
            listed(&app).is_empty(),
            "an unchanged record is not listed again"
        );
        // A write that changes nothing is not listed either (the publish step compares).
        crate::orders::writer::edit_unit_orders(app.world_mut(), first, |_| ());
        app.update();
        assert!(listed(&app).is_empty());
    }

    /// A record that leaves the view is in `orders_cleared` with its owner, once. Plant:
    /// `orders_cleared` not written (case A of ORDW1).
    #[test]
    fn a_record_that_leaves_the_view_is_cleared_once() {
        let mut app = app_with(20, 1000, 5);
        let first = entity_of(&app, 1);
        crate::orders::writer::set_unit_orders(app.world_mut(), first, UnitOrders::default());
        app.update();
        app.update();
        assert!(listed(&app).is_empty());
        crate::orders::writer::clear_unit_orders(app.world_mut(), first);
        app.update();
        assert_eq!(cleared(&app), vec![(1, 0)]);
        assert!(listed(&app).is_empty());
        app.update();
        assert!(cleared(&app).is_empty());
    }

    /// The removal rule of the order records: a unit that the tick removes has no record in
    /// `unit_orders` and no entry in `orders_cleared`; `removed` is its only mention. Plant: the
    /// removed unit is not skipped.
    #[test]
    fn a_removed_unit_has_no_order_record_and_is_not_cleared() {
        let mut app = app_with(20, 0, 200);
        set_ammo(&mut app, 1, 0, 0);
        let target = entity_of(&app, 2);
        crate::orders::writer::set_unit_orders(
            app.world_mut(),
            target,
            UnitOrders {
                current: Some(hold_order()),
                ..Default::default()
            },
        );
        // Tick 1: no ammo, so no shot; the record of unit 2 is published.
        app.update();
        assert!(listed(&app).contains(&2));
        // Tick 2: the shot kills unit 2. Its record left the view, and it is not cleared, also
        // when something noted the unit in the same tick (a moving unit that dies loses its
        // movement components, which notes it).
        set_ammo(&mut app, 1, 10, 0);
        crate::orders::writer::edit_unit_orders(app.world_mut(), target, |_| ());
        app.update();
        let committed = app
            .world()
            .resource::<crate::economy::events::CommittedTick>();
        assert_eq!(committed.removed, vec![2]);
        assert!(!listed(&app).contains(&2), "no record of the removed unit");
        assert!(!cleared(&app).iter().any(|(unit, _)| *unit == 2));
        app.update();
        assert!(!cleared(&app).iter().any(|(unit, _)| *unit == 2));
    }

    /// A `Stop` that comes through the command queue clears the current order and lists the
    /// record in the tick of the command. The probe `check_order_changes` (feature
    /// `test-probes`) also panics when a writer that the scan cannot see (an alias of the type)
    /// leaves the record out of the list.
    #[test]
    fn a_stop_order_lists_the_cleared_record() {
        let mut app = app_with(20, 1000, 5);
        install_order(
            &mut app,
            "combat_fixture:stop",
            Behaviour::Stop,
            TargetKind::None,
            None,
            None,
        );
        set_order(&mut app, hold_order());
        app.update();
        assert!(listed(&app).contains(&1));
        app.world_mut()
            .resource_mut::<crate::command::CommandQueue>()
            .0
            .push_back(crate::command::Command {
                slot: SlotId(0),
                seq: 1,
                kind: crate::command::CommandKind::Order(Box::new(crate::orders::OrderCommand {
                    order: cid("combat_fixture:stop"),
                    behaviour: Behaviour::Stop,
                    target_kind: TargetKind::None,
                    policy: None,
                    units: vec![1],
                    target: OrderTargetSim::None,
                    queue: crate::orders::QueueMode::Replace,
                    group: 0,
                    allowed_units: Vec::new(),
                    queue_depth: 16,
                })),
            });
        app.update();
        let entity = entity_of(&app, 1);
        assert!(
            app.world()
                .entity(entity)
                .get::<UnitOrders>()
                .unwrap()
                .current
                .is_none(),
            "the stop cleared the current order"
        );
        assert_eq!(
            listed(&app),
            vec![1],
            "the record changed in the tick of the stop"
        );
    }

    /// A unit that a tick spawns has its record in the delta of that tick.
    #[test]
    fn the_first_tick_lists_every_record_when_nothing_was_published_before() {
        let before: Vec<crate::economy::views::UnitOrderView> = vec![];
        let record = |unit_id: u32| crate::economy::views::UnitOrderView {
            rally: None,
            unit_id,
            owner_slot: 0,
            activity: crate::economy::views::UnitOrderActivityView::Idle,
            current: None,
            queued: vec![],
            last_failure: None,
        };
        let after = vec![record(1), record(2), record(3)];
        let list = crate::orders::writer::order_change_list(
            &std::collections::BTreeSet::new(),
            &before,
            &after,
            &[3],
        );
        assert_eq!(
            list.records.iter().map(|r| r.unit_id).collect::<Vec<_>>(),
            vec![1, 2],
            "every record but the removed unit's"
        );
    }

    // ---- L0-WIRE repair: one red test for each input of the change list ----------------------
    //
    // The record of a unit reads more than `UnitOrders`: `MoveTarget`, `MoveProgress`,
    // `PlainMoveProgress`, the pending move table and the gather order. Each
    // test changes ONE of these directly (no writer of `UnitOrders` is called), and the record
    // changes by that input only. A plant that drops the input from `orders::writer` turns the
    // test red (plants (13) to (24) of `l0-wire.json`).

    /// An app whose unit 1 has a published, empty order record and no pending change.
    fn quiet_orders_app() -> bevy_app::App {
        let mut app = app_with(20, 1000, 5);
        let first = entity_of(&app, 1);
        crate::orders::writer::set_unit_orders(app.world_mut(), first, UnitOrders::default());
        app.update();
        app.update();
        assert!(listed(&app).is_empty(), "the app is quiet");
        app
    }

    fn move_progress(activity: crate::movement::MovementActivity) -> crate::movement::MoveProgress {
        crate::movement::MoveProgress {
            pool_id: 0,
            slot: bevy_math::Vec2::new(30.0, 30.0),
            activity,
            pass_mode: false,
            stalling_on_group: false,
            stalled_ticks: 0,
            best_distance: 0.0,
            claim_count: 0,
            follow_origin: None,
        }
    }

    fn plain_progress(
        activity: crate::movement::MovementActivity,
    ) -> crate::movement::PlainMoveProgress {
        crate::movement::PlainMoveProgress {
            arrival_yield: false,
            original_point: bevy_math::Vec2::new(30.0, 30.0),
            slot: bevy_math::Vec2::new(30.0, 30.0),
            pool_slots: Vec::new(),
            gather_goal: None,
            activity,
            stalled_ticks: 0,
            best_distance: 0.0,
            claim_count: 0,
            failure_recorded: false,
        }
    }

    fn activity_of(app: &bevy_app::App, unit: u32) -> crate::economy::views::UnitOrderActivityView {
        app.world()
            .resource::<crate::economy::events::CommittedTick>()
            .unit_orders
            .iter()
            .find(|record| record.unit_id == unit)
            .expect("the record is listed")
            .activity
    }

    #[test]
    fn input_move_target_added_is_listed() {
        let mut app = quiet_orders_app();
        let entity = entity_of(&app, 1);
        app.world_mut()
            .entity_mut(entity)
            .insert(crate::world::MoveTarget(bevy_math::Vec2::new(30.0, 30.0)));
        app.update();
        assert_eq!(listed(&app), vec![1]);
        assert_eq!(
            activity_of(&app, 1),
            crate::economy::views::UnitOrderActivityView::Moving
        );
    }

    #[test]
    fn input_move_target_removed_is_listed() {
        let mut app = quiet_orders_app();
        let entity = entity_of(&app, 1);
        app.world_mut()
            .entity_mut(entity)
            .insert(crate::world::MoveTarget(bevy_math::Vec2::new(30.0, 30.0)));
        app.update();
        app.update();
        assert!(listed(&app).is_empty(), "the move is steady");
        app.world_mut()
            .entity_mut(entity)
            .remove::<crate::world::MoveTarget>();
        app.update();
        assert_eq!(listed(&app), vec![1]);
        assert_eq!(
            activity_of(&app, 1),
            crate::economy::views::UnitOrderActivityView::Idle
        );
    }

    #[test]
    fn input_move_progress_added_is_listed() {
        let mut app = quiet_orders_app();
        let entity = entity_of(&app, 1);
        app.world_mut()
            .entity_mut(entity)
            .insert(move_progress(crate::movement::MovementActivity::Blocked));
        app.update();
        assert_eq!(listed(&app), vec![1]);
        assert_eq!(
            activity_of(&app, 1),
            crate::economy::views::UnitOrderActivityView::Blocked
        );
    }

    #[test]
    fn input_move_progress_removed_is_listed() {
        let mut app = quiet_orders_app();
        let entity = entity_of(&app, 1);
        app.world_mut()
            .entity_mut(entity)
            .insert(move_progress(crate::movement::MovementActivity::Blocked));
        app.update();
        app.update();
        app.world_mut()
            .entity_mut(entity)
            .remove::<crate::movement::MoveProgress>();
        app.update();
        assert_eq!(listed(&app), vec![1]);
    }

    #[test]
    fn input_plain_move_progress_added_is_listed() {
        let mut app = quiet_orders_app();
        let entity = entity_of(&app, 1);
        app.world_mut()
            .entity_mut(entity)
            .insert(plain_progress(crate::movement::MovementActivity::Blocked));
        app.update();
        assert_eq!(listed(&app), vec![1]);
    }

    #[test]
    fn input_plain_move_progress_removed_is_listed() {
        let mut app = quiet_orders_app();
        let entity = entity_of(&app, 1);
        app.world_mut()
            .entity_mut(entity)
            .insert(plain_progress(crate::movement::MovementActivity::Blocked));
        app.update();
        app.update();
        app.world_mut()
            .entity_mut(entity)
            .remove::<crate::movement::PlainMoveProgress>();
        app.update();
        assert_eq!(listed(&app), vec![1]);
    }

    #[test]
    fn input_pending_table_entry_is_listed_in_both_directions() {
        let mut app = quiet_orders_app();
        app.world_mut()
            .resource_mut::<crate::orders::PendingMovementOrders>()
            .pending_member_counts
            .insert(1, 1);
        app.update();
        assert_eq!(listed(&app), vec![1]);
        assert_eq!(
            activity_of(&app, 1),
            crate::economy::views::UnitOrderActivityView::Pending
        );
        app.world_mut()
            .resource_mut::<crate::orders::PendingMovementOrders>()
            .pending_member_counts
            .remove(&1);
        app.update();
        assert_eq!(
            listed(&app),
            vec![1],
            "the end of the pending state is listed too"
        );
    }

    /// A unit with no `UnitOrders` has a record from its gather order only: the record changes by
    /// the gather stage and by nothing else (this is the `gather_changed` input).
    #[test]
    fn input_gather_stage_is_listed() {
        let mut app = quiet_orders_app();
        let unit = entity_of(&app, 2);
        assert!(app.world().entity(unit).get::<UnitOrders>().is_none());
        let gather = |stage| crate::economy::GatherOrder {
            node: Some(crate::ids::NodeId(7)),
            deposit: None,
            receiver: None,
            stage,
            carry: crate::economy::gather::RateCarry::default(),
        };
        app.world_mut()
            .resource_mut::<crate::economy::EconomyOrders>()
            .0
            .insert(2, gather(crate::economy::gather::GatherStage::Gathering));
        app.update();
        assert_eq!(listed(&app), vec![2]);
        assert_eq!(
            activity_of(&app, 2),
            crate::economy::views::UnitOrderActivityView::Gathering
        );
        app.update();
        app.world_mut()
            .resource_mut::<crate::economy::EconomyOrders>()
            .0
            .insert(2, gather(crate::economy::gather::GatherStage::Idle));
        app.update();
        assert!(
            cleared(&app).contains(&(2, 1)),
            "the record leaves the view when the stage goes to Idle: {:?}",
            cleared(&app)
        );
    }

    /// A unit that a transaction spawns in a tick has its record in that tick, also when no writer
    /// noted it (this is the `SpawnedThisTick` input).
    #[test]
    fn input_a_spawned_unit_is_listed() {
        let mut app = quiet_orders_app();
        let state = crate::world::UnitState {
            unit_id: 9,
            content_id: WEAPON.into(),
            owner_slot: 0,
            facing: None,
            pos: bevy_math::Vec2::new(9.0, 9.0),
        };
        let kind = app
            .world()
            .entity(entity_of(&app, 1))
            .get::<crate::world::UnitType>()
            .unwrap()
            .0;
        let mut spawn = app.world_mut().spawn((
            UnitId(9),
            crate::world::UnitType(kind),
            crate::world::Owner(SlotId(0)),
            crate::world::Position(bevy_math::Vec2::new(9.0, 9.0)),
        ));
        spawn.insert(UnitOrders::default());
        app.world_mut()
            .resource_mut::<crate::economy::events::SpawnedThisTick>()
            .0
            .push(state);
        app.update();
        assert!(listed(&app).contains(&9));
    }
    // ---- API 0.2.26 (flight): the layers that a weapon can hit ----------------------------

    /// The health of a target after a few ticks, when a weapon with `layers` stands next to a
    /// target that is in the Air layer (`target_air`) or on the ground.
    fn health_after_shots(layers: turts_mod_api::TargetLayers, target_air: bool) -> u64 {
        let mut shooter = weapon(100, 10);
        shooter.weapon.as_mut().unwrap().targets = TargetFilter {
            slots: SlotRelation::Other,
            layers,
        };
        let mut target = unit(TARGET, Some(200));
        if target_air {
            target.movement = Some(turts_mod_api::MovementDef {
                speed: 3.0,
                layer: turts_mod_api::MovementLayer::Air { height: 4.0 },
            });
        }
        let mut app = app_with_units(
            20,
            vec![shooter, target],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 6.0, 5.0),
            ],
            BTreeMap::new(),
        );
        for _ in 0..10 {
            app.world_mut().run_schedule(bevy_app::FixedUpdate);
        }
        app.world().resource::<Healths>().0[&2]
    }

    /// Red when the weapon ignores `layers` (every row below the first two would then hit).
    #[test]
    fn a_weapon_hits_only_the_layers_that_it_declares() {
        use turts_mod_api::TargetLayers::{Air, Both, Ground};
        assert!(
            health_after_shots(Ground, false) < 200,
            "Ground hits ground"
        );
        assert_eq!(
            health_after_shots(Ground, true),
            200,
            "Ground does not hit air"
        );
        assert_eq!(
            health_after_shots(Air, false),
            200,
            "Air does not hit ground"
        );
        assert!(health_after_shots(Air, true) < 200, "Air hits air");
        assert!(health_after_shots(Both, false) < 200, "Both hits ground");
        assert!(health_after_shots(Both, true) < 200, "Both hits air");
    }

    // ---- API 0.2.26: status effects, take control and fields ------------------------------

    const MACHINE: &str = "combat_fixture:machine";
    const BODY: &str = "combat_fixture:body";

    fn armour_of(class: &str) -> turts_mod_api::ArmourDef {
        turts_mod_api::ArmourDef {
            class: class.into(),
            flat: 0,
            points: 0,
            tags: vec![],
            flat_by_type: vec![],
        }
    }

    /// A shooter (unit 1, slot 0) with the given `on_hit` rows that hits a victim (unit 2, slot 1,
    /// a mobile unit that fires back with a weak weapon) once. The victim has the armour class
    /// `class`.
    fn status_app(
        on_hit: Vec<turts_mod_api::OnHitDef>,
        class: &str,
        victim_health: u64,
    ) -> bevy_app::App {
        let mut shooter = weapon(100_000, 1);
        let weapon_def = shooter.weapon.as_mut().unwrap();
        weapon_def.on_hit = on_hit;
        weapon_def.ammo = None;
        let mut victim = weapon(100, 1);
        victim.id = cid(TARGET);
        victim.health = Some(turts_mod_api::HealthDef { max: victim_health });
        victim.armour = Some(armour_of(class));
        victim.movement = Some(turts_mod_api::MovementDef::ground(3.0));
        victim.weapon.as_mut().unwrap().ammo = None;
        victim.inventory = None;
        let mut app = app_with_units(
            20,
            vec![shooter, victim],
            vec![
                placement(WEAPON, 0, 5.0, 5.0),
                placement(TARGET, 1, 8.0, 5.0),
            ],
            BTreeMap::new(),
        );
        // The shooter is unit 1 with 100 health, so a weak victim shot never kills it.
        app.world_mut().resource_mut::<Healths>().0.insert(1, 100);
        app
    }

    fn row(
        effect: turts_mod_api::StatusEffect,
        duration_ms: u64,
        against: &[&str],
    ) -> turts_mod_api::OnHitDef {
        turts_mod_api::OnHitDef {
            effect,
            duration_ms,
            against: against.iter().map(|name| (*name).into()).collect(),
        }
    }

    /// One whole simulation tick (the harness runs one fixed tick for each `update`).
    fn tick(app: &mut bevy_app::App) {
        app.update();
    }

    fn status_of(app: &bevy_app::App, unit: u32) -> crate::economy::status::StatusSet {
        app.world()
            .resource::<crate::economy::status::StatusEffects>()
            .units
            .get(&unit)
            .copied()
            .unwrap_or_default()
    }

    /// Red when the `against` filter is ignored (the body would be stunned too) or when a hit
    /// never applies its effect (the machine would not be).
    #[test]
    fn an_on_hit_effect_applies_only_to_a_target_that_matches_against() {
        for (class, stunned) in [(MACHINE, true), (BODY, false)] {
            let mut app = status_app(
                vec![row(turts_mod_api::StatusEffect::Stun, 1000, &[MACHINE])],
                class,
                1000,
            );
            tick(&mut app);
            assert_eq!(
                status_of(&app, 2).stunned(2),
                stunned,
                "a victim of class {class}"
            );
        }
    }

    /// Red when a stun does not stop the weapon: the shooter would lose health in the stun.
    /// Red when a stun does not end: the shooter would not lose health after it.
    #[test]
    fn a_stun_stops_the_weapon_and_the_movement_and_then_ends() {
        let mut app = status_app(
            vec![row(turts_mod_api::StatusEffect::Stun, 1000, &[])],
            MACHINE,
            1000,
        );
        tick(&mut app); // tick 1: both fire; the hit stuns the victim until tick 21.
        let after_first = app.world().resource::<Healths>().0[&1];
        assert_eq!(after_first, 99, "the victim fired once in tick 1");
        app.world_mut()
            .resource_mut::<crate::CommandQueue>()
            .0
            .push_back(crate::Command {
                slot: crate::SlotId(1),
                seq: 1,
                kind: crate::CommandKind::MoveTo {
                    unit_ids: vec![2],
                    target: bevy_math::Vec2::new(30.0, 5.0),
                },
            });
        let start_x = app
            .world()
            .entity(entity_of(&app, 2))
            .get::<Position>()
            .unwrap()
            .0
            .x;
        for _ in 2..=21 {
            tick(&mut app);
            assert_eq!(
                app.world().resource::<Healths>().0[&1],
                after_first,
                "a stunned victim must not fire (tick {})",
                app.world().resource::<crate::Tick>().0
            );
        }
        let held_x = app
            .world()
            .entity(entity_of(&app, 2))
            .get::<Position>()
            .unwrap()
            .0
            .x;
        assert_eq!(held_x, start_x, "a stunned unit must not move");
        for _ in 22..=40 {
            tick(&mut app);
        }
        let later_x = app
            .world()
            .entity(entity_of(&app, 2))
            .get::<Position>()
            .unwrap()
            .0
            .x;
        assert!(
            later_x > start_x + 1.0,
            "the unit moves after the stun: {later_x}"
        );
        assert!(
            app.world().resource::<Healths>().0[&1] < after_first,
            "the victim fires again after the stun"
        );
    }

    /// Red when a slow does not scale the speed.
    #[test]
    fn a_slow_scales_the_speed() {
        let mut slowed = status_app(
            vec![row(
                turts_mod_api::StatusEffect::Slow { percent: 50 },
                60_000,
                &[],
            )],
            MACHINE,
            1000,
        );
        let mut free = status_app(vec![], MACHINE, 1000);
        for app in [&mut slowed, &mut free] {
            tick(app);
            app.world_mut()
                .resource_mut::<crate::CommandQueue>()
                .0
                .push_back(crate::Command {
                    slot: crate::SlotId(1),
                    seq: 1,
                    kind: crate::CommandKind::MoveTo {
                        unit_ids: vec![2],
                        target: bevy_math::Vec2::new(30.0, 5.0),
                    },
                });
            for _ in 0..40 {
                tick(app);
            }
        }
        let travelled = |app: &bevy_app::App| {
            app.world()
                .entity(entity_of(app, 2))
                .get::<Position>()
                .unwrap()
                .0
                .x
                - 8.0
        };
        let (slow, fast) = (travelled(&slowed), travelled(&free));
        assert!(fast > 3.0, "the free unit moves: {fast}");
        assert!(
            (slow / fast - 0.5).abs() < 0.06,
            "half speed: slowed {slow}, free {fast}"
        );
    }

    /// Red when a hit that kills still leaves an effect on the dead unit.
    #[test]
    fn a_hit_that_kills_applies_no_effect() {
        let mut app = status_app(
            vec![row(turts_mod_api::StatusEffect::Stun, 1000, &[])],
            MACHINE,
            1,
        );
        tick(&mut app);
        assert!(
            app.world()
                .resource::<Healths>()
                .0
                .get(&2)
                .is_none_or(|health| *health == 0)
        );
        assert!(
            app.world()
                .resource::<crate::economy::status::StatusEffects>()
                .units
                .is_empty()
        );
    }

    fn convert_app(break_on_damage: bool, victim_damage: u64) -> bevy_app::App {
        convert_app_with(break_on_damage, victim_damage, false)
    }

    /// The conversion fixture. With `killer`, a strong unit of slot 1 (unit 4) stands next to the
    /// victim: it only has the converter as a target until the victim changes sides.
    fn convert_app_with(break_on_damage: bool, victim_damage: u64, killer: bool) -> bevy_app::App {
        let mut converter = weapon(100, 1);
        converter.id = cid(WEAPON);
        let weapon_def = converter.weapon.as_mut().unwrap();
        weapon_def.ammo = None;
        weapon_def.damage = 0;
        weapon_def.convert = Some(turts_mod_api::ConvertDef {
            channel_ms: 1000,
            break_on_damage,
            against: vec![MACHINE.into()],
        });
        let mut victim = weapon(100, victim_damage);
        victim.id = cid(TARGET);
        victim.armour = Some(armour_of(MACHINE));
        victim.weapon.as_mut().unwrap().ammo = None;
        victim.inventory = None;
        victim.movement = Some(turts_mod_api::MovementDef::ground(3.0));
        let mut ally = weapon(100, 1);
        ally.id = cid("combat_fixture:ally");
        ally.weapon.as_mut().unwrap().ammo = None;
        ally.inventory = None;
        ally.movement = Some(turts_mod_api::MovementDef::ground(3.0));
        let mut units = vec![converter, victim, ally];
        let mut placements = vec![
            placement(WEAPON, 0, 5.0, 5.0),
            placement(TARGET, 1, 8.0, 5.0),
            placement("combat_fixture:ally", 0, 5.0, 9.0),
        ];
        if killer {
            let mut strong = weapon(100, 30);
            strong.id = cid("combat_fixture:killer");
            strong.weapon.as_mut().unwrap().ammo = None;
            strong.inventory = None;
            units.push(strong);
            placements.push(placement("combat_fixture:killer", 1, 11.0, 5.0));
        }
        let mut app = app_with_units(20, units, placements, BTreeMap::new());
        app.world_mut().resource_mut::<Healths>().0.insert(1, 1000);
        app.world_mut().resource_mut::<Healths>().0.insert(2, 1000);
        app
    }

    fn owner_of(app: &bevy_app::App, unit: u32) -> u8 {
        app.world()
            .entity(entity_of(app, unit))
            .get::<crate::Owner>()
            .unwrap()
            .0
            .0
    }

    /// Red when the channel is too short or too long (the owner flips at the wrong tick), when it
    /// never completes, or when the old orders of the unit survive.
    #[test]
    fn a_channel_of_one_second_converts_the_target_at_tick_20() {
        let mut app = convert_app(false, 1);
        for _ in 0..19 {
            tick(&mut app);
        }
        assert_eq!(owner_of(&app, 2), 1, "still the old owner after 19 ticks");
        tick(&mut app);
        assert_eq!(owner_of(&app, 2), 0, "the new owner after 20 ticks");
        let batch = crate::economy::events::committed_tick(app.world());
        assert_eq!(
            batch.owner_changes,
            vec![(2, 0)],
            "the change goes to the wire"
        );
        assert!(
            batch.events.iter().any(|event| matches!(
                event.kind,
                crate::economy::events::EconomyEventKind::UnitConverted {
                    unit: 2,
                    from: 1,
                    to: 0,
                    by: 1
                }
            )),
            "the audit sees one UnitConverted event"
        );
    }

    /// Red when `break_on_damage` is ignored: the channel would complete although the victim
    /// shoots the converter each tick.
    #[test]
    fn break_on_damage_keeps_a_shot_converter_from_finishing() {
        let mut shot = convert_app(true, 1);
        let mut free = convert_app(false, 1);
        for _ in 0..40 {
            tick(&mut shot);
            tick(&mut free);
        }
        assert_eq!(
            owner_of(&shot, 2),
            1,
            "a converter under fire never finishes"
        );
        assert_eq!(
            owner_of(&free, 2),
            0,
            "the control without the rule converts"
        );
    }

    /// Red when an ally's Attack order on the converted unit survives the change.
    #[test]
    fn orders_against_a_converted_unit_end_with_target_invalid() {
        let mut app = convert_app(false, 1);
        install_attack_order(&mut app);
        let accepted = apply_command(
            app.world_mut(),
            &crate::Command {
                slot: SlotId(0),
                seq: 1,
                kind: crate::CommandKind::Order(Box::new(attack_command(vec![3], 2))),
            },
        );
        assert_eq!(accepted.units.accepted, vec![3]);
        for _ in 0..25 {
            tick(&mut app);
        }
        assert_eq!(owner_of(&app, 2), 0);
        let orders = app
            .world()
            .entity(entity_of(&app, 3))
            .get::<UnitOrders>()
            .unwrap();
        assert!(
            orders.current.is_none(),
            "the order on a now-friendly unit ended"
        );
        assert_eq!(
            orders.last_failure.as_ref().map(|failure| failure.reason),
            Some(RejectReason::TargetInvalid)
        );
    }

    fn attack_command(units: Vec<u32>, target: u32) -> crate::OrderCommand {
        crate::OrderCommand {
            order: cid("combat_fixture:attack"),
            behaviour: Behaviour::Attack,
            target_kind: turts_mod_api::TargetKind::Unit,
            policy: None,
            units,
            target: OrderTargetSim::Unit(target),
            queue: crate::QueueMode::Replace,
            group: 1,
            allowed_units: Vec::new(),
            queue_depth: 16,
        }
    }

    fn pylon(id: &str, field: turts_mod_api::FieldDef) -> ResolvedUnit {
        let mut pylon = unit(id, Some(500));
        pylon.field = Some(field);
        // The fixture gives the ammunition to unit 1, so it needs an inventory.
        pylon.inventory = Some(ResolvedInventory {
            capacity: 10,
            accepts: vec![cid(AMMO)],
        });
        pylon
    }

    fn field_def(radius: f32) -> turts_mod_api::FieldDef {
        turts_mod_api::FieldDef {
            radius,
            slots: SlotRelation::Same,
            affects: vec![],
            weapon_damage: 0,
            armour: vec![],
            repair: None,
        }
    }

    /// Red when a field reaches units outside its radius, units of the wrong side, or units that
    /// the `affects` list does not name; or when two sources of one type add up.
    #[test]
    fn a_field_reaches_the_right_units_once_for_each_source_type() {
        let mut near = unit("combat_fixture:near", Some(100));
        near.armour = Some(armour_of(MACHINE));
        let mut far = unit("combat_fixture:far", Some(100));
        far.armour = Some(armour_of(MACHINE));
        let mut person = unit("combat_fixture:person", Some(100));
        person.armour = Some(armour_of(BODY));
        let mut grid = field_def(6.0);
        grid.weapon_damage = 5;
        grid.affects = vec![MACHINE.into()];
        let mut beacon = field_def(6.0);
        beacon.weapon_damage = 2;
        let mut app = app_with_units(
            20,
            vec![
                pylon("combat_fixture:grid", grid),
                pylon("combat_fixture:beacon", beacon),
                near,
                far,
                person,
            ],
            vec![
                placement("combat_fixture:grid", 0, 10.0, 10.0),
                placement("combat_fixture:grid", 0, 10.0, 12.0),
                placement("combat_fixture:beacon", 0, 12.0, 10.0),
                placement("combat_fixture:near", 0, 8.0, 10.0),
                placement("combat_fixture:far", 0, 25.0, 10.0),
                placement("combat_fixture:person", 0, 9.0, 11.0),
                placement("combat_fixture:near", 1, 11.0, 10.0),
            ],
            BTreeMap::new(),
        );
        tick(&mut app);
        let world = app.world();
        // ids: 1,2 grid; 3 beacon; 4 near; 5 far; 6 person; 7 enemy near.
        let damage = |unit| crate::economy::field::weapon_damage(world, unit).unwrap();
        assert_eq!(
            damage(4),
            5 + 2,
            "two grid pylons count once, the beacon adds"
        );
        assert_eq!(damage(5), 0, "outside the radius");
        assert_eq!(damage(6), 2, "a person is not a machine: only the beacon");
        assert_eq!(
            damage(7),
            0,
            "an enemy unit gets nothing from the field of the other side"
        );
    }

    /// Red when the armour rows of a field do not change the hit, or when they reach a target
    /// outside the field.
    #[test]
    fn a_field_changes_the_armour_of_a_hit() {
        for (inside, expected) in [(true, 1000 - 11), (false, 1000 - 15)] {
            let mut shooter = weapon(0, 15);
            shooter.weapon.as_mut().unwrap().damage_type = Some("combat_fixture:pierce".into());
            let mut target = unit(TARGET, Some(1000));
            target.armour = Some(turts_mod_api::ArmourDef {
                class: "combat_fixture:light".into(),
                flat: 0,
                points: 0,
                tags: vec![],
                flat_by_type: vec![],
            });
            let mut shield = field_def(6.0);
            shield.armour = vec![turts_mod_api::FieldArmour {
                stat: turts_mod_api::ArmourStat::Flat,
                add: 4,
            }];
            let mut app = app_with_units(
                20,
                vec![shooter, target, pylon("combat_fixture:shield", shield)],
                vec![
                    placement(WEAPON, 0, 5.0, 5.0),
                    placement(TARGET, 1, 8.0, 5.0),
                    placement(
                        "combat_fixture:shield",
                        1,
                        if inside { 10.0 } else { 28.0 },
                        5.0,
                    ),
                ],
                BTreeMap::new(),
            );
            app.world_mut().resource_mut::<InstalledCatalog>().0.combat =
                Some(turts_mod_api::CombatDef {
                    damage_types: vec!["pierce".into()],
                    armour_classes: vec!["light".into()],
                    tags: vec![],
                    curve: turts_mod_api::ArmourCurve::None,
                    cells: vec![],
                    minimum: 1,
                });
            tick(&mut app);
            assert_eq!(
                app.world().resource::<Healths>().0[&2],
                expected,
                "target inside the field: {inside}"
            );
        }
    }

    /// Red when the repair of a field never runs, runs in every tick, or goes over the largest
    /// health.
    #[test]
    fn a_field_repairs_at_its_period_and_never_over_the_maximum() {
        let mut medic = field_def(6.0);
        medic.repair = Some(turts_mod_api::FieldRepair {
            amount: 10,
            period_ms: 1000,
        });
        let wounded = unit("combat_fixture:wounded", Some(100));
        let mut app = app_with_units(
            20,
            vec![pylon("combat_fixture:medic", medic), wounded],
            vec![
                placement("combat_fixture:medic", 0, 10.0, 10.0),
                placement("combat_fixture:wounded", 0, 12.0, 10.0),
                placement("combat_fixture:wounded", 0, 30.0, 10.0),
            ],
            BTreeMap::new(),
        );
        app.world_mut().resource_mut::<Healths>().0.insert(2, 50);
        app.world_mut().resource_mut::<Healths>().0.insert(3, 50);
        for _ in 0..19 {
            tick(&mut app);
        }
        assert_eq!(
            app.world().resource::<Healths>().0[&2],
            50,
            "no repair before tick 20"
        );
        tick(&mut app);
        assert_eq!(
            app.world().resource::<Healths>().0[&2],
            60,
            "one repair at tick 20"
        );
        assert_eq!(
            app.world().resource::<Healths>().0[&3],
            50,
            "a unit outside gets none"
        );
        for _ in 0..20 * 6 {
            tick(&mut app);
        }
        assert_eq!(
            app.world().resource::<Healths>().0[&2],
            100,
            "never over the maximum"
        );
    }
    /// Red when a unit with `acquire` chases a target in a layer that its weapon cannot hit.
    #[test]
    fn acquisition_ignores_a_target_in_a_layer_that_the_weapon_cannot_hit() {
        use turts_mod_api::TargetLayers::{Air, Ground};
        for (layers, chases) in [(Ground, false), (Air, true)] {
            let mut shooter = weapon(100, 10);
            let weapon_def = shooter.weapon.as_mut().unwrap();
            weapon_def.targets = TargetFilter {
                slots: SlotRelation::Other,
                layers,
            };
            weapon_def.ammo = None;
            shooter.movement = Some(turts_mod_api::MovementDef::ground(3.0));
            shooter.acquire = Some(turts_mod_api::AcquireDef {
                range: 14.0,
                leash: 18.0,
            });
            let mut target = unit(TARGET, Some(200));
            target.movement = Some(turts_mod_api::MovementDef {
                speed: 3.0,
                layer: turts_mod_api::MovementLayer::Air { height: 4.0 },
            });
            let mut app = app_with_units(
                20,
                vec![shooter, target],
                vec![
                    placement(WEAPON, 0, 5.0, 5.0),
                    placement(TARGET, 1, 17.0, 5.0),
                ],
                BTreeMap::new(),
            );
            tick(&mut app);
            let chasing = app
                .world()
                .entity(entity_of(&app, 1))
                .get::<crate::world::MoveTarget>()
                .is_some();
            assert_eq!(chasing, chases, "weapon layers {layers:?}");
        }
    }
    /// Red when the statistics keep the old owner of a converted unit: the loss would count for
    /// slot 1 and the kill for no one.
    #[test]
    fn a_converted_unit_that_dies_counts_for_its_new_owner() {
        let mut app = convert_app_with(false, 1, true);
        for _ in 0..21 {
            tick(&mut app);
        }
        assert_eq!(owner_of(&app, 2), 0, "converted");
        let stats = |app: &bevy_app::App| {
            let stats = app
                .world()
                .resource::<crate::match_stats::MatchStatistics>();
            (
                stats.slots[0].units_lost,
                stats.slots[1].units_lost,
                stats.slots[1].units_destroyed,
            )
        };
        assert_eq!(
            stats(&app),
            (0, 0, 0),
            "a conversion is no loss and no kill"
        );
        // The killer of slot 1 now has the converted unit as an enemy; make it die in two shots.
        app.world_mut().resource_mut::<Healths>().0.insert(2, 40);
        for _ in 0..6 {
            tick(&mut app);
        }
        assert!(
            app.world()
                .resource::<Healths>()
                .0
                .get(&2)
                .is_none_or(|h| *h == 0)
        );
        assert_eq!(
            stats(&app),
            (1, 0, 1),
            "slot 0 lost the unit that it converted; slot 1 destroyed it"
        );
    }
}
