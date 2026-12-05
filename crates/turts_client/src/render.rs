//! Rendering.
//!
//! The scene is built from the [`Presented`] record and the ClientContent shapes. It reads the
//! `Presented` resource and nothing else about the world: the mesh of a unit is never the
//! authority for its position (design 4.2, spec 4.1). The window path only: the headless client
//! has no `Assets<Mesh>`, so `build_app` adds [`UnitRenderPlugin`] in the window branch.
//!
//! Coordinates: the map is on the ground plane with `x` right and `y` forward. The scene has `y`
//! up, so a map `(x, y)` is the scene point `(x, 0, y)` (design 4.4).

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use turts_mod_api::{ContentId, Footprint, Shape};
use turts_net_protocol::Pos;

use crate::ingest::ReplicaState;
use crate::join::{AcquiredPackages, Acquisition, Phase};
use crate::present::{Presented, update_presented};

#[derive(Component)]
pub struct MainSceneCamera;

const CAMERA_TILT_UP: f32 = 0.8;
const CAMERA_TILT_BACK: f32 = 0.6;
const CAMERA_MAX_FIT_ITERATIONS: usize = 96;

/// The scene point of a map position, on the ground.
pub fn world_to_scene(pos: Pos) -> Vec3 {
    Vec3::new(pos.x, 0.0, pos.y)
}

/// Project a map-ground point into the active camera's logical viewport coordinates.
///
/// The returned coordinate uses a top-left origin in the camera target's logical pixel space.
/// Points outside the camera frustum or viewport have no selectable screen center.
pub fn projected_ground_center(
    camera: &Camera,
    camera_transform: &GlobalTransform,
    pos: Pos,
) -> Option<Vec2> {
    projected_ground_center_at_height(camera, camera_transform, pos, 0.)
}

pub fn projected_ground_center_at_height(
    camera: &Camera,
    camera_transform: &GlobalTransform,
    pos: Pos,
    height: f32,
) -> Option<Vec2> {
    if !camera.is_active || !height.is_finite() {
        return None;
    }
    let center = camera
        .world_to_viewport(camera_transform, world_to_scene(pos) + Vec3::Y * height)
        .ok()?;
    let viewport = camera.logical_viewport_rect()?;
    (center.is_finite() && viewport.contains(center)).then_some(center)
}

/// Declared unit pick radius from the accepted package catalog.
pub fn declared_unit_pick_radius(
    content: &crate::content::ClientContent,
    content_id: &str,
) -> Option<f32> {
    let id = ContentId::parse(content_id).ok()?;
    let definition = content.catalog.units.get(&id)?;
    match &definition.footprint {
        Footprint::Circle { radius } if radius.is_finite() && *radius > 0.0 => Some(*radius),
        _ => None,
    }
}

/// Declared node pick radius from the accepted package catalog.
pub fn declared_node_pick_radius(
    content: &crate::content::ClientContent,
    content_id: &str,
) -> Option<f32> {
    let id = ContentId::parse(content_id).ok()?;
    let radius = content.catalog.nodes.get(&id)?.radius;
    (radius.is_finite() && radius > 0.0).then_some(radius)
}

/// The greatest valid ground pick radius declared by the accepted client catalog.
pub fn max_declared_pick_radius(content: &crate::content::ClientContent) -> f32 {
    let unit_radius = content
        .catalog
        .units
        .values()
        .filter_map(|definition| match &definition.footprint {
            Footprint::Circle { radius } if radius.is_finite() && *radius > 0.0 => Some(*radius),
            _ => None,
        })
        .fold(0.0_f32, f32::max);
    content
        .catalog
        .nodes
        .values()
        .map(|definition| definition.radius)
        .filter(|radius| radius.is_finite() && *radius > 0.0)
        .fold(unit_radius, f32::max)
}

/// The part of a full-window camera that is not covered by the measured economy panel.
pub fn free_scene_rect(viewport_size: Vec2, panel_rect: Option<Rect>, margin: f32) -> Option<Rect> {
    if !viewport_size.is_finite()
        || viewport_size.min_element() <= 0.0
        || !margin.is_finite()
        || margin < 0.0
    {
        return None;
    }
    let viewport = Rect::from_corners(Vec2::ZERO, viewport_size);
    let panel = panel_rect?;
    if !panel.min.is_finite() || !panel.max.is_finite() {
        return None;
    }
    let rect = if panel.min.y > viewport_size.y * 0.5 {
        Rect::from_corners(
            Vec2::splat(margin),
            Vec2::new(viewport_size.x - margin, panel.min.y - margin),
        )
    } else {
        Rect::from_corners(
            Vec2::new(panel.max.x + margin, margin),
            Vec2::new(viewport_size.x - margin, viewport_size.y - margin),
        )
    };
    (rect.min.x >= viewport.min.x
        && rect.min.y >= viewport.min.y
        && rect.max.x <= viewport.max.x
        && rect.max.y <= viewport.max.y
        && rect.min.x < rect.max.x
        && rect.min.y < rect.max.y)
        .then_some(rect)
}

