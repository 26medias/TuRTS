//! Parts of a model that move on their own (API 0.2.32): a turret that turns toward the target of its
//! unit, and nodes that spin (the rotors of a drone).
//!
//! This is client presentation only. The server does not model the facing of a turret: the client reads
//! what it already receives (the target of the attack order of an own unit, the last target of its
//! weapon, and the `Fired` event of any unit) and turns the node at a rate that the package gives. The
//! node turns about its own up axis (glTF Y); the model front is the rest position.

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use turts_net_protocol::{Activity, Effect, OrderTarget};

use crate::{
    animation::VisualEvents, ingest::ReplicaState, present::Presented, render::PresentedUnit,
};

/// A node that turns toward the target of its unit. `angle` is the turn from the rest position, in
/// radians, to the right of the front of the unit (the same sense as the yaw of a unit).
#[derive(Component, Debug, Clone)]
pub struct TurretNode {
    pub unit: u32,
    /// The rotation of the node in the file: the turn is applied about its own up axis after it.
    pub base: Quat,
    pub angle: f32,
    /// Radians a second.
    pub rate: f32,
    /// Seconds without a target before the turret turns back to the front.
    pub return_after: f32,
    /// The world yaw of the last aim, kept while the target is out of sight.
    pub aim: Option<f32>,
    pub idle_secs: f32,
}

impl TurretNode {
    pub fn new(unit: u32, base: Quat, rate_deg: f32, return_after: f32) -> Self {
        Self {
            unit,
            base,
            angle: 0.0,
            rate: rate_deg.to_radians(),
            return_after,
            aim: None,
            idle_secs: 0.0,
        }
    }
}

/// A node that spins about its own up axis while its unit lives.
#[derive(Component, Debug, Clone)]
pub struct SpinNode {
    pub unit: u32,
    pub base: Quat,
    pub angle: f32,
    /// Radians a second; negative turns the other way.
    pub rate: f32,
    pub only_moving: bool,
    previous: Option<Vec2>,
}

impl SpinNode {
    pub fn new(unit: u32, base: Quat, deg_per_sec: f32, only_moving: bool) -> Self {
        Self {
            unit,
            base,
            // The rotors of the units of a group do not start in step.
            angle: (unit.wrapping_mul(2_654_435_761) % 1000) as f32 / 1000.0 * TAU,
            rate: deg_per_sec.to_radians(),
            only_moving,
            previous: None,
        }
    }
}

/// The angle in (-pi, pi] that is equal to `angle` modulo a full turn.
pub fn wrap_angle(angle: f32) -> f32 {
    let wrapped = (angle + PI).rem_euclid(TAU) - PI;
    if wrapped <= -PI { PI } else { wrapped }
}

/// Move `current` toward `target` by at most `max_step`, the short way round.
pub fn step_angle(current: f32, target: f32, max_step: f32) -> f32 {
    let delta = wrap_angle(target - current);
    wrap_angle(current + delta.clamp(-max_step, max_step))
}

/// The world yaw (+Z forward, as the yaw of a unit) of the direction from `from` to `to` on the map.
pub fn aim_yaw(from: Vec2, to: Vec2) -> Option<f32> {
    let direction = to - from;
    (direction.length_squared() > 1e-8).then(|| direction.x.atan2(direction.y))
}

/// The turn of a turret from its rest position that points it along the world yaw `aim`, when the hull
/// looks along `hull_yaw`; 0 (the front) when there is no aim.
pub fn turret_goal(aim: Option<f32>, hull_yaw: f32) -> f32 {
    aim.map_or(0.0, |aim| wrap_angle(aim - hull_yaw))
}

