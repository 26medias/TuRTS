//! API 0.2.34: decoration. The client scatters the models of `ground.decoration` over a flat map from
//! the seed of each entry. The objects are not simulated, are not on the wire, block nothing, take no
//! click, and darken under fog as the ground does (they use the ground material with the fog field).
//! Every client computes the same places, because the plan uses integer maths and the IEEE operations
//! that the standard library defines the same on every machine, and the seed from the package.
use std::collections::{BTreeMap, HashMap};

use bevy::{gltf::GltfMaterial, light::NotShadowCaster, prelude::*};
use turts_mod_api::{DecorTerrainDef, DecorationDef, TerrainCell};

use crate::{
    acquire::PresentationContent,
    ground::{GroundExtension, GroundMaterial},
    ingest::ReplicaState,
    join::{AcquiredPackages, Phase},
    models::{GraphicsSettings, ModelState, Quality},
    terrain::store::{PermittedTerrain, SurfaceView},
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

/// One planned object that the client draws: where it stands (`None`: it has no place on the terrain
/// now), and the entities of its model parts.
struct Placed {
    instance: DecorInstance,
    /// The half of the larger side of the scaled model on the ground, in metres.
    radius: f32,
    height: Option<f32>,
    entities: Vec<Entity>,
}

/// What `sync_decor` has spawned, and for which graphics quality and terrain.
#[derive(Default)]
pub struct DecorState {
    quality: Option<Quality>,
    placed: Vec<Placed>,
    /// The ground material of each glTF material (the objects share them).
    materials: HashMap<AssetId<GltfMaterial>, Handle<GroundMaterial>>,
    /// API 0.2.37: the match and map of the terrain that the objects were placed on, and the revision of
    /// each terrain chunk at that time. A changed revision places the objects of that chunk again.
    terrain: Option<(u64, String)>,
    revisions: BTreeMap<TerrainCell, u64>,
    pub count: usize,
}

/// The farthest an object can be from the cell that changed and still be affected: the largest
/// clearance that `DecorTerrainDef` allows, plus the largest object.
const REPLACE_MARGIN: f32 = 60.0;

/// API 0.2.37: the height at which an object of footprint radius `radius` stands at `at` on the terrain,
/// or `None` when it cannot stand there. It never stands where a cell of another elevation lies inside
/// its clearance circle (so never on a step, and never in a wall), and a large object never stands on a
/// ramp or within its clearance of one. How shipped games do it: Age of Empires II and StarCraft II
/// editors keep doodads off cliff edges and ramps.
pub fn terrain_place(
    surface: &SurfaceView,
    at: Vec2,
    radius: f32,
    rules: DecorTerrainDef,
) -> Option<f32> {
    let layout = &surface.layout;
    let width = layout.cell_width();
    let (columns, rows) = (layout.grid.columns as i64, layout.grid.rows as i64);
    if !(at.x >= 0.0 && at.y >= 0.0 && at.x < columns as f32 * width && at.y < rows as f32 * width)
    {
        return None;
    }
    let own = TerrainCell {
        x: (at.x / width) as u32,
        y: (at.y / width) as u32,
    };
    let level = surface.elevation(own)?;
    let clearance = rules.step_clearance.max(radius);
    let small = radius <= rules.ramp_max_radius;
    // API 0.2.38: the cliff wall leans out over the lower ground (the skirt, see `terrain::mesh::skirt_run`). Next to a higher
    // cell the object keeps off the foot of the skirt: its reach plus the radius of the object. The widest reach is the cap.
    let widest = clearance.max(radius + crate::terrain::mesh::WallLook::SKIRT_CAP);
    let (first_x, last_x) = (
        ((at.x - widest) / width).floor() as i64,
        ((at.x + widest) / width).floor() as i64,
    );
    let (first_y, last_y) = (
        ((at.y - widest) / width).floor() as i64,
        ((at.y + widest) / width).floor() as i64,
    );
    for y in first_y..=last_y {
        for x in first_x..=last_x {
            // The nearest point of this cell to the object, and its distance.
            let nearest = Vec2::new(
                at.x.clamp(x as f32 * width, (x + 1) as f32 * width),
                at.y.clamp(y as f32 * width, (y + 1) as f32 * width),
            );
            let (elevation, ramp) = if x < 0 || y < 0 || x >= columns || y >= rows {
                (layout.grid.floor, false)
            } else {
                let cell = TerrainCell {
                    x: x as u32,
                    y: y as u32,
                };
                (surface.elevation(cell)?, surface.ramp_of(cell).is_some())
            };
            // The circle that this cell must stay out of: the clearance, and next to a higher cell also the skirt of its wall.
            let limit = if elevation > level {
                let rise = layout.elevation_height(elevation) - layout.elevation_height(level);
                clearance.max(
                    radius
                        + (rise * crate::terrain::mesh::WallLook::SKIRT_PER_HEIGHT)
                            .min(crate::terrain::mesh::WallLook::SKIRT_CAP),
                )
            } else {
                clearance
            };
            // A cell that only touches the circle is not inside it.
            if nearest.distance(at) >= limit {
                continue;
            }
            if elevation != level || (ramp && !small) {
                return None;
            }
        }
    }
    surface.height_at(at.x, at.y)
}

/// The half of the larger horizontal side of a scaled model, in metres.
fn footprint_radius(presentation: &PresentationContent, asset: &str, scale: f32) -> f32 {
    presentation
        .model_bounds
        .get(asset)
        .map_or(0.0, |(min, max)| {
            0.5 * (max[0] - min[0]).max(max[2] - min[2]) * scale
        })
}

/// Spawn the model parts of one object at height `y`.
#[allow(clippy::too_many_arguments)]
fn spawn_object(
    commands: &mut Commands,
    instance: &DecorInstance,
    y: f32,
    entry: &DecorationDef,
    presentation: &PresentationContent,
    quality: Quality,
    model_state: &mut ModelState,
    gltf_materials: &Assets<GltfMaterial>,
    ground_materials: &mut Assets<GroundMaterial>,
    images: &mut Assets<Image>,
    materials: &mut HashMap<AssetId<GltfMaterial>, Handle<GroundMaterial>>,
) -> Vec<Entity> {
    let asset = &entry.models[instance.model].asset;
    let Some(parts) = model_state.template(asset) else {
        return Vec::new();
    };
    let (floor, _) = presentation
        .model_bounds
        .get(asset)
        .map_or((0.0, 0.0), |(min, max)| (min[1], max[1]));
    let lift = -floor * instance.scale - entry.sink;
    let root = Transform {
        translation: Vec3::new(instance.pos.x, lift + y, instance.pos.y),
        rotation: Quat::from_rotation_y(instance.yaw_deg.to_radians()),
        scale: Vec3::splat(instance.scale),
    };
    let mut spawned_entities = Vec::new();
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
                        *handle = model_state.texture(handle, quality, images);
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
        spawned_entities.push(spawned.id());
    }
    spawned_entities
}

