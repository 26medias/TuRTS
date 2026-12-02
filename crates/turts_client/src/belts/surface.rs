//! Draw the belt itself and the boom of an arm (T-72; API 0.2.40).
//!
//! A belt visual with `belt.surface` gets a moving surface on each piece, at the carrying height: a
//! straight strip, or a quarter arc on a piece that turns (the same arc that the items follow). One
//! texture with one cross bar for each slot repeats along the strip, and the material moves the
//! texture at the speed of the belt. All the pieces of one belt type share the three meshes (straight,
//! turn from the left, turn from the right) and the one material, so the renderer draws them as
//! instances.
//!
//! With no model, the engine also draws the bed of the belt: a body and two side rails that follow the
//! same path. The bed takes the place of the mesh of the shape on the entity of the unit, so it keeps
//! the colour of the owner, and a corner is a curve.
//!
//! An arm with no model gets a boom from its centre to its hand.

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use super::{BeltItems, Turn, arms::Arms};
use crate::ingest::ReplicaState;
use crate::join::AcquiredPackages;
use crate::models::ModelInstance;
use crate::render::{PresentedUnit, mesh_lift};

/// The segments of the arc of a piece that turns.
const ARC_SEGMENTS: usize = 8;
/// How far the surface is above the carrying height, so that it does not fight with a face there.
const SURFACE_GAP: f32 = 0.004;
/// How far the body of the bed is below the surface.
const BED_GAP: f32 = 0.01;
/// The height of a side rail above the carrying height, as a part of the width of the bed.
const RAIL_RISE: f32 = 0.06;
/// The default colours of the surface and of its cross bars.
const SURFACE_COLOUR: &str = "#2a2d33";
const MARK_COLOUR: &str = "#7b838f";
/// The rows of the surface texture for one slot, and the rows of them that the cross bar takes.
const TEXTURE_ROWS: usize = 16;
const BAR_ROWS: usize = 2;
/// The thickness of the boom of an arm, and how far it is above the base of the item in the hand.
const BOOM_THICKNESS: f32 = 0.08;
const BOOM_ABOVE_ITEM: f32 = 0.22;

/// Marks the moving surface of one belt piece.
#[derive(Component)]
pub struct BeltSurfacePart;

/// Marks the boom of one arm.
#[derive(Component)]
pub struct ArmBoom;

/// One point of the centre line of a piece, in the frame of the piece: the centre of the piece is the
/// origin, `x` goes to the right of the direction of travel at the exit, and `y` goes along it (it is
/// the z axis of the scene).
#[derive(Debug, Clone, Copy, PartialEq)]
struct PathPoint {
    at: Vec2,
    tangent: Vec2,
    /// 0 at the entry edge and 1 at the exit edge.
    along: f32,
}

impl PathPoint {
    /// The point `across` to the right of the centre line, at `height`.
    fn point(&self, across: f32, height: f32) -> Vec3 {
        let at = self.at + Vec2::new(self.tangent.y, -self.tangent.x) * across;
        Vec3::new(at.x, height, at.y)
    }
}

/// The centre line of a piece: straight, or the quarter circle of `Chain::place` from the middle of
/// the entry edge to the middle of the exit edge.
fn centre_line(turn: Turn, pitch: f32) -> Vec<PathPoint> {
    let half = pitch * 0.5;
    let dir = Vec2::Y;
    let from = match turn {
        Turn::Straight => {
            return [(-half, 0.0), (half, 1.0)]
                .map(|(along_dir, along)| PathPoint {
                    at: dir * along_dir,
                    tangent: dir,
                    along,
                })
                .to_vec();
        }
        Turn::FromLeft => Vec2::X,
        Turn::FromRight => Vec2::NEG_X,
    };
    let centre = (dir - from) * half;
    (0..=ARC_SEGMENTS)
        .map(|step| {
            let along = step as f32 / ARC_SEGMENTS as f32;
            let (sin, cos) = (along * FRAC_PI_2).sin_cos();
            PathPoint {
                at: centre + (from * sin - dir * cos) * half,
                tangent: from * cos + dir * sin,
                along,
            }
        })
        .collect()
}