/// `Update`, after `sync_models`: turn the turrets and spin the rotors.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn animate_parts(
    time: Res<Time>,
    state: Res<ReplicaState>,
    presented: Res<Presented>,
    events: Res<VisualEvents>,
    roots: Query<(&PresentedUnit, &Transform), (Without<TurretNode>, Without<SpinNode>)>,
    mut turrets: Query<(&mut TurretNode, &mut Transform)>,
    mut spins: Query<(&mut SpinNode, &mut Transform), Without<TurretNode>>,
) {
    let dt = time.delta_secs();
    let positions: HashMap<u32, Vec2> = presented
        .units
        .iter()
        .map(|unit| (unit.unit_id, Vec2::new(unit.pos.x, unit.pos.y)))
        .collect();
    if !turrets.is_empty() {
        let hull: HashMap<u32, f32> = roots
            .iter()
            .map(|(unit, transform)| (unit.0, transform.rotation.to_euler(EulerRot::YXZ).0))
            .collect();
        let replica = state.replica.as_ref();
        let mut fired: HashMap<u32, u32> = HashMap::new();
        for event in &events.raw {
            if let Effect::Fired { unit, target, .. } = event.effect {
                fired.insert(unit.0, target.0);
            }
        }
        for (mut turret, mut transform) in &mut turrets {
            let unit = turret.unit;
            // The target, from what the client knows: a shot of this frame, the attack order of an own
            // unit, the last target of its weapon.
            let target = fired.get(&unit).copied().or_else(|| {
                let replica = replica?;
                let order = replica.unit_orders.get(&unit).and_then(|record| {
                    match (record.activity, record.current.as_ref().map(|c| &c.target)) {
                        (Activity::Attacking, Some(OrderTarget::Unit(target))) => Some(target.0),
                        _ => None,
                    }
                });
                order.or_else(|| {
                    replica
                        .weapons
                        .iter()
                        .find(|weapon| weapon.unit.0 == unit)
                        .and_then(|weapon| weapon.last_target.map(|t| t.0))
                })
            });
            let aim = target
                .and_then(|target| positions.get(&target).copied())
                .zip(positions.get(&unit).copied())
                .and_then(|(target, own)| aim_yaw(own, target));
            if let Some(aim) = aim {
                turret.aim = Some(aim);
                turret.idle_secs = 0.0;
            } else if target.is_none() || !positions.contains_key(&unit) {
                turret.idle_secs += dt;
                if turret.idle_secs >= turret.return_after {
                    turret.aim = None;
                }
            }
            let goal = turret_goal(turret.aim, hull.get(&unit).copied().unwrap_or(0.0));
            let next = step_angle(turret.angle, goal, turret.rate * dt);
            if next != turret.angle || transform.rotation == Quat::IDENTITY {
                turret.angle = next;
                transform.rotation = turret.base * Quat::from_rotation_y(next);
            }
        }
    }
    for (mut spin, mut transform) in &mut spins {
        let Some(pos) = positions.get(&spin.unit).copied() else {
            continue;
        };
        let moving = spin
            .previous
            .is_some_and(|previous| previous.distance(pos) > 1e-5);
        spin.previous = Some(pos);
        if spin.only_moving && !moving {
            continue;
        }
        spin.angle = (spin.angle + spin.rate * dt).rem_euclid(TAU);
        transform.rotation = spin.base * Quat::from_rotation_y(spin.angle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::present::PresentedUnit as Shown;
    use crate::replica::{Replica, VisualEvent};
    use std::time::Duration;
    use turts_net_protocol::{Pos, UnitId, WeaponRecord, WeaponStatus};

    fn app() -> App {
        let mut app = App::new();
        app.insert_resource(Time::<()>::default())
            .init_resource::<Presented>()
            .init_resource::<ReplicaState>()
            .init_resource::<VisualEvents>()
            .add_systems(Update, animate_parts);
        app.world_mut().resource_mut::<ReplicaState>().replica = Some(Replica::new(20));
        app
    }

    fn shown(id: u32, x: f32, y: f32) -> Shown {
        Shown {
            unit_id: id,
            content_id: "t:u".into(),
            pos: Pos { x, y },
            lo_tick: 1,
            hi_tick: 1,
            fraction: 0.0,
        }
    }

    fn step(app: &mut App, secs: f32) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(secs));
        app.update();
    }

    fn weapon(target: Option<u32>) -> WeaponRecord {
        WeaponRecord {
            unit: UnitId(1),
            enabled: true,
            ready_tick: 0,
            damage: Ok(1),
            status: WeaponStatus::Ready,
            last_target: target.map(UnitId),
        }
    }

    fn turret_yaw(app: &App, entity: Entity) -> f32 {
        app.world()
            .get::<Transform>(entity)
            .unwrap()
            .rotation
            .to_euler(EulerRot::YXZ)
            .0
            .to_degrees()
    }

    /// API 0.2.32. A tank drives north (hull yaw 0) and shoots a target to its east. Red when the turret does
    /// not turn (system missing), turns at the wrong rate, takes the hull for the world (the goal would be 0
    /// when the hull yaw is 90), or does not come back to the front after the return time.
    #[test]
    fn a_turret_turns_to_a_target_at_its_side_and_comes_back() {
        let mut app = app();
        app.world_mut().resource_mut::<Presented>().units =
            vec![shown(1, 0.0, 0.0), shown(2, 10.0, 0.0)];
        app.world_mut()
            .resource_mut::<ReplicaState>()
            .replica
            .as_mut()
            .unwrap()
            .weapons = vec![weapon(Some(2))];
        let hull = app
            .world_mut()
            .spawn((PresentedUnit(1), Transform::IDENTITY))
            .id();
        let turret = app
            .world_mut()
            .spawn((
                TurretNode::new(1, Quat::IDENTITY, 90.0, 1.5),
                Transform::IDENTITY,
            ))
            .id();
        step(&mut app, 0.0);
        step(&mut app, 0.5);
        assert!(
            (turret_yaw(&app, turret) - 45.0).abs() < 1.0,
            "90 degrees a second for 0.5 s: {}",
            turret_yaw(&app, turret)
        );
        step(&mut app, 1.0);
        assert!(
            (turret_yaw(&app, turret) - 90.0).abs() < 0.5,
            "east: {}",
            turret_yaw(&app, turret)
        );
        let hull_yaw = app.world().get::<Transform>(hull).unwrap().rotation;
        assert_eq!(hull_yaw, Quat::IDENTITY, "the hull is not touched");
        // The target is lost: the turret waits, then turns back to the front.
        app.world_mut()
            .resource_mut::<ReplicaState>()
            .replica
            .as_mut()
            .unwrap()
            .weapons = vec![weapon(None)];
        step(&mut app, 1.0);
        assert!(
            (turret_yaw(&app, turret) - 90.0).abs() < 0.5,
            "waits 1.5 s: {}",
            turret_yaw(&app, turret)
        );
        step(&mut app, 2.0);
        assert!(
            turret_yaw(&app, turret).abs() < 0.5,
            "back to the front: {}",
            turret_yaw(&app, turret)
        );
    }

    /// API 0.2.32. The target is east, and the hull already looks east (yaw 90): no turn is needed. Red when
    /// the turret goal ignores the hull yaw.
    #[test]
    fn a_turret_aims_relative_to_a_turned_hull() {
        let mut app = app();
        app.world_mut().resource_mut::<Presented>().units =
            vec![shown(1, 0.0, 0.0), shown(2, 10.0, 0.0)];
        app.world_mut()
            .resource_mut::<ReplicaState>()
            .replica
            .as_mut()
            .unwrap()
            .weapons = vec![weapon(Some(2))];
        app.world_mut().spawn((
            PresentedUnit(1),
            Transform::from_rotation(Quat::from_rotation_y(90_f32.to_radians())),
        ));
        let turret = app
            .world_mut()
            .spawn((
                TurretNode::new(1, Quat::IDENTITY, 90.0, 1.5),
                Transform::IDENTITY,
            ))
            .id();
        step(&mut app, 0.0);
        step(&mut app, 1.0);
        assert!(
            turret_yaw(&app, turret).abs() < 0.5,
            "{}",
            turret_yaw(&app, turret)
        );
    }

    /// API 0.2.32. An enemy tank has no weapon record for the client, but its shots are visible events.
    /// Red when the turret reads only the own weapon records: a `Fired` event must aim it.
    #[test]
    fn a_turret_aims_at_the_target_of_a_shot_event() {
        let mut app = app();
        app.world_mut().resource_mut::<Presented>().units =
            vec![shown(1, 0.0, 0.0), shown(2, -10.0, 0.0)];
        app.world_mut()
            .spawn((PresentedUnit(1), Transform::IDENTITY));
        let turret = app
            .world_mut()
            .spawn((
                TurretNode::new(1, Quat::IDENTITY, 720.0, 1.5),
                Transform::IDENTITY,
            ))
            .id();
        app.world_mut().resource_mut::<VisualEvents>().raw = vec![VisualEvent {
            sequence: 1,
            tick: 1,
            effect: Effect::Fired {
                unit: UnitId(1),
                target: UnitId(2),
                weapon: 0,
                reduced: false,
            },
        }];
        step(&mut app, 0.0);
        step(&mut app, 1.0);
        assert!(
            (turret_yaw(&app, turret) + 90.0).abs() < 0.5,
            "a target to the west (-X) is -90 degrees: {}",
            turret_yaw(&app, turret)
        );
    }

    /// API 0.2.32. A rotor spins while its unit is shown. Red when it does not turn, turns the wrong way for a
    /// negative rate, or (only_moving) turns while the unit stands still.
    #[test]
    fn a_rotor_spins_and_only_moving_waits_for_a_move() {
        let mut app = app();
        app.world_mut().resource_mut::<Presented>().units = vec![shown(1, 0.0, 0.0)];
        let always = app
            .world_mut()
            .spawn((
                SpinNode::new(1, Quat::IDENTITY, 360.0, false),
                Transform::IDENTITY,
            ))
            .id();
        let reverse = app
            .world_mut()
            .spawn((
                SpinNode::new(1, Quat::IDENTITY, -360.0, false),
                Transform::IDENTITY,
            ))
            .id();
        let moving = app
            .world_mut()
            .spawn((
                SpinNode::new(1, Quat::IDENTITY, 360.0, true),
                Transform::IDENTITY,
            ))
            .id();
        let yaw = |app: &App, entity: Entity| {
            wrap_angle(
                app.world()
                    .get::<Transform>(entity)
                    .unwrap()
                    .rotation
                    .to_euler(EulerRot::YXZ)
                    .0,
            )
        };
        step(&mut app, 0.0);
        let (a0, r0) = (yaw(&app, always), yaw(&app, reverse));
        step(&mut app, 0.1);
        let da = wrap_angle(yaw(&app, always) - a0).to_degrees();
        let dr = wrap_angle(yaw(&app, reverse) - r0).to_degrees();
        assert!(
            (da - 36.0).abs() < 1.0,
            "360 degrees a second for 0.1 s: {da}"
        );
        assert!(
            (dr + 36.0).abs() < 1.0,
            "a negative rate turns the other way: {dr}"
        );
        assert_eq!(
            app.world().get::<Transform>(moving).unwrap().rotation,
            Quat::IDENTITY,
            "a standing unit keeps its only_moving rotor still"
        );
        app.world_mut().resource_mut::<Presented>().units = vec![shown(1, 1.0, 0.0)];
        step(&mut app, 0.1);
        step(&mut app, 0.1);
        assert_ne!(
            app.world().get::<Transform>(moving).unwrap().rotation,
            Quat::IDENTITY,
            "a moving unit turns it"
        );
        // The unit is gone (dead or out of sight): the rotor stops.
        app.world_mut().resource_mut::<Presented>().units.clear();
        let before = yaw(&app, always);
        step(&mut app, 0.1);
        assert_eq!(
            yaw(&app, always),
            before,
            "no rotor spins for a unit that is not shown"
        );
    }

    /// Red when the turn takes the long way round or jumps: from 170 degrees to -170 degrees the short way
    /// is 20 degrees through 180, and no step is longer than the rate allows.
    #[test]
    fn a_turret_turns_the_short_way_at_its_rate() {
        let from = 170_f32.to_radians();
        let to = -170_f32.to_radians();
        let step = step_angle(from, to, 5_f32.to_radians());
        assert!(
            (step - 175_f32.to_radians()).abs() < 1e-4,
            "5 degrees toward 180, not 5 degrees back: {}",
            step.to_degrees()
        );
        let arrived = step_angle(from, to, 90_f32.to_radians());
        assert!(
            (wrap_angle(arrived - to)).abs() < 1e-4,
            "{}",
            arrived.to_degrees()
        );
        assert!((step_angle(0.3, 0.3, 1.0) - 0.3).abs() < 1e-6);
    }

    /// Red when the goal ignores the hull: a target at the world yaw 90 degrees and a hull that looks
    /// along 90 degrees need no turn; a hull at 0 needs 90 degrees; no aim means the front.
    #[test]
    fn the_goal_of_a_turret_is_relative_to_the_hull() {
        let aim = aim_yaw(Vec2::ZERO, Vec2::new(10.0, 0.0)).unwrap();
        assert!(
            (aim - 90_f32.to_radians()).abs() < 1e-5,
            "east is yaw 90: {aim}"
        );
        assert!(turret_goal(Some(aim), 90_f32.to_radians()).abs() < 1e-5);
        assert!((turret_goal(Some(aim), 0.0) - 90_f32.to_radians()).abs() < 1e-5);
        assert_eq!(turret_goal(None, 1.0), 0.0);
        assert!(aim_yaw(Vec2::ONE, Vec2::ONE).is_none());
    }
}
