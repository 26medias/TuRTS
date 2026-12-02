//! Draw the items of [`BeltItems`] (T-71). Each item is a small set of entities with no parent, one for each
//! part of its look. All the items of one type share the mesh and the material of each part, so the
//! renderer draws them as instances of one batch. An entity that is not in use stays hidden for the next
//! item: a belt that moves does not spawn and despawn.

use bevy::camera::visibility::ViewVisibility;
use bevy::gltf::GltfMaterial;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;

use super::{BeltItems, DEFAULT_ITEM_SHAPE};
use crate::acquire::ItemVisual;
use crate::fx::flash::ModelMaterial;
use crate::ingest::ReplicaState;
use crate::join::AcquiredPackages;
use crate::models::{GraphicsSettings, ModelState, Quality};
use crate::render::{mesh_for, mesh_lift};

/// Marks one part of one item on a belt.
#[derive(Component)]
pub struct BeltItemPart;

/// What the last frame drew, for the debug state.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BeltItemsDrawn {
    /// The items that have entities (an item on a piece with no ground record has none).
    pub items: usize,
    /// The entities that are not hidden: the instances that the renderer gets.
    pub parts: usize,
    /// The items that a camera saw in the frame before.
    pub in_view: usize,
}

#[derive(Clone)]
enum PartMaterial {
    Plain(Handle<StandardMaterial>),
    Model(Handle<ModelMaterial>),
}

#[derive(Clone)]
struct Part {
    mesh: Handle<Mesh>,
    material: PartMaterial,
    /// The place of the part in the item: the point of the item is on the top of the belt.
    local: Transform,
}

/// The entities of one item type.
struct Pool {
    /// The model asset of the look, or `None` for a shape.
    model: Option<String>,
    parts: Vec<Part>,
    /// Item by item: the entity of each part.
    entities: Vec<Entity>,
    /// The items that are not hidden.
    live: usize,
}

#[derive(Default)]
pub(crate) struct Pools {
    by_type: Vec<Option<Pool>>,
    epoch: u64,
    version: Option<u64>,
    quality: Option<Quality>,
}