/// Fit the complete declared-pick-radius-expanded ground map into a free physical-pixel rect.
pub fn fit_camera_transform(
    map_size: (f32, f32),
    pick_radius: f32,
    viewport_size: Vec2,
    free_rect: Rect,
    fov: f32,
    near: f32,
) -> Option<Transform> {
    let (map_width, map_depth) = map_size;
    if !map_width.is_finite()
        || !map_depth.is_finite()
        || map_width <= 0.0
        || map_depth <= 0.0
        || !pick_radius.is_finite()
        || pick_radius < 0.0
        || !viewport_size.is_finite()
        || viewport_size.min_element() <= 0.0
        || !free_rect.min.is_finite()
        || !free_rect.max.is_finite()
        || free_rect.min.x < 0.0
        || free_rect.min.y < 0.0
        || free_rect.max.x > viewport_size.x
        || free_rect.max.y > viewport_size.y
        || free_rect.min.x >= free_rect.max.x
        || free_rect.min.y >= free_rect.max.y
        || !fov.is_finite()
        || fov <= 0.0
        || fov >= std::f32::consts::PI
        || !near.is_finite()
        || near <= 0.0
    {
        return None;
    }

    let focal = viewport_size.y / (2.0 * (fov * 0.5).tan());
    if !focal.is_finite() || focal <= 0.0 {
        return None;
    }
    let screen_center = viewport_size * 0.5;
    let x_min = -pick_radius;
    let x_max = map_width + pick_radius;
    let z_min = -pick_radius;
    let z_max = map_depth + pick_radius;
    let t_top = (free_rect.min.y - screen_center.y) / focal;
    let t_bottom = (free_rect.max.y - screen_center.y) / focal;
    let bottom_denominator = CAMERA_TILT_UP + CAMERA_TILT_BACK * t_bottom;
    let top_denominator = CAMERA_TILT_UP + CAMERA_TILT_BACK * t_top;
    if bottom_denominator <= 0.0 || top_denominator <= 0.0 {
        return None;
    }

    let mut distance = map_width.max(map_depth).max(1.0);
    for _ in 0..CAMERA_MAX_FIT_ITERATIONS {
        let cz_low = z_max - t_bottom * distance / bottom_denominator;
        let cz_high = z_min - t_top * distance / top_denominator;
        if cz_low <= cz_high {
            let center_z = (cz_low + cz_high) * 0.5;
            let mut cx_low = f32::NEG_INFINITY;
            let mut cx_high = f32::INFINITY;
            let corners = [
                (x_min, z_min),
                (x_max, z_min),
                (x_min, z_max),
                (x_max, z_max),
            ];
            let mut all_in_front = true;
            for (x, z) in corners {
                let depth = distance - CAMERA_TILT_BACK * (z - center_z);
                if !depth.is_finite() || depth <= near {
                    all_in_front = false;
                    break;
                }
                cx_low = cx_low.max(x - (free_rect.max.x - screen_center.x) * depth / focal);
                cx_high = cx_high.min(x - (free_rect.min.x - screen_center.x) * depth / focal);
            }
            if all_in_front && cx_low <= cx_high {
                let center_x = (cx_low + cx_high) * 0.5;
                let inside = corners.into_iter().all(|(x, z)| {
                    let depth = distance - CAMERA_TILT_BACK * (z - center_z);
                    let point = Vec2::new(
                        screen_center.x + focal * (x - center_x) / depth,
                        screen_center.y + focal * CAMERA_TILT_UP * (z - center_z) / depth,
                    );
                    point.is_finite()
                        && point.x >= free_rect.min.x - 0.5
                        && point.x <= free_rect.max.x + 0.5
                        && point.y >= free_rect.min.y - 0.5
                        && point.y <= free_rect.max.y + 0.5
                });
                if inside {
                    let target = Vec3::new(center_x, 0.0, center_z);
                    let eye = target
                        + Vec3::new(0.0, CAMERA_TILT_UP * distance, CAMERA_TILT_BACK * distance);
                    return Some(Transform::from_translation(eye).looking_at(target, Vec3::Y));
                }
            }
        }
        distance *= 1.06;
        if !distance.is_finite() {
            return None;
        }
    }
    None
}

/// The mesh of a visual shape. The mesh is centred on its own origin.
///
/// A capsule `height` is the full height, so the cylinder between the caps is
/// `height - 2 * radius`. A cuboid `z` is its height in the map, so it is the scene `y`; a
/// cuboid `y` lies on the ground plane, so it is the scene `z`.
pub fn mesh_for(shape: &Shape) -> Mesh {
    match *shape {
        Shape::Capsule { radius, height } => Capsule3d::new(radius, height - 2.0 * radius).into(),
        Shape::Cuboid { x, y, z } => Cuboid::new(x, z, y).into(),
    }
}

