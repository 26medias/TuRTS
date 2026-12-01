//! Local chunk meshes use only the activated permitted store and verified public appearance.
use super::{mesh, store::PermittedTerrain};
use crate::{
    ground::{GroundMaterial, OverlaySource},
    ingest::ReplicaState,
    join::AcquiredPackages,
    models::GroundSurface,
};
use bevy::prelude::*;
use std::collections::BTreeMap;
use turts_mod_api::{ContentId, TerrainCell};

/// The setup plane keeps the shared authored material/texture sources for chunks.
#[derive(Component)]
pub(crate) struct MaterialSource;
#[derive(Component)]
pub(crate) struct TerrainTile;
/// The wall faces of a tile (API 0.2.37). The walls are a separate entity so that they can have their
/// own material.
#[derive(Component)]
pub(crate) struct TerrainWall;
/// API 0.2.37: the own material of the cliff walls, and how they look. Present when the map names a
/// `ground.cliff`, or has ground layers (the layers use world X and Z, so on a wall they would smear).
/// With no `CliffLook` the walls keep the material of the cell tops, as before.
#[derive(Resource, Clone)]
pub(crate) struct CliffLook {
    pub material: Handle<GroundMaterial>,
    pub tile_size: f32,
    pub foot_shade: f32,
    pub foot_height: f32,
}
#[derive(Resource, Default)]
pub(crate) struct ChunkRender {
    identity: Option<(u64, ContentId)>,
    tiles: BTreeMap<(TerrainCell, TerrainCell), Tile>,
    pub rebuilt_tiles: u64,
}
struct Tile {
    entity: Entity,
    mesh: Handle<Mesh>,
    walls: Option<(Entity, Handle<Mesh>)>,
    revision: u64,
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn sync(
    mut commands: Commands,
    state: Res<ReplicaState>,
    acquired: Option<Res<AcquiredPackages>>,
    mut renderer: ResMut<ChunkRender>,
    mut meshes: ResMut<Assets<Mesh>>,
    cliff: Option<Res<CliffLook>>,
    sources: Query<
        (
            &GroundSurface,
            Option<&MeshMaterial3d<StandardMaterial>>,
            Option<&MeshMaterial3d<GroundMaterial>>,
            Option<&OverlaySource>,
        ),
        With<MaterialSource>,
    >,
) {
    let terrain = state
        .replica
        .as_ref()
        .and_then(|replica| replica.terrain.as_ref());
    let identity = terrain.map(|terrain| (terrain.basis.match_id, terrain.basis.map.clone()));
    if renderer.identity != identity {
        for tile in std::mem::take(&mut renderer.tiles).into_values() {
            commands.entity(tile.entity).despawn();
            meshes.remove(tile.mesh.id());
            if let Some((entity, mesh)) = tile.walls {
                commands.entity(entity).despawn();
                meshes.remove(mesh.id());
            }
        }
        renderer.identity = identity;
    }
    let (Some(terrain), Some(acquired), Some((source, standard, layered, overlay))) =
        (terrain, acquired, sources.iter().next())
    else {
        return;
    };
    let colors = terrain
        .materials
        .iter()
        .map(|id| {
            ContentId::parse(id)
                .ok()
                .and_then(|id| acquired.0.content.catalog.terrain_materials.get(&id))
                .and_then(|material| {
                    crate::widgets::primitives::parse_colour(&material.surface_color)
                })
                .unwrap_or(Color::WHITE)
                .to_linear()
                .to_vec4()
                .to_array()
        })
        .collect::<Vec<_>>();
    let initial = if acquired.0.presentation.ground.is_some() {
        [1., 1., 1., 1.]
    } else {
        Color::srgb(0.25, 0.4, 0.25)
            .to_linear()
            .to_vec4()
            .to_array()
    };
    let tile_size = acquired
        .0
        .presentation
        .ground
        .as_ref()
        .map_or(1., |ground| ground.tile_size);
    let walls = cliff.as_deref().map_or(
        mesh::WallLook {
            tile_size,
            own_material: false,
            foot_shade: 0.,
            foot_height: 1.,
            rim_shade: 0.,
            rim_height: 1.,
            skirt_per_height: 0.,
            skirt_cap: 0.,
            top_jitter: 0.,
        },
        |cliff| mesh::WallLook {
            tile_size: cliff.tile_size,
            own_material: true,
            foot_shade: cliff.foot_shade,
            foot_height: cliff.foot_height,
            rim_shade: mesh::WallLook::RIM_SHADE,
            rim_height: mesh::WallLook::RIM_HEIGHT,
            skirt_per_height: mesh::WallLook::SKIRT_PER_HEIGHT,
            skirt_cap: mesh::WallLook::SKIRT_CAP,
            top_jitter: mesh::WallLook::TOP_JITTER,
        },
    );
    for y in 0..terrain.layout.chunk_rows() {
        for x in 0..terrain.layout.chunk_columns() {
            let chunk = TerrainCell { x, y };
            let revision = terrain.revision(chunk);
            for rect in mesh::tiles(&terrain.layout, chunk) {
                let key = (chunk, rect.min);
                if renderer
                    .tiles
                    .get(&key)
                    .is_some_and(|tile| tile.revision == revision)
                {
                    continue;
                }
                let Some(built) = mesh::build(terrain, rect, &colors, initial, tile_size, walls)
                else {
                    continue;
                };
                let mesh::Tile {
                    tops,
                    walls: wall_mesh,
                } = built;
                if let Some(tile) = renderer.tiles.get_mut(&key) {
                    if let Some(mut current) = meshes.get_mut(tile.mesh.id()) {
                        *current = tops;
                    } else {
                        let mesh = meshes.add(tops);
                        commands.entity(tile.entity).insert(Mesh3d(mesh.clone()));
                        tile.mesh = mesh;
                    }
                    match (tile.walls.take(), wall_mesh) {
                        (Some((entity, handle)), Some(next)) => {
                            if let Some(mut current) = meshes.get_mut(handle.id()) {
                                *current = next;
                                tile.walls = Some((entity, handle));
                            } else {
                                let mesh = meshes.add(next);
                                commands.entity(entity).insert(Mesh3d(mesh.clone()));
                                tile.walls = Some((entity, mesh));
                            }
                        }
                        (Some((entity, handle)), None) => {
                            commands.entity(entity).despawn();
                            meshes.remove(handle.id());
                        }
                        (None, Some(next)) => {
                            let mesh = meshes.add(next);
                            let entity = spawn_wall(
                                &mut commands,
                                mesh.clone(),
                                cliff.as_deref(),
                                (source, standard, layered, overlay),
                            );
                            tile.walls = Some((entity, mesh));
                        }
                        (None, None) => {}
                    }
                    tile.revision = revision;
                } else {
                    let mesh = meshes.add(tops);
                    let mut entity = commands.spawn((
                        TerrainTile,
                        Mesh3d(mesh.clone()),
                        Transform::default(),
                        GroundSurface {
                            base: source.base.clone(),
                            normal: source.normal.clone(),
                        },
                    ));
                    if let Some(material) = standard {
                        entity.insert(MeshMaterial3d(material.0.clone()));
                    }
                    if let Some(material) = layered {
                        entity.insert(MeshMaterial3d(material.0.clone()));
                    }
                    if let Some(overlay) = overlay {
                        entity.insert(OverlaySource(overlay.0.clone()));
                    }
                    let entity = entity.id();
                    let walls = wall_mesh.map(|next| {
                        let mesh = meshes.add(next);
                        let wall = spawn_wall(
                            &mut commands,
                            mesh.clone(),
                            cliff.as_deref(),
                            (source, standard, layered, overlay),
                        );
                        (wall, mesh)
                    });
                    renderer.tiles.insert(
                        key,
                        Tile {
                            entity,
                            mesh,
                            walls,
                            revision,
                        },
                    );
                }
                renderer.rebuilt_tiles = renderer.rebuilt_tiles.saturating_add(1);
            }
        }
    }
}

type WallSource<'a> = (
    &'a GroundSurface,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a MeshMaterial3d<GroundMaterial>>,
    Option<&'a OverlaySource>,
);

