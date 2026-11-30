//! Flight: the movement step of the units in the Air layer (API 0.2.26).
//!
//! Industry practice: StarCraft, Command & Conquer and Age of Empires move air units on a plain
//! straight course that ignores the path map, the ground obstacles and the ground units, and give
//! them a soft separation from each other. This step does the same. The flock
//! (`terrain::navigation`) never sees an air unit, so an air unit does not block a ground unit,
//! and a ground unit does not block an air unit.
//!
//! One tick, with every rule read from the state at the start of the tick (no unit reads a
//! position that another unit has already changed), so the result does not depend on the order
//! of the units:
//!
//! 1. A unit with a target moves toward it by `speed * dt`. A unit within one step lands on it,
//!    loses its target, and is at rest.
//! 2. Air units whose bodies overlap push each other apart, by half of the overlap each. The
//!    push is part of the step: the whole displacement of a tick never exceeds `speed * dt`.
//! 3. The position stays inside the map.
use std::cmp::Ordering;

use bevy_math::Vec2;

use super::{MovementActivity, MovementFrameOutput, MovementFrameUnit};

/// The tie of two bodies at the same point. Only a pair that cannot be told apart by type,
/// owner and position takes its order from the unit id, and then the swap is invisible.
fn tie_order(a: &MovementFrameUnit, b: &MovementFrameUnit) -> Ordering {
    (a.unit_type, a.owner_slot, a.radius.to_bits())
        .cmp(&(b.unit_type, b.owner_slot, b.radius.to_bits()))
        .then(a.unit_id.cmp(&b.unit_id))
}

