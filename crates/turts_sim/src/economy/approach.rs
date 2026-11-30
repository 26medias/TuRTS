//! The approach point of a gatherer (operator play, 2026-11-30). Each gatherer drives to its OWN
//! point on the ring round its node or its drop-off, and not to the one point that is nearest to
//! its position. A point is the nearest free place of the ring to the line from the target to the
//! gatherer: no other gatherer claims it and no standing body covers it. This is the request of the
//! design agent (2026-11-30), who names StarCraft workers and Age of Empires 2 villagers as the
//! model (the claim is from the request; it is not checked here).
//!
//! It runs for the gatherers of a type with `gatherer.pass_own_gatherers` only (API 0.2.35). Those
//! gatherers do not push each other, so each needs its own place or they would stack on one point.
//!
//! The claim is the `MoveTarget` of the gatherer (or the original point of its plain move
//! progress), so no new state exists: the audit sees it already. A claim ends when the stage of
//! the cycle ends (`set_stage` removes the target), which is the release.
//!
//! Order of claims: the gatherers that need a claim in one tick take it in the order of their
//! distance to the target, then their position. The unit id decides nothing.

use bevy_ecs::{prelude::*, world::World};
use bevy_math::Vec2;

use super::{EconomyOrders, gather::GatherStage};
use crate::{
    registry::UnitTypes,
    unit_index::unit_entity,
    world::{MapBounds, MoveTarget, Position, UnitId, UnitType},
};

/// A point of a ring is a claim of its target when its distance to the target centre differs from
/// the reach by less than this.
const RING_EPS: f32 = 1.0e-3;
/// Free space that two claims keep between their bodies.
const GAP: f32 = 0.05;

/// The point that the gatherer `unit` has claimed: the original point of its plain move progress,
/// else its `MoveTarget`.
fn claim_of(world: &World, entity: Entity) -> Option<Vec2> {
    world
        .get::<crate::movement::PlainMoveProgress>(entity)
        .map(|progress| progress.original_point)
        .or_else(|| world.get::<MoveTarget>(entity).map(|target| target.0))
}

fn on_ring(point: Vec2, center: Vec2, reach: f32) -> bool {
    (point.distance(center) - reach).abs() <= RING_EPS
}

