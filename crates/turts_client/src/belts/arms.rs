//! The swing of the arms (T-72; belt decision 6 of 2026-12-02).
//!
//! The record of an arm has its stage and the ticks that it spent in the stage (`InserterRecord`). The
//! unit has the time of the swing and of the return. So the view knows where the hand is at each tick:
//! at the source (behind the arm), at the destination (in front of it), or on the half turn between
//! them. The hand turns over the left side of the arm in both directions, as the arm of a Factorio
//! inserter turns back the way it came.
//!
//! Between two ticks the hand goes on at the speed of the stage, but never further than the place of
//! the next tick. So the hand is at most one tick behind the record and does not jump.
//!
//! Limit: the server sends the record of an arm only to its owner. An arm of another slot has no
//! record, so it shows no swing.

use std::collections::HashMap;
use std::f32::consts::PI;

use bevy::prelude::*;

use super::ItemPose;

/// How high an item in the hand rises at the middle of the swing, as a part of the reach.
const SWING_LIFT: f32 = 0.3;

/// The stage of the record of an arm, with no wait reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmPhase {
    AtSource,
    ToDestination,
    AtDestination,
    Returning,
}

/// What the view needs from the record of one arm and from its unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmFacts {
    pub unit: u32,
    pub at: Vec2,
    /// The direction from the arm to its destination: the facing of the arm.
    pub dir: Vec2,
    pub reach: f32,
    pub phase: ArmPhase,
    /// The ticks that the arm spent in the stage.
    pub elapsed: u32,
    pub swing_ticks: u32,
    pub return_ticks: u32,
    /// The height of the top of the body of the arm above the ground.
    pub body_top: f32,
    /// The height above the ground of an item at the source end and at the destination end.
    pub source_top: f32,
    pub destination_top: f32,
    /// The item in the inventory of the arm, as an index of `BeltItems::types`.
    pub held: Option<u16>,
}

/// Where one arm is drawn in this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmPose {
    pub unit: u32,
    pub at: Vec2,
    /// The height of the top of the body of the arm above the ground.
    pub body_top: f32,
    /// The point of the hand on the map.
    pub hand: Vec2,
    /// The height of the hand above the ground: the base of an item in the hand.
    pub hand_top: f32,
    /// The direction from the arm to the hand, as `ItemPose::yaw`: 0 looks along +y.
    pub yaw: f32,
    /// The turn of the arm from its facing, about the vertical axis: 0 when the hand is at the
    /// destination, PI when it is at the source.
    pub turn: f32,
    pub reach: f32,
    /// The item in the hand, when the arm carries one.
    pub held: Option<u16>,
}

/// The arms that this client has a record for, and where each one is drawn.
#[derive(Resource, Debug, Default)]
pub struct Arms {
    /// The angle of each arm as drawn: 0 at the source, PI at the destination.
    angles: HashMap<u32, f32>,
    poses: Vec<ArmPose>,
    /// Goes up when `poses` changes.
    version: u64,
}

/// The ticks of `ms` at `tick_hz`: the rule of the simulation (`try_ms_to_ticks`, rounded up).
pub fn duration_ticks(ms: u64, tick_hz: u16) -> u32 {
    let ticks = (u128::from(ms) * u128::from(tick_hz)).div_ceil(1000);
    u32::try_from(ticks).unwrap_or(u32::MAX).max(1)
}

/// The rotation of the entity of a unit with the rotation `facing`. `turn` is the turn of its arm
/// (`Arms::turn_of`), or `None` for a unit that is not an arm of the view. An arm with a model turns
/// as a whole, so that its front points at the hand. An arm with no model keeps its body in place:
/// only its boom turns (`surface::draw_arm_booms`).
pub fn body_rotation(facing: Quat, turn: Option<f32>, has_model: bool) -> Quat {
    match turn {
        Some(turn) if has_model => facing * Quat::from_rotation_y(turn),
        _ => facing,
    }
}

/// The angle of the record, and the angle one tick later.
fn record_angles(facts: &ArmFacts) -> (f32, f32) {
    let part = |elapsed: u32, ticks: u32| (elapsed as f32 / ticks.max(1) as f32).min(1.0) * PI;
    match facts.phase {
        ArmPhase::AtSource => (0.0, 0.0),
        ArmPhase::ToDestination => (
            part(facts.elapsed, facts.swing_ticks),
            part(facts.elapsed + 1, facts.swing_ticks),
        ),
        ArmPhase::AtDestination => (PI, PI),
        ArmPhase::Returning => (
            PI - part(facts.elapsed, facts.return_ticks),
            PI - part(facts.elapsed + 1, facts.return_ticks),
        ),
    }
}

impl Arms {
    pub fn poses(&self) -> &[ArmPose] {
        &self.poses
    }
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The turn of the arm `unit` from its facing, when the view follows it.
    pub fn turn_of(&self, unit: u32) -> Option<f32> {
        self.angles.get(&unit).map(|angle| PI - angle)
    }