/// `Update`, after `sync_models`: spawn the decoration once all its models are loaded, and again when
/// the graphics quality changes (on Low the client draws every second object). On a map with terrain
/// (API 0.2.37) each object stands at the surface height of its place, an object with no place on
/// the terrain is not drawn, and a terrain edit places the objects near the changed chunk again.
#[allow(clippy::too_many_arguments)]
pub fn sync_decor(
    mut commands: Commands,
    phase: Res<Phase>,
    acquired: Option<Res<AcquiredPackages>>,
    settings: Res<GraphicsSettings>,
    replica: Option<Res<ReplicaState>>,
    mut model_state: ResMut<ModelState>,
    gltf_materials: Res<Assets<GltfMaterial>>,
    mut ground_materials: ResMut<Assets<GroundMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut state: Local<DecorState>,
) {
    if !matches!(*phase, Phase::Joined { .. }) {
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
    let on_terrain = acquired.0.content.terrain.is_some();
    let terrain = replica
        .as_ref()
        .and_then(|state| state.replica.as_ref())
        .and_then(|replica| replica.terrain.as_ref());
    if on_terrain && terrain.is_none() {
        // The terrain of the match has not come yet: no object can be placed.
        return;
    }
    if !on_terrain && state.quality == Some(settings.quality) {
        return;
    }
    let identity = terrain.map(|terrain| (terrain.basis.match_id, terrain.basis.map.to_string()));
    let rebuild = state.quality != Some(settings.quality) || state.terrain != identity;
    if rebuild {
        let assets: Vec<&String> = ground
            .decoration
            .iter()
            .flat_map(|entry| entry.models.iter().map(|model| &model.asset))
            .collect();
        if assets.iter().any(|asset| !model_state.has_template(asset)) {
            return;
        }
        for placed in state.placed.drain(..) {
            for entity in placed.entities {
                commands.entity(entity).despawn();
            }
        }
        state.materials.clear();
        let map_size = Vec2::new(acquired.0.map_size.0, acquired.0.map_size.1);
        let plan = plan_all(&ground.decoration, map_size, &presentation.decor_anchors);
        let step = if settings.quality == Quality::Low {
            2
        } else {
            1
        };
        let mut materials = std::mem::take(&mut state.materials);
        let mut placed_all = Vec::new();
        for (index, instance) in plan.into_iter().enumerate() {
            if index % step != 0 {
                continue;
            }
            let entry = &ground.decoration[instance.entry];
            let asset = &entry.models[instance.model].asset;
            let radius = footprint_radius(presentation, asset, instance.scale);
            let height = match terrain {
                None => Some(0.0),
                Some(terrain) => {
                    terrain_place(&terrain.geometry, instance.pos, radius, entry.terrain)
                }
            };
            let entities = height.map_or_else(Vec::new, |y| {
                spawn_object(
                    &mut commands,
                    &instance,
                    y,
                    entry,
                    presentation,
                    settings.quality,
                    &mut model_state,
                    &gltf_materials,
                    &mut ground_materials,
                    &mut images,
                    &mut materials,
                )
            });
            placed_all.push(Placed {
                instance,
                radius,
                height,
                entities,
            });
        }
        state.materials = materials;
        state.placed = placed_all;
        state.quality = Some(settings.quality);
        state.terrain = identity;
        state.revisions = terrain.map_or_else(BTreeMap::new, chunk_revisions);
    } else if let Some(terrain) = terrain {
        // A terrain edit: place again the objects that stand near a changed chunk.
        let now = chunk_revisions(terrain);
        let changed: Vec<TerrainCell> = now
            .iter()
            .filter(|(chunk, revision)| state.revisions.get(chunk) != Some(revision))
            .map(|(chunk, _)| *chunk)
            .collect();
        if !changed.is_empty() {
            let layout = &terrain.layout;
            let side = layout.chunk_width as f32 * layout.cell_width();
            let near = |at: Vec2| {
                changed.iter().any(|chunk| {
                    at.x >= chunk.x as f32 * side - REPLACE_MARGIN
                        && at.x < (chunk.x + 1) as f32 * side + REPLACE_MARGIN
                        && at.y >= chunk.y as f32 * side - REPLACE_MARGIN
                        && at.y < (chunk.y + 1) as f32 * side + REPLACE_MARGIN
                })
            };
            let mut materials = std::mem::take(&mut state.materials);
            for placed in &mut state.placed {
                if !near(placed.instance.pos) {
                    continue;
                }
                let entry = &ground.decoration[placed.instance.entry];
                let height = terrain_place(
                    &terrain.geometry,
                    placed.instance.pos,
                    placed.radius,
                    entry.terrain,
                );
                if height == placed.height {
                    continue;
                }
                for entity in placed.entities.drain(..) {
                    commands.entity(entity).despawn();
                }
                placed.height = height;
                if let Some(y) = height {
                    placed.entities = spawn_object(
                        &mut commands,
                        &placed.instance,
                        y,
                        entry,
                        presentation,
                        settings.quality,
                        &mut model_state,
                        &gltf_materials,
                        &mut ground_materials,
                        &mut images,
                        &mut materials,
                    );
                }
            }
            state.materials = materials;
            state.revisions = now;
        }
    }
    state.count = state
        .placed
        .iter()
        .map(|placed| placed.entities.len())
        .sum();
}

/// The revision of each chunk of the terrain that has changed at least once.
fn chunk_revisions(terrain: &PermittedTerrain) -> BTreeMap<TerrainCell, u64> {
    let layout = &terrain.layout;
    let mut revisions = BTreeMap::new();
    for y in 0..layout.chunk_rows() {
        for x in 0..layout.chunk_columns() {
            let chunk = TerrainCell { x, y };
            revisions.insert(chunk, terrain.revision(chunk));
        }
    }
    revisions
}

#[cfg(test)]
mod tests {
    use super::*;
    use turts_mod_api::{
        DecorKeepOutDef, DecorModelDef, GroundShapeDef, GroundShapeKind, MapSize, WorldPos,
    };

    /// The skirmish package, with one decoration entry of 40 objects that name its model `trees_glb`.
    fn decorated_app(quality: Quality) -> App {
        decorated_app_on(quality, None, 40)
    }

    /// The same, with `terrain` (API 0.2.37): the layout is in the content of the package and the
    /// terrain is in the replica, as after a join.
    fn decorated_app_on(quality: Quality, terrain: Option<PermittedTerrain>, count: u32) -> App {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/skirmish");
        let archive = turts_mod_runtime::archive::PackageArchive::parse(
            &turts_mod_runtime::pack::pack_dir(&root).unwrap(),
        )
        .unwrap();
        let mut acquired = crate::acquire::build_acquired(&[archive], String::new()).unwrap();
        let mut entry = entry(count, 3);
        entry.models.truncate(1);
        entry.models[0].asset = "skirmish:trees_glb".into();
        entry.min_spacing = 0.0;
        acquired.presentation.ground.as_mut().unwrap().decoration = vec![entry];
        let mut replica_state = ReplicaState::default();
        if let Some(terrain) = terrain {
            acquired.content.terrain = Some(terrain.layout.clone());
            let mut replica = crate::replica::Replica::new(20);
            replica.terrain = Some(terrain);
            replica_state.replica = Some(replica);
        }
        let mut app = App::new();
        app.insert_resource(replica_state)
            .insert_resource(Phase::Joined { slot: 0 })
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

    /// API 0.2.37, a map with terrain: each object stands on the surface at its place and off the steps, the
    /// objects that cannot stand are not drawn, and a terrain edit puts the objects near the changed chunk
    /// through the rule again. Red when an object keeps the height of the old surface after the edit, when
    /// an object stands within the clearance of a step, or when the decoration waits for no terrain.
    #[test]
    fn objects_follow_the_surface_and_are_placed_again_after_an_edit() {
        use crate::terrain::{
            ramp::tests::relief,
            store::tests::{Public, basis, row},
        };
        let consistent = |app: &mut App, terrain_of: &dyn Fn(&App) -> PermittedTerrain| {
            let terrain = terrain_of(app);
            let world = app.world_mut();
            let mut count = 0;
            for transform in world
                .query_filtered::<&Transform, With<Decor>>()
                .iter(world)
            {
                let at = Vec2::new(transform.translation.x, transform.translation.z);
                let height = terrain_place(&terrain.geometry, at, 0.0, DecorTerrainDef::default())
                    .unwrap_or_else(|| panic!("an object stands where none can: {at:?}"));
                assert!(
                    (transform.translation.y - height).abs() < 1e-5,
                    "{at:?}: drawn at {}, the surface is {height}",
                    transform.translation.y
                );
                count += 1;
            }
            count
        };
        let terrain_of = |app: &App| -> PermittedTerrain {
            app.world()
                .resource::<ReplicaState>()
                .replica
                .as_ref()
                .unwrap()
                .terrain
                .clone()
                .unwrap()
        };
        let mut app = decorated_app_on(Quality::High, Some(relief(true)), 4000);
        app.update();
        let before = consistent(&mut app, &terrain_of);
        // The map is 16 m by 12 m of 64 m by 48 m of the plan: most tries fall outside the grid.
        assert!(before > 20 && before < 400, "{before}");
        // Raise a block of 3 by 3 cells of the plateau (x from 0 m to 6 m, z from 2 m to 8 m) by one step: a
        // step appears inside the plateau, and the block has ground of its own at 3 m.
        {
            let mut state = app.world_mut().resource_mut::<ReplicaState>();
            let terrain = state.replica.as_mut().unwrap().terrain.as_mut().unwrap();
            let patch = terrain
                .stage_delta(
                    &basis(2),
                    &turts_net_protocol::TerrainDelta {
                        surfaces: (0..3)
                            .flat_map(|x| (1..4).map(move |y| row(x, y, 3, 2)))
                            .collect(),
                        ..Default::default()
                    },
                    &Public,
                )
                .unwrap();
            terrain.commit(patch);
        }
        app.update();
        let after = consistent(&mut app, &terrain_of);
        assert!(
            after < before,
            "the objects near the new step are gone: {before} to {after}"
        );
        // An object stands on the raised cell, at its new height.
        let world = app.world_mut();
        let raised = world
            .query_filtered::<&Transform, With<Decor>>()
            .iter(world)
            .any(|t| (t.translation.y - 3.0).abs() < 1e-5);
        assert!(raised, "no object on the raised block");
        // A still frame leaves the objects alone.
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
        assert_eq!(first, second);
    }

    /// Red when the decoration of a map with terrain is drawn before the terrain of the match has come
    /// (the heights are not known: an object would stand on the base plane).
    #[test]
    fn a_map_with_terrain_waits_for_its_terrain() {
        use crate::terrain::ramp::tests::relief;
        let mut app = decorated_app_on(Quality::High, Some(relief(true)), 400);
        app.world_mut()
            .resource_mut::<ReplicaState>()
            .replica
            .as_mut()
            .unwrap()
            .terrain = None;
        app.update();
        let world = app.world_mut();
        assert_eq!(
            world
                .query_filtered::<(), With<Decor>>()
                .iter(world)
                .count(),
            0
        );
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
            terrain: DecorTerrainDef::default(),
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

    /// API 0.2.37: the places on a terrain. Red when an object stands within its clearance of a height
    /// step, when a large object stands on a ramp, when a small one is refused on the middle of a ramp,
    /// or when the height is the step instead of the slope.
    #[test]
    fn objects_keep_off_the_steps_and_follow_the_surface() {
        use crate::terrain::ramp::tests::relief;
        let rules = DecorTerrainDef::default();
        let terrain = relief(true);
        let place = |x: f32, z: f32, radius: f32| {
            terrain_place(&terrain.geometry, Vec2::new(x, z), radius, rules)
        };
        // The plateau (2 m) is the columns 0 to 2: x below 6 m. Its edge with the landing is x = 6 m.
        assert_eq!(place(3.0, 6.0, 0.5), Some(2.0));
        assert_eq!(
            place(5.5, 6.0, 0.5),
            None,
            "0.5 m from a step: inside the clearance of 1 m"
        );
        assert_eq!(
            place(4.0, 6.0, 2.5),
            None,
            "a large object: its own radius is the clearance"
        );
        assert_eq!(place(4.0, 6.0, 1.5), Some(2.0));
        // The low ground is flat east of the landing, with the same rule.
        assert_eq!(place(13.0, 6.0, 0.5), Some(0.0));
        assert_eq!(place(10.5, 6.0, 0.5), None);
        // The middle of the landing (x = 8 m, z = 5 m) is a ramp cell: only a small object stands there,
        // on the slope (1 m at the middle of the landing), and not within 1 m of the side of the ramp.
        assert_eq!(place(8.0, 5.0, 0.2), Some(1.0));
        assert_eq!(place(8.0, 5.0, 0.9), None, "a large object on a ramp");
        assert_eq!(
            place(8.0, 2.9, 0.2),
            None,
            "0.9 m from the side of the ramp"
        );
        assert_eq!(
            place(8.0, 3.0, 0.2),
            Some(1.0),
            "1 m from it: the cell only touches the circle"
        );
        // API 0.2.38: the wall of 2 m (row 0, x = 6 m) leans out 1 m over the low ground (0.5 m for each metre of rise is cut at 1.6 m;
        // here 0.55 * 2 = 1.1 m). An object of 0.3 m at 1 m from the wall foot lies under the skirt: it has no place on the low side
        // (the plain clearance of 1 m would keep it), and it keeps its place on the high side at the same distance, and further out.
        assert_eq!(place(7.0, 1.0, 0.3), None, "under the skirt");
        assert_eq!(place(8.0, 1.0, 0.3), Some(0.0), "beyond the skirt");
        assert_eq!(
            place(5.0, 1.0, 0.3),
            Some(2.0),
            "the high side has no skirt"
        );
        // A point outside the grid has no place.
        assert_eq!(place(-1.0, 3.0, 0.2), None);
        assert_eq!(place(40.0, 3.0, 0.2), None);
    }
}
