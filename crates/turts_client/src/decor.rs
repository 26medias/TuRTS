//! API 0.2.34: decoration. The client scatters the models of `ground.decoration` over a flat map from
//! the seed of each entry. The objects are not simulated, are not on the wire, block nothing, take no
//! click, and darken under fog as the ground does (they use the ground material with the fog field).
//! Every client computes the same places, because the plan uses integer maths and the IEEE operations
//! that the standard library defines the same on every machine, and the seed from the package.
use std::collections::HashMap;

use bevy::{gltf::GltfMaterial, light::NotShadowCaster, prelude::*};
use turts_mod_api::DecorationDef;

use crate::{
    ground::{GroundExtension, GroundMaterial},
    join::{AcquiredPackages, Phase},
    models::{GraphicsSettings, ModelState, Quality},
};

/// The places that the map knows at its start, for the keep-out distances of the decoration.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecorAnchors {
    pub start_places: Vec<Vec2>,
    pub nodes: Vec<Vec2>,
    pub placements: Vec<Vec2>,
}

/// One object of the plan: the entry and the model choice, the place on the ground, the turn and the
/// scale (the model scale times the random factor).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecorInstance {
    pub entry: usize,
    pub model: usize,
    pub pos: Vec2,
    pub yaw_deg: f32,
    pub scale: f32,
}

/// A small, fixed generator (splitmix64). It does not change between versions of a library.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// A number from 0 (included) to 1 (excluded), with 24 random bits.
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// The objects of one decoration entry. The plan has at most `count` objects: a try that falls outside
/// the area, in an exclude shape, too near to a place of the map, or too near to another object of the
/// entry is dropped, and the plan stops after 40 tries for each object.
pub fn plan(
    entry: usize,
    def: &DecorationDef,
    map_size: Vec2,
    anchors: &DecorAnchors,
) -> Vec<DecorInstance> {
    let mut rng = Rng(def.seed);
    let (x0, y0, x1, y1) = if def.area.is_empty() {
        (0.0, 0.0, map_size.x, map_size.y)
    } else {
        def.area.iter().fold(
            (
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            ),
            |acc, shape| {
                let (a, b, c, d) = shape.bounds();
                (acc.0.min(a), acc.1.min(b), acc.2.max(c), acc.3.max(d))
            },
        )
    };
    let total_weight: f32 = def.models.iter().map(|model| model.weight).sum();
    let bounds_of = |shapes: &[turts_mod_api::GroundShapeDef]| -> Vec<(f32, f32, f32, f32)> {
        shapes.iter().map(|shape| shape.bounds()).collect()
    };
    let (area_bounds, exclude_bounds) = (bounds_of(&def.area), bounds_of(&def.exclude));
    // The strongest coverage of the shapes at a point. The box of a shape is a cheap first test.
    let cover =
        |shapes: &[turts_mod_api::GroundShapeDef], bounds: &[(f32, f32, f32, f32)], at: Vec2| {
            shapes
                .iter()
                .zip(bounds)
                .filter(|(_, b)| at.x >= b.0 && at.x <= b.2 && at.y >= b.1 && at.y <= b.3)
                .map(|(shape, _)| shape.coverage(at.x, at.y))
                .fold(0.0, f32::max)
        };
    let keep = def.keep_out;
    let near = |points: &[Vec2], distance: f32, at: Vec2| {
        distance > 0.0
            && points
                .iter()
                .any(|p| p.distance_squared(at) < distance * distance)
    };
    let cell = def.min_spacing.max(0.001);
    let mut grid: HashMap<(i32, i32), Vec<Vec2>> = HashMap::new();
    let mut planned = Vec::new();
    let mut tries = 0u32;
    while (planned.len() as u32) < def.count && tries < def.count.saturating_mul(40) {
        tries += 1;
        let at = Vec2::new(x0 + (x1 - x0) * rng.unit(), y0 + (y1 - y0) * rng.unit());
        let chance = rng.unit();
        let weight_roll = rng.unit() * total_weight;
        let scale_roll = rng.unit();
        let yaw_roll = rng.unit();
        if near(&anchors.start_places, keep.start_places, at)
            || near(&anchors.nodes, keep.nodes, at)
            || near(&anchors.placements, keep.placements, at)
        {
            continue;
        }
        if !def.area.is_empty() && chance >= cover(&def.area, &area_bounds, at) {
            continue;
        }
        if !def.exclude.is_empty() && chance < cover(&def.exclude, &exclude_bounds, at) {
            continue;
        }
        let key = ((at.x / cell).floor() as i32, (at.y / cell).floor() as i32);
        if def.min_spacing > 0.0 {
            let crowded = (key.0 - 1..=key.0 + 1).any(|i| {
                (key.1 - 1..=key.1 + 1).any(|j| {
                    grid.get(&(i, j)).is_some_and(|points| {
                        points
                            .iter()
                            .any(|p| p.distance_squared(at) < def.min_spacing * def.min_spacing)
                    })
                })
            });
            if crowded {
                continue;
            }
            grid.entry(key).or_default().push(at);
        }
        let mut model = def.models.len() - 1;
        let mut left = weight_roll;
        for (index, choice) in def.models.iter().enumerate() {
            if left < choice.weight {
                model = index;
                break;
            }
            left -= choice.weight;
        }
        let choice = &def.models[model];
        let (low, high) = def.scale_range;
        planned.push(DecorInstance {
            entry,
            model,
            pos: at,
            yaw_deg: choice.yaw_deg + yaw_roll * 360.0,
            scale: choice.scale * (low + (high - low) * scale_roll),
        });
    }
    planned
}

