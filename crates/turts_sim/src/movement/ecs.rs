//! The ECS system that runs the movement frame.

use bevy_ecs::prelude::*;
use bevy_ecs::world::World;
use bevy_math::Vec2;
use bevy_time::{Fixed, Time};

use super::frame::{MovementFrame, MovementFrameOutput};
use super::plain::PlainMoveProgress;
use super::{MoveProgress, MovementPools, PhysicalEscape};
use crate::registry::UnitTypes;
use crate::world::{MoveTarget, Position, UnitType};

/// FixedUpdate: move each unit with a `MoveTarget` by `speed * delta` toward its target.
/// A unit that is within one step of its target lands on it and loses the `MoveTarget`.
pub(crate) fn integrate_movement(world: &mut World) {
    let delta = world.resource::<Time<Fixed>>().delta_secs();
    let types = world.resource::<UnitTypes>();
    let air_layer: std::collections::BTreeSet<u32> = types
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.is_air())
        .map(|(index, _)| index as u32)
        .collect();
    // API 0.2.31: the stat table of a slot (research) changes the speed of its units. The table is
    // built once when a technology completes; a slot with none gives the base speed untouched.
    let stats = world
        .get_resource::<crate::economy::research::ResearchState>()
        .filter(|research| !research.stats.is_empty());
    let passing = crate::economy::gather::passing_gatherers(world);
    let mut units: Vec<_> = world
        .iter_entities()
        .filter_map(|entity| {
            let unit_type = entity.get::<UnitType>()?;
            let position = entity.get::<Position>()?;
            let entry = types.get(unit_type.0)?;
            let owner_slot = entity
                .get::<crate::world::Owner>()
                .map_or(0, |owner| owner.0.0);
            let table = stats.and_then(|research| research.stats.get(&owner_slot));
            Some((
                entity
                    .get::<crate::world::UnitId>()
                    .map_or(u32::MAX, |id| id.0),
                entity.id(),
                crate::movement::MovementFrameUnit {
                    unit_id: entity
                        .get::<crate::world::UnitId>()
                        .map_or(u32::MAX, |id| id.0),
                    owner_slot,
                    unit_type: unit_type.0.0,
                    position: position.0,
                    radius: entry.radius,
                    speed: entry.movement.as_ref().map(|movement| {
                        // A research change never takes a speed above the bound of the registry.
                        table.map_or(movement.speed, |table| {
                            table
                                .apply_f32(
                                    turts_mod_api::StatKind::MoveSpeed,
                                    &entry.content_id,
                                    movement.speed,
                                )
                                .min(crate::registry::MAX_SPEED)
                        })
                    }),
                    target: entity.get::<MoveTarget>().map(|target| target.0),
                    progress: entity.get::<MoveProgress>().cloned(),
                    plain_progress: entity.get::<PlainMoveProgress>().cloned(),
                    physical_escape: entity.get::<PhysicalEscape>().cloned(),
                    gather_pass: entity
                        .get::<crate::world::UnitId>()
                        .is_some_and(|id| passing.contains(&id.0)),
                },
            ))
        })
        .collect();
    units.sort_unstable_by_key(|(id, ..)| *id);
    let bounds = world
        .get_resource::<crate::world::MapBounds>()
        .map_or(Vec2::ZERO, |bounds| bounds.size);
    let tick_hz = world
        .get_resource::<crate::SimClock>()
        .map_or(20, |clock| clock.tick_hz);
    let recovery: std::collections::BTreeMap<u32, super::RecoverySearch> = world
        .iter_entities()
        .filter_map(|entity| {
            Some((
                entity.get::<crate::world::UnitId>()?.0,
                *entity.get::<super::RecoverySearch>()?,
            ))
        })
        .collect();
    // API 0.2.26 (status effects): a slowed unit moves at a share of its speed. A stunned unit
    // does not move: the flock sees it as a body that stands still, and its own target, progress
    // and recovery state stay as they were.
    let (stunned, slowed) = crate::economy::status::movement_effects(world);
    let held: std::collections::BTreeMap<u32, _> = units
        .iter()
        .filter(|(id, ..)| stunned.contains(id))
        .map(|(id, _, unit)| (*id, unit.clone()))
        .collect();
    for (id, _, unit) in &mut units {
        if stunned.contains(id) {
            unit.target = None;
        } else if let (Some(percent), Some(speed)) = (slowed.get(id), unit.speed.as_mut()) {
            *speed *= f32::from(*percent) / 100.0;
        }
    }
    // API 0.2.26 (flight): an air unit leaves the frame of the flock. It is not an obstacle to a
    // ground unit and no ground rule moves it (`air::step`).
    let (air, ground): (Vec<_>, Vec<_>) = units
        .iter()
        .map(|(_, _, unit)| unit.clone())
        .partition(|unit| air_layer.contains(&unit.unit_type));
    let frame_recovery = recovery.clone();
    let frame = MovementFrame {
        recovery,
        bounds,
        tick_hz,
        units: ground,
        pools: world.resource::<MovementPools>().0.clone(),
    };
    let (ground_outputs, terrain_waiting) = crate::terrain::navigation::step(world, &frame, delta);
    let mut outputs: std::collections::BTreeMap<u32, _> = ground_outputs
        .into_iter()
        .map(|output| (output.unit_id, output))
        .collect();
    outputs.extend(
        super::air::step(&air, bounds, delta)
            .into_iter()
            .map(|output| (output.unit_id, output)),
    );
    for (id, entity, _) in units {
        let Some(mut output) = outputs.remove(&id) else {
            continue;
        };
        if let Some(before) = held.get(&id) {
            output = MovementFrameOutput {
                unit_id: id,
                position: before.position,
                target: before.target,
                progress: before.progress.clone(),
                plain_progress: before.plain_progress.clone(),
                physical_escape: before.physical_escape.clone(),
                failed_blocked: false,
                arrival_slot: None,
                recovery: frame_recovery.get(&id).map(|job| Box::new(*job)),
            };
        }
        let mut entity_mut = world.entity_mut(entity);
        if terrain_waiting.contains(&id) {
            entity_mut.insert(crate::terrain::navigation::TerrainMotionWait);
        } else {
            entity_mut.remove::<crate::terrain::navigation::TerrainMotionWait>();
        }
        if let Some(target) = output.target {
            entity_mut.insert(MoveTarget(target));
        } else {
            entity_mut.remove::<MoveTarget>();
        }
        if let Some(mut position) = entity_mut.get_mut::<Position>() {
            position.set_if_neq(Position(output.position));
        }
        if let Some(progress) = output.progress {
            entity_mut.insert(progress);
        } else {
            entity_mut.remove::<MoveProgress>();
        }
        if let Some(progress) = output.plain_progress {
            entity_mut.insert(progress);
        } else {
            entity_mut.remove::<PlainMoveProgress>();
        }
        if let Some(escape) = output.physical_escape {
            entity_mut.insert(escape);
        } else {
            entity_mut.remove::<PhysicalEscape>();
        }
        if let Some(job) = output.recovery {
            entity_mut.insert(*job);
        } else {
            entity_mut.remove::<super::RecoverySearch>();
        }
    }
    let active_pools: std::collections::BTreeSet<_> = world
        .iter_entities()
        .filter_map(|entity| {
            entity
                .get::<MoveProgress>()
                .map(|progress| progress.pool_id)
        })
        .collect();
    world
        .resource_mut::<MovementPools>()
        .0
        .retain(|pool_id, _| active_pools.contains(pool_id));
}