/// One flight tick for the air units of the frame.
pub(crate) fn step(units: &[MovementFrameUnit], bounds: Vec2, dt: f32) -> Vec<MovementFrameOutput> {
    let reach = units
        .iter()
        .fold(0.0_f32, |reach, unit| reach.max(unit.radius));
    let mut proposed: Vec<Vec2> = Vec::with_capacity(units.len());
    let mut arrived = vec![false; units.len()];
    for (row, unit) in units.iter().enumerate() {
        let mut next = unit.position;
        if let (Some(target), Some(speed)) = (unit.target, unit.speed)
            && target.is_finite()
        {
            // The goal is inside the map, as for the flock.
            let low = Vec2::splat(unit.radius);
            let target = if bounds == Vec2::ZERO {
                target
            } else {
                target.clamp(low, (bounds - low).max(low))
            };
            let step = (speed * dt).max(0.0);
            let offset = target - unit.position;
            let distance = offset.length();
            if distance <= step {
                next = target;
                arrived[row] = true;
            } else if distance > 0.0 {
                next = unit.position + offset / distance * step;
            }
        }
        proposed.push(next);
    }
    // The separation, from the proposed positions. A grid is not needed for the few air units of
    // a match; the cell list keeps the cost near linear when there are many.
    let mut cells: std::collections::BTreeMap<(i32, i32), Vec<usize>> = Default::default();
    let size = (2.0 * reach).max(1.0);
    let cell_of = |point: Vec2| {
        (
            (point.x / size).floor() as i32,
            (point.y / size).floor() as i32,
        )
    };
    for (row, point) in proposed.iter().enumerate() {
        cells.entry(cell_of(*point)).or_default().push(row);
    }
    let mut result = Vec::with_capacity(units.len());
    for (row, unit) in units.iter().enumerate() {
        let here = proposed[row];
        let (cx, cy) = cell_of(here);
        let mut push = Vec2::ZERO;
        // A unit that moves passes another air unit on its right side (the rule of the road), so
        // two units that meet head on do not stop each other.
        let heading = (here - unit.position).normalize_or_zero();
        for gx in cx - 1..=cx + 1 {
            for gy in cy - 1..=cy + 1 {
                let Some(rows) = cells.get(&(gx, gy)) else {
                    continue;
                };
                for &other in rows {
                    if other == row {
                        continue;
                    }
                    let there = proposed[other];
                    let contact = unit.radius + units[other].radius;
                    let offset = here - there;
                    let distance = offset.length();
                    if distance >= contact {
                        continue;
                    }
                    let direction = if distance > f32::EPSILON {
                        offset / distance
                    } else if tie_order(unit, &units[other]) == Ordering::Less {
                        Vec2::X
                    } else {
                        -Vec2::X
                    };
                    let overlap = 0.5 * (contact - distance);
                    push += direction * overlap;
                    if heading != Vec2::ZERO && heading.dot(-direction) > 0.0 {
                        // The other unit is ahead: sidestep to the right of the heading.
                        push += Vec2::new(heading.y, -heading.x) * overlap;
                    }
                }
            }
        }
        let mut next = here + push;
        // The displacement of the whole tick is bounded by the speed.
        if let Some(speed) = unit.speed {
            let limit = (speed * dt).max(0.0);
            let moved = next - unit.position;
            if moved.length() > limit {
                next = unit.position + moved.clamp_length_max(limit);
            }
        }
        let low = Vec2::splat(unit.radius);
        let high = (bounds - low).max(low);
        if bounds != Vec2::ZERO {
            next = next.clamp(low, high);
        }
        let mut progress = unit.progress.clone();
        let mut plain_progress = unit.plain_progress.clone();
        let moving = unit.target.is_some() && !arrived[row];
        let activity = if moving {
            MovementActivity::Moving
        } else {
            MovementActivity::Resting
        };
        if unit.target.is_some() {
            if let Some(progress) = progress.as_mut() {
                progress.activity = activity;
            }
            if let Some(progress) = plain_progress.as_mut() {
                progress.activity = activity;
            }
        }
        result.push(MovementFrameOutput {
            unit_id: unit.unit_id,
            position: next,
            target: if moving { unit.target } else { None },
            progress,
            plain_progress,
            physical_escape: None,
            failed_blocked: false,
            arrival_slot: None,
            recovery: None,
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.05;

    fn unit(id: u32, at: (f32, f32), target: Option<(f32, f32)>) -> MovementFrameUnit {
        MovementFrameUnit {
            unit_id: id,
            owner_slot: 0,
            unit_type: 1,
            position: Vec2::new(at.0, at.1),
            radius: 0.5,
            speed: Some(3.0),
            target: target.map(|(x, y)| Vec2::new(x, y)),
            progress: None,
            plain_progress: None,
            physical_escape: None,
            gather_pass: false,
        }
    }

    fn run(units: &mut [MovementFrameUnit], ticks: u32) {
        for _ in 0..ticks {
            let outputs = step(units, Vec2::new(64.0, 64.0), DT);
            for (unit, output) in units.iter_mut().zip(outputs) {
                assert!(unit.position.distance(output.position) <= 3.0 * DT + 1e-5);
                unit.position = output.position;
                unit.target = output.target;
            }
        }
    }

    /// Red when the separation is missing: two bodies on top of each other stay overlapped.
    #[test]
    fn overlapping_units_separate_and_never_exceed_their_speed() {
        let mut units = vec![unit(1, (30.0, 30.0), None), unit(2, (30.1, 30.0), None)];
        run(&mut units, 40);
        assert!(units[0].position.distance(units[1].position) >= 1.0 - 1e-4);
    }

    /// Red when the push depends on the order of the rows or on the ids.
    #[test]
    fn the_result_does_not_depend_on_the_order_or_the_ids() {
        let rows = [
            unit(1, (30.0, 30.0), Some((40.0, 30.0))),
            unit(2, (30.2, 30.1), Some((40.0, 30.0))),
            unit(3, (29.9, 29.8), None),
        ];
        let first = step(&rows, Vec2::new(64.0, 64.0), DT);
        let mut swapped = [rows[2].clone(), rows[0].clone(), rows[1].clone()];
        swapped[0].unit_id = 77;
        let second = step(&swapped, Vec2::new(64.0, 64.0), DT);
        assert_eq!(first[2].position, second[0].position);
        assert_eq!(first[0].position, second[1].position);
        assert_eq!(first[1].position, second[2].position);
    }

    /// Red when a head-on pair stops each other for good.
    #[test]
    fn two_units_that_meet_head_on_pass_each_other() {
        let mut units = vec![
            unit(1, (10.0, 30.0), Some((20.0, 30.0))),
            unit(2, (20.0, 30.0), Some((10.0, 30.0))),
        ];
        run(&mut units, 200);
        assert!(units[0].position.distance(Vec2::new(20.0, 30.0)) < 1.0);
        assert!(units[1].position.distance(Vec2::new(10.0, 30.0)) < 1.0);
    }

    #[test]
    fn a_unit_lands_on_its_point_and_rests() {
        let mut units = vec![unit(1, (10.0, 10.0), Some((10.05, 10.0)))];
        let outputs = step(&units, Vec2::new(64.0, 64.0), DT);
        assert_eq!(outputs[0].position, Vec2::new(10.05, 10.0));
        assert_eq!(outputs[0].target, None);
        units[0].position = outputs[0].position;
    }

    #[test]
    fn a_goal_outside_the_map_is_clamped_like_the_flock() {
        let units = vec![unit(1, (62.0, 32.0), Some((90.0, 32.0)))];
        let mut units = units;
        run(&mut units, 20);
        assert!((units[0].position.x - 63.5).abs() < 1e-4);
        assert_eq!(units[0].target, None);
    }
}