/// The wall entity of a tile: the own cliff material when the map has one, else the material of the
/// cell tops (the old look).
fn spawn_wall(
    commands: &mut Commands,
    mesh: Handle<Mesh>,
    cliff: Option<&CliffLook>,
    (source, standard, layered, overlay): WallSource,
) -> Entity {
    let mut entity = commands.spawn((TerrainWall, Mesh3d(mesh), Transform::default()));
    if let Some(cliff) = cliff {
        entity.insert(MeshMaterial3d(cliff.material.clone()));
    } else {
        entity.insert(GroundSurface {
            base: source.base.clone(),
            normal: source.normal.clone(),
        });
        if let Some(material) = standard {
            entity.insert(MeshMaterial3d(material.0.clone()));
        }
        if let Some(material) = layered {
            entity.insert(MeshMaterial3d(material.0.clone()));
        }
        if let Some(overlay) = overlay {
            entity.insert(OverlaySource(overlay.0.clone()));
        }
    }
    entity.id()
}

/// A live body is grounded only by its authorized contact record, including sites.
/// It cannot infer an edited hidden height from the public initial surface.
pub(crate) fn live_height(terrain: Option<&PermittedTerrain>, unit: u32) -> Option<f32> {
    match terrain {
        None => Some(0.),
        Some(terrain) => terrain
            .anchors
            .get(&unit)
            .filter(|anchor| anchor.current)
            .map(|anchor| terrain.layout.elevation_height(anchor.elevation)),
    }
}