/// The plan of all the entries of a map, in the order of the entries.
pub fn plan_all(
    entries: &[DecorationDef],
    map_size: Vec2,
    anchors: &DecorAnchors,
) -> Vec<DecorInstance> {
    entries
        .iter()
        .enumerate()
        .flat_map(|(entry, def)| plan(entry, def, map_size, anchors))
        .collect()
}

/// An object of the decoration. It has no unit id, no selection and no collision.
#[derive(Component)]
pub struct Decor;

/// What `sync_decor` has spawned, and for which graphics quality.
#[derive(Default)]
pub struct DecorState {
    quality: Option<Quality>,
    entities: Vec<Entity>,
    pub count: usize,
}

/// `Update`, after `sync_models`: spawn the decoration once all its models are loaded, and again when
/// the graphics quality changes (on Low the client draws every second object).
#[allow(clippy::too_many_arguments)]
pub fn sync_decor(
    mut commands: Commands,
    phase: Res<Phase>,
    acquired: Option<Res<AcquiredPackages>>,
    settings: Res<GraphicsSettings>,
    mut model_state: ResMut<ModelState>,
    gltf_materials: Res<Assets<GltfMaterial>>,
    mut ground_materials: ResMut<Assets<GroundMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut state: Local<DecorState>,
) {
    if !matches!(*phase, Phase::Joined { .. }) || state.quality == Some(settings.quality) {
        return;
    }
    let Some(acquired) = acquired else { return };
    let presentation = &acquired.0.presentation;
    let Some(ground) = presentation
        .ground
        .as_ref()
        .filter(|g| !g.decoration.is_empty())
    else {
        return;
    };
    let assets: Vec<&String> = ground
        .decoration
        .iter()
        .flat_map(|entry| entry.models.iter().map(|model| &model.asset))
        .collect();
    if assets.iter().any(|asset| !model_state.has_template(asset)) {
        return;
    }
    for entity in state.entities.drain(..) {
        commands.entity(entity).despawn();
    }
    let map_size = Vec2::new(acquired.0.map_size.0, acquired.0.map_size.1);
    let plan = plan_all(&ground.decoration, map_size, &presentation.decor_anchors);
    let step = if settings.quality == Quality::Low {
        2
    } else {
        1
    };
    let mut materials: HashMap<AssetId<GltfMaterial>, Handle<GroundMaterial>> = HashMap::new();
    for (index, instance) in plan.iter().enumerate() {
        if index % step != 0 {
            continue;
        }
        let entry = &ground.decoration[instance.entry];
        let asset = &entry.models[instance.model].asset;
        let Some(parts) = model_state.template(asset) else {
            continue;
        };
        let (floor, _) = presentation
            .model_bounds
            .get(asset)
            .map_or((0.0, 0.0), |(min, max)| (min[1], max[1]));
        let lift = -floor * instance.scale - entry.sink;
        let root = Transform {
            translation: Vec3::new(instance.pos.x, lift, instance.pos.y),
            rotation: Quat::from_rotation_y(instance.yaw_deg.to_radians()),
            scale: Vec3::splat(instance.scale),
        };
        for part in parts {
            let material = materials
                .entry(part.material.id())
                .or_insert_with(|| {
                    let raw = gltf_materials
                        .get(&part.material)
                        .cloned()
                        .unwrap_or_default();
                    let mut base = bevy::pbr::gltf::standard_material_from_gltf_material(&raw);
                    for texture in [
                        &mut base.base_color_texture,
                        &mut base.normal_map_texture,
                        &mut base.metallic_roughness_texture,
                        &mut base.occlusion_texture,
                        &mut base.emissive_texture,
                    ] {
                        if let Some(handle) = texture.as_mut() {
                            *handle = model_state.texture(handle, settings.quality, &mut images);
                        }
                    }
                    ground_materials.add(GroundMaterial {
                        base,
                        extension: GroundExtension::decoration(),
                    })
                })
                .clone();
            let mut spawned = commands.spawn((
                Decor,
                Mesh3d(part.mesh.clone()),
                MeshMaterial3d(material),
                root.mul_transform(part.transform),
            ));
            if !entry.shadow {
                spawned.insert(NotShadowCaster);
            }
            state.entities.push(spawned.id());
        }
    }
    state.count = state.entities.len();
    state.quality = Some(settings.quality);
}

