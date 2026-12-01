//! Client presentation for authored minimap widgets.

use std::collections::{HashMap, HashSet};

use bevy::asset::RenderAssetUsages;
use bevy::camera::{CameraUpdateSystems, RenderTarget};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::transform::TransformSystems;
use bevy::window::{PrimaryWindow, WindowRef};
use turts_net_protocol::NodeId;

use crate::{
    debug_feed::AlertPingsFeed, ingest::ReplicaState, join::AcquiredPackages, present::Presented,
    widgets::primitives::MinimapViewConfig,
};

#[derive(Debug, Clone, Copy, PartialEq)]
struct PingMarker {
    id: u64,
    position: Vec2,
}

#[derive(Component, Default)]
struct MinimapChildren {
    units: HashMap<u32, Entity>,
    nodes: HashMap<NodeId, Entity>,
    pings: HashMap<u64, [Entity; 2]>,
    frame: Vec<Entity>,
    fog: Vec<Entity>,
    fog_image: Option<(Handle<Image>, Vec2)>,
    /// The height shade of a map with relief (one image under the fog, see `relief_pixels`).
    relief: Vec<Entity>,
    relief_image: Option<(Handle<Image>, Vec2)>,
    remembered: HashMap<(bool, u32), Entity>,
}

/// The most that the highest ground lightens the minimap: white at this alpha.
const RELIEF_LIGHT: f32 = 0.30;
/// The most that the lowest ground darkens the minimap: black at this alpha.
const RELIEF_DARK: f32 = 0.35;
/// How dark the shadow line is at the foot of a cliff, as an alpha of black.
const RELIEF_FOOT: f32 = 0.55;
/// How light the rim is on the higher cell at the top of a cliff, as an alpha of white. The dark line of the foot
/// is not visible on dark ground; the rim is, and the two together read on any ground colour.
const RELIEF_RIM: f32 = 0.75;

/// The height shade of a map with relief, as RGBA texels, one for each terrain cell (row by row). How shipped
/// RTS games do it: the minimap of StarCraft II and of Age of Empires II shows the levels of the ground and
/// the cliffs between them. The shade is one image, made once for a map and again only when the terrain
/// changes; it costs nothing in a frame. The ground level is the height that most cells have (the lowest one when
/// two have the same count): it has no shade, so the minimap keeps its look. Higher ground is lighter (white, up to
/// `RELIEF_LIGHT` of alpha at the highest cell), lower ground is darker (black, up to `RELIEF_DARK`), and the lower
/// cell at the foot of a step is a dark line (a cliff), and the higher cell at the top of it is a light rim (the dark line
/// does not show on dark ground; StarCraft II draws the edge of a cliff light for the same reason). A cell that is
/// the foot of one step and the top of another has the rim. A step on a ramp is no cliff, so no line there. A cell with
/// no known height has no shade. `None` when the map has no step (a flat map, or no height known): the minimap then
/// has no layer, and looks as it did before.
pub(crate) fn relief_pixels(
    columns: u32,
    rows: u32,
    elevation: &dyn Fn(u32, u32) -> Option<i32>,
    is_ramp: &dyn Fn(u32, u32) -> bool,
) -> Option<Vec<u8>> {
    let heights: Vec<Option<i32>> = (0..rows)
        .flat_map(|y| (0..columns).map(move |x| (x, y)))
        .map(|(x, y)| elevation(x, y))
        .collect();
    let low = heights.iter().flatten().copied().min()?;
    let high = heights.iter().flatten().copied().max()?;
    if low == high {
        return None;
    }
    let mut counts = std::collections::BTreeMap::<i32, usize>::new();
    for height in heights.iter().flatten() {
        *counts.entry(*height).or_default() += 1;
    }
    // The first of the highest counts, in the order of the heights: the lowest height wins a tie.
    let ground = counts
        .iter()
        .fold((0, 0), |best, (height, count)| {
            if *count > best.1 {
                (*height, *count)
            } else {
                best
            }
        })
        .0;
    let at = |x: i64, y: i64| -> Option<i32> {
        if x < 0 || y < 0 || x >= i64::from(columns) || y >= i64::from(rows) {
            return None;
        }
        heights[y as usize * columns as usize + x as usize]
    };
    let mut bytes = Vec::with_capacity(heights.len() * 4);
    for y in 0..rows {
        for x in 0..columns {
            let Some(own) = at(i64::from(x), i64::from(y)) else {
                bytes.extend([0, 0, 0, 0]);
                continue;
            };
            let (cx, cy) = (i64::from(x), i64::from(y));
            // A cliff: a step to a 4-neighbour (higher or lower) where neither cell is on a ramp.
            let step = |higher: bool| {
                [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| {
                    let (nx, ny) = (cx + dx, cy + dy);
                    at(nx, ny).is_some_and(|other| if higher { other > own } else { other < own })
                        && !is_ramp(x, y)
                        && !is_ramp(nx as u32, ny as u32)
                })
            };
            if step(false) {
                bytes.extend([255, 255, 255, (RELIEF_RIM * 255.0).round() as u8]);
            } else if step(true) {
                bytes.extend([0, 0, 0, (RELIEF_FOOT * 255.0).round() as u8]);
            } else if own > ground {
                let level = (own - ground) as f32 / (high - ground) as f32;
                bytes.extend([255, 255, 255, (RELIEF_LIGHT * level * 255.0).round() as u8]);
            } else if own < ground {
                let level = (ground - own) as f32 / (ground - low) as f32;
                bytes.extend([0, 0, 0, (RELIEF_DARK * level * 255.0).round() as u8]);
            } else {
                bytes.extend([0, 0, 0, 0]);
            }
        }
    }
    Some(bytes)
}

