//! A queued building shows at its spot from the moment the server accepts the order, not when its site
//! starts (API 0.2.33 lane place3). The held orders of the own constructors come with the replica
//! (`Replica::construction_queues`, owner only): a translucent blue model of the building and a
//! dashed ring stand at each held spot until the site starts, or the order is gone. The look differs
//! from the green and the red of the placement ghost. How shipped games do it: StarCraft II shows a
//! queued building as a blueprint at its spot; Age of Empires II and Command & Conquer put the
//! foundation on the map at once.

use super::*;
use crate::models::{PropModelWant, PropModelWants};

/// The tint of the model of a queued building: a pale blue, more clear than the placement ghost.
pub(super) const QUEUED_TINT: Color = Color::srgba(0.55, 0.72, 1.0, 0.34);
/// The colour of the dashed ring of a queued building.
const QUEUED_RING: Color = Color::srgb(0.62, 0.8, 1.0);

/// The key of the model of a queued building in `PropModelWants`: the bit 41, the constructor and the
/// place in its queue. A site model has the unit id, a wreck the bit 40, the placement ghost the
/// top of the range, so the four cannot meet.
pub(super) fn queued_key(constructor: u32, index: usize) -> u64 {
    (1 << 41) | (u64::from(constructor) << 8) | (index as u64 & 0xff)
}

/// `Update`, after `sync_props` and before `sync_prop_models`: put the model of each held order into
/// the list of the prop models.
pub(super) fn sync_queued_models(
    state: Res<ReplicaState>,
    acquired: Option<Res<crate::join::AcquiredPackages>>,
    model_state: Option<Res<crate::models::ModelState>>,
    wants: Option<ResMut<PropModelWants>>,
) {
    let (Some(replica), Some(acquired), Some(model_state), Some(mut wants)) =
        (state.replica.as_ref(), acquired, model_state, wants)
    else {
        return;
    };
    for (constructor, orders) in replica.construction_queues() {
        for (index, held) in orders.iter().enumerate() {
            let Some(model) = placement::recipe_model(
                &held.content,
                &acquired.0.content.catalog,
                &acquired.0.presentation.model_visuals,
            )
            .filter(|model| model_state.has_template(&model.asset)) else {
                continue;
            };
            let at = Pos {
                x: held.point.x,
                y: held.point.y,
            };
            wants.0.push(PropModelWant {
                key: queued_key(constructor, index),
                asset: model.asset.clone(),
                at: Vec3::new(
                    at.x,
                    crate::terrain::render::marker_height(replica.terrain.as_ref(), at)
                        .unwrap_or(0.0),
                    at.y,
                ),
                yaw_deg: model.yaw_deg,
                scale: model.scale,
                lift: model.lift,
                sink: 0.0,
                tint: Some(QUEUED_TINT),
            });
        }
    }
}

/// The segments of a dashed ring on the ground: `dashes` arcs with a gap of the same length.
pub(super) fn dashed_ring(
    centre: Vec2,
    height: f32,
    radius: f32,
    dashes: u32,
) -> Vec<(Vec3, Vec3)> {
    let steps_per_dash = 3;
    let steps = dashes * 2 * steps_per_dash;
    let point = |step: u32| {
        let angle = step as f32 / steps as f32 * std::f32::consts::TAU;
        Vec3::new(
            centre.x + radius * angle.cos(),
            height,
            centre.y + radius * angle.sin(),
        )
    };
    (0..steps)
        .filter(|step| (step / steps_per_dash) % 2 == 0)
        .map(|step| (point(step), point(step + 1)))
        .collect()
}

/// The dashed ring of each held order, at the radius of the footprint of its building.
pub(super) fn draw_rings(
    gizmos: &mut Gizmos<OrderMarkerGizmoConfigGroup>,
    replica: &crate::replica::Replica,
    catalog: &turts_mod_api::ContentCatalog,
) {
    for (_, orders) in replica.construction_queues() {
        for held in orders {
            let Some(output) = ContentId::parse(&held.content)
                .ok()
                .and_then(|recipe| catalog.production.get(&recipe))
                .and_then(|recipe| catalog.units.get(&recipe.output_unit))
            else {
                continue;
            };
            let turts_mod_api::Footprint::Circle { radius } = output.footprint;
            let at = Pos {
                x: held.point.x,
                y: held.point.y,
            };
            let height = crate::terrain::render::marker_height(replica.terrain.as_ref(), at)
                .unwrap_or(0.0)
                + 0.08;
            for (from, to) in dashed_ring(Vec2::new(at.x, at.y), height, radius, 12) {
                gizmos.line(from, to, QUEUED_RING);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red when two queued buildings of a constructor share a key (the second would not draw), or when a
    /// queued key can meet the key of a site, a wreck or the placement ghost.
    #[test]
    fn the_keys_of_queued_buildings_are_apart_from_every_other_prop_key() {
        let keys: std::collections::BTreeSet<u64> = (0..4)
            .flat_map(|constructor| (0..4).map(move |index| queued_key(constructor, index)))
            .collect();
        assert_eq!(keys.len(), 16);
        for key in keys {
            assert!(key >> 41 == 1, "bit 41, and no wreck bit: {key:x}");
            assert_ne!(key, u64::MAX - 7, "not the key of the placement ghost");
        }
        assert_ne!(queued_key(u32::MAX, 255), queued_key(u32::MAX, 254));
        assert!(
            queued_key(u32::MAX, 255) < 1 << 42,
            "no overlap with the top range"
        );
    }

    /// Red when the ring is a closed circle (no gap), or the dashes are not about half the circle.
    #[test]
    fn a_queued_ring_is_dashed() {
        let segments = dashed_ring(Vec2::new(10.0, 10.0), 0.0, 3.0, 12);
        assert_eq!(segments.len(), 12 * 3);
        for (from, to) in &segments {
            assert!((from.x - 10.0).hypot(from.z - 10.0) - 3.0 < 1e-4);
            assert!(from.distance(*to) < 3.0 * 0.5);
        }
        // The gaps: the end of one dash is not the start of the next.
        let joined = segments
            .windows(2)
            .filter(|pair| pair[0].1.distance(pair[1].0) < 1e-4)
            .count();
        assert_eq!(joined, 12 * 2, "two joins in each dash of three segments");
    }

    /// The look of a queued building differs from the placement ghost in colour and in clearness.
    #[test]
    fn the_queued_tint_is_not_the_green_or_the_red_of_the_placement_ghost() {
        let queued = QUEUED_TINT.to_srgba();
        let style = placement::Style::default();
        for ghost in [style.valid(), style.invalid()] {
            let ghost = ghost.to_srgba();
            assert!(
                (queued.red - ghost.red).abs()
                    + (queued.green - ghost.green).abs()
                    + (queued.blue - ghost.blue).abs()
                    > 0.5,
                "the colours are apart"
            );
        }
        assert!(
            queued.blue > queued.red && queued.blue > queued.green,
            "blue"
        );
        assert!(queued.alpha < 0.55, "clearer than the ghost");
    }
}