#[cfg(test)]
mod tests {
    use super::*;
    use turts_mod_api::{
        DecorKeepOutDef, DecorModelDef, GroundShapeDef, GroundShapeKind, MapSize, WorldPos,
    };

    /// The skirmish package, with one decoration entry of 40 objects that name its model `trees_glb`.
    fn decorated_app(quality: Quality) -> App {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/skirmish");
        let archive = turts_mod_runtime::archive::PackageArchive::parse(
            &turts_mod_runtime::pack::pack_dir(&root).unwrap(),
        )
        .unwrap();
        let mut acquired = crate::acquire::build_acquired(&[archive], String::new()).unwrap();
        let mut entry = entry(40, 3);
        entry.models.truncate(1);
        entry.models[0].asset = "skirmish:trees_glb".into();
        entry.min_spacing = 0.0;
        acquired.presentation.ground.as_mut().unwrap().decoration = vec![entry];
        let mut app = App::new();
        app.insert_resource(Phase::Joined { slot: 0 })
            .insert_resource(AcquiredPackages(acquired))
            .insert_resource(GraphicsSettings { quality })
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<GltfMaterial>>()
            .init_resource::<Assets<GroundMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<ModelState>()
            .add_systems(Update, sync_decor);
        let mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::new(1.0, 1.0, 1.0));
        let material = app
            .world_mut()
            .resource_mut::<Assets<GltfMaterial>>()
            .add(GltfMaterial::default());
        app.world_mut()
            .resource_mut::<ModelState>()
            .insert_test_template("skirmish:trees_glb", mesh, material);
        app
    }

    /// Red when decoration draws before its model is loaded, when an object has its own material (each
    /// one would be a draw call), when an object can be picked as a unit, or when a still frame spawns
    /// the objects again.
    #[test]
    fn the_objects_share_one_material_carry_no_unit_and_spawn_once() {
        let mut app = decorated_app(Quality::High);
        app.update();
        let world = app.world_mut();
        let count = world
            .query_filtered::<(), With<Decor>>()
            .iter(world)
            .count();
        assert_eq!(count, 40);
        let handles: std::collections::HashSet<_> = world
            .query_filtered::<&MeshMaterial3d<GroundMaterial>, With<Decor>>()
            .iter(world)
            .map(|handle| handle.0.id())
            .collect();
        assert_eq!(handles.len(), 1, "one material for one model");
        // The fog: the material makes the shader leave the object out on ground that nobody has explored.
        let materials = world.resource::<Assets<GroundMaterial>>();
        assert!(materials.iter().count() == 1);
        assert!(
            materials
                .iter()
                .all(|(_, m)| m.extension.hides_when_unexplored())
        );
        let units = world
            .query_filtered::<(), (With<Decor>, With<crate::render::PresentedUnit>)>()
            .iter(world)
            .count();
        assert_eq!(units, 0);
        let shadowless = world
            .query_filtered::<(), (With<Decor>, With<NotShadowCaster>)>()
            .iter(world)
            .count();
        assert_eq!(shadowless, 40);
        let first: Vec<_> = world
            .query_filtered::<Entity, With<Decor>>()
            .iter(world)
            .collect();
        app.update();
        let world = app.world_mut();
        let second: Vec<_> = world
            .query_filtered::<Entity, With<Decor>>()
            .iter(world)
            .collect();
        assert_eq!(first, second, "a still frame leaves the objects alone");
    }

    /// Red when the objects stand off the ground (the lowest point of the model must be on y = 0), or
    /// when Low draws all of them.
    #[test]
    fn low_quality_draws_every_second_object_on_the_ground() {
        let mut app = decorated_app(Quality::Low);
        app.update();
        let world = app.world_mut();
        let count = world
            .query_filtered::<(), With<Decor>>()
            .iter(world)
            .count();
        assert_eq!(count, 20);
        let model = Vec3::new(0.0, 0.5, 0.0);
        for transform in world
            .query_filtered::<&Transform, With<Decor>>()
            .iter(world)
        {
            // A unit cuboid with no recorded bounds stands with its centre on the ground (floor 0).
            assert!(
                transform.translation.y.abs() < 1e-5,
                "{model:?} {:?}",
                transform.translation
            );
        }
    }

    fn entry(count: u32, seed: u64) -> DecorationDef {
        DecorationDef {
            id: "rocks".into(),
            models: vec![
                DecorModelDef {
                    asset: "t:a".into(),
                    weight: 1.0,
                    scale: 1.0,
                    yaw_deg: 0.0,
                },
                DecorModelDef {
                    asset: "t:b".into(),
                    weight: 3.0,
                    scale: 2.0,
                    yaw_deg: 90.0,
                },
            ],
            count,
            seed,
            scale_range: (0.5, 1.5),
            min_spacing: 0.0,
            area: vec![],
            exclude: vec![],
            keep_out: DecorKeepOutDef::default(),
            sink: 0.0,
            shadow: false,
        }
    }

    fn rect(x: f32, y: f32, w: f32, h: f32, feather: f32) -> GroundShapeDef {
        GroundShapeDef {
            shape: GroundShapeKind::Rect {
                centre: WorldPos { x, y },
                size: MapSize { x: w, y: h },
                rotation_deg: 0.0,
            },
            feather,
            opacity: 1.0,
            wobble: 0.0,
            wobble_scale: 8.0,
        }
    }

    const MAP: Vec2 = Vec2::new(100.0, 80.0);

    /// Red when the plan depends on anything but the seed (a second run, or the order of the calls, gives
    /// other places) or when a different seed gives the same places. Two players need the same objects.
    #[test]
    fn the_plan_is_the_same_for_the_same_seed_and_differs_for_another() {
        let anchors = DecorAnchors::default();
        let a = plan(0, &entry(300, 7), MAP, &anchors);
        let b = plan(0, &entry(300, 7), MAP, &anchors);
        let c = plan(0, &entry(300, 8), MAP, &anchors);
        assert_eq!(a.len(), 300);
        assert_eq!(a, b);
        assert_ne!(a, c);
        // A pinned place: another generator or another order of the draws fails here.
        assert_eq!(
            (a[0].pos.x.to_bits(), a[0].pos.y.to_bits()),
            (1109126800, 1068231008)
        );
        assert!(
            a.iter()
                .all(|i| i.pos.x >= 0.0 && i.pos.x <= 100.0 && i.pos.y >= 0.0 && i.pos.y <= 80.0)
        );
    }

    /// Red when the keep-out distance of a start place, of a node or of a placement is ignored, or when
    /// an exclude shape lets an object in.
    #[test]
    fn keep_out_and_exclude_leave_their_places_empty() {
        let anchors = DecorAnchors {
            start_places: vec![Vec2::new(20.0, 40.0)],
            nodes: vec![Vec2::new(70.0, 20.0)],
            placements: vec![Vec2::new(50.0, 60.0)],
        };
        let mut def = entry(800, 3);
        def.keep_out = DecorKeepOutDef {
            start_places: 15.0,
            nodes: 6.0,
            placements: 4.0,
        };
        def.exclude = vec![rect(50.0, 40.0, 10.0, 200.0, 1.0)];
        let planned = plan(0, &def, MAP, &anchors);
        assert!(planned.len() > 400, "{}", planned.len());
        for instance in &planned {
            assert!(instance.pos.distance(anchors.start_places[0]) >= 15.0);
            assert!(instance.pos.distance(anchors.nodes[0]) >= 6.0);
            assert!(instance.pos.distance(anchors.placements[0]) >= 4.0);
            assert!(
                (instance.pos.x - 50.0).abs() >= 4.0,
                "an object stands in the exclude band: {:?}",
                instance.pos
            );
        }
    }

    /// Red when objects leave the area shape, or when a soft edge does not thin them out.
    #[test]
    fn the_area_holds_the_objects_and_a_soft_edge_thins_them() {
        let mut def = entry(2000, 5);
        def.area = vec![rect(50.0, 40.0, 40.0, 40.0, 20.0)];
        let planned = plan(0, &def, MAP, &DecorAnchors::default());
        assert!(
            planned
                .iter()
                .all(|i| (i.pos.x - 50.0).abs() <= 20.0 && (i.pos.y - 40.0).abs() <= 20.0)
        );
        let edge = planned
            .iter()
            .filter(|i| (i.pos.x - 50.0).abs() > 15.0)
            .count();
        let middle = planned
            .iter()
            .filter(|i| (i.pos.x - 50.0).abs() < 5.0)
            .count();
        assert!(middle > 2 * edge, "middle {middle}, edge {edge}");
    }

    /// Red when two objects of one entry are closer than the spacing.
    #[test]
    fn min_spacing_keeps_the_objects_apart() {
        let mut def = entry(400, 11);
        def.min_spacing = 3.0;
        let planned = plan(0, &def, MAP, &DecorAnchors::default());
        assert!(planned.len() > 100);
        for (i, a) in planned.iter().enumerate() {
            for b in &planned[i + 1..] {
                assert!(a.pos.distance(b.pos) >= 3.0);
            }
        }
    }

    /// Red when the weights of the models are not followed (model 1 has three times the weight).
    #[test]
    fn the_models_follow_their_weights_and_the_scale_range() {
        let planned = plan(0, &entry(2000, 9), MAP, &DecorAnchors::default());
        let second = planned.iter().filter(|i| i.model == 1).count();
        assert!(second > 1300 && second < 1700, "{second}");
        assert!(
            planned
                .iter()
                .filter(|i| i.model == 0)
                .all(|i| (0.5..=1.5).contains(&i.scale))
        );
        assert!(
            planned
                .iter()
                .filter(|i| i.model == 1)
                .all(|i| (1.0..=3.0).contains(&i.scale))
        );
    }
}