/// How far the mesh origin is above the ground, so that the mesh stands on the ground: half the
/// height of the shape.
pub fn mesh_lift(shape: &Shape) -> f32 {
    match *shape {
        Shape::Capsule { height, .. } => height / 2.0,
        Shape::Cuboid { z, .. } => z / 2.0,
    }
}

/// Marks the entity that shows one unit.
#[derive(Component)]
pub struct PresentedUnit(pub u32);

/// The marker above a unit with an active status effect (protocol 14, API 0.2.26): a small
/// diamond, cyan for a stun, orange for a slow, grey for a disabled weapon.
#[derive(Component)]
pub struct StatusMarker(pub u32);

/// The mesh and the three materials of the status markers.
#[derive(Default)]
pub struct StatusMarkerAssets {
    mesh: Option<Handle<Mesh>>,
    materials: Vec<Handle<StandardMaterial>>,
}

/// `Update`, after [`sync_units`]: one marker for each presented unit that has an active status
/// effect, above the unit (and above its flight height). A unit with several effects shows the
/// strongest: stun, then disabled weapon, then slow. A marker of a unit with no effect goes away.
#[allow(clippy::too_many_arguments)]
pub fn sync_status_markers(
    mut commands: Commands,
    presented: Res<Presented>,
    state: Res<ReplicaState>,
    acquired: Option<Res<AcquiredPackages>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut shown: Query<(Entity, &StatusMarker, &mut Transform)>,
    mut assets: Local<StatusMarkerAssets>,
) {
    use turts_net_protocol::StatusKind;
    let (Some(replica), Some(acquired)) = (state.replica.as_ref(), acquired) else {
        for (entity, ..) in &shown {
            commands.entity(entity).despawn();
        }
        return;
    };
    let now = replica.last_applied_tick.unwrap_or(0);
    // The strongest active effect of each unit: 0 stun, 1 disabled weapon, 2 slow.
    let mut strongest: HashMap<u32, usize> = HashMap::new();
    for row in replica.statuses.iter().filter(|row| row.until_tick >= now) {
        let rank = match row.effect {
            StatusKind::Stun => 0,
            StatusKind::DisableWeapon => 1,
            StatusKind::Slow { .. } => 2,
        };
        let entry = strongest.entry(row.unit.0).or_insert(rank);
        *entry = (*entry).min(rank);
    }
    if assets.mesh.is_none() {
        assets.mesh = Some(meshes.add(Cuboid::new(0.45, 0.45, 0.45)));
        assets.materials = [
            Color::srgb(0.2, 0.9, 1.0),
            Color::srgb(0.6, 0.6, 0.6),
            Color::srgb(1.0, 0.6, 0.1),
        ]
        .into_iter()
        .map(|colour| {
            materials.add(StandardMaterial {
                base_color: colour,
                unlit: true,
                ..default()
            })
        })
        .collect();
    }
    let Some(mesh) = assets.mesh.clone() else {
        return;
    };
    let mut have: HashSet<u32> = HashSet::new();
    for unit in &presented.units {
        let Some(&rank) = strongest.get(&unit.unit_id) else {
            continue;
        };
        let flight = flight_height(&acquired.0.content.catalog, &unit.content_id);
        let ground = crate::terrain::render::live_height_at(
            replica.terrain.as_ref(),
            unit.unit_id,
            unit.pos.x,
            unit.pos.y,
        )
        .unwrap_or(0.0);
        let translation = world_to_scene(unit.pos) + Vec3::Y * (ground + flight + 2.9);
        have.insert(unit.unit_id);
        if let Some((_, _, mut transform)) = shown
            .iter_mut()
            .find(|(_, marker, _)| marker.0 == unit.unit_id)
        {
            transform.translation = translation;
            continue;
        }
        commands.spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(assets.materials[rank].clone()),
            Transform {
                translation,
                rotation: Quat::from_euler(EulerRot::XYZ, 0.6, 0.0, 0.6),
                ..default()
            },
            StatusMarker(unit.unit_id),
        ));
    }
    for (entity, marker, _) in &shown {
        if !have.contains(&marker.0) {
            commands.entity(entity).despawn();
        }
    }
}

/// Public surface resource node mesh, keyed by its stable protocol id.
#[derive(Component)]
pub struct PresentedNode(pub u32);

/// The mesh and lift of each shown shape, by content id, and the one material of all units.
#[derive(Default)]
pub struct UnitAssets {
    meshes: HashMap<String, (Handle<Mesh>, f32)>,
    /// The flight height of each unit type that the client has met (API 0.2.26).
    flight: HashMap<String, f32>,
}