/// The relief image of the terrain of the replica, kept between frames. The key is the identity of the layout and
/// the sum of the revisions of the chunks, so the image is made again only when the map or its terrain changes.
#[derive(Resource, Default)]
struct MinimapRelief {
    key: Option<(usize, u64)>,
    image: Option<(Handle<Image>, Vec2)>,
}

/// The shared relief image and the part of it that shows the map (in texels), or `None` for a flat map.
fn relief_layer(world: &mut World, map_size: Vec2) -> Option<(Handle<Image>, Vec2)> {
    let current = world
        .get_resource::<ReplicaState>()
        .and_then(|state| state.replica.as_ref())
        .and_then(|replica| replica.terrain.as_ref())
        .map(|terrain| {
            (
                terrain.layout.clone(),
                terrain.geometry.clone(),
                terrain.revision_total(),
            )
        });
    let key = current
        .as_ref()
        .map(|(layout, _, revision)| (std::sync::Arc::as_ptr(layout) as usize, *revision));
    let mut cache = world.remove_resource::<MinimapRelief>().unwrap_or_default();
    if cache.key != key {
        cache.key = key;
        cache.image = None;
        if let Some((layout, geometry, _)) = current {
            let (columns, rows) = (layout.grid.columns, layout.grid.rows);
            let bytes = relief_pixels(
                columns,
                rows,
                &|x, y| geometry.elevation(turts_mod_api::TerrainCell { x, y }),
                &|x, y| {
                    layout.ramps.iter().any(|ramp| {
                        (ramp.min.x..ramp.max.x).contains(&x)
                            && (ramp.min.y..ramp.max.y).contains(&y)
                    })
                },
            );
            if let Some(bytes) = bytes
                && let Some(mut images) = world.get_resource_mut::<Assets<Image>>()
            {
                let mut image = Image::new(
                    Extent3d {
                        width: columns,
                        height: rows,
                        depth_or_array_layers: 1,
                    },
                    TextureDimension::D2,
                    bytes,
                    TextureFormat::Rgba8UnormSrgb,
                    RenderAssetUsages::default(),
                );
                image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                    address_mode_u: ImageAddressMode::ClampToEdge,
                    address_mode_v: ImageAddressMode::ClampToEdge,
                    mag_filter: ImageFilterMode::Linear,
                    min_filter: ImageFilterMode::Linear,
                    ..default()
                });
                let cell = layout.cell_width();
                let view = Vec2::new(
                    (map_size.x / cell).min(columns as f32),
                    (map_size.y / cell).min(rows as f32),
                );
                cache.image = Some((images.add(image), view));
            }
        }
    }
    let layer = cache.image.clone();
    world.insert_resource(cache);
    layer
}

fn ping_markers(pings: &AlertPingsFeed, map_size: Vec2, now: f64) -> Vec<PingMarker> {
    pings
        .0
        .iter()
        .filter_map(|value| {
            let id = value.get("id")?.as_u64()?;
            // The feed retains recent alerts for diagnostics. Their map pictures expire.
            if let Some(at) = value.get("at") {
                let at = at.as_f64()?;
                if !(at..at + 2.0).contains(&now) || !at.is_finite() {
                    return None;
                }
            }
            let x = value.get("x")?.as_f64()? as f32;
            let y = value.get("y")?.as_f64()? as f32;
            let position = Vec2::new(x, y);
            (position.is_finite()
                && map_size.is_finite()
                && map_size.x > 0.0
                && map_size.y > 0.0
                && position.x >= 0.0
                && position.y >= 0.0
                && position.x <= map_size.x
                && position.y <= map_size.y)
                .then_some(PingMarker { id, position })
        })
        .collect()
}

/// Owns only the contents of the authored `MinimapView` root. Every child inherits the root's
/// normal widget visibility and layout target, so hidden or clipped authored widgets stay hidden.
pub struct MinimapPlugin;
impl Plugin for MinimapPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            sync_minimap
                .after(TransformSystems::Propagate)
                .after(CameraUpdateSystems),
        );
    }
}