/// The point on the ring of radius `reach` round `center` that the gatherer `unit` drives to.
/// `from` is its position. It keeps the point that it holds when that point is on this ring, and
/// it takes a new point when it holds none or `keep` is false.
pub(super) fn approach_point(
    world: &World,
    unit: u32,
    from: Vec2,
    center: Vec2,
    reach: f32,
    unit_radius: f32,
    keep: bool,
) -> Vec2 {
    let bounds = world.get_resource::<MapBounds>().map(|bounds| bounds.size);
    let clamp = |point: Vec2| match bounds {
        Some(bounds) => Vec2::new(
            point
                .x
                .clamp(unit_radius, (bounds.x - unit_radius).max(unit_radius)),
            point
                .y
                .clamp(unit_radius, (bounds.y - unit_radius).max(unit_radius)),
        ),
        None => point,
    };
    let own = unit_entity(world, unit);
    if keep
        && let Some(held) = own.and_then(|entity| claim_of(world, entity))
        && on_ring(held, center, reach)
    {
        return held;
    }
    let direction = (from - center).try_normalize().unwrap_or(Vec2::X);
    let direct = clamp(center + direction * reach);
    // The bodies that bar a point: a standing body by its footprint, and a gatherer on a trip by
    // the point that it claims.
    let orders = world.resource::<EconomyOrders>();
    let types = world.resource::<UnitTypes>();
    let mut bars: Vec<(Vec2, f32)> = Vec::new();
    for entity in world.iter_entities() {
        let (Some(id), Some(position), Some(kind)) = (
            entity.get::<UnitId>(),
            entity.get::<Position>(),
            entity.get::<UnitType>(),
        ) else {
            continue;
        };
        if id.0 == unit {
            continue;
        }
        let Some(radius) = types.get(kind.0).map(|entry| entry.radius) else {
            continue;
        };
        let trip = orders.0.get(&id.0).is_some_and(|order| {
            matches!(
                order.stage,
                GatherStage::MovingToNode | GatherStage::MovingToReceiver
            )
        });
        let claim = if trip {
            claim_of(world, entity.id())
        } else {
            None
        };
        match claim {
            Some(point) => bars.push((point, radius)),
            None => {
                let standing = entity.get::<MoveTarget>().is_none()
                    && entity.get::<crate::movement::PlainMoveProgress>().is_none();
                if standing {
                    bars.push((position.0, radius));
                }
            }
        }
    }
    let free = |point: Vec2| {
        bars.iter()
            .all(|(at, radius)| point.distance(*at) >= radius + unit_radius + GAP * 0.5)
    };
    // The gatherer stops at the first point of the ring that it reaches. A point on the far side
    // of the ring would not be the stop: the straight line to it enters the ring earlier. So a
    // point counts only when that line stays outside the ring until the point.
    let reachable = |point: Vec2| (from - point).dot(point - center) >= 0.0;
    // The places of the ring are one lattice, the same for every gatherer: the ring holds the most
    // bodies that fit, at equal angles. A gatherer takes the free place nearest in angle to its
    // line to the centre, alternating sides. The side of the first try comes from the position of
    // the gatherer, never from its id.
    let step_min = 2.0 * ((2.0 * unit_radius + GAP) / (2.0 * reach)).min(0.99).asin();
    let places = ((std::f32::consts::TAU / step_min).floor() as i32).max(1);
    let step = std::f32::consts::TAU / places as f32;
    let nearest = (direction.y.atan2(direction.x) / step).round() as i32;
    let first = if (from.x.to_bits() ^ from.y.to_bits()) & 1 == 0 {
        1
    } else {
        -1
    };
    // The room of a point: its distance to the nearest bar, beyond the touch distance.
    let room = |point: Vec2| {
        bars.iter()
            .map(|(at, radius)| point.distance(*at) - radius - unit_radius)
            .fold(f32::MAX, f32::min)
    };
    // When no place is free, the place with the most room: the ring is full, so the gatherer
    // takes the place where it overlaps the others least (a package that lets gatherers pass
    // through each other shows that overlap; the others wait in a queue).
    let mut best: Option<(f32, Vec2)> = None;
    for offset in 0..=places / 2 {
        for side in [first, -first] {
            if offset == 0 && side != first {
                continue;
            }
            let angle = (nearest + side * offset) as f32 * step;
            let candidate = clamp(center + Vec2::new(angle.cos(), angle.sin()) * reach);
            if !reachable(candidate) {
                continue;
            }
            if free(candidate) {
                return candidate;
            }
            let space = room(candidate);
            if best.is_none_or(|(most, _)| space > most) {
                best = Some((space, candidate));
            }
        }
    }
    best.map_or(direct, |(_, point)| point)
}

/// True when the type of `unit` has `gatherer.pass_own_gatherers`.
pub(super) fn passes_own(
    world: &World,
    unit: u32,
    catalog: &turts_mod_api::ContentCatalog,
) -> bool {
    let types = world.resource::<UnitTypes>();
    unit_entity(world, unit)
        .and_then(|entity| world.get::<UnitType>(entity))
        .and_then(|kind| types.get(kind.0))
        .and_then(|entry| turts_mod_api::ContentId::parse(&entry.content_id).ok())
        .and_then(|id| catalog.units.get(&id))
        .and_then(|definition| definition.gatherer.as_ref())
        .is_some_and(|gatherer| gatherer.pass_own_gatherers)
}

/// The goal of one trip of a gatherer: the centre, the reach and the unit radius.
struct Trip {
    unit: u32,
    goal: crate::movement::PlainGatherGoal,
    from: Vec2,
    center: Vec2,
    reach: f32,
    radius: f32,
}