/// The height above the ground at which the client draws a unit of this type: the `height` of
/// its `Air` movement layer (API 0.2.26), 0 for a ground unit or an unknown type. The server
/// decides nothing from it: the sim has no height.
pub fn flight_height(catalog: &turts_mod_api::ContentCatalog, content_id: &str) -> f32 {
    turts_mod_api::ContentId::parse(content_id)
        .ok()
        .and_then(|id| catalog.units.get(&id))
        .and_then(|unit| unit.movement.as_ref())
        .map_or(0.0, |movement| movement.layer.height())
}

/// Shared unlit material handles for all slots. World visuals use these same assets.
#[derive(Resource, Default)]
pub struct SlotMaterials(pub Vec<Handle<StandardMaterial>>);

/// Keep one unit material per palette slot and share each handle with visual overlays.
fn sync_slot_materials(
    mut slots: ResMut<SlotMaterials>,
    acquired: Option<Res<AcquiredPackages>>,
    phase: Option<Res<Phase>>,
    state: Option<Res<ReplicaState>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !slots.0.is_empty() {
        return;
    }
    // Wait for Welcome before creating shared body and ring colours in a live client.
    let start = state
        .as_deref()
        .and_then(|state| state.match_start.as_ref());
    if phase.is_some() && start.is_none() {
        return;
    }
    let Some(acquired) = acquired else { return };
    let authored = acquired
        .0
        .presentation
        .interface
        .as_ref()
        .map(|interface| &interface.slot_colours);
    slots.0 = crate::palette::SLOT_RGB
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let colour_index = crate::palette::colour_index(index as u8, start);
            let fallback =
                &crate::palette::SLOT_RGB[colour_index.min(crate::palette::SLOT_RGB.len() - 1)];
            let colour = authored
                .and_then(|colours| colours.get(colour_index))
                .map_or_else(
                    || Color::srgb_u8(fallback[0], fallback[1], fallback[2]),
                    |hex| parse_hex(hex),
                );
            materials.add(StandardMaterial {
                base_color: colour,
                unlit: true,
                ..default()
            })
        })
        .collect();
    // The last entry is the neutral owner (API 0.2.27).
    let [red, green, blue] = crate::palette::NEUTRAL_RGB;
    let neutral = materials.add(StandardMaterial {
        base_color: Color::srgb_u8(red, green, blue),
        unlit: true,
        ..default()
    });
    slots.0.push(neutral);
}

fn parse_hex(value: &str) -> Color {
    let raw = value.strip_prefix('#').unwrap_or(value);
    if raw.len() != 6 {
        return Color::WHITE;
    }
    let Ok(red) = u8::from_str_radix(&raw[0..2], 16) else {
        return Color::WHITE;
    };
    let Ok(green) = u8::from_str_radix(&raw[2..4], 16) else {
        return Color::WHITE;
    };
    let Ok(blue) = u8::from_str_radix(&raw[4..6], 16) else {
        return Color::WHITE;
    };
    Color::srgb_u8(red, green, blue)
}