    /// Forget all: there is no replica.
    pub fn clear(&mut self) {
        if self.poses.is_empty() && self.angles.is_empty() {
            return;
        }
        *self = Self {
            version: self.version + 1,
            ..Self::default()
        };
    }

    /// Take the facts of this frame. `seconds` of the frame clock went by since the last call.
    pub fn update(&mut self, arms: &[ArmFacts], seconds: f32, tick_hz: u16) {
        let tick_secs = 1.0 / f32::from(tick_hz.max(1));
        let mut angles = HashMap::with_capacity(arms.len());
        let mut poses = Vec::with_capacity(arms.len());
        for facts in arms {
            let (now, next) = record_angles(facts);
            let angle = match self.angles.get(&facts.unit) {
                // A new arm is where its record says.
                None => now,
                Some(&shown) => {
                    let ticks = if next >= shown {
                        facts.swing_ticks
                    } else {
                        facts.return_ticks
                    };
                    let step = PI / (ticks.max(1) as f32 * tick_secs) * seconds.max(0.0);
                    shown + (next - shown).clamp(-step, step)
                }
            };
            angles.insert(facts.unit, angle);
            let (sin, cos) = angle.sin_cos();
            // The hand goes from behind the arm over its left side to the front. The play camera shows
            // +y of the map towards the viewer, so the left of `dir` on the screen is (dir.y, -dir.x).
            let towards = Vec2::new(facts.dir.y, -facts.dir.x) * sin - facts.dir * cos;
            let carries = matches!(
                facts.phase,
                ArmPhase::ToDestination | ArmPhase::AtDestination
            );
            poses.push(ArmPose {
                unit: facts.unit,
                at: facts.at,
                body_top: facts.body_top,
                hand: facts.at + towards * facts.reach,
                hand_top: facts.source_top
                    + (facts.destination_top - facts.source_top) * (angle / PI)
                    + SWING_LIFT * facts.reach * sin,
                yaw: towards.x.atan2(towards.y),
                turn: PI - angle,
                reach: facts.reach,
                held: facts.held.filter(|_| carries),
            });
        }
        self.angles = angles;
        if self.poses != poses {
            self.poses = poses;
            self.version += 1;
        }
    }