#[derive(Default)]
struct MeshBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colours: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl MeshBuilder {
    /// A flat face. The corners go around the face, counter-clockwise for the side that shows.
    /// `shade` darkens the face (the colour of the material times `shade`).
    fn quad(&mut self, corners: [Vec3; 4], uvs: [[f32; 2]; 4], shade: f32) {
        let normal = (corners[1] - corners[0])
            .cross(corners[3] - corners[0])
            .normalize_or_zero();
        let first = self.positions.len() as u32;
        for (corner, uv) in corners.into_iter().zip(uvs) {
            self.positions.push(corner.to_array());
            self.normals.push(normal.to_array());
            self.uvs.push(uv);
            self.colours.push([shade, shade, shade, 1.0]);
        }
        self.indices
            .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }

    /// The faces between the points `from` and `to` of the profile (each one is the distance across and
    /// the height), along the whole path. A face shows on the left side of the way from `from` to
    /// `to`, seen along the direction of travel: a way from the left to the right shows from above.
    /// `slots` gives the texture one repeat for each slot; with `None` the face has no texture.
    fn sweep(
        &mut self,
        path: &[PathPoint],
        from: (f32, f32),
        to: (f32, f32),
        slots: Option<f32>,
        shade: f32,
    ) {
        for pair in path.windows(2) {
            let v = |point: &PathPoint| slots.map_or(0.0, |slots| point.along * slots);
            self.quad(
                [
                    pair[0].point(from.0, from.1),
                    pair[1].point(from.0, from.1),
                    pair[1].point(to.0, to.1),
                    pair[0].point(to.0, to.1),
                ],
                [
                    [0.0, v(&pair[0])],
                    [0.0, v(&pair[1])],
                    [1.0, v(&pair[1])],
                    [1.0, v(&pair[0])],
                ],
                shade,
            );
        }
    }

    /// The face that closes the box from `low` to `high` (each one is the distance across and the
    /// height) at the two ends of the path.
    fn caps(&mut self, path: &[PathPoint], low: (f32, f32), high: (f32, f32), shade: f32) {
        let (Some(first), Some(last)) = (path.first(), path.last()) else {
            return;
        };
        let plain = [[0.0, 0.0]; 4];
        self.quad(
            [
                first.point(low.0, low.1),
                first.point(low.0, high.1),
                first.point(high.0, high.1),
                first.point(high.0, low.1),
            ],
            plain,
            shade,
        );
        self.quad(
            [
                last.point(low.0, low.1),
                last.point(high.0, low.1),
                last.point(high.0, high.1),
                last.point(low.0, high.1),
            ],
            plain,
            shade,
        );
    }

    fn build(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colours);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }
}

/// The moving surface of one piece: a strip of `width` at `height` above the origin, with one repeat
/// of the texture for each slot.
fn surface_mesh(turn: Turn, pitch: f32, width: f32, height: f32, slots: u8) -> Mesh {
    let mut builder = MeshBuilder::default();
    let half = width * 0.5;
    builder.sweep(
        &centre_line(turn, pitch),
        (-half, height),
        (half, height),
        Some(f32::from(slots)),
        1.0,
    );
    builder.build()
}

/// The sizes of the bed of a belt piece.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BedSize {
    pitch: f32,
    /// The width of the bed and the width of the moving surface between the rails.
    width: f32,
    surface_width: f32,
    /// The carrying height above the ground.
    carry: f32,
    /// The height of the origin of the mesh above the ground: the lift of the shape of the unit.
    lift: f32,
}