/// Before the gatherers run: each gatherer that starts a trip takes its approach point, the
/// nearest one to its target first (arrival order is geometry, never the unit id).
pub(super) fn claim_trips(
    world: &mut World,
    catalog: &turts_mod_api::ContentCatalog,
    auditing: bool,
) {
    // The claims are part of `gatherer.pass_own_gatherers` (API 0.2.35): gatherers that pass through
    // each other need their own point, or they would stack on one. Gatherers that push each other
    // keep the nearest point of the ring (measured: a point for each pushing gatherer did not make
    // the trip shorter or the final approach calmer, `crates/turts_pack/tests/gather_approach.rs`).
    // A package with no such gatherer pays nothing.
    if !catalog
        .units
        .values()
        .any(|unit| unit.gatherer.as_ref().is_some_and(|g| g.pass_own_gatherers))
    {
        return;
    }
    let mut pending: Vec<Trip> = Vec::new();
    {
        let orders = world.resource::<EconomyOrders>();
        let types = world.resource::<UnitTypes>();
        for (&unit, order) in &orders.0 {
            let (center, target_radius, goal) = match order.stage {
                GatherStage::MovingToNode => {
                    let Some(node) = order.deposit.and_then(|id| {
                        world
                            .resource::<super::SurfaceNodes>()
                            .0
                            .iter()
                            .find(|node| node.id == id)
                    }) else {
                        continue;
                    };
                    let Some(definition) = catalog.nodes.get(&node.content_id) else {
                        continue;
                    };
                    (
                        node.position.0,
                        definition.radius,
                        crate::movement::PlainGatherGoal::Node(node.id.0),
                    )
                }
                GatherStage::MovingToReceiver => {
                    let Some(receiver) = order.receiver.and_then(|id| unit_entity(world, id))
                    else {
                        continue;
                    };
                    let (Some(position), Some(kind)) = (
                        world.get::<Position>(receiver),
                        world.get::<UnitType>(receiver),
                    ) else {
                        continue;
                    };
                    let Some(entry) = types.get(kind.0) else {
                        continue;
                    };
                    (
                        position.0,
                        entry.radius,
                        crate::movement::PlainGatherGoal::Receiver(order.receiver.unwrap_or(0)),
                    )
                }
                _ => continue,
            };
            if !passes_own(world, unit, catalog) {
                continue;
            }
            let Some(entity) = unit_entity(world, unit) else {
                continue;
            };
            let (Some(position), Some(kind)) =
                (world.get::<Position>(entity), world.get::<UnitType>(entity))
            else {
                continue;
            };
            let Some(entry) = types.get(kind.0) else {
                continue;
            };
            let Ok(content) = turts_mod_api::ContentId::parse(&entry.content_id) else {
                continue;
            };
            let Some(gatherer) = catalog
                .units
                .get(&content)
                .and_then(|definition| definition.gatherer.as_ref())
            else {
                continue;
            };
            let reach = entry.radius + target_radius + gatherer.interaction_range;
            // A gatherer in range stops at once: it needs no point.
            if position.0.distance(center) <= reach + 1.0e-4 {
                continue;
            }
            if claim_of(world, entity).is_some_and(|held| on_ring(held, center, reach)) {
                continue;
            }
            pending.push(Trip {
                unit,
                goal,
                from: position.0,
                center,
                reach,
                radius: entry.radius,
            });
        }
    }
    pending.sort_by(|a, b| {
        a.from
            .distance_squared(a.center)
            .total_cmp(&b.from.distance_squared(b.center))
            .then(a.from.x.total_cmp(&b.from.x))
            .then(a.from.y.total_cmp(&b.from.y))
    });
    for trip in pending {
        let claim = |world: &mut World| {
            let point = approach_point(
                world,
                trip.unit,
                trip.from,
                trip.center,
                trip.reach,
                trip.radius,
                false,
            );
            super::gather::set_target(world, trip.unit, point, trip.goal);
        };
        // An audited run records each claim as one operation, like the other writes of a cycle.
        if auditing {
            super::transaction::capture_operation(world, claim);
        } else {
            claim(world);
        }
    }
}
