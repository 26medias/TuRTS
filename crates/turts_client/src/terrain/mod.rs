//! Permitted terrain presentation. Private geological columns and seeds have no client type.
//!
//! Implementation in progress. Runtime behavior is unverified until the shared build window.
pub(crate) mod advice;
pub(crate) mod authority;
pub(crate) mod cliff;
pub mod mesh;
pub(crate) mod present;
pub mod ramp;
pub(crate) mod render;
pub mod store;

/// Bevy and the pure input core use the identical plateau/wall ray contract.
pub(crate) fn ray_hit(
    terrain: &store::PermittedTerrain,
    ray: bevy::prelude::Ray3d,
) -> Option<turts_rules::terrain::geometry::RayHit> {
    use turts_rules::terrain::geometry::{Budget, Point3, Ray};
    // API 0.2.38: the hit is on the surface that is drawn (the slope of a ramp), not on the flat cell.
    ramp::ray_hit_drawn(
        terrain.geometry.as_ref(),
        Ray {
            origin: Point3 {
                x: f64::from(ray.origin.x),
                y: f64::from(ray.origin.z),
                z: f64::from(ray.origin.y),
            },
            direction: Point3 {
                x: f64::from(ray.direction.x),
                y: f64::from(ray.direction.z),
                z: f64::from(ray.direction.y),
            },
        },
        &mut Budget::new(8_388_608),
    )
    .ok()?
}

/// The terrain under a building footprint of radius `radius` at `point`: the height of its foundation, or
/// the key of the refusal. The one source of the ghost (`WorldView::terrain_foundation`) and of the map of
/// the legal ground (the placement overlay), so the picture cannot disagree with the ghost.
/// `current(cell)` says whether the player sees the cell now: an unseen cell is `placement_unknown`.
pub(crate) fn foundation(
    view: &store::SurfaceView,
    current: &dyn Fn(turts_mod_api::TerrainCell) -> bool,
    point: bevy::prelude::Vec2,
    radius: f32,
) -> Result<f32, &'static str> {
    use turts_rules::terrain::geometry::{Budget, Cell, Error, Point};
    let support = view.layout.grid.flat_foundation(
        &|cell: Cell| {
            let cell = turts_mod_api::TerrainCell {
                x: cell.x,
                y: cell.y,
            };
            current(cell).then(|| view.elevation(cell)).flatten()
        },
        Point {
            x: f64::from(point.x),
            y: f64::from(point.y),
        },
        f64::from(radius),
        &mut Budget::new(1_048_576),
    );
    support
        .map(|support| support.anchor as f32)
        .map_err(|error| match error {
            Error::Unknown(_) => turts_interaction::placement::GHOST_KEYS[0],
            Error::Step => turts_interaction::placement::GHOST_KEYS[1],
            _ => turts_interaction::placement::GHOST_KEYS[2],
        })
}

/// Whether the terrain cell is observed now, by the fog knowledge of the viewer. With no knowledge every
/// cell counts as observed (a map with no fog).
pub(crate) fn cell_current(
    view: &store::SurfaceView,
    knowledge: Option<&turts_mod_api::KnowledgeSnapshot>,
    cell: turts_mod_api::TerrainCell,
    budget: &mut turts_rules::terrain::geometry::Budget,
) -> bool {
    let Some(knowledge) = knowledge else {
        return true;
    };
    let shape = knowledge.grid;
    let Some(fog) =
        turts_rules::visibility::Grid::checked(shape.size.x, shape.size.y, shape.cell_size)
    else {
        return false;
    };
    view.layout
        .grid
        .cell_observed(
            turts_rules::terrain::geometry::Cell {
                x: cell.x,
                y: cell.y,
            },
            fog,
            budget,
            |index| {
                knowledge
                    .observed
                    .get(index as usize / 8)
                    .is_some_and(|byte| byte & (1 << (index % 8)) != 0)
            },
        )
        .unwrap_or(false)
}