/// `Update`: on the first frame in `Phase::Joined`, spawn the camera, the light and the ground.
#[allow(clippy::too_many_arguments)]
pub fn setup_scene(
    mut commands: Commands,
    phase: Res<Phase>,
    acquired: Option<Res<AcquiredPackages>>,
    acquisition: Option<Res<Acquisition>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    settings: Res<crate::models::GraphicsSettings>,
    mut model_state: ResMut<crate::models::ModelState>,
    mut layered_materials: ResMut<Assets<crate::ground::GroundMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut done: Local<bool>,
) {
    if *done || !matches!(*phase, Phase::Joined { .. }) {
        return;
    }
    let Some(acquired) = acquired else { return };
    *done = true;
    let (width, depth) = acquired.0.map_size;
    let centre = Vec3::new(width / 2.0, 0.0, depth / 2.0);
    commands.spawn((Camera3d::default(), MainSceneCamera, Transform::default()));
    let light = acquisition
        .as_deref()
        .and_then(|acquisition| crate::camera::resolve_light(acquisition.accepted_archives()));
    let (directional, transform, ambient) = crate::camera::light_components(light.as_ref());
    commands.spawn((directional, transform));
    commands.insert_resource(ambient);
    let (ground_width, ground_depth) = crate::environment::ground_extent(
        (width, depth),
        acquired.0.presentation.environment.as_ref(),
    );
    let mut ground_mesh = Plane3d::default()
        .mesh()
        .size(ground_width, ground_depth)
        .build();
    let splat = crate::ground_splat::build_splat(
        &acquired.0.presentation,
        acquired.0.map_size,
        settings.quality,
        &mut images,
    );
    let mut ground_material = StandardMaterial::from(Color::srgb(0.25, 0.4, 0.25));
    if let Some(ground) = &acquired.0.presentation.ground {
        if let Some(bevy::mesh::VertexAttributeValues::Float32x2(uvs)) =
            ground_mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0)
        {
            for uv in uvs {
                let margin = acquired
                    .0
                    .presentation
                    .environment
                    .as_ref()
                    .map_or(0.0, |environment| environment.ground_margin);
                uv[0] = uv[0] * ground_width / ground.tile_size - margin / ground.tile_size;
                uv[1] = uv[1] * ground_depth / ground.tile_size - margin / ground.tile_size;
            }
        }
        let texture = |id: &str, srgb: bool, images: &mut Assets<Image>| -> Option<Handle<Image>> {
            let bytes = &acquired.0.presentation.images.get(id)?.bytes;
            let dynamic = image::load_from_memory(bytes).ok()?;
            // Keep the authored pixels for later quality changes, without a GPU copy.
            let mut image =
                Image::from_dynamic(dynamic, srgb, bevy::asset::RenderAssetUsages::MAIN_WORLD);
            image.sampler =
                bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
                    address_mode_u: bevy::image::ImageAddressMode::Repeat,
                    address_mode_v: bevy::image::ImageAddressMode::Repeat,
                    ..default()
                });
            Some(images.add(image))
        };
        ground_material.base_color = Color::WHITE;
        ground_material.base_color_texture = texture(&ground.base_colour, true, &mut images);
        ground_material.normal_map_texture = ground
            .normal
            .as_deref()
            .and_then(|id| texture(id, false, &mut images));
        ground_material.perceptual_roughness = 1.0;
    }
    let ground_source = crate::models::GroundSurface {
        base: ground_material.base_color_texture.clone(),
        normal: ground_material.normal_map_texture.clone(),
    };
    ground_material.base_color_texture = ground_source
        .base
        .as_ref()
        .map(|source| model_state.texture(source, settings.quality, &mut images));
    ground_material.normal_map_texture = ground_source
        .normal
        .as_ref()
        .map(|source| model_state.texture(source, settings.quality, &mut images));
    if splat.is_some() {
        // The layer array holds the base ground, so the material needs no base texture of its own.
        ground_material.base_color_texture = None;
    }
    let terrain = acquired.0.content.terrain.as_deref();
    let margin = acquired
        .0
        .presentation
        .environment
        .as_ref()
        .map_or(0., |environment| environment.ground_margin);
    let ground_origin = if let Some(layout) = terrain {
        let color = ground_material.base_color.to_linear().to_vec4().to_array();
        ground_material.base_color = Color::WHITE;
        ground_mesh = crate::terrain::mesh::margin(
            layout,
            margin,
            acquired
                .0
                .presentation
                .ground
                .as_ref()
                .map_or(1., |ground| ground.tile_size),
            color,
        );
        Vec3::ZERO
    } else {
        centre
    };
    // API 0.2.37: the own material of the cliff walls of a map with terrain.
    if terrain.is_some()
        && let Some(look) = crate::terrain::cliff::cliff_look(
            &acquired,
            splat.is_some(),
            settings.quality,
            &mut images,
            &mut model_state,
            &mut layered_materials,
        )
    {
        commands.insert_resource(look);
    }
    let mut entity = commands.spawn((
        ground_source,
        Mesh3d(meshes.add(ground_mesh)),
        Transform::from_translation(ground_origin),
    ));
    if terrain.is_some() {
        entity.insert(crate::terrain::render::MaterialSource);
        if margin <= 0. {
            entity.insert(Visibility::Hidden);
        }
    }
    let overlay = acquired
        .0
        .presentation
        .ground
        .as_ref()
        .and_then(|g| g.overlay.as_ref());
    // A map with terrain always takes the ground material: the placement overlay is painted by its shader.
    if overlay.is_some()
        || acquired.0.presentation.requires_fog
        || splat.is_some()
        || terrain.is_some()
    {
        let mut extension = crate::ground::GroundExtension::default();
        if let Some(layer) = overlay {
            let source = layer.base_colour.as_ref().and_then(|id| {
                let bytes = &acquired.0.presentation.images.get(id)?.bytes;
                let dynamic = image::load_from_memory(bytes).ok()?;
                let mut image =
                    Image::from_dynamic(dynamic, true, bevy::asset::RenderAssetUsages::MAIN_WORLD);
                image.sampler =
                    bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
                        address_mode_u: bevy::image::ImageAddressMode::Repeat,
                        address_mode_v: bevy::image::ImageAddressMode::Repeat,
                        ..default()
                    });
                Some(images.add(image))
            });
            extension.texture = source
                .as_ref()
                .map(|h| model_state.texture(h, settings.quality, &mut images));
            extension.layer = crate::ground::Layer::from_definition(layer);
            entity.insert(crate::ground::OverlaySource(source));
        }
        if let Some(splat) = splat.as_ref() {
            extension.set_splat(splat);
        }
        entity.insert(MeshMaterial3d(layered_materials.add(
            crate::ground::GroundMaterial {
                base: ground_material,
                extension,
            },
        )));
    } else {
        entity.insert(MeshMaterial3d(materials.add(ground_material)));
    }
    if let Some(splat) = splat {
        commands.insert_resource(splat);
    }
}