/// The same as [`live_height`], for a body at the plan point (`x`, `z`). On and next to a ramp (API 0.2.37)
/// the body stands on the slope, not on the step of its cell. The record of contact still decides whether
/// the body touches the ground at all.
pub(crate) fn live_height_at(
    terrain: Option<&PermittedTerrain>,
    unit: u32,
    x: f32,
    z: f32,
) -> Option<f32> {
    let step = live_height(terrain, unit)?;
    let Some(terrain) = terrain else {
        return Some(step);
    };
    if terrain.layout.ramps.is_empty() || !(x >= 0. && z >= 0.) {
        return Some(step);
    }
    let width = terrain.layout.cell_width();
    let cell = TerrainCell {
        x: (x / width) as u32,
        y: (z / width) as u32,
    };
    // The record of contact is made at the tick of the server, and the body is drawn between two ticks,
    // so the record can still hold the step of the cell that the body has just left. Near a ramp the
    // height therefore comes from the surface under the drawn position, which is the same on both
    // sides of the edge of the ramp: the body never jumps one step there. A cell that the player does not
    // see now keeps the step of its record.
    let near_ramp = terrain.layout.ramps.iter().any(|ramp| {
        cell.x + 1 >= ramp.min.x
            && cell.x <= ramp.max.x
            && cell.y + 1 >= ramp.min.y
            && cell.y <= ramp.max.y
    });
    let current = terrain.surfaces.get(&cell).is_none_or(|row| row.current);
    if !near_ramp || !current {
        return Some(step);
    }
    // A height more than two steps from the record is not a lag but a wrong surface: keep the record.
    let limit = terrain.layout.elevation_height(2).abs();
    Some(
        terrain
            .geometry
            .height_at(x, z)
            .filter(|height| (height - step).abs() <= limit)
            .unwrap_or(step),
    )
}

/// API 0.2.38: the turn (pitch and roll) that lays a flat thing of footprint radius `radius` (a selection ring)
/// on the surface under the plan point (`x`, `z`): the identity on flat ground and on a map with no ramp.
pub(crate) fn surface_tilt(
    terrain: Option<&PermittedTerrain>,
    x: f32,
    z: f32,
    radius: f32,
) -> Quat {
    terrain.map_or(Quat::IDENTITY, |terrain| {
        super::ramp::gradient_tilt(terrain.geometry.footprint_gradient(x, z, radius))
    })
}

/// Infrastructure cannot lose support in M4, so its verified initial footprint
/// remains the physical height without exposing any dynamic hidden surface.
pub(crate) fn infrastructure_height(
    layout: Option<&super::store::Layout>,
    position: turts_net_protocol::Pos,
    radius: f32,
) -> Option<f32> {
    let Some(layout) = layout else {
        return Some(0.);
    };
    let mut budget = turts_rules::terrain::geometry::Budget::new(1_048_576);
    layout
        .grid
        .flat_foundation(
            layout,
            turts_rules::terrain::geometry::Point {
                x: f64::from(position.x),
                y: f64::from(position.y),
            },
            f64::from(radius),
            &mut budget,
        )
        .ok()
        .map(|support| support.anchor as f32)
}

/// Permitted top geometry, including remembered/public initial geometry. This is
/// for markers only, never for grounding a live actor or granting cell knowledge.
pub(crate) fn marker_height(
    terrain: Option<&PermittedTerrain>,
    position: turts_net_protocol::Pos,
) -> Option<f32> {
    let Some(terrain) = terrain else {
        return Some(0.);
    };
    let cell = terrain
        .layout
        .grid
        .point_to_cell(turts_rules::terrain::geometry::Point {
            x: f64::from(position.x),
            y: f64::from(position.y),
        })
        .ok()?;
    let cell = TerrainCell {
        x: cell.x,
        y: cell.y,
    };
    let flat = terrain
        .elevation(cell)
        .map(|level| terrain.layout.elevation_height(level))?;
    // API 0.2.37: a marker on a ramp lies on the slope.
    Some(terrain.geometry.slope(cell).map_or(flat, |slope| {
        slope.height(slope.along(position.x, position.y))
    }))
}