fn sync_minimap(world: &mut World) {
    let roots = world
        .query::<(Entity, &MinimapViewConfig, &ComputedNode)>()
        .iter(world)
        .map(|(entity, config, node)| (entity, *config, node.size() * node.inverse_scale_factor))
        .collect::<Vec<_>>();
    if roots.is_empty() {
        return;
    }

    let Some(acquired) = world.get_resource::<AcquiredPackages>() else {
        return;
    };
    let map_size = Vec2::new(acquired.0.map_size.0, acquired.0.map_size.1);
    if !map_size.is_finite() || map_size.x <= 0.0 || map_size.y <= 0.0 {
        return;
    }
    let slot_colours = acquired
        .0
        .presentation
        .interface
        .as_ref()
        .map(|interface| interface.slot_colours.clone())
        .unwrap_or_default();
    let match_start = world
        .get_resource::<ReplicaState>()
        .and_then(|state| state.match_start.as_ref());
    let slot_colours = (0..crate::palette::SLOT_RGB.len())
        .map(|index| {
            let colour_index = crate::palette::colour_index(index as u8, match_start);
            slot_colours
                .get(colour_index)
                .and_then(|hex| crate::widgets::primitives::parse_colour(hex))
                .unwrap_or_else(|| {
                    let [r, g, b] = crate::palette::SLOT_RGB
                        [colour_index.min(crate::palette::SLOT_RGB.len() - 1)];
                    Color::srgb_u8(r, g, b)
                })
        })
        .chain(std::iter::once({
            // The last entry is the neutral owner (API 0.2.27, G10).
            let [r, g, b] = crate::palette::NEUTRAL_RGB;
            Color::srgb_u8(r, g, b)
        }))
        .collect::<Vec<_>>();
    let node_colour = Color::srgb_u8(242, 204, 96);

    let units = world
        .get_resource::<Presented>()
        .zip(world.get_resource::<ReplicaState>())
        .and_then(|(presented, state)| state.replica.as_ref().map(|replica| (presented, replica)))
        .map(|(presented, replica)| {
            presented
                .units
                .iter()
                .filter_map(|shown| {
                    let owner_slot = replica.units.get(&shown.unit_id)?.owner_slot;
                    Some((shown.unit_id, shown.pos, owner_slot))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let nodes = world
        .get_resource::<ReplicaState>()
        .and_then(|state| state.replica.as_ref())
        .map(|replica| {
            replica
                .nodes
                .values()
                .map(|node| (node.id, node.pos))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let knowledge = world
        .get_resource::<ReplicaState>()
        .and_then(|state| state.replica.as_ref())
        .and_then(|replica| replica.knowledge.clone());
    let now = world
        .get_resource::<Time>()
        .map_or(0.0, Time::elapsed_secs_f64);
    let pings = world
        .get_resource::<AlertPingsFeed>()
        .map_or_else(Vec::new, |feed| ping_markers(feed, map_size, now));
    let frame_corners = camera_ground_corners(world);
    let relief = relief_layer(world, map_size);

    for (root, config, size) in roots {
        if !size.is_finite() || size.min_element() <= 0.0 {
            continue;
        }
        if world.get::<MinimapChildren>(root).is_none() {
            world.entity_mut(root).insert(MinimapChildren::default());
        }
        let mut children = world
            .entity_mut(root)
            .take::<MinimapChildren>()
            .unwrap_or_default();

        let fog_image = world
            .get_resource::<crate::fog_field::FogField>()
            .and_then(|field| field.minimap.clone().map(|image| (image, field.view_cells)))
            .filter(|_| knowledge.is_some());
        if children.fog_image != fog_image {
            sync_fog(world, root, &mut children.fog, fog_image.clone());
            children.fog_image = fog_image;
        }
        if children.relief_image != relief {
            sync_image_layer(world, root, &mut children.relief, relief.clone(), 0);
            children.relief_image = relief.clone();
        }
        let remembered = knowledge
            .as_ref()
            .map(|knowledge| {
                knowledge
                    .remembered_units
                    .iter()
                    .map(|row| ((false, row.unit), row.position))
                    .chain(
                        knowledge
                            .remembered_nodes
                            .iter()
                            .map(|row| ((true, row.node), row.position)),
                    )
                    .filter_map(|(id, pos)| {
                        map_local(Vec2::new(pos.x, pos.y), map_size, size)
                            .map(|point| (id, point, Color::srgb(0.48, 0.50, 0.56)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        sync_square_markers(world, root, &mut children.remembered, remembered, 3.0);

        let desired_units = units
            .iter()
            .filter_map(|(id, pos, slot)| {
                map_local(Vec2::new(pos.x, pos.y), map_size, size).map(|local| {
                    (
                        *id,
                        local,
                        slot_colours[crate::palette::owner_palette_index(
                            *slot,
                            slot_colours.len(),
                        )
                        .min(slot_colours.len() - 1)],
                    )
                })
            })
            .collect::<Vec<_>>();
        sync_square_markers(
            world,
            root,
            &mut children.units,
            desired_units,
            config.unit_size,
        );

        let desired_nodes = nodes
            .iter()
            .filter_map(|(id, pos)| {
                map_local(Vec2::new(pos.x, pos.y), map_size, size)
                    .map(|local| (*id, local, node_colour))
            })
            .collect::<Vec<_>>();
        sync_square_markers(world, root, &mut children.nodes, desired_nodes, 4.0);

        if let Some(ping_colour) = config.ping_colour {
            sync_ping_markers(
                world,
                root,
                &mut children.pings,
                &pings,
                map_size,
                size,
                ping_colour,
            );
        } else {
            sync_ping_markers(
                world,
                root,
                &mut children.pings,
                &[],
                map_size,
                size,
                Color::NONE,
            );
        }

        let frame_points = frame_corners.as_ref().map_or_else(Vec::new, |corners| {
            camera_frame_points(corners, map_size, size)
        });
        sync_frame_points(
            world,
            root,
            &mut children.frame,
            &frame_points,
            config.frame_colour.unwrap_or(Color::WHITE),
        );
        world.entity_mut(root).insert(children);
    }
}

fn camera_ground_corners(world: &mut World) -> Option<[Vec2; 4]> {
    let primary = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .iter(world)
        .next()?;
    let mut query =
        world.query_filtered::<(&Camera, &GlobalTransform, &RenderTarget), With<Camera3d>>();
    let (camera, transform, _) = query.iter(world).find(|(camera, _, target)| {
        camera.is_active
            && (matches!(target, RenderTarget::Window(WindowRef::Primary))
                || matches!(target, RenderTarget::Window(WindowRef::Entity(entity)) if *entity == primary))
    })?;
    let viewport = camera.logical_viewport_rect()?;
    let positions = [
        viewport.min,
        Vec2::new(viewport.max.x, viewport.min.y),
        viewport.max,
        Vec2::new(viewport.min.x, viewport.max.y),
    ];
    let mut corners = [Vec2::ZERO; 4];
    for (index, position) in positions.into_iter().enumerate() {
        let ray = camera.viewport_to_world(transform, position).ok()?;
        let direction = ray.direction.as_vec3();
        if !direction.is_finite() || direction.y.abs() <= f32::EPSILON {
            return None;
        }
        let distance = -ray.origin.y / direction.y;
        if !distance.is_finite() || distance < 0.0 {
            return None;
        }
        let ground = ray.origin + direction * distance;
        if !ground.is_finite() {
            return None;
        }
        corners[index] = Vec2::new(ground.x, ground.z);
    }
    Some(corners)
}

fn map_local(position: Vec2, map_size: Vec2, widget_size: Vec2) -> Option<Vec2> {
    if !position.is_finite()
        || !map_size.is_finite()
        || map_size.min_element() <= 0.0
        || !widget_size.is_finite()
        || widget_size.min_element() <= 0.0
        || position.x < 0.0
        || position.y < 0.0
        || position.x > map_size.x
        || position.y > map_size.y
    {
        return None;
    }
    let max = (widget_size - Vec2::splat(1.0)).max(Vec2::ZERO);
    let local = turts_interaction::minimap::map_to_minimap(position, map_size) * widget_size;
    Some(local.clamp(Vec2::ZERO, max))
}

fn camera_frame_points(corners: &[Vec2; 4], map_size: Vec2, widget_size: Vec2) -> Vec<Vec2> {
    let mut unique = HashSet::new();
    let mut points = Vec::new();
    for index in 0..4 {
        let start = corners[index];
        let end = corners[(index + 1) % 4];
        let Some((start, end)) = clip_to_map(start, end, map_size) else {
            continue;
        };
        let start_local = map_local(start, map_size, widget_size).unwrap_or(Vec2::ZERO);
        let end_local = map_local(end, map_size, widget_size).unwrap_or(Vec2::ZERO);
        let steps = ((end_local - start_local).length() / 2.0).ceil().max(1.0) as usize;
        for step in 0..=steps {
            let point = start_local
                .lerp(end_local, step as f32 / steps as f32)
                .round();
            let key = (point.x as i32, point.y as i32);
            if unique.insert(key) {
                points.push(point);
            }
        }
    }
    points
}

fn clip_to_map(start: Vec2, end: Vec2, size: Vec2) -> Option<(Vec2, Vec2)> {
    let delta = end - start;
    let mut near = 0.0_f32;
    let mut far = 1.0_f32;
    for (p, q) in [
        (-delta.x, start.x),
        (delta.x, size.x - start.x),
        (-delta.y, start.y),
        (delta.y, size.y - start.y),
    ] {
        if p.abs() <= f32::EPSILON {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let ratio = q / p;
        if p < 0.0 {
            near = near.max(ratio);
        } else {
            far = far.min(ratio);
        }
        if near > far {
            return None;
        }
    }
    Some((start + delta * near, start + delta * far))
}

fn sync_square_markers<K: Copy + Eq + std::hash::Hash>(
    world: &mut World,
    root: Entity,
    existing: &mut HashMap<K, Entity>,
    desired: Vec<(K, Vec2, Color)>,
    marker_size: f32,
) {
    let marker_size = if marker_size.is_finite() && marker_size > 0.0 {
        marker_size
    } else {
        2.0
    };
    let keep = desired.iter().map(|(id, _, _)| *id).collect::<HashSet<_>>();
    let removed = existing
        .keys()
        .filter(|id| !keep.contains(id))
        .copied()
        .collect::<Vec<_>>();
    for id in removed {
        if let Some(entity) = existing.remove(&id) {
            let _ = world.despawn(entity);
        }
    }
    for (key, point, color) in desired {
        let entity = if let Some(entity) = existing.get(&key).copied() {
            entity
        } else {
            let entity = spawn_marker(world, root);
            existing.insert(key, entity);
            entity
        };
        let half = marker_size / 2.0;
        update_marker(
            world,
            entity,
            marker_node(point.x - half, point.y - half, marker_size, marker_size),
            color,
            2,
        );
    }
}

fn sync_ping_markers(
    world: &mut World,
    root: Entity,
    existing: &mut HashMap<u64, [Entity; 2]>,
    desired: &[PingMarker],
    map_size: Vec2,
    widget_size: Vec2,
    color: Color,
) {
    let keep = desired.iter().map(|ping| ping.id).collect::<HashSet<_>>();
    let removed = existing
        .keys()
        .filter(|id| !keep.contains(id))
        .copied()
        .collect::<Vec<_>>();
    for id in removed {
        if let Some(entities) = existing.remove(&id) {
            for entity in entities {
                let _ = world.despawn(entity);
            }
        }
    }
    for ping in desired {
        let Some(point) = map_local(ping.position, map_size, widget_size) else {
            continue;
        };
        let entities = if let Some(entities) = existing.get(&ping.id).copied() {
            entities
        } else {
            let pair = [spawn_marker(world, root), spawn_marker(world, root)];
            existing.insert(ping.id, pair);
            pair
        };
        update_marker(
            world,
            entities[0],
            marker_node(point.x - 5.0, point.y - 1.0, 10.0, 2.0),
            color,
            4,
        );
        update_marker(
            world,
            entities[1],
            marker_node(point.x - 1.0, point.y - 5.0, 2.0, 10.0),
            color,
            4,
        );
    }
}

fn sync_frame_points(
    world: &mut World,
    root: Entity,
    existing: &mut Vec<Entity>,
    desired: &[Vec2],
    color: Color,
) {
    while existing.len() > desired.len() {
        if let Some(entity) = existing.pop() {
            let _ = world.despawn(entity);
        }
    }
    while existing.len() < desired.len() {
        existing.push(spawn_marker(world, root));
    }
    for (entity, point) in existing.iter().copied().zip(desired) {
        update_marker(
            world,
            entity,
            marker_node(point.x - 1.0, point.y - 1.0, 2.0, 2.0),
            color,
            3,
        );
    }
}

// Avoid forcing a full UI layout when a stationary marker has no visible change.
fn update_marker(world: &mut World, entity: Entity, node: Node, color: Color, z: i32) {
    if let Some(mut current) = world.get_mut::<Node>(entity) {
        current.set_if_neq(node);
    }
    if let Some(mut current) = world.get_mut::<BackgroundColor>(entity) {
        current.set_if_neq(BackgroundColor(color));
    }
    if let Some(mut current) = world.get_mut::<ZIndex>(entity) {
        current.set_if_neq(ZIndex(z));
    }
}

fn spawn_marker(world: &mut World, root: Entity) -> Entity {
    let entity = world
        .spawn((
            marker_node(0.0, 0.0, 1.0, 1.0),
            BackgroundColor(Color::NONE),
            ZIndex(2),
        ))
        .id();
    world.entity_mut(root).add_child(entity);
    entity
}

fn marker_node(left: f32, top: f32, width: f32, height: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(left),
        top: Val::Px(top),
        width: Val::Px(width),
        height: Val::Px(height),
        ..default()
    }
}

/// One image over the whole minimap. Its texels are the same smooth field as the ground fog
/// (fog_field.rs), so the two always agree. The GPU filter blends the texels.
fn sync_fog(
    world: &mut World,
    root: Entity,
    entities: &mut Vec<Entity>,
    image: Option<(Handle<Image>, Vec2)>,
) {
    sync_image_layer(world, root, entities, image, 1);
}

/// One image over the whole minimap at the layer `z` (the fog is at 1, the relief under it at 0), or no entity for
/// `None`. `view_cells` is the part of the image that shows the map, in texels.
fn sync_image_layer(
    world: &mut World,
    root: Entity,
    entities: &mut Vec<Entity>,
    image: Option<(Handle<Image>, Vec2)>,
    z: i32,
) {
    let Some((handle, view_cells)) = image else {
        for entity in entities.drain(..) {
            let _ = world.despawn(entity);
        }
        return;
    };
    let node = ImageNode {
        image: handle,
        // Show only the map part of the last cell row and column.
        rect: Some(Rect::new(0.0, 0.0, view_cells.x, view_cells.y)),
        // Fill the whole minimap. The default mode keeps the aspect ratio of the image, so a minimap of another
        // aspect had a strip with no image at its sides, and the image did not line up with the markers.
        image_mode: NodeImageMode::Stretch,
        ..default()
    };
    if let Some(entity) = entities.first().copied() {
        world.entity_mut(entity).insert(node);
        return;
    }
    let entity = world
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            node,
            ZIndex(z),
            bevy::picking::Pickable::IGNORE,
        ))
        .id();
    world.entity_mut(root).add_child(entity);
    entities.push(entity);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::PathBuf;

    #[test]
    fn subpixel_minimap_dimensions_keep_marker_coordinates_finite_and_clipped() {
        let size = Vec2::splat(0.5);

        assert_eq!(
            map_local(Vec2::ZERO, Vec2::new(64.0, 48.0), size),
            Some(Vec2::ZERO)
        );
        assert_eq!(
            map_local(Vec2::new(64.0, 48.0), Vec2::new(64.0, 48.0), size),
            Some(Vec2::ZERO)
        );
        assert_eq!(map_local(Vec2::ZERO, Vec2::ZERO, size), None);
    }

    #[test]
    fn ping_shows_for_an_alert_ping() {
        let feed = AlertPingsFeed(vec![serde_json::json!({
            "id": 7,
            "alert_id": "muster_unit_damaged",
            "tick": 19,
            "unit": 41,
            "x": 12.0,
            "y": 9.0,
            "text": "Unit damaged",
        })]);

        let markers = ping_markers(&feed, Vec2::new(64.0, 48.0), 0.0);

        assert_eq!(
            markers.len(),
            1,
            "the real alert-ping feed entry must make one minimap marker"
        );
        assert_eq!(markers[0].id, 7);
        assert_eq!(markers[0].position, Vec2::new(12.0, 9.0));
    }

    #[test]
    fn timed_attack_ping_disappears_after_two_seconds() {
        let feed = AlertPingsFeed(vec![serde_json::json!({"id":1,"x":10.0,"y":20.0,"at":5.0})]);
        let map = Vec2::new(64.0, 48.0);
        assert!(ping_markers(&feed, map, 4.99).is_empty());
        assert_eq!(ping_markers(&feed, map, 5.0).len(), 1);
        assert_eq!(ping_markers(&feed, map, 6.99).len(), 1);
        assert!(ping_markers(&feed, map, 7.0).is_empty());
        assert!(ping_markers(&feed, map, 100.0).is_empty());
    }

    #[test]
    fn stationary_marker_does_not_request_another_layout() {
        let mut world = World::new();
        let root = world.spawn_empty().id();
        let entity = spawn_marker(&mut world, root);
        update_marker(
            &mut world,
            entity,
            marker_node(20.0, 30.0, 4.0, 4.0),
            Color::WHITE,
            2,
        );
        world.clear_trackers();
        update_marker(
            &mut world,
            entity,
            marker_node(20.0, 30.0, 4.0, 4.0),
            Color::WHITE,
            2,
        );
        assert!(!world.entity(entity).get_ref::<Node>().unwrap().is_changed());
        assert!(
            !world
                .entity(entity)
                .get_ref::<BackgroundColor>()
                .unwrap()
                .is_changed()
        );
        update_marker(
            &mut world,
            entity,
            marker_node(21.0, 30.0, 4.0, 4.0),
            Color::WHITE,
            2,
        );
        assert!(world.entity(entity).get_ref::<Node>().unwrap().is_changed());
    }

    #[test]
    fn malformed_or_out_of_map_alert_pings_do_not_make_minimap_markers() {
        let feed = AlertPingsFeed(vec![
            Value::Null,
            serde_json::json!({ "id": 8, "x": 65.0, "y": 9.0 }),
            serde_json::json!({ "id": 9, "x": 12.0, "y": f32::NAN }),
        ]);

        assert!(ping_markers(&feed, Vec2::new(64.0, 48.0), 0.0).is_empty());
    }

    #[test]
    fn alert_ping_feed_is_consumed_as_two_visible_minimap_cross_primitives() {
        let package = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/muster");
        let archive = turts_mod_runtime::archive::PackageArchive::parse(
            &turts_mod_runtime::pack::pack_dir(&package).expect("pack Muster"),
        )
        .expect("parse Muster");
        let mut acquired = crate::acquire::build_acquired(&[archive], String::new())
            .expect("acquire authored minimap presentation");
        acquired.map_size = (64.0, 48.0);

        let mut world = World::new();
        world.insert_resource(AcquiredPackages(acquired));
        world.insert_resource(ReplicaState::default());
        world.insert_resource(Presented::default());
        world.insert_resource(AlertPingsFeed(vec![serde_json::json!({
            "id": 7,
            "alert_id": "muster_unit_damaged",
            "tick": 19,
            "unit": 41,
            "x": 12.0,
            "y": 9.0,
        })]));
        let root = world
            .spawn((
                ComputedNode {
                    size: Vec2::splat(200.0),
                    inverse_scale_factor: 1.0,
                    ..default()
                },
                MinimapViewConfig {
                    unit_size: 4.0,
                    frame_colour: Some(Color::WHITE),
                    ping_colour: Some(Color::srgb_u8(255, 204, 0)),
                },
            ))
            .id();

        sync_minimap(&mut world);

        let children = world
            .get::<MinimapChildren>(root)
            .expect("minimap draw state");
        let [horizontal, vertical] = children.pings.get(&7).expect("rendered alert ping");
        let horizontal_node = world.get::<Node>(*horizontal).expect("horizontal ping arm");
        let vertical_node = world.get::<Node>(*vertical).expect("vertical ping arm");
        assert_eq!(horizontal_node.left, Val::Px(32.5));
        assert_eq!(horizontal_node.top, Val::Px(36.5));
        assert_eq!(vertical_node.left, Val::Px(36.5));
        assert_eq!(vertical_node.top, Val::Px(32.5));
        assert_eq!(
            world.get::<BackgroundColor>(*horizontal).unwrap().0,
            Color::srgb_u8(255, 204, 0)
        );
        assert_eq!(
            world.get::<BackgroundColor>(*vertical).unwrap().0,
            Color::srgb_u8(255, 204, 0)
        );
    }

    /// Defect: the minimap fog is a pile of per-row rectangles with cell-sized steps, not the
    /// shared smooth field.
    #[test]
    fn minimap_fog_is_one_image_of_the_shared_field() {
        let mut world = World::new();
        let root = world.spawn(Node::default()).id();
        let mut images = Assets::<Image>::default();
        let handle = images.add(Image::default());
        let mut entities = Vec::new();
        sync_fog(
            &mut world,
            root,
            &mut entities,
            Some((handle.clone(), Vec2::new(4.0, 3.0))),
        );
        sync_fog(
            &mut world,
            root,
            &mut entities,
            Some((handle.clone(), Vec2::new(4.0, 3.0))),
        );
        assert_eq!(entities.len(), 1, "one fog entity, reused");
        let node = world.get::<ImageNode>(entities[0]).unwrap();
        assert_eq!(node.image, handle);
        assert_eq!(node.rect, Some(Rect::new(0.0, 0.0, 4.0, 3.0)));
        assert!(matches!(node.image_mode, NodeImageMode::Stretch));
        sync_fog(&mut world, root, &mut entities, None);
        assert!(entities.is_empty());
    }

    /// A step of the ground shows on the minimap: the higher ground is lighter, the lower cell at the foot of
    /// the step is a dark line, and the higher cell at the top of it is a light rim. Red when the height is not read
    /// (the plateau and the low ground have the same texel), when the foot line is missing (a cliff is not drawn),
    /// when the rim is missing (the plateau edge has only the shade of its height, and does not show on dark ground),
    /// when a ramp draws a cliff or a rim, or when a flat map gets a layer (a flat map must look as before: no image).
    #[test]
    fn the_minimap_shades_the_height_and_the_cliff_foot_of_a_relief_map() {
        // 6 by 4 cells: the columns 0 and 1 are at 2 steps, the others at 0 steps.
        let elevation = |x: u32, _y: u32| Some(if x < 2 { 2 } else { 0 });
        let none = |_x: u32, _y: u32| false;
        let bytes = relief_pixels(6, 4, &elevation, &none).expect("a map with a step has a layer");
        assert_eq!(bytes.len(), 6 * 4 * 4);
        let texel = |x: usize, y: usize| -> [u8; 4] {
            let at = (y * 6 + x) * 4;
            [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]
        };
        // Higher ground: white, at the full light.
        assert_eq!(texel(0, 0), [255, 255, 255, 77]);
        // The higher cell at the step: the light rim (0.75 of white), one cell wide, on every row.
        for y in 0..4 {
            assert_eq!(texel(1, y), [255, 255, 255, 191], "the rim of row {y}");
            assert_eq!(texel(0, y)[3], 77, "the rim is one cell wide");
        }
        // The lowest ground away from a step: no shade.
        assert_eq!(texel(5, 0)[3], 0);
        // The lower cell beside the step: the dark foot line.
        assert_eq!(texel(2, 1), [0, 0, 0, 140]);
        assert_eq!(texel(3, 1)[3], 0, "the line is one cell wide");
        // A step on a ramp is no cliff: the low cell has no line.
        let ramp = |x: u32, _y: u32| x == 2;
        let ramped = relief_pixels(6, 4, &elevation, &ramp).unwrap();
        assert_eq!(ramped[(6 + 2) * 4 + 3], 0);
        assert_eq!(ramped[(6 + 1) * 4 + 3], 77, "a ramp has no rim either");
        // Three levels: the middle one is half as light as the top (38 of 77), and the low ground has none.
        // The cells away from a step carry the shade of their height; the cells at a step carry the rim or the foot.
        let three = |x: u32, _y: u32| {
            Some(if x < 3 {
                4
            } else if x < 6 {
                2
            } else {
                0
            })
        };
        let bytes = relief_pixels(9, 1, &three, &none).unwrap();
        let alpha = |x: usize| bytes[x * 4 + 3];
        assert_eq!([alpha(0), alpha(4), alpha(8)], [77, 38, 0]);
        assert_eq!(
            [alpha(2), alpha(5)],
            [191, 191],
            "the top of each step has the rim"
        );
        assert_eq!(alpha(3), 140, "the foot of the high step");
        // A terrace of one cell is the top of the low step and the foot of the high step: it has the rim.
        let terrace = |x: u32, _y: u32| Some([4, 2, 0][x as usize]);
        let bytes = relief_pixels(3, 1, &terrace, &none).unwrap();
        assert_eq!(bytes[4..8], [255, 255, 255, 191]);
        // Ground lower than the ground level is darker: the level is the height that most cells have (0 here). With
        // a ramp everywhere there is no foot line, so the shade of the height shows alone.
        let pits = |x: u32, _y: u32| Some([0, 0, 0, 0, -1, -2][x as usize]);
        let all_ramp = |_x: u32, _y: u32| true;
        let bytes = relief_pixels(6, 1, &pits, &all_ramp).unwrap();
        assert_eq!(
            [bytes[3], bytes[4 * 4 + 3], bytes[5 * 4 + 3]],
            [0, 45, 89],
            "the ground level has no shade; the deeper, the darker"
        );
        assert_eq!(&bytes[4 * 4..4 * 4 + 3], &[0, 0, 0]);
        // A cell with no known height has no shade, and the other cells keep theirs.
        let unknown = |x: u32, _y: u32| if x == 3 { None } else { elevation(x, 0) };
        let bytes = relief_pixels(6, 1, &unknown, &none).unwrap();
        assert_eq!(&bytes[3 * 4..3 * 4 + 4], &[0, 0, 0, 0]);
        // A flat map, and a map with no known height, have no layer.
        assert!(relief_pixels(6, 4, &|_, _| Some(3), &none).is_none());
        assert!(relief_pixels(6, 4, &|_, _| None, &none).is_none());
    }

    /// The relief image is one image, made once: a second frame makes no new image and no new entity, and a
    /// flat map (no terrain) gets none. Red when the image is made in each frame (the asset count grows), or
    /// when a map without terrain gets a layer.
    #[test]
    fn the_relief_layer_is_made_once_and_only_for_a_map_with_relief() {
        let package = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/muster");
        let archive = turts_mod_runtime::archive::PackageArchive::parse(
            &turts_mod_runtime::pack::pack_dir(&package).expect("pack Muster"),
        )
        .expect("parse Muster");
        let mut acquired = crate::acquire::build_acquired(&[archive], String::new())
            .expect("acquire authored minimap presentation");
        // The relief map of the terrain tests: 8 by 6 cells of 2 m.
        acquired.map_size = (16.0, 12.0);
        let mut world = World::new();
        world.insert_resource(AcquiredPackages(acquired));
        world.insert_resource(Presented::default());
        world.insert_resource(Assets::<Image>::default());
        let mut replica = crate::replica::Replica::new(20);
        replica.terrain = Some(crate::terrain::ramp::tests::relief(false));
        world.insert_resource(ReplicaState {
            replica: Some(replica),
            ..default()
        });
        let root = world
            .spawn((
                ComputedNode {
                    size: Vec2::splat(200.0),
                    inverse_scale_factor: 1.0,
                    ..default()
                },
                MinimapViewConfig {
                    unit_size: 4.0,
                    frame_colour: None,
                    ping_colour: None,
                },
            ))
            .id();
        sync_minimap(&mut world);
        let layer = |world: &World| {
            let children = world.get::<MinimapChildren>(root).unwrap();
            (children.relief.clone(), children.relief_image.clone())
        };
        let (entities, image) = layer(&world);
        assert_eq!(entities.len(), 1, "one relief entity");
        let node = world.get::<ImageNode>(entities[0]).unwrap();
        assert_eq!(node.rect, Some(Rect::new(0.0, 0.0, 8.0, 6.0)));
        // The image fills the minimap (the default mode keeps the aspect of the image and leaves strips).
        assert!(matches!(node.image_mode, NodeImageMode::Stretch));
        assert_eq!(world.resource::<Assets<Image>>().len(), 1);
        assert_eq!(world.get::<ZIndex>(entities[0]), Some(&ZIndex(0)));
        sync_minimap(&mut world);
        sync_minimap(&mut world);
        assert_eq!(world.resource::<Assets<Image>>().len(), 1, "made once");
        assert_eq!(layer(&world), (entities, image));
        // A map with no terrain: the layer goes.
        world
            .resource_mut::<ReplicaState>()
            .replica
            .as_mut()
            .unwrap()
            .terrain = None;
        sync_minimap(&mut world);
        assert!(layer(&world).0.is_empty());
        assert!(layer(&world).1.is_none());
    }
}