/// The bed of one piece: a body under the surface and a rail on each side, from the ground up.
fn bed_mesh(turn: Turn, size: BedSize) -> Mesh {
    let path = centre_line(turn, size.pitch);
    let outer = size.width * 0.5;
    let inner = (size.surface_width * 0.5).min(outer);
    let ground = -size.lift;
    let floor = (size.carry - BED_GAP).max(0.0) - size.lift;
    let top = size.carry + RAIL_RISE * size.width - size.lift;
    let mut builder = MeshBuilder::default();
    let mut face = |from: (f32, f32), to: (f32, f32), shade: f32| {
        if from != to {
            builder.sweep(&path, from, to, None, shade);
        }
    };
    face((-outer, ground), (-outer, top), 0.7);
    face((-outer, top), (-inner, top), 1.0);
    face((-inner, top), (-inner, floor), 0.55);
    face((-inner, floor), (inner, floor), 0.4);
    face((inner, floor), (inner, top), 0.55);
    face((inner, top), (outer, top), 1.0);
    face((outer, top), (outer, ground), 0.7);
    if inner < outer {
        builder.caps(&path, (-outer, ground), (-inner, top), 0.6);
        builder.caps(&path, (inner, ground), (outer, top), 0.6);
    }
    builder.caps(&path, (-inner, ground), (inner, floor), 0.6);
    builder.build()
}