    /// The item in the hand of each arm that carries one.
    pub fn carried(&self) -> Vec<ItemPose> {
        self.poses
            .iter()
            .filter_map(|pose| {
                Some(ItemPose {
                    item: pose.held?,
                    piece: pose.unit,
                    at: pose.hand,
                    yaw: pose.yaw,
                    top: pose.hand_top,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An arm at (10, 10) that faces +x, with a reach of 1, a swing of 5 ticks and a return of 4.
    fn facts(phase: ArmPhase, elapsed: u32) -> ArmFacts {
        ArmFacts {
            unit: 7,
            at: Vec2::new(10.0, 10.0),
            dir: Vec2::X,
            reach: 1.0,
            phase,
            elapsed,
            swing_ticks: 5,
            return_ticks: 4,
            body_top: 0.7,
            source_top: 0.25,
            destination_top: 0.5,
            held: Some(3),
        }
    }

    fn near(a: Vec2, b: Vec2) -> bool {
        a.distance(b) < 1.0e-5
    }

    /// The rule of the simulation: a duration is rounded up to whole ticks.
    #[test]
    fn a_duration_is_rounded_up_to_whole_ticks() {
        assert_eq!(duration_ticks(250, 20), 5);
        assert_eq!(duration_ticks(251, 20), 6);
        assert_eq!(duration_ticks(1, 20), 1);
        assert_eq!(duration_ticks(0, 20), 1);
    }

    /// The hand is behind the arm at the source and in front of it at the destination, and it turns
    /// over the left side. Red when the two ends are exchanged, or when the hand goes over the right.
    #[test]
    fn the_hand_goes_from_the_source_over_the_left_side_to_the_destination() {
        let mut arms = Arms::default();
        arms.update(&[facts(ArmPhase::AtSource, 0)], 0.0, 20);
        let pose = arms.poses()[0];
        assert!(near(pose.hand, Vec2::new(9.0, 10.0)), "{pose:?}");
        assert_eq!(pose.held, None, "an arm at its source carries nothing");
        assert!((pose.hand_top - 0.25).abs() < 1.0e-6);
        assert!((pose.turn - PI).abs() < 1.0e-6);

        // A new arm in the middle of its swing: the facing is +x, so its left side is -y.
        let mut arms = Arms::default();
        arms.update(&[facts(ArmPhase::ToDestination, 0)], 0.0, 20);
        assert!(near(arms.poses()[0].hand, Vec2::new(9.0, 10.0)));
        let mut arms = Arms::default();
        let mut half = facts(ArmPhase::ToDestination, 2);
        half.swing_ticks = 4;
        arms.update(&[half], 0.0, 20);
        let pose = arms.poses()[0];
        assert!(near(pose.hand, Vec2::new(10.0, 9.0)), "{pose:?}");
        assert_eq!(pose.held, Some(3));
        // Half way between the two ends, plus the lift of the swing.
        assert!(
            (pose.hand_top - (0.375 + SWING_LIFT)).abs() < 1.0e-5,
            "{pose:?}"
        );

        let mut arms = Arms::default();
        arms.update(&[facts(ArmPhase::AtDestination, 0)], 0.0, 20);
        let pose = arms.poses()[0];
        assert!(near(pose.hand, Vec2::new(11.0, 10.0)), "{pose:?}");
        assert_eq!(pose.held, Some(3));
        assert!((pose.hand_top - 0.5).abs() < 1.0e-5);
        assert!(pose.turn.abs() < 1.0e-6);
        assert_eq!(
            arms.carried(),
            vec![ItemPose {
                item: 3,
                piece: 7,
                at: pose.hand,
                yaw: pose.yaw,
                top: pose.hand_top,
            }]
        );
        // The return starts at the destination with an empty hand.
        let mut arms = Arms::default();
        arms.update(&[facts(ArmPhase::Returning, 0)], 0.0, 20);
        let pose = arms.poses()[0];
        assert!(near(pose.hand, Vec2::new(11.0, 10.0)), "{pose:?}");
        assert_eq!(pose.held, None);
        assert!(arms.carried().is_empty());
    }

    /// The whole cycle at 60 frames for each second and 20 ticks for each second: the hand never
    /// jumps (the step of one frame is the speed of the stage at most), it is never more than one
    /// tick behind the record, and it is at each end when the record is there. Red when the hand
    /// takes the angle of the record at once (a jump at each tick), and when it does not move
    /// between two ticks.
    #[test]
    fn the_hand_turns_at_the_speed_of_the_stage_with_no_jump() {
        let mut arms = Arms::default();
        let mut records = vec![facts(ArmPhase::AtSource, 0)];
        records.extend((0..5).map(|tick| facts(ArmPhase::ToDestination, tick)));
        records.extend((0..4).map(|tick| facts(ArmPhase::Returning, tick)));
        records.push(facts(ArmPhase::AtSource, 0));
        records.push(facts(ArmPhase::AtSource, 0));
        let frame = 1.0 / 60.0;
        let mut angle_before = 0.0f32;
        let mut moved_between_ticks = false;
        for (index, record) in records.iter().enumerate() {
            for sub in 0..3 {
                arms.update(std::slice::from_ref(record), frame, 20);
                let angle = PI - arms.turn_of(7).unwrap();
                let (now, next) = record_angles(record);
                let fastest = PI / (4.0 / 20.0) * frame;
                assert!(
                    (angle - angle_before).abs() <= fastest + 1.0e-5,
                    "record {index}, frame {sub}: {angle_before} to {angle}"
                );
                let one_tick = PI / 4.0;
                assert!(
                    (angle - now).abs() <= one_tick + 1.0e-4
                        && (angle - next).abs() <= one_tick + 1.0e-4,
                    "record {index}, frame {sub}: {angle} against {now} and {next}"
                );
                moved_between_ticks |= sub > 0 && angle != angle_before;
                angle_before = angle;
            }
        }
        assert!(moved_between_ticks, "the hand moves between two ticks");
        assert!(
            angle_before.abs() < 1.0e-4,
            "the hand is back at the source"
        );
    }

    /// The model of an arm turns with the hand. The body of an arm with no model stays, and a unit
    /// that is not an arm stays. Red when the body of an arm with no model turns, and when a model
    /// does not turn.
    #[test]
    fn only_an_arm_with_a_model_turns_with_its_hand() {
        let facing = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let turn = Some(std::f32::consts::FRAC_PI_2);
        assert_eq!(body_rotation(facing, turn, false), facing);
        assert_eq!(body_rotation(facing, None, true), facing);
        // The front of the model (+z at no rotation) points along the facing (+x) at no turn, and a
        // quarter turn later at a turn of a quarter.
        let front = body_rotation(facing, turn, true) * Vec3::Z;
        assert!((front - Vec3::NEG_Z).length() < 1.0e-5, "{front}");
        let front = body_rotation(facing, Some(0.0), true) * Vec3::Z;
        assert!((front - Vec3::X).length() < 1.0e-5, "{front}");
    }

    /// An arm with no record in this frame goes out of the view.
    #[test]
    fn an_arm_with_no_record_goes_out_of_the_view() {
        let mut arms = Arms::default();
        arms.update(&[facts(ArmPhase::AtDestination, 0)], 0.0, 20);
        let version = arms.version();
        arms.update(&[], 0.1, 20);
        assert!(arms.poses().is_empty());
        assert_eq!(arms.turn_of(7), None);
        assert!(arms.version() > version);
        arms.clear();
        assert!(arms.carried().is_empty());
    }
}