/// `Update`, after [`update_presented`]: one entity per presented unit. A new unit gets an
/// entity with the mesh of its visual. A shown unit moves to its presented position. A unit that
/// is gone from the record loses its entity. The entities never write back to the replica.
#[allow(clippy::too_many_arguments)]
pub fn sync_units(
    mut commands: Commands,
    presented: Res<Presented>,
    state: Res<ReplicaState>,
    acquired: Option<Res<AcquiredPackages>>,
    mut meshes: ResMut<Assets<Mesh>>,
    palette: Res<SlotMaterials>,
    mut shown: Query<(Entity, &PresentedUnit, &mut Transform)>,
    mut assets: Local<UnitAssets>,
    visual_events: Option<Res<crate::animation::VisualEvents>>,
    mut serial: Option<ResMut<crate::animation::BodySerial>>,
    mut animations: Query<&mut crate::animation::UnitAnimation>,
    combat: Option<Res<crate::fx::CombatPresentation>>,
    arms: Option<Res<crate::belts::arms::Arms>>,
) {
    let Some(acquired) = acquired else { return };
    let mut entities: HashMap<u32, Entity> = HashMap::new();
    for (entity, unit, _) in &shown {
        entities.insert(unit.0, entity);
    }
    let mut kept: HashSet<u32> = HashSet::new();
    for unit in &presented.units {
        let terrain = state
            .replica
            .as_ref()
            .and_then(|replica| replica.terrain.as_ref());
        if acquired.0.content.terrain.is_some() && terrain.is_none() {
            continue;
        }
        let flight = *assets
            .flight
            .entry(unit.content_id.clone())
            .or_insert_with(|| flight_height(&acquired.0.content.catalog, &unit.content_id));
        // A flying unit has no terrain contact: it is drawn `flight` above the base plane.
        let Some(ground) =
            crate::terrain::render::live_height_at(terrain, unit.unit_id, unit.pos.x, unit.pos.y)
                .or_else(|| (flight > 0.0).then_some(0.0))
        else {
            continue;
        };
        kept.insert(unit.unit_id);
        let position = world_to_scene(unit.pos) + Vec3::Y * (ground + flight);
        if let Some(&entity) = entities.get(&unit.unit_id) {
            if let Ok((_, _, mut transform)) = shown.get_mut(entity) {
                let lift = assets
                    .meshes
                    .get(&unit.content_id)
                    .map_or(0.0, |&(_, lift)| lift);
                let next_translation = position + Vec3::Y * lift;
                if transform.translation != next_translation {
                    transform.translation = next_translation;
                }
                if let Some(rotation) = state
                    .replica
                    .as_ref()
                    .and_then(|replica| replica.units.get(&unit.unit_id))
                    .and_then(|unit| unit.facing)
                    .map(facing_rotation)
                    // The model of an arm turns with its hand (T-72).
                    .map(|rotation| {
                        crate::belts::arms::body_rotation(
                            rotation,
                            arms.as_deref().and_then(|arms| arms.turn_of(unit.unit_id)),
                            acquired
                                .0
                                .presentation
                                .model_visuals
                                .contains_key(&unit.content_id),
                        )
                    })
                    && transform.rotation != rotation
                {
                    transform.rotation = rotation;
                }
            }
            continue;
        }
        let Some(shape) = acquired.0.content.shapes.get(&unit.content_id) else {
            continue;
        };
        let (mesh, lift) = assets
            .meshes
            .entry(unit.content_id.clone())
            .or_insert_with(|| (meshes.add(mesh_for(shape)), mesh_lift(shape)))
            .clone();
        let Some(owner_slot) = state
            .replica
            .as_ref()
            .and_then(|replica| replica.units.get(&unit.unit_id))
            .map(|unit| unit.owner_slot)
        else {
            continue;
        };
        let Some(material) = palette
            .0
            .get(crate::palette::owner_palette_index(
                owner_slot,
                palette.0.len(),
            ))
            .cloned()
        else {
            continue;
        };
        let rotation = state
            .replica
            .as_ref()
            .and_then(|replica| replica.units.get(&unit.unit_id))
            .and_then(|unit| unit.facing)
            .map(facing_rotation)
            .unwrap_or(Quat::IDENTITY);
        commands.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Transform {
                translation: position + Vec3::Y * lift,
                rotation,
                ..default()
            },
            PresentedUnit(unit.unit_id),
        ));
    }
    for (unit_id, entity) in entities {
        if !kept.contains(&unit_id) {
            if let Some(combat) = combat.as_deref()
                && let Some(&at) = if animations.get(entity).is_ok() {
                    combat.death_at.get(&unit_id)
                } else {
                    combat.model_remove_at.get(&unit_id)
                }
                && at > combat.now
            {
                let remove_model = animations.get(entity).is_err();
                if let Some(pose) = combat.authorized_death_pose(unit_id) {
                    commands.entity(entity).insert(pose);
                }
                commands
                    .entity(entity)
                    .remove::<PresentedUnit>()
                    .insert(crate::fx::PendingDeath { at, remove_model });
                continue;
            }
            if (visual_events
                .as_ref()
                .is_some_and(|e| e.destroyed.contains(&unit_id))
                || combat
                    .as_ref()
                    .is_some_and(|fx| fx.released_deaths.contains(&unit_id)))
                && let Ok(mut animation) = animations.get_mut(entity)
            {
                animation.dead = true;
                animation.current = None;
                if let Some(pose) = combat
                    .as_deref()
                    .and_then(|fx| fx.authorized_death_pose(unit_id))
                {
                    commands.entity(entity).insert(pose);
                }
                let ground_y = shown.get(entity).map_or(0., |(_, _, t)| t.translation.y);
                let body_serial = if let Some(serial) = serial.as_deref_mut() {
                    serial.0 += 1;
                    serial.0
                } else {
                    0
                };
                commands.entity(entity).remove::<PresentedUnit>().insert(
                    crate::animation::VisualBody {
                        age: 0.,
                        ground_y,
                        serial: body_serial,
                    },
                );
            } else {
                commands.entity(entity).despawn();
            }
        }
    }
}