/// The colour of an item with no model: one colour for each content id, so two item types on one belt
/// look different.
fn shape_colour(id: &str) -> Color {
    // FNV-1a.
    let hash = id.bytes().fold(0x811c_9dc5u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    Color::hsl((hash % 360) as f32, 0.55, 0.55)
}

/// The look of the item type `id`: its model when the visual has one and the model is loaded, else its
/// shape, else the default box.
#[allow(clippy::too_many_arguments)]
fn look(
    id: &str,
    visual: Option<&ItemVisual>,
    quality: Quality,
    model_state: &mut ModelState,
    gltf_materials: &Assets<GltfMaterial>,
    model_materials: &mut Assets<ModelMaterial>,
    plain_materials: &mut Assets<StandardMaterial>,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
) -> (Option<String>, Vec<Part>) {
    if let Some(model) = visual.and_then(|visual| visual.model.as_ref())
        && let Some(template) = model_state.template(&model.asset)
    {
        let root = Transform {
            translation: Vec3::Y * model.lift,
            rotation: Quat::from_rotation_y(model.yaw_deg.to_radians()),
            scale: Vec3::splat(model.scale),
        };
        let parts = template
            .into_iter()
            .map(|part| Part {
                mesh: part.mesh,
                material: PartMaterial::Model(crate::models::unowned_model_material(
                    model_state,
                    gltf_materials,
                    model_materials,
                    images,
                    &part.material,
                    quality,
                )),
                local: root.mul_transform(part.transform),
            })
            .collect();
        return (Some(model.asset.clone()), parts);
    }
    let shape = visual.map_or(&DEFAULT_ITEM_SHAPE, |visual| &visual.shape);
    let part = Part {
        mesh: meshes.add(mesh_for(shape)),
        material: PartMaterial::Plain(plain_materials.add(StandardMaterial {
            base_color: shape_colour(id),
            perceptual_roughness: 0.8,
            ..default()
        })),
        local: Transform::from_translation(Vec3::Y * mesh_lift(shape)),
    };
    (None, vec![part])
}

/// `Update`, after `sync_models`: one set of entities for each item of [`BeltItems`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_belt_items(
    mut commands: Commands,
    items: Res<BeltItems>,
    state: Res<ReplicaState>,
    acquired: Option<Res<AcquiredPackages>>,
    settings: Res<GraphicsSettings>,
    mut model_state: ResMut<ModelState>,
    gltf_materials: Res<Assets<GltfMaterial>>,
    mut model_materials: ResMut<Assets<ModelMaterial>>,
    mut plain_materials: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut shown: Query<(&mut Transform, &mut Visibility, &ViewVisibility), With<BeltItemPart>>,
    mut pools: Local<Pools>,
    mut drawn: ResMut<BeltItemsDrawn>,
) {
    let Some(acquired) = acquired else { return };
    let pools = &mut *pools;
    let in_view = pools
        .by_type
        .iter()
        .flatten()
        .flat_map(|pool| {
            pool.entities
                .iter()
                .step_by(pool.parts.len().max(1))
                .take(pool.live)
        })
        .filter(|&&entity| shown.get(entity).is_ok_and(|(_, _, seen)| seen.get()))
        .count();
    if drawn.in_view != in_view {
        drawn.in_view = in_view;
    }
    // A new view (another match) and another graphics quality make all the looks again.
    let quality = settings.quality;
    let mut changed = pools.version != Some(items.version());
    if pools.epoch != items.epoch() || pools.quality != Some(quality) {
        for pool in pools.by_type.drain(..).flatten() {
            for entity in pool.entities {
                commands.entity(entity).despawn();
            }
        }
        pools.epoch = items.epoch();
        pools.quality = Some(quality);
        changed = true;
    }
    pools.by_type.resize_with(items.types().len(), || None);
    let visuals = &acquired.0.presentation.item_visuals;
    for (index, id) in items.types().iter().enumerate() {
        let visual = visuals.get(id);
        // A model that was not loaded when the item came: the shape stands in until the model is there.
        let wanted = visual
            .and_then(|visual| visual.model.as_ref())
            .filter(|model| model_state.has_template(&model.asset))
            .map(|model| &model.asset);
        if pools.by_type[index]
            .as_ref()
            .is_some_and(|pool| pool.model.as_ref() == wanted)
        {
            continue;
        }
        for entity in pools.by_type[index]
            .take()
            .into_iter()
            .flat_map(|pool| pool.entities)
        {
            commands.entity(entity).despawn();
        }
        let (model, parts) = look(
            id,
            visual,
            quality,
            &mut model_state,
            &gltf_materials,
            &mut model_materials,
            &mut plain_materials,
            &mut meshes,
            &mut images,
        );
        pools.by_type[index] = Some(Pool {
            model,
            parts,
            entities: Vec::new(),
            live: 0,
        });
        changed = true;
    }
    if !changed {
        return;
    }
    pools.version = Some(items.version());
    let terrain = state
        .replica
        .as_ref()
        .and_then(|replica| replica.terrain.as_ref());
    // As for a unit: on a map with terrain nothing stands on the ground before the terrain is there.
    let grounded = acquired.0.content.terrain.is_none() || terrain.is_some();
    let mut used = vec![0usize; pools.by_type.len()];
    for pose in items.poses().iter().filter(|_| grounded) {
        // The ground under the item, from the record of contact of its piece (on a ramp: the slope).
        let height =
            crate::terrain::render::live_height_at(terrain, pose.piece, pose.at.x, pose.at.y);
        let (Some(height), Some(pool)) = (height, pools.by_type[usize::from(pose.item)].as_mut())
        else {
            continue;
        };
        let root = Transform {
            translation: Vec3::new(pose.at.x, height + pose.top, pose.at.y),
            rotation: Quat::from_rotation_y(pose.yaw),
            scale: Vec3::ONE,
        };
        let first = used[usize::from(pose.item)] * pool.parts.len();
        used[usize::from(pose.item)] += 1;
        for (offset, part) in pool.parts.iter().enumerate() {
            let next = root.mul_transform(part.local);
            if let Some(&entity) = pool.entities.get(first + offset) {
                if let Ok((mut transform, mut visibility, _)) = shown.get_mut(entity) {
                    if *transform != next {
                        *transform = next;
                    }
                    if *visibility != Visibility::Inherited {
                        *visibility = Visibility::Inherited;
                    }
                }
                continue;
            }
            let mut entity = commands.spawn((
                BeltItemPart,
                Mesh3d(part.mesh.clone()),
                next,
                Visibility::Inherited,
                NotShadowCaster,
            ));
            match &part.material {
                PartMaterial::Plain(material) => entity.insert(MeshMaterial3d(material.clone())),
                // The model material reads the mesh tag (the flash of a unit): an item never flashes.
                PartMaterial::Model(material) => entity.insert((
                    MeshMaterial3d(material.clone()),
                    bevy::mesh::MeshTag::new(0),
                )),
            };
            pool.entities.push(entity.id());
        }
    }
    let mut totals = BeltItemsDrawn {
        in_view,
        ..default()
    };
    for (pool, &count) in pools.by_type.iter_mut().zip(&used) {
        let Some(pool) = pool else { continue };
        let parts = pool.parts.len();
        for &entity in pool
            .entities
            .iter()
            .take(pool.live * parts)
            .skip(count * parts)
        {
            if let Ok((_, mut visibility, _)) = shown.get_mut(entity) {
                *visibility = Visibility::Hidden;
            }
        }
        pool.live = count;
        totals.items += count;
        totals.parts += count * parts;
    }
    if *drawn != totals {
        *drawn = totals;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::belts::{BeltKind, Piece};
    use turts_net_protocol::Facing;

    const ORE: &str = "forge:ore";
    const CRATE: &str = "forge:crate_glb";

    /// A window-less app with the draw system and the content of the package `forge`, which has an item
    /// `ore` and no item visual.
    fn app() -> App {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/forge");
        let archive = turts_mod_runtime::archive::PackageArchive::parse(
            &turts_mod_runtime::pack::pack_dir(&root).unwrap(),
        )
        .unwrap();
        let acquired = crate::acquire::build_acquired(&[archive], String::new()).unwrap();
        assert!(acquired.presentation.item_visuals.is_empty());
        let mut app = App::new();
        app.insert_resource(ReplicaState::default())
            .insert_resource(AcquiredPackages(acquired))
            .insert_resource(GraphicsSettings {
                quality: Quality::High,
            })
            .init_resource::<BeltItems>()
            .init_resource::<BeltItemsDrawn>()
            .init_resource::<ModelState>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<GltfMaterial>>()
            .init_resource::<Assets<ModelMaterial>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .add_systems(Update, draw_belt_items);
        app
    }

    /// Put `count` items of ore on a belt of two pieces at (0, 0) and (1, 0), from slot 0.
    fn show(app: &mut App, tick: u32, count: usize) {
        let slots: Vec<Vec<Option<String>>> = (0..2)
            .map(|piece| {
                (0..4)
                    .map(|slot| (piece * 4 + slot < count).then(|| ORE.to_string()))
                    .collect()
            })
            .collect();
        let pieces: Vec<Piece> = slots
            .iter()
            .enumerate()
            .map(|(index, slots)| Piece {
                id: index as u32 + 1,
                kind: "forge:belt",
                owner: 0,
                at: Vec2::new(index as f32, 0.0),
                facing: Some(Facing::PosX),
                slots,
            })
            .collect();
        let mut items = app.world_mut().resource_mut::<BeltItems>();
        // A long time between the states: each item is on its slot.
        items.ingest(tick, 20, &pieces, &|_| {
            Some(BeltKind {
                pitch: 1.0,
                slots_per_piece: 4,
                slots_per_second: 4,
                top: 0.25,
            })
        });
        items.refresh_poses();
        app.update();
    }

    fn parts(app: &mut App) -> Vec<(Entity, Transform, Visibility)> {
        let world = app.world_mut();
        let mut parts: Vec<_> = world
            .query_filtered::<(Entity, &Transform, &Visibility), With<BeltItemPart>>()
            .iter(world)
            .map(|(entity, transform, visibility)| (entity, *transform, *visibility))
            .collect();
        parts.sort_by(|a, b| a.1.translation.x.total_cmp(&b.1.translation.x));
        parts
    }

    fn give_ore_a_model(app: &mut App) {
        let model: turts_mod_api::ModelDef =
            ron::from_str(&format!(r#"(asset: "{CRATE}", scale: 0.5, lift: 0.1)"#)).unwrap();
        app.world_mut()
            .resource_mut::<AcquiredPackages>()
            .0
            .presentation
            .item_visuals
            .insert(
                ORE.into(),
                ItemVisual {
                    shape: turts_mod_api::Shape::Cuboid {
                        x: 0.2,
                        y: 0.2,
                        z: 0.3,
                    },
                    model: Some(model),
                },
            );
    }

    /// Clara's condition on API 0.2.39: an item with no visual gets the default box. Red when such an item
    /// is not drawn, and when each item has its own mesh or material (then the renderer cannot draw the
    /// items of one type as instances).
    #[test]
    fn an_item_with_no_visual_is_the_default_box_and_all_boxes_share_one_mesh() {
        let mut app = app();
        show(&mut app, 1, 5);
        let drawn = parts(&mut app);
        assert_eq!(drawn.len(), 5, "one entity for each item");
        // The box stands on the top of the belt (0.25): its centre is half its height above it.
        let places: Vec<[f32; 3]> = drawn
            .iter()
            .map(|(_, transform, _)| transform.translation.to_array())
            .collect();
        assert_eq!(places[0], [-0.375, 0.31, 0.0]);
        assert_eq!(places[4], [0.625, 0.31, 0.0]);
        let world = app.world_mut();
        let looks: std::collections::HashSet<_> = world
            .query_filtered::<(&Mesh3d, &MeshMaterial3d<StandardMaterial>), With<BeltItemPart>>()
            .iter(world)
            .map(|(mesh, material)| (mesh.0.id(), material.0.id()))
            .collect();
        assert_eq!(
            looks.len(),
            1,
            "one mesh and one material for the item type"
        );
        let (mesh, _) = looks.into_iter().next().unwrap();
        let corners: Vec<Vec3> = world
            .resource::<Assets<Mesh>>()
            .get(mesh)
            .and_then(|mesh| mesh.attribute(Mesh::ATTRIBUTE_POSITION))
            .and_then(|positions| positions.as_float3())
            .expect("the mesh of the box")
            .iter()
            .map(|&corner| Vec3::from(corner))
            .collect();
        let low = corners.iter().copied().reduce(Vec3::min).unwrap();
        let high = corners.iter().copied().reduce(Vec3::max).unwrap();
        let turts_mod_api::Shape::Cuboid { x, y, z } = DEFAULT_ITEM_SHAPE else {
            panic!("the default look is a box");
        };
        // The height of a shape is its z; the scene has y up.
        assert_eq!(
            high - low,
            Vec3::new(x, z, y),
            "the size of the default box"
        );
        assert_eq!(
            *world.resource::<BeltItemsDrawn>(),
            BeltItemsDrawn {
                items: 5,
                parts: 5,
                in_view: 0
            }
        );
        let shadowless = world
            .query_filtered::<(), (With<BeltItemPart>, With<NotShadowCaster>)>()
            .iter(world)
            .count();
        assert_eq!(shadowless, 5);
    }

    /// API 0.2.39: the visual of an item. Its shape stands in while the model loads. Then each item is
    /// the parts of the model with the shared material of the model, at the scale and the lift of the
    /// visual. Red when the model never replaces the shape, and when each item gets its own material.
    #[test]
    fn an_item_with_a_model_is_drawn_with_the_shared_parts_of_the_model() {
        let mut app = app();
        give_ore_a_model(&mut app);
        show(&mut app, 1, 3);
        let before = parts(&mut app);
        assert_eq!(before.len(), 3);
        // The shape of the visual: 0.3 high, so its centre is 0.15 above the belt.
        assert_eq!(before[0].1.translation.y, 0.25 + 0.15);
        let world = app.world_mut();
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::new(1.0, 1.0, 1.0));
        let material = world
            .resource_mut::<Assets<GltfMaterial>>()
            .add(GltfMaterial::default());
        world
            .resource_mut::<ModelState>()
            .insert_test_template(CRATE, mesh.clone(), material);
        app.update();
        let after = parts(&mut app);
        assert_eq!(after.len(), 3);
        assert!(
            before
                .iter()
                .all(|(old, ..)| after.iter().all(|(new, ..)| old != new)),
            "the entities of the shape are gone"
        );
        for (_, transform, visibility) in &after {
            assert_eq!(transform.scale, Vec3::splat(0.5));
            assert_eq!(transform.translation.y, 0.25 + 0.1);
            assert_eq!(*visibility, Visibility::Inherited);
        }
        let world = app.world_mut();
        let looks: std::collections::HashSet<_> = world
            .query_filtered::<(&Mesh3d, &MeshMaterial3d<ModelMaterial>), With<BeltItemPart>>()
            .iter(world)
            .map(|(mesh, material)| (mesh.0.id(), material.0.id()))
            .collect();
        assert_eq!(looks.len(), 1);
        assert!(looks.iter().all(|(id, _)| *id == mesh.id()));
        assert_eq!(world.resource::<Assets<ModelMaterial>>().len(), 1);
    }

    /// A belt that moves does not spawn and despawn: an entity that is free is hidden and the next item
    /// takes it. Red when the entities of items that left stay on the screen.
    #[test]
    fn a_free_entity_is_hidden_and_used_again() {
        let mut app = app();
        show(&mut app, 1, 5);
        let first = parts(&mut app);
        show(&mut app, 1000, 2);
        let fewer = parts(&mut app);
        assert_eq!(fewer.len(), 5);
        let hidden = fewer
            .iter()
            .filter(|(.., visibility)| *visibility == Visibility::Hidden)
            .count();
        assert_eq!(hidden, 3);
        assert_eq!(app.world().resource::<BeltItemsDrawn>().items, 2);
        show(&mut app, 2000, 5);
        let again = parts(&mut app);
        assert_eq!(
            again.iter().map(|(entity, ..)| *entity).collect::<Vec<_>>(),
            first.iter().map(|(entity, ..)| *entity).collect::<Vec<_>>()
        );
        assert!(
            again
                .iter()
                .all(|(.., visibility)| *visibility == Visibility::Inherited)
        );
        // A new view (another match): no entity of the old one stays.
        app.world_mut().resource_mut::<BeltItems>().clear();
        app.update();
        assert!(parts(&mut app).is_empty());
    }
}