/// The texture of the moving surface: one slot long, with a cross bar at its start. It repeats.
fn surface_image(colour: Color, mark: Color) -> Image {
    let data: Vec<u8> = (0..TEXTURE_ROWS)
        .flat_map(|row| {
            let colour = if row < BAR_ROWS { mark } else { colour };
            colour.to_srgba().to_u8_array().repeat(2)
        })
        .collect();
    let mut image = Image::new(
        Extent3d {
            width: 2,
            height: TEXTURE_ROWS as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// How far the texture of a belt that moves `slots_per_second` is moved at `seconds`: a pattern on
/// the surface goes one slot (one repeat of the texture) towards the exit for each slot of travel.
fn surface_shift(seconds: f64, slots_per_second: f32) -> f32 {
    -((seconds * f64::from(slots_per_second)).fract() as f32)
}

fn parse_hex(value: &str) -> Option<Color> {
    let channel = |at: usize| u8::from_str_radix(value.get(at..at + 2)?, 16).ok();
    (value.len() == 7 && value.starts_with('#'))
        .then(|| Some(Color::srgb_u8(channel(1)?, channel(3)?, channel(5)?)))
        .flatten()
}

/// What the drawing of the pieces of one belt type shares.
struct KindLook {
    /// In the order of `Turn::ALL`.
    surfaces: [Handle<Mesh>; 3],
    /// The bed, when the visual has no model.
    beds: Option<[Handle<Mesh>; 3]>,
    material: Handle<StandardMaterial>,
    slots_per_second: f32,
}

fn turn_index(turn: Turn) -> usize {
    Turn::ALL
        .iter()
        .position(|&candidate| candidate == turn)
        .unwrap_or(0)
}

/// The look of the belt type `id`, or `None` when its visual has no `belt.surface`.
fn kind_look(
    id: &str,
    acquired: &crate::acquire::Acquired,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<KindLook> {
    let look = acquired.presentation.belt_looks.get(id)?;
    let surface = look.surface.as_ref()?;
    let unit = acquired
        .content
        .catalog
        .units
        .get(&turts_mod_api::ContentId::parse(id).ok()?)?;
    let conveyor = unit.conveyor.as_ref()?;
    let turts_mod_api::Footprint::Circle { radius } = unit.footprint;
    let pitch = radius * 2.0;
    let shape = acquired.content.shapes.get(id)?;
    let lift = mesh_lift(shape);
    let carry = look.carry_height.unwrap_or(2.0 * lift);
    let width = match *shape {
        turts_mod_api::Shape::Cuboid { x, .. } => x,
        turts_mod_api::Shape::Capsule { radius, .. } => 2.0 * radius,
    }
    .min(pitch);
    let surface_width = surface.width.min(width);
    let colour = |value: &Option<String>, default: &str| {
        value
            .as_deref()
            .and_then(parse_hex)
            .or_else(|| parse_hex(default))
            .unwrap_or(Color::BLACK)
    };
    let image = images.add(surface_image(
        colour(&surface.colour, SURFACE_COLOUR),
        colour(&surface.mark, MARK_COLOUR),
    ));
    let beds = (!acquired.presentation.model_visuals.contains_key(id)).then(|| {
        Turn::ALL.map(|turn| {
            meshes.add(bed_mesh(
                turn,
                BedSize {
                    pitch,
                    width,
                    surface_width,
                    carry,
                    lift,
                },
            ))
        })
    });
    Some(KindLook {
        surfaces: Turn::ALL.map(|turn| {
            meshes.add(surface_mesh(
                turn,
                pitch,
                surface_width,
                carry + SURFACE_GAP,
                conveyor.slots_per_piece,
            ))
        }),
        beds,
        material: materials.add(StandardMaterial {
            base_color_texture: Some(image),
            perceptual_roughness: 0.9,
            ..default()
        }),
        slots_per_second: conveyor.slots_per_second as f32,
    })
}

#[derive(Default)]
pub(crate) struct Surfaces {
    /// By the content id of the belt unit.
    looks: HashMap<String, Option<KindLook>>,
    entities: Vec<Entity>,
    /// The entities that are not hidden.
    live: usize,
    /// The bed mesh of each piece that the engine draws the bed of.
    beds: HashMap<u32, Handle<Mesh>>,
    epoch: u64,
    /// The layout that the entities show, when each piece of it had its ground.
    layout: Option<u64>,
}

/// `Update`, after `update_belt_items` and `sync_units`: the moving surface of each belt piece, and the
/// bed in the place of the shape of a piece with no model.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn draw_belt_surfaces(
    mut commands: Commands,
    items: Res<BeltItems>,
    state: Res<ReplicaState>,
    acquired: Option<Res<AcquiredPackages>>,
    time: Res<Time>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut parts: Query<
        (
            &mut Transform,
            &mut Visibility,
            &mut Mesh3d,
            &mut MeshMaterial3d<StandardMaterial>,
        ),
        With<BeltSurfacePart>,
    >,
    mut units: Query<
        (&PresentedUnit, &mut Mesh3d),
        (Without<BeltSurfacePart>, Without<ModelInstance>),
    >,
    mut surfaces: Local<Surfaces>,
) {
    let Some(acquired) = acquired else { return };
    let surfaces = &mut *surfaces;
    if surfaces.epoch != items.epoch() {
        // Another match: the looks of the old packages go.
        for entity in surfaces.entities.drain(..) {
            commands.entity(entity).despawn();
        }
        *surfaces = Surfaces {
            epoch: items.epoch(),
            ..default()
        };
    }
    for look in surfaces.looks.values().flatten() {
        if let Some(mut material) = materials.get_mut(&look.material) {
            material.uv_transform.translation.y =
                surface_shift(time.elapsed_secs_f64(), look.slots_per_second);
        }
    }
    if surfaces.layout != Some(items.layout())
        && let Some(replica) = state.replica.as_ref()
    {
        let terrain = replica.terrain.as_ref();
        let mut complete = true;
        let mut used = 0;
        surfaces.beds.clear();
        for piece in items.pieces() {
            let Some(unit) = replica.units.get(&piece.id) else {
                continue;
            };
            let look = surfaces
                .looks
                .entry(unit.content_id.clone())
                .or_insert_with(|| {
                    kind_look(
                        &unit.content_id,
                        &acquired.0,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                    )
                });
            let Some(look) = look else { continue };
            let turn = turn_index(piece.turn);
            if let Some(beds) = &look.beds {
                surfaces.beds.insert(piece.id, beds[turn].clone());
            }
            let Some(ground) =
                crate::terrain::render::live_height_at(terrain, piece.id, piece.at.x, piece.at.y)
            else {
                // As for a unit: nothing stands on the ground before the terrain is there.
                complete = false;
                continue;
            };
            let transform = Transform {
                translation: Vec3::new(piece.at.x, ground, piece.at.y),
                rotation: Quat::from_rotation_y(piece.dir.x.atan2(piece.dir.y)),
                scale: Vec3::ONE,
            };
            let mesh = &look.surfaces[turn];
            if let Some(&entity) = surfaces.entities.get(used) {
                if let Ok((mut shown, mut visibility, mut shown_mesh, mut shown_material)) =
                    parts.get_mut(entity)
                {
                    if *shown != transform {
                        *shown = transform;
                    }
                    if *visibility != Visibility::Inherited {
                        *visibility = Visibility::Inherited;
                    }
                    if shown_mesh.0 != *mesh {
                        shown_mesh.0 = mesh.clone();
                    }
                    if shown_material.0 != look.material {
                        shown_material.0 = look.material.clone();
                    }
                }
            } else {
                surfaces.entities.push(
                    commands
                        .spawn((
                            BeltSurfacePart,
                            Mesh3d(mesh.clone()),
                            MeshMaterial3d(look.material.clone()),
                            transform,
                            Visibility::Inherited,
                            NotShadowCaster,
                        ))
                        .id(),
                );
            }
            used += 1;
        }
        for &entity in surfaces.entities.iter().take(surfaces.live).skip(used) {
            if let Ok((_, mut visibility, ..)) = parts.get_mut(entity) {
                *visibility = Visibility::Hidden;
            }
        }
        surfaces.live = used;
        surfaces.layout = complete.then_some(items.layout());
    }
    // The entity of a unit can come after the layout: look at each one in each frame.
    for (unit, mut mesh) in &mut units {
        if let Some(bed) = surfaces.beds.get(&unit.0)
            && mesh.0 != *bed
        {
            mesh.0 = bed.clone();
        }
    }
}

#[derive(Default)]
pub(crate) struct Booms {
    look: Option<(Handle<Mesh>, Handle<StandardMaterial>)>,
    entities: Vec<Entity>,
    live: usize,
    version: Option<u64>,
}

/// The place of the boom of an arm: from the centre of the arm to its hand, above the item.
fn boom_transform(pose: &super::arms::ArmPose, ground: f32) -> Transform {
    let middle = (pose.at + pose.hand) * 0.5;
    Transform {
        translation: Vec3::new(middle.x, ground + pose.hand_top + BOOM_ABOVE_ITEM, middle.y),
        rotation: Quat::from_rotation_y(pose.yaw),
        scale: Vec3::new(BOOM_THICKNESS, BOOM_THICKNESS, pose.reach),
    }
}

/// `Update`, after `update_belt_items`: the boom of each arm that the view follows and that has no
/// model. An arm with a model turns as a whole (`render::sync_units`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_arm_booms(
    mut commands: Commands,
    arms: Res<Arms>,
    state: Res<ReplicaState>,
    acquired: Option<Res<AcquiredPackages>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut shown: Query<(&mut Transform, &mut Visibility), With<ArmBoom>>,
    mut booms: Local<Booms>,
) {
    let (Some(acquired), Some(replica)) = (acquired, state.replica.as_ref()) else {
        return;
    };
    if booms.version == Some(arms.version()) {
        return;
    }
    let booms = &mut *booms;
    let (mesh, material) = booms
        .look
        .get_or_insert_with(|| {
            (
                meshes.add(Cuboid::new(1.0, 1.0, 1.0)),
                materials.add(StandardMaterial {
                    base_color: Color::srgb(0.2, 0.21, 0.24),
                    perceptual_roughness: 0.6,
                    ..default()
                }),
            )
        })
        .clone();
    let terrain = replica.terrain.as_ref();
    let mut complete = true;
    let mut used = 0;
    for pose in arms.poses() {
        let has_model = replica.units.get(&pose.unit).is_none_or(|unit| {
            acquired
                .0
                .presentation
                .model_visuals
                .contains_key(&unit.content_id)
        });
        if has_model {
            continue;
        }
        let Some(ground) =
            crate::terrain::render::live_height_at(terrain, pose.unit, pose.at.x, pose.at.y)
        else {
            complete = false;
            continue;
        };
        let transform = boom_transform(pose, ground);
        if let Some(&entity) = booms.entities.get(used) {
            if let Ok((mut placed, mut visibility)) = shown.get_mut(entity) {
                if *placed != transform {
                    *placed = transform;
                }
                if *visibility != Visibility::Inherited {
                    *visibility = Visibility::Inherited;
                }
            }
        } else {
            booms.entities.push(
                commands
                    .spawn((
                        ArmBoom,
                        Mesh3d(mesh.clone()),
                        MeshMaterial3d(material.clone()),
                        transform,
                        Visibility::Inherited,
                        NotShadowCaster,
                    ))
                    .id(),
            );
        }
        used += 1;
    }
    for &entity in booms.entities.iter().take(booms.live).skip(used) {
        if let Ok((_, mut visibility)) = shown.get_mut(entity) {
            *visibility = Visibility::Hidden;
        }
    }
    booms.live = used;
    booms.version = complete.then_some(arms.version());
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    fn positions(mesh: &Mesh) -> Vec<Vec3> {
        match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(values)) => {
                values.iter().copied().map(Vec3::from_array).collect()
            }
            other => panic!("positions: {other:?}"),
        }
    }

    fn uvs(mesh: &Mesh) -> Vec<Vec2> {
        match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(VertexAttributeValues::Float32x2(values)) => {
                values.iter().copied().map(Vec2::from_array).collect()
            }
            other => panic!("uvs: {other:?}"),
        }
    }

    fn triangles(mesh: &Mesh) -> Vec<[Vec3; 3]> {
        let points = positions(mesh);
        let Some(Indices::U32(indices)) = mesh.indices() else {
            panic!("the mesh has u32 indices");
        };
        indices
            .chunks_exact(3)
            .map(|corner| [0, 1, 2].map(|at| points[corner[at] as usize]))
            .collect()
    }

    fn bounds(mesh: &Mesh) -> (Vec3, Vec3) {
        positions(mesh).into_iter().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(low, high), point| (low.min(point), high.max(point)),
        )
    }

    fn near(a: Vec2, b: Vec2) -> bool {
        a.distance(b) < 1.0e-5
    }

    /// The centre line of a piece starts at the middle of its entry edge and ends at the middle of
    /// its exit edge, with the direction of travel at each end. So the surface of one piece joins the
    /// surface of the next piece, and it is the path of the items (`Chain::place`). Red when the arc
    /// of a turn bends to the wrong side.
    #[test]
    fn the_centre_line_joins_the_edge_middles() {
        for (turn, entry, entry_tangent) in [
            (Turn::Straight, Vec2::new(0.0, -1.0), Vec2::Y),
            // Seen along the travel (+y), -x is the left.
            (Turn::FromLeft, Vec2::new(-1.0, 0.0), Vec2::X),
            (Turn::FromRight, Vec2::new(1.0, 0.0), Vec2::NEG_X),
        ] {
            let line = centre_line(turn, 2.0);
            let (first, last) = (line[0], line[line.len() - 1]);
            assert!(near(first.at, entry), "{turn:?}: {first:?}");
            assert!(near(first.tangent, entry_tangent), "{turn:?}: {first:?}");
            assert!(near(last.at, Vec2::new(0.0, 1.0)), "{turn:?}: {last:?}");
            assert!(near(last.tangent, Vec2::Y), "{turn:?}: {last:?}");
            assert_eq!((first.along, last.along), (0.0, 1.0));
            for pair in line.windows(2) {
                assert!(pair[1].along > pair[0].along);
                assert!(pair[0].at.abs().max_element() <= 1.0 + 1.0e-5);
            }
        }
        // The arc of a turn is a quarter circle about the inner corner of the piece.
        for point in centre_line(Turn::FromLeft, 2.0) {
            assert!((point.at.distance(Vec2::new(-1.0, 1.0)) - 1.0).abs() < 1.0e-5);
        }
    }

    /// The surface is a strip of the given width at the given height, it shows from above, and its
    /// texture has one repeat for each slot from the entry to the exit. Red when the strip is too
    /// wide, when a face looks down (it would not show), and when the texture does not count the
    /// slots (the cross bars would not be one for each item place).
    #[test]
    fn the_surface_is_a_strip_that_shows_from_above_with_one_repeat_for_each_slot() {
        let straight = surface_mesh(Turn::Straight, 1.0, 0.7, 0.3, 4);
        let (low, high) = bounds(&straight);
        assert!(
            (low - Vec3::new(-0.35, 0.3, -0.5)).length() < 1.0e-5,
            "{low}"
        );
        assert!(
            (high - Vec3::new(0.35, 0.3, 0.5)).length() < 1.0e-5,
            "{high}"
        );
        for turn in Turn::ALL {
            let mesh = surface_mesh(turn, 1.0, 0.7, 0.3, 4);
            for [a, b, c] in triangles(&mesh) {
                assert!((b - a).cross(c - a).y > 0.0, "{turn:?}: a face looks down");
            }
            let points = positions(&mesh);
            let (mut least, mut most) = (f32::MAX, f32::MIN);
            for (point, uv) in points.iter().zip(uvs(&mesh)) {
                assert!((point.y - 0.3).abs() < 1.0e-6);
                assert!(point.x.abs() <= 0.5 + 1.0e-5 && point.z.abs() <= 0.5 + 1.0e-5);
                assert!(uv.x == 0.0 || uv.x == 1.0);
                least = least.min(uv.y);
                most = most.max(uv.y);
            }
            assert_eq!((least, most), (0.0, 4.0), "{turn:?}");
        }
        // The exit edge of each form is the same: the front edge of the piece.
        for turn in Turn::ALL {
            let mesh = surface_mesh(turn, 1.0, 0.7, 0.3, 4);
            let exit: Vec<Vec3> = positions(&mesh)
                .into_iter()
                .zip(uvs(&mesh))
                .filter(|(_, uv)| uv.y == 4.0)
                .map(|(point, _)| point)
                .collect();
            assert!(!exit.is_empty());
            for point in exit {
                assert!((point.z - 0.5).abs() < 1.0e-5 && point.x.abs() <= 0.35 + 1.0e-5);
            }
        }
    }

    /// The pattern of the surface goes towards the exit at the speed of the belt: the texture
    /// coordinate of a mark on the surface grows along the travel, so the shift of the texture goes
    /// down, by one repeat for each slot. Red when the surface moves the wrong way or at another
    /// speed.
    #[test]
    fn the_surface_moves_towards_the_exit_at_the_speed_of_the_belt() {
        assert_eq!(surface_shift(0.0, 8.0), 0.0);
        // After 1/16 s a belt of 8 slots for each second went half a slot.
        assert!((surface_shift(0.0625, 8.0) + 0.5).abs() < 1.0e-6);
        // The mark that was at the texture coordinate 1.0 (at uv' = uv + shift = 1.0) is now at the
        // coordinate 1.5 of the mesh: half a slot nearer to the exit.
        let mark = 1.0;
        assert!((mark - surface_shift(0.0625, 8.0) - 1.5).abs() < 1.0e-6);
        // The shift stays in one repeat, also after a long time.
        let late = surface_shift(100_000.03125, 8.0);
        assert!((-1.0..=0.0).contains(&late));
        assert!((late + 0.25).abs() < 1.0e-3, "{late}");
    }

    /// The texture: one slot long, the cross bar at the start, and it repeats.
    #[test]
    fn the_surface_texture_has_one_cross_bar_and_repeats() {
        let image = surface_image(Color::srgb_u8(10, 20, 30), Color::srgb_u8(200, 210, 220));
        let data = image.data.as_ref().expect("the image has its pixels");
        assert_eq!(data.len(), 2 * TEXTURE_ROWS * 4);
        assert_eq!(&data[0..4], &[200, 210, 220, 255]);
        let body = BAR_ROWS * 2 * 4;
        assert_eq!(&data[body..body + 4], &[10, 20, 30, 255]);
        let ImageSampler::Descriptor(sampler) = &image.sampler else {
            panic!("the image has its own sampler");
        };
        assert!(matches!(sampler.address_mode_v, ImageAddressMode::Repeat));
    }

    /// The bed stands on the ground under the shape origin, it is as wide as the shape, its rails
    /// rise above the carrying height, and its floor is below the surface. Red when the bed floats or
    /// goes into the ground, and when the body covers the moving surface.
    #[test]
    fn the_bed_stands_on_the_ground_and_stays_below_the_surface() {
        let size = BedSize {
            pitch: 1.0,
            width: 1.0,
            surface_width: 0.7,
            carry: 0.3,
            lift: 0.2,
        };
        for turn in Turn::ALL {
            let mesh = bed_mesh(turn, size);
            let (low, high) = bounds(&mesh);
            assert!(
                (low.y + 0.2).abs() < 1.0e-6,
                "{turn:?}: the bed stands on the ground"
            );
            assert!(
                (high.y - (0.3 + RAIL_RISE - 0.2)).abs() < 1.0e-6,
                "{turn:?}"
            );
            assert!(low.x >= -0.5 - 1.0e-5 && high.x <= 0.5 + 1.0e-5, "{turn:?}");
            assert!(low.z >= -0.5 - 1.0e-5 && high.z <= 0.5 + 1.0e-5, "{turn:?}");
        }
        // Between the rails of a straight piece, no face that looks up is at the surface or above it.
        let surface = 0.3 + SURFACE_GAP - 0.2;
        for [a, b, c] in triangles(&bed_mesh(Turn::Straight, size)) {
            let middle = (a + b + c) / 3.0;
            if middle.x.abs() < 0.34 && (b - a).cross(c - a).y > 0.0 {
                assert!(middle.y < surface, "a face at {middle} covers the surface");
            }
        }
        // The top of the rails shows from above, and the outer walls show from the sides.
        let faces = triangles(&bed_mesh(Turn::Straight, size));
        let shows = |normal: Vec3, at: fn(Vec3) -> bool| {
            faces.iter().any(|[a, b, c]| {
                (*b - *a).cross(*c - *a).normalize().dot(normal) > 0.99 && at((*a + *b + *c) / 3.0)
            })
        };
        assert!(shows(Vec3::Y, |middle| middle.x < -0.36));
        assert!(shows(Vec3::Y, |middle| middle.x > 0.36));
        assert!(shows(Vec3::NEG_X, |middle| middle.x < -0.49));
        assert!(shows(Vec3::X, |middle| middle.x > 0.49));
        assert!(shows(Vec3::Z, |middle| middle.z > 0.49));
        assert!(shows(Vec3::NEG_Z, |middle| middle.z < -0.49));
    }

    /// The boom goes from the centre of the arm to its hand, above the item. Red when the boom points
    /// away from the hand.
    #[test]
    fn the_boom_goes_from_the_arm_to_its_hand() {
        let pose = crate::belts::arms::ArmPose {
            unit: 1,
            at: Vec2::new(10.0, 10.0),
            hand: Vec2::new(10.0, 8.0),
            hand_top: 0.5,
            yaw: std::f32::consts::PI,
            turn: 0.0,
            reach: 2.0,
            held: None,
        };
        let transform = boom_transform(&pose, 3.0);
        let end = transform.transform_point(Vec3::new(0.0, 0.0, 0.5));
        assert!(
            (end - Vec3::new(10.0, 3.5 + BOOM_ABOVE_ITEM, 8.0)).length() < 1.0e-4,
            "{end}"
        );
        let start = transform.transform_point(Vec3::new(0.0, 0.0, -0.5));
        assert!(
            (start - Vec3::new(10.0, 3.5 + BOOM_ABOVE_ITEM, 10.0)).length() < 1.0e-4,
            "{start}"
        );
    }

    #[test]
    fn a_colour_is_rrggbb() {
        assert_eq!(parse_hex("#102030"), Some(Color::srgb_u8(16, 32, 48)));
        assert_eq!(parse_hex("102030"), None);
        assert_eq!(parse_hex("#1020"), None);
        assert_eq!(parse_hex("#10203g"), None);
    }
}