/// Convert authored map facing to a visual yaw. Missing facing keeps the shape's default pose.
pub fn facing_rotation(facing: turts_net_protocol::Facing) -> Quat {
    let yaw = match facing {
        turts_net_protocol::Facing::PosY => 0.0,
        turts_net_protocol::Facing::PosX => std::f32::consts::FRAC_PI_2,
        turts_net_protocol::Facing::NegY => std::f32::consts::PI,
        turts_net_protocol::Facing::NegX => -std::f32::consts::FRAC_PI_2,
    };
    Quat::from_rotation_y(yaw)
}

/// The window path of presentation: the scene and the unit entities.
pub struct UnitRenderPlugin;

impl Plugin for UnitRenderPlugin {
    fn build(&self, app: &mut App) {
        crate::models::register_gpu_readiness(app);
        crate::ground::register(app);
        crate::fx::particles::register(app);
        crate::fx::flash::register(app);
        crate::animation::shared_skin::register(app);
        app.init_resource::<crate::environment::EnvironmentObservation>()
            .init_resource::<SlotMaterials>()
            .init_resource::<crate::models::ModelState>()
            .init_resource::<crate::belts::draw::BeltItemsDrawn>()
            .init_resource::<crate::models::GraphicsSettings>()
            .init_resource::<crate::animation::AnimationLibrary>()
            .init_resource::<crate::animation::VisualEvents>()
            .init_resource::<crate::fx::flash::EffectSettings>()
            .init_resource::<crate::fx::flash::FlashMaterials>()
            .init_resource::<crate::fx::CombatPresentation>()
            .init_resource::<crate::fx::emitters::Emitters>()
            .init_resource::<crate::fx::ribbons::Ribbons>()
            .init_resource::<crate::fx::decals::DecalInstances>()
            .init_resource::<crate::fx::model_particles::ModelPictures>()
            .init_resource::<crate::fx::emitters::EffectSounds>()
            .init_resource::<crate::fx::camera_feedback::FlashLights>()
            .init_resource::<crate::fx::warnings::WarningPulse>()
            .init_resource::<crate::animation::BodySerial>()
            .init_resource::<crate::animation::SharedPoses>();
        app.add_systems(
            Update,
            crate::fx::warnings::update_warning_pulse.after(crate::feedback::FeedbackSet),
        );
        app.add_systems(
            PostUpdate,
            crate::fx::camera_feedback::shake_camera
                .before(bevy::transform::TransformSystems::Propagate),
        );
        app.add_systems(
            PostUpdate,
            (
                crate::animation::group_crowd_poses
                    .after(bevy::animation::advance_animations)
                    .before(bevy::animation::animate_targets),
                crate::animation::copy_crowd_poses
                    .after(bevy::animation::animate_targets)
                    .before(bevy::transform::TransformSystems::Propagate),
            ),
        );
        crate::terrain::mesh::read_look_off();
        app.init_resource::<crate::terrain::render::ChunkRender>()
            .init_resource::<crate::terrain::present::WorkPanel>();
        app.add_systems(
            Update,
            (
                crate::terrain::present::panel,
                crate::terrain::present::preview,
            )
                .after(crate::core_adapter::CoreAdapterSet),
        );
        app.add_systems(
            Update,
            crate::drag_box::show_drag_box.after(crate::core_adapter::CoreAdapterSet),
        );
        app.add_systems(Update, sync_status_markers.after(sync_units));
        // API 0.2.34: the ground layers follow the graphics quality.
        app.add_systems(Update, crate::ground_splat::sync_splat_quality);
        app.add_systems(
            Update,
            crate::decor::sync_decor.after(crate::models::sync_models),
        );
        // API 0.2.39: the items on the belts, as instances of the look of each item type.
        app.add_systems(
            Update,
            crate::belts::draw::draw_belt_items
                .after(crate::belts::update_belt_items)
                .after(crate::models::sync_models),
        );
        // API 0.2.40: the moving surface and the bed of each belt piece, and the boom of each arm.
        app.add_systems(
            Update,
            (
                crate::belts::surface::draw_belt_surfaces
                    .after(sync_units)
                    .after(crate::models::sync_models),
                crate::belts::surface::draw_arm_booms,
            )
                .after(crate::belts::update_belt_items),
        );
        // API 0.2.32: the turrets that turn and the rotors that spin.
        app.add_systems(
            Update,
            crate::parts::animate_parts.after(crate::models::sync_models),
        );
        app.add_systems(
            Update,
            (
                (setup_scene, crate::terrain::render::sync).chain(),
                (
                    crate::environment::sync_camera,
                    crate::environment::draw_boundary,
                    crate::environment::capture,
                )
                    .chain(),
                sync_slot_materials,
                crate::animation::collect_events,
                crate::fx::update_combat,
                sync_units,
                sync_nodes,
                crate::models::sync_models,
                crate::models::quality_lighting,
                (
                    crate::models::sync_ground_quality,
                    crate::ground::sync_quality,
                )
                    .chain(),
                crate::fx::release_deaths,
                crate::animation::animate_units,
                crate::animation::age_bodies,
                crate::fx::emitters::emit_effects,
                crate::fx::camera_feedback::update_lights,
                crate::fx::particles::update_particles,
                crate::fx::model_particles::update_model_particles,
                crate::fx::decals::draw_decals,
                crate::fx::ribbons::draw_ribbons,
                crate::fx::flash::flash_models,
            )
                .chain()
                .after(update_presented),
        );
    }
}