/// An order record may retain an unavailable target, but its public designation
/// must still be bounded and name an actual capability of that owned actor.
pub(crate) fn valid_designation(
    content: &crate::content::ClientContent,
    actor: &str,
    order: &str,
    work: &turts_mod_api::TerrainDesignation,
) -> bool {
    let Some(layout) = content.terrain.as_ref() else {
        return false;
    };
    let Ok(actor) = turts_mod_api::ContentId::parse(actor) else {
        return false;
    };
    let Ok(order) = turts_mod_api::ContentId::parse(order) else {
        return false;
    };
    let Ok(tool) = turts_mod_api::ContentId::parse(&work.tool) else {
        return false;
    };
    let Some(definition) = content.catalog.units.get(&actor) else {
        return false;
    };
    let Some(order) = content.catalog.orders.get(&order) else {
        return false;
    };
    let r = work.cells;
    order.behaviour == turts_mod_api::Behaviour::TerrainWork
        && order.target == turts_mod_api::TargetKind::TerrainDesignation
        && definition.terrain_tools.contains(&tool)
        && content.catalog.terrain_tools.contains_key(&tool)
        && r.min.x < r.max.x
        && r.min.y < r.max.y
        && r.max.x <= layout.grid.columns
        && r.max.y <= layout.grid.rows
        && u64::from(r.max.x - r.min.x) * u64::from(r.max.y - r.min.y) <= 256
        && (layout.grid.floor..=layout.grid.ceiling).contains(&work.target_elevation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::store::{
        Layout, PermittedTerrain,
        tests::{Public, basis},
    };
    use turts_mod_api::{
        ContentId, TerrainCell, TerrainDef, TerrainGenerationDef, TerrainHeightRect, TerrainRect,
    };
    use turts_net_protocol::TerrainSnapshot;

    fn rect(x0: u32, y0: u32, x1: u32, y1: u32, elevation: i32) -> TerrainHeightRect {
        TerrainHeightRect {
            cells: TerrainRect {
                min: TerrainCell { x: x0, y: y0 },
                max: TerrainCell { x: x1, y: y1 },
            },
            elevation,
        }
    }

    /// The terrain of the relief map of the game (128 by 96 cells of 2 m): plateaus, ridges and a bed.
    fn relief_map() -> PermittedTerrain {
        let layout = Layout::new(
            ContentId::parse("test:map").unwrap(),
            &TerrainDef {
                length_scale: 1000,
                cell_width: 2000,
                elevation_step: 1000,
                columns: 128,
                rows: 96,
                chunk_width: 16,
                initial_elevation: 0,
                initial_heights: vec![
                    rect(0, 29, 31, 67, 2),
                    rect(97, 29, 128, 67, 2),
                    rect(31, 44, 34, 52, 1),
                    rect(42, 8, 48, 28, 3),
                    rect(80, 68, 86, 88, 3),
                    rect(60, 10, 68, 44, -2),
                ],
                floor: -4,
                ceiling: 6,
                generation: TerrainGenerationDef::Version1 { bands: vec![] },
            },
        )
        .unwrap();
        PermittedTerrain::stage_snapshot(
            std::sync::Arc::new(layout),
            &basis(1),
            &["test:soil".into()],
            &TerrainSnapshot {
                materials: vec!["test:soil".into()],
                ..Default::default()
            },
            &Public,
            None,
        )
        .unwrap()
    }

    /// The footprint of a building over a height step is `placement_nonflat`, one on flat ground has a
    /// foundation, and an unseen cell is `placement_unknown`. Red when the key of a step is another one (the
    /// pointer would say "Order unavailable"), or when a footprint over a step is accepted. It also prints
    /// the cost of the map of the legal ground (one call for each metre of a 256 by 192 m map).
    #[test]
    fn the_foundation_gives_the_key_of_the_cause_and_costs_little() {
        let terrain = relief_map();
        let view = &terrain.geometry;
        // The plateau (2 m) is x below 62 m, and the first ridge is x from 84 m to 96 m, z from 16 m to 56 m.
        assert_eq!(
            foundation(view, &|_| true, bevy::math::Vec2::new(20.0, 96.0), 4.5),
            Ok(2.0)
        );
        assert_eq!(
            foundation(view, &|_| true, bevy::math::Vec2::new(60.0, 100.0), 4.5),
            Err("placement_nonflat"),
            "the footprint reaches the ramp (1 m) from the plateau"
        );
        assert_eq!(
            foundation(
                view,
                &|cell| cell.x < 38,
                bevy::math::Vec2::new(78.0, 100.0),
                1.0
            ),
            Err("placement_unknown")
        );
        let started = std::time::Instant::now();
        let mut keys = std::collections::BTreeMap::<&str, u32>::new();
        for y in 0..192 {
            for x in 0..256 {
                let point = bevy::math::Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let key = match foundation(view, &|_| true, point, 4.5) {
                    Ok(_) => "flat",
                    Err(key) => key,
                };
                *keys.entry(key).or_default() += 1;
            }
        }
        println!(
            "foundation: 49152 calls in {:?} {keys:?}",
            started.elapsed()
        );
        assert!(
            keys["flat"] > 10_000 && keys["placement_nonflat"] > 1_000,
            "{keys:?}"
        );
    }
}
