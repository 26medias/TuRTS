//! The queued point targets of the selected own units, and the rally line of a selected producer.

use super::*;
use crate::{present::PresentedUnit, replica::Replica};

/// The line to a rally point (API 0.2.4, row H11, `world.rally`). With no `world.rally` the line is
/// the amber of the engine, one pixel wide. Industry: StarCraft II, Age of Empires II and
/// Warcraft III draw a line and a flag from the selected producer to its rally point.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RallyStyle {
    colour: Color,
    width: f32,
}

impl Default for RallyStyle {
    fn default() -> Self {
        Self {
            colour: Color::srgb(0.95, 0.85, 0.25),
            width: 1.0,
        }
    }
}

impl RallyStyle {
    pub(super) fn from_world(world: Option<&turts_mod_api::WorldStyle>) -> Self {
        world
            .and_then(|world| world.rally.as_ref())
            .map_or_else(Self::default, |line| Self {
                colour: parse_hex(&line.colour),
                width: line.width,
            })
    }
}

/// The segments of the rally line and its flag, from the producer to the foot of the flag. A gizmo
/// line has one width for the whole group, so a wider line is drawn as up to four lines side by
/// side (`width` in pixels, about one line for each pixel). The flag is a pole and a pennant.
pub(super) fn rally_segments(from: Vec3, foot: Vec3, style: &RallyStyle) -> Vec<(Vec3, Vec3)> {
    let lines = style.width.round().clamp(1.0, 4.0) as u32;
    let direction = (foot - from).with_y(0.0).normalize_or_zero();
    let side = Vec3::new(-direction.z, 0.0, direction.x);
    let mut segments = (0..lines)
        .map(|index| {
            let shift = side * ((index as f32 - (lines - 1) as f32 / 2.0) * 0.07);
            (from + shift, foot + shift)
        })
        .collect::<Vec<_>>();
    let tip = foot + Vec3::Y * 1.2;
    segments.push((foot, tip));
    segments.push((tip, tip + Vec3::new(0.55, -0.2, 0.0)));
    segments.push((tip + Vec3::new(0.55, -0.2, 0.0), tip - Vec3::Y * 0.4));
    segments
}

/// Selected own units show queued point targets in queue order.
pub(super) fn draw_queued_targets(
    gizmos: &mut Gizmos,
    selected: &SelectionFeed,
    replica: &Replica,
    presented_by_id: &HashMap<u32, &PresentedUnit>,
    local_slot: u8,
    rally: &RallyStyle,
) {
    for unit_id in &selected.0 {
        let Some(record) = replica.unit_orders.get(unit_id) else {
            continue;
        };
        let Some(unit) = presented_by_id.get(unit_id) else {
            continue;
        };
        if replica
            .units
            .get(unit_id)
            .is_none_or(|unit| unit.owner_slot != local_slot)
        {
            continue;
        }
        let mut previous = Vec3::new(
            unit.pos.x,
            0.04 + crate::terrain::render::live_height_at(
                replica.terrain.as_ref(),
                unit.unit_id,
                unit.pos.x,
                unit.pos.y,
            )
            .unwrap_or(0.),
            unit.pos.y,
        );
        if let Some(turts_net_protocol::RallyTarget::Point(Pos { x, y })) = record.rally {
            let foot = Vec3::new(
                x,
                0.06 + crate::terrain::render::marker_height(
                    replica.terrain.as_ref(),
                    Pos { x, y },
                )
                .unwrap_or(0.),
                y,
            );
            for (start, end) in rally_segments(previous, foot, rally) {
                gizmos.line(start, end, rally.colour);
            }
        }

        for order in record.current.iter().chain(record.queued.iter()) {
            if let OrderTarget::Point(Pos { x, y }) = &order.target {
                let next = Vec3::new(
                    *x,
                    0.04 + crate::terrain::render::marker_height(
                        replica.terrain.as_ref(),
                        Pos { x: *x, y: *y },
                    )
                    .unwrap_or(0.),
                    *y,
                );
                gizmos.line(previous, next, Color::srgb(0.9, 0.9, 0.85));
                previous = next;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(rally: &str) -> turts_mod_api::WorldStyle {
        ron::from_str(&format!(
            r##"(ground: "#000000", grid: "#000000", selection: "#ffffff", health: "#00ff00", range: "#ffffff", show_range: false,
                tooltip: (background: "#000000", colour: "#ffffff", font: None, size: 14),
                health_bar: (width: 40, height: 5, background: "#000000", health: "#00ff00"){rally})"##
        ))
        .expect("world style parses")
    }

    /// Red when the style ignores `world.rally` (the line keeps the amber of the engine).
    #[test]
    fn the_rally_style_follows_the_world_block_of_the_interface() {
        let styled = world(r##", rally: Some((colour: "#ff00ff", width: 3.0))"##);
        let style = RallyStyle::from_world(Some(&styled));
        assert_eq!(style.colour, Color::srgb(1.0, 0.0, 1.0));
        assert_eq!(style.width, 3.0);
        assert_eq!(
            RallyStyle::from_world(Some(&world(""))),
            RallyStyle::default(),
            "no world.rally: the engine style"
        );
        assert_eq!(RallyStyle::from_world(None), RallyStyle::default());
    }

    /// Red when the width is ignored (always one line) or when the flag is missing.
    #[test]
    fn a_wider_rally_line_is_drawn_as_more_lines_and_the_flag_stays() {
        let from = Vec3::new(0.0, 0.0, 0.0);
        let foot = Vec3::new(10.0, 0.0, 0.0);
        let mut style = RallyStyle::default();
        assert_eq!(rally_segments(from, foot, &style).len(), 1 + 3);
        style.width = 3.0;
        let segments = rally_segments(from, foot, &style);
        assert_eq!(segments.len(), 3 + 3);
        assert_eq!(segments[0].0.z, -0.07, "the lines lie side by side");
        assert_eq!(segments[2].0.z, 0.07);
        style.width = 40.0;
        assert_eq!(
            rally_segments(from, foot, &style).len(),
            4 + 3,
            "at most 4 lines"
        );
        // The flag stands on the foot.
        assert_eq!(segments[3], (foot, foot + Vec3::Y * 1.2));
    }
}