#[derive(Default)]
pub struct NodeAssets {
    meshes: HashMap<String, (Handle<Mesh>, f32)>,
    material: Option<Handle<StandardMaterial>>,
}

/// Public nodes are rendered from the coherent replica and downloaded shape catalog.
pub fn sync_nodes(
    mut commands: Commands,
    state: Res<ReplicaState>,
    acquired: Option<Res<AcquiredPackages>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut shown: Query<(Entity, &PresentedNode, &mut Transform)>,
    mut assets: Local<NodeAssets>,
) {
    let Some(replica) = state.replica.as_ref() else {
        return;
    };
    let Some(acquired) = acquired else {
        return;
    };
    let mut entities = HashMap::new();
    for (entity, node, _) in &shown {
        entities.insert(node.0, entity);
    }
    let mut kept = HashSet::new();
    for node in replica.nodes.values() {
        let radius = declared_node_pick_radius(&acquired.0.content, &node.content_id).unwrap_or(0.);
        let Some(ground) = crate::terrain::render::infrastructure_height(
            acquired.0.content.terrain.as_deref(),
            node.pos,
            radius,
        ) else {
            continue;
        };
        kept.insert(node.id.0);
        let pos = world_to_scene(node.pos) + Vec3::Y * ground;
        if let Some(&entity) = entities.get(&node.id.0) {
            if let Ok((_, _, mut transform)) = shown.get_mut(entity) {
                let lift = assets
                    .meshes
                    .get(&node.content_id)
                    .map_or(0.0, |(_, lift)| *lift);
                transform.translation = pos + Vec3::Y * lift;
            }
            continue;
        }
        let Some(shape) = acquired.0.content.shapes.get(&node.content_id) else {
            continue;
        };
        let (mesh, lift) = assets
            .meshes
            .entry(node.content_id.clone())
            .or_insert_with(|| (meshes.add(mesh_for(shape)), mesh_lift(shape)))
            .clone();
        let material = assets
            .material
            .get_or_insert_with(|| materials.add(Color::srgb(0.72, 0.62, 0.31)))
            .clone();
        commands.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Transform::from_translation(pos + Vec3::Y * lift),
            PresentedNode(node.id.0),
        ));
    }
    for (id, entity) in entities {
        if !kept.contains(&id) {
            commands.entity(entity).despawn();
        }
    }
}
