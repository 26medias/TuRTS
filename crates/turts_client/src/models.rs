//! Package-owned glTF bytes, shared render assets, client quality, LOD and facing.
use crate::{
    ingest::ReplicaState,
    join::AcquiredPackages,
    present::Presented,
    render::{PresentedNode, PresentedUnit, SlotMaterials},
};
use bevy::{
    asset::{
        AssetApp, AssetId,
        io::{
            AssetSourceBuilder,
            memory::{Dir, MemoryAssetReader},
        },
    },
    gltf::{Gltf, GltfLoaderSettings, GltfMaterial, GltfMesh, GltfNode, GltfSkin},
    prelude::*,
};
use std::{collections::HashMap, path::Path};

#[derive(Resource, Clone, Default)]
pub struct PackageModelSource(Dir);
/// Register before AssetPlugin. No package model is ever resolved through an HTTP reader.
pub fn register_model_source(app: &mut App) {
    #[cfg(target_family = "wasm")]
    if let Some(delay) = web_sys::window()
        .and_then(|w| w.location().search().ok())
        .and_then(|q| {
            q.trim_start_matches('?').split('&').find_map(|v| {
                v.strip_prefix("test_model_delay_ms=")
                    .and_then(|v| v.parse::<u64>().ok())
            })
        })
    {
        app.insert_resource(ModelState {
            ready_delay_ms: delay.min(10000),
            ..Default::default()
        });
    }
    let dir = Dir::default();
    let reader = dir.clone();
    app.register_asset_source(
        "package",
        AssetSourceBuilder::new(move || {
            Box::new(MemoryAssetReader {
                root: reader.clone(),
            })
        }),
    );
    app.insert_resource(PackageModelSource(dir));
}
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Low,
    Medium,
    #[default]
    High,
}
impl Quality {
    pub fn next(self) -> Self {
        match self {
            Self::Low => Self::Medium,
            Self::Medium => Self::High,
            Self::High => Self::Low,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }
    pub(crate) fn texture_limit(self) -> u32 {
        match self {
            Self::Low => 512,
            Self::Medium => 1024,
            Self::High => 4096,
        }
    }
    fn lod_bias(self) -> f32 {
        match self {
            Self::Low => 0.5,
            Self::Medium => 0.75,
            Self::High => 1.0,
        }
    }
}
#[derive(Resource, Default, Clone, Copy)]
pub struct GraphicsSettings {
    pub quality: Quality,
}
#[derive(Clone)]
pub(crate) struct Primitive {
    pub(crate) mesh: Handle<Mesh>,
    pub(crate) material: Handle<GltfMaterial>,
    pub(crate) transform: Transform,
    /// The index of the glTF node that holds the mesh (API 0.2.32: a model with a turret or a spinning
    /// node keeps its node tree).
    node: usize,
}
#[derive(Component)]
pub struct ModelInstance {
    pub ready: bool,
    ticket: u64,
    retired_children: Vec<Entity>,
    pub asset: String,
    pub level: usize,
    pub quality: Quality,
    /// The owner slot that the model was built for. A model with a team material is built again when
    /// the owner changes (API 0.2.32).
    owner: Option<u8>,
    children: Vec<Entity>,
}
#[derive(Resource, Default)]
pub struct ModelState {
    next_gpu_ticket: u64,
    handles: HashMap<String, Handle<Gltf>>,
    templates: HashMap<String, Vec<Primitive>>,
    materials: HashMap<
        (AssetId<GltfMaterial>, Option<u8>, Quality),
        Handle<crate::fx::flash::ModelMaterial>,
    >,
    images: HashMap<(AssetId<Image>, Quality), Handle<Image>>,
    /// The translucent ghost copies of the model materials (`ghost_material`).
    ghosts: HashMap<
        (AssetId<crate::fx::flash::ModelMaterial>, [u32; 4]),
        Handle<crate::fx::flash::ModelMaterial>,
    >,
    facing: HashMap<u32, (Vec2, f32)>,
    /// API 0.2.38: the slope gradient (d height / d x, d height / d z) that a unit model is tilted to now. It
    /// approaches the gradient of the ramp under the unit over about 0.15 s. A unit on level ground has no entry.
    slope: HashMap<u32, Vec2>,
    /// Test driver may delay readiness. It never changes authoritative state.
    pub ready_delay_ms: u64,
    first_ready: HashMap<String, f64>,
}
impl ModelState {
    /// True when the glTF of an asset is loaded and flattened: a prop can draw it (API 0.2.32).
    pub(crate) fn has_template(&self, id: &str) -> bool {
        self.templates.contains_key(id)
    }
    /// A loaded model with one mesh and one material, for the tests of the decoration (API 0.2.34).
    #[cfg(test)]
    pub(crate) fn insert_test_template(
        &mut self,
        id: &str,
        mesh: Handle<Mesh>,
        material: Handle<GltfMaterial>,
    ) {
        self.templates.insert(
            id.to_string(),
            vec![Primitive {
                mesh,
                material,
                transform: Transform::IDENTITY,
                node: 0,
            }],
        );
    }
    /// The flattened meshes of a loaded model (the decoration draws them, API 0.2.34).
    pub(crate) fn template(&self, id: &str) -> Option<Vec<Primitive>> {
        self.templates.get(id).cloned()
    }
    pub(crate) fn effect_model(&self, id: &str) -> Option<Handle<Gltf>> {
        self.handles.get(id).cloned()
    }

    pub(crate) fn texture(
        &mut self,
        source: &Handle<Image>,
        quality: Quality,
        images: &mut Assets<Image>,
    ) -> Handle<Image> {
        limited_texture(source, quality, images, &mut self.images)
    }
    pub fn yaw(&self, id: u32) -> Option<f32> {
        self.facing.get(&id).map(|(_, yaw)| *yaw)
    }
    pub fn yaws(&self) -> HashMap<u32, f32> {
        self.facing
            .iter()
            .map(|(id, (_, yaw))| (*id, *yaw))
            .collect()
    }
}
#[derive(bevy::ecs::system::SystemParam)]
pub struct ModelSources<'w> {
    acquired: Option<Res<'w, AcquiredPackages>>,
    source: Option<Res<'w, PackageModelSource>>,
    server: Res<'w, AssetServer>,
    gltfs: Res<'w, Assets<Gltf>>,
    meshes: Res<'w, Assets<GltfMesh>>,
    nodes: Res<'w, Assets<GltfNode>>,
    skins: Res<'w, Assets<GltfSkin>>,
    bindposes: Res<'w, Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>,
    clips: Res<'w, Assets<AnimationClip>>,
    materials: Res<'w, Assets<GltfMaterial>>,
    palette: Res<'w, SlotMaterials>,
    replica: Res<'w, ReplicaState>,
    presented: Res<'w, Presented>,
    time: Res<'w, Time>,
    settings: Res<'w, GraphicsSettings>,
    events: Res<'w, crate::animation::VisualEvents>,
}
fn flatten(
    handle: &Handle<GltfNode>,
    parent: Transform,
    nodes: &Assets<GltfNode>,
    meshes: &Assets<GltfMesh>,
    out: &mut Vec<Primitive>,
) -> Option<()> {
    let node = nodes.get(handle)?;
    let transform = parent.mul_transform(node.transform);
    if let Some(mesh) = &node.mesh {
        for p in &meshes.get(mesh)?.primitives {
            out.push(Primitive {
                mesh: p.mesh.clone(),
                material: p.material.clone().unwrap_or_default(),
                transform,
                node: node.index,
            });
        }
    }
    for child in &node.children {
        flatten(child, transform, nodes, meshes, out)?;
    }
    Some(())
}
/// Select by projected model height. The previous level adds hysteresis around each threshold.
pub fn select_lod(
    model: &turts_mod_api::ModelDef,
    screen_height: f32,
    quality: Quality,
    previous: usize,
) -> usize {
    let height = screen_height * quality.lod_bias();
    let mut level = 0;
    for (i, lod) in model.lods.iter().enumerate() {
        let hysteresis = if previous > i { 1.08 } else { 0.92 };
        if height < lod.below_screen_height * hysteresis {
            level = i + 1;
        }
    }
    level
}
/// Place a static model part: scale it, turn it about the vertical axis (`yaw_deg`), then raise it
/// (`lift`, in metres after the scale). API 0.2.30.
pub(crate) fn placed_transform(node: Transform, scale: f32, yaw_deg: f32, lift: f32) -> Transform {
    let turn = Quat::from_rotation_y(yaw_deg.to_radians());
    Transform {
        translation: turn * (node.translation * scale) + Vec3::Y * lift,
        rotation: turn * node.rotation,
        scale: node.scale * scale,
    }
}
/// The height of a model part over the root of its unit, in metres. The root of a unit sits at
/// the ground, plus the flight height of an `Air` unit (API 0.2.26), plus the lift of the
/// placeholder shape (`mesh_lift`, which the model does not use); the model adds its own `lift`
/// (API 0.2.30). So the model stands at the ground plus the flight height plus `lift`.
pub fn model_y_offset(model_lift: f32, mesh_lift: f32) -> f32 {
    model_lift - mesh_lift
}
/// The transform of an attachment in the space of its bone: offset, then rotation in degrees (X, Y,
/// Z), then scale. API 0.2.30.
pub(crate) fn attachment_transform(attachment: &turts_mod_api::ModelAttachment) -> Transform {
    Transform {
        translation: Vec3::new(
            attachment.offset.0,
            attachment.offset.1,
            attachment.offset.2,
        ),
        rotation: Quat::from_euler(
            EulerRot::XYZ,
            attachment.rotation_deg.0.to_radians(),
            attachment.rotation_deg.1.to_radians(),
            attachment.rotation_deg.2.to_radians(),
        ),
        scale: Vec3::splat(attachment.scale),
    }
}
/// The unit that each shooter fired at in the events of this frame (the last shot of a unit wins).
pub(crate) fn shot_targets(events: &[crate::replica::VisualEvent]) -> HashMap<u32, u32> {
    events
        .iter()
        .filter_map(|event| match event.effect {
            turts_net_protocol::Effect::Fired { unit, target, .. } => Some((unit.0, target.0)),
            _ => None,
        })
        .collect()
}

/// The direction that a unit turns its body to: toward its target while it has one, else the way it
/// moves. A model with a turret keeps its hull to the way it moves, and the turret turns toward the
/// target (API 0.2.32; a tank drives forward and shoots to its side).
pub(crate) fn hull_direction(moving: Vec2, target: Option<Vec2>, has_turret: bool) -> Vec2 {
    match target {
        Some(target) if !has_turret => target,
        _ => moving,
    }
}

/// The node of an attachment for each action, with the transform of the model in that node: idle, move,
/// attack, death (API 0.2.32). An action without a node of its own uses `bone` and the transform of the
/// attachment. A node with an offset and a rotation of its own replaces them, with the scale of the attachment.
pub(crate) fn attachment_nodes(
    attachment: &turts_mod_api::ModelAttachment,
) -> [(String, Transform); 4] {
    let base = attachment_transform(attachment);
    let pick = |node: &Option<turts_mod_api::AttachmentNode>| match node {
        None => (attachment.bone.clone(), base),
        Some(turts_mod_api::AttachmentNode::Name(name)) => (name.clone(), base),
        Some(turts_mod_api::AttachmentNode::Placed(placed)) => (
            placed.node.clone(),
            attachment_transform(&turts_mod_api::ModelAttachment {
                offset: placed.offset,
                rotation_deg: placed.rotation_deg,
                ..attachment.clone()
            }),
        ),
    };
    [
        pick(&attachment.idle),
        pick(&attachment.r#move),
        pick(&attachment.attack),
        pick(&attachment.death),
    ]
}

/// A static model whose nodes stay entities, so that a node can turn about its own up axis: the turret
/// and the spinning nodes of API 0.2.32. `base` is the placement of the whole model (scale, yaw, lift).
/// The node `muzzle_node` carries the shot point of the unit and moves with its parents.
#[allow(clippy::too_many_arguments)]
fn spawn_node_tree(
    commands: &mut Commands,
    root: Entity,
    unit_id: u32,
    flash_unit: Option<u32>,
    gltf: &Gltf,
    nodes: &Assets<GltfNode>,
    primitives: &[Primitive],
    materials: &HashMap<AssetId<GltfMaterial>, Handle<crate::fx::flash::ModelMaterial>>,
    model: &turts_mod_api::ModelDef,
    base: Transform,
) -> Option<(Entity, crate::animation::GpuChildren)> {
    let source = gltf.source.as_ref()?;
    let model_root = commands
        .spawn((base, Visibility::default(), ChildOf(root)))
        .id();
    let mut parents = HashMap::new();
    for node in source.nodes() {
        for child in node.children() {
            parents.insert(child.index(), node.index());
        }
    }
    let mut entities = HashMap::new();
    for node in source.nodes() {
        let data = nodes.get(&gltf.nodes[node.index()])?;
        entities.insert(
            node.index(),
            commands
                .spawn((
                    data.transform,
                    Visibility::default(),
                    Name::new(data.name.clone()),
                ))
                .id(),
        );
    }
    for node in source.nodes() {
        let data = nodes.get(&gltf.nodes[node.index()])?;
        let entity = entities[&node.index()];
        let parent = parents
            .get(&node.index())
            .map_or(model_root, |parent| entities[parent]);
        commands.entity(entity).insert(ChildOf(parent));
        if model.muzzle_node.as_deref() == Some(data.name.as_str()) {
            commands
                .entity(entity)
                .insert(crate::fx::UnitMuzzle(unit_id));
        }
        if model.turret_node.as_deref() == Some(data.name.as_str()) {
            commands
                .entity(entity)
                .insert(crate::parts::TurretNode::new(
                    unit_id,
                    data.transform.rotation,
                    model.turret_rate_deg.unwrap_or(120.0),
                    model.turret_return_secs.unwrap_or(1.5),
                ));
        }
        if let Some(spin) = model.spin.iter().find(|spin| spin.node == data.name) {
            commands.entity(entity).insert(crate::parts::SpinNode::new(
                unit_id,
                data.transform.rotation,
                spin.deg_per_sec,
                spin.only_moving,
            ));
        }
    }
    let mut gpu = Vec::new();
    for primitive in primitives {
        let Some(&anchor) = entities.get(&primitive.node) else {
            continue;
        };
        let material = materials.get(&primitive.material.id())?.clone();
        let mut child = commands.spawn((
            Mesh3d(primitive.mesh.clone()),
            MeshMaterial3d(material.clone()),
            bevy::mesh::MeshTag::new(0),
            Transform::IDENTITY,
            ChildOf(anchor),
        ));
        if let Some(unit) = flash_unit {
            child.insert(crate::fx::flash::ModelFlash(unit));
        }
        gpu.push((child.id(), primitive.mesh.id(), material.id().untyped()));
    }
    Some((model_root, gpu))
}

/// API 0.2.32: a model for a site or a wreck that this frame wants. `visuals::props` writes the list, and
/// `sync_prop_models` draws it. `at` is the point on the ground; the model goes up by `lift` and down by `sink`.
#[derive(Resource, Default)]
pub struct PropModelWants(pub Vec<PropModelWant>);
#[derive(Clone, Debug, PartialEq)]
pub struct PropModelWant {
    pub key: u64,
    pub asset: String,
    pub at: Vec3,
    pub yaw_deg: f32,
    pub scale: f32,
    pub lift: f32,
    pub sink: f32,
    /// A translucent tint: the model is a ghost (the placement preview of a building). `None` draws the
    /// model with its own materials.
    pub tint: Option<Color>,
}
#[derive(Component)]
pub struct PropModelEntity {
    key: u64,
    asset: String,
    tint: Option<Color>,
}

/// The transform of a prop model: scale, turn about the vertical axis, then the lift (metres after the
/// scale) less the sink. The same placement as the model of a unit (`placed_transform`).
pub(crate) fn prop_model_transform(want: &PropModelWant) -> Transform {
    Transform {
        translation: want.at + Vec3::Y * (want.lift - want.sink),
        rotation: Quat::from_rotation_y(want.yaw_deg.to_radians()),
        scale: Vec3::splat(want.scale),
    }
}

/// `Update`, after `sync_props`: draw the models of the sites and wrecks that `PropModelWants` lists.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_prop_models(
    mut commands: Commands,
    wants: Res<PropModelWants>,
    sources: ModelSources,
    mut state: ResMut<ModelState>,
    material_assets: Res<Assets<StandardMaterial>>,
    mut model_materials: ResMut<Assets<crate::fx::flash::ModelMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut shown: Query<(Entity, &PropModelEntity, &mut Transform)>,
) {
    let quality = sources.settings.quality;
    let mut existing: HashMap<u64, Entity> = HashMap::new();
    for (entity, prop, mut transform) in &mut shown {
        match wants.0.iter().find(|want| want.key == prop.key) {
            Some(want) if want.asset == prop.asset && want.tint == prop.tint => {
                let next = prop_model_transform(want);
                if *transform != next {
                    *transform = next;
                }
                existing.insert(prop.key, entity);
            }
            _ => commands.entity(entity).despawn(),
        }
    }
    for want in &wants.0 {
        if existing.contains_key(&want.key) {
            continue;
        }
        let Some(parts) = state.templates.get(&want.asset).cloned() else {
            continue;
        };
        let root = commands
            .spawn((
                prop_model_transform(want),
                Visibility::default(),
                PropModelEntity {
                    key: want.key,
                    asset: want.asset.clone(),
                    tint: want.tint,
                },
            ))
            .id();
        for part in parts {
            let material = model_material(
                &mut state,
                &sources,
                &material_assets,
                &mut model_materials,
                &mut images,
                &part.material,
                None,
                quality,
            );
            let mut child = commands.spawn((
                Mesh3d(part.mesh.clone()),
                bevy::mesh::MeshTag::new(0),
                part.transform,
                ChildOf(root),
            ));
            if let Some(tint) = want.tint {
                // A ghost casts no shadow and is blended over the ground.
                child.insert((
                    MeshMaterial3d(ghost_material(
                        &mut state,
                        &mut model_materials,
                        &material,
                        tint,
                    )),
                    bevy::light::NotShadowCaster,
                ));
            } else {
                child.insert(MeshMaterial3d(material));
            }
        }
    }
}

/// The translucent copy of a model material, in the colour of a verdict: the texture is kept and
/// multiplied by the tint, the alpha is blended, and a little glow keeps the colour readable in shade.
/// One copy for each (material, tint): the ghost moves with the pointer and builds nothing new.
pub(crate) fn ghost_material(
    state: &mut ModelState,
    assets: &mut Assets<crate::fx::flash::ModelMaterial>,
    source: &Handle<crate::fx::flash::ModelMaterial>,
    tint: Color,
) -> Handle<crate::fx::flash::ModelMaterial> {
    let colour = tint.to_srgba();
    let key = (
        source.id(),
        [colour.red, colour.green, colour.blue, colour.alpha].map(f32::to_bits),
    );
    if let Some(handle) = state.ghosts.get(&key) {
        return handle.clone();
    }
    let Some(mut material) = assets.get(source).cloned() else {
        return source.clone();
    };
    material.base.base_color = tint;
    material.base.alpha_mode = AlphaMode::Blend;
    material.base.emissive = LinearRgba::from(tint) * 0.2;
    material.base.unlit = false;
    let handle = assets.add(material);
    state.ghosts.insert(key, handle.clone());
    handle
}

/// API 0.2.38: whether the model of a unit lies on the slope of a ramp. The visual can say (`slope_tilt`); with no
/// word, a rigid model (a vehicle) tilts and a model with `animations` (a figure on legs) stays upright, as in shipped
/// RTS games (a tank or a truck pitches on a ramp, an infantry unit steps up it with its feet on the ground). A unit
/// that flies (`flight` above 0) never tilts.
pub(crate) fn tilts_to_slope(slope_tilt: Option<bool>, animated: bool, flight: f32) -> bool {
    slope_tilt.unwrap_or(!animated) && flight == 0.0
}

/// Rate-limited visual yaw (+Z forward), independent of server movement and combat.
pub fn turn_toward(yaw: f32, direction: Vec2, dt: f32) -> f32 {
    if direction.length_squared() < 1e-8 {
        return yaw;
    }
    let target = direction.x.atan2(direction.y);
    let delta = (target - yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI;
    yaw + delta.clamp(
        -std::f32::consts::TAU / 0.4 * dt,
        std::f32::consts::TAU / 0.4 * dt,
    )
}
fn limited_texture(
    handle: &Handle<Image>,
    quality: Quality,
    images: &mut Assets<Image>,
    cache: &mut HashMap<(AssetId<Image>, Quality), Handle<Image>>,
) -> Handle<Image> {
    if let Some(result) = cache.get(&(handle.id(), quality)) {
        return result.clone();
    }
    let Some(source) = images.get(handle) else {
        return handle.clone();
    };
    let limit = quality.texture_limit();
    if source.width() <= limit && source.height() <= limit {
        let mut result = source.clone();
        // The render copy keeps no CPU data: with the default usage each model texture was held twice
        // in the browser memory (the glTF original and this copy; 41 textures of 2048 by 2048 made 1.9 GB).
        result.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
        let result = images.add(result);
        cache.insert((handle.id(), quality), result.clone());
        return result;
    }
    let Ok(dynamic) = source.clone().try_into_dynamic() else {
        return handle.clone();
    };
    let scaled = dynamic.resize(limit, limit, image::imageops::FilterType::Triangle);
    let mut result = Image::from_dynamic(
        scaled,
        source.texture_descriptor.format.is_srgb(),
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    result.sampler = source.sampler.clone();
    let result = images.add(result);
    cache.insert((handle.id(), quality), result.clone());
    result
}

/// The shared render material of one glTF material, for one owner slot and one quality. The cache is
/// `ModelState::materials`, so a model part and an attachment of the same file share it.
#[allow(clippy::too_many_arguments)]
fn model_material(
    state: &mut ModelState,
    sources: &ModelSources,
    material_assets: &Assets<StandardMaterial>,
    model_materials: &mut Assets<crate::fx::flash::ModelMaterial>,
    images: &mut Assets<Image>,
    source: &Handle<GltfMaterial>,
    slot: Option<u8>,
    quality: Quality,
) -> Handle<crate::fx::flash::ModelMaterial> {
    let owner_colour = slot
        .and_then(|slot| {
            sources.palette.0.get(crate::palette::owner_palette_index(
                slot,
                sources.palette.0.len(),
            ))
        })
        .and_then(|h| material_assets.get(h))
        .map(|material| material.base_color);
    shared_model_material(
        state,
        &sources.materials,
        model_materials,
        images,
        source,
        slot,
        owner_colour,
        quality,
    )
}

/// The shared render material of one glTF material with no owner colour, for a look that belongs to no
/// slot (an item on a belt). It is the material of `model_material` with no slot.
pub(crate) fn unowned_model_material(
    state: &mut ModelState,
    gltf_materials: &Assets<GltfMaterial>,
    model_materials: &mut Assets<crate::fx::flash::ModelMaterial>,
    images: &mut Assets<Image>,
    source: &Handle<GltfMaterial>,
    quality: Quality,
) -> Handle<crate::fx::flash::ModelMaterial> {
    shared_model_material(
        state,
        gltf_materials,
        model_materials,
        images,
        source,
        None,
        None,
        quality,
    )
}

#[allow(clippy::too_many_arguments)]
fn shared_model_material(
    state: &mut ModelState,
    gltf_materials: &Assets<GltfMaterial>,
    model_materials: &mut Assets<crate::fx::flash::ModelMaterial>,
    images: &mut Assets<Image>,
    source: &Handle<GltfMaterial>,
    slot: Option<u8>,
    owner_colour: Option<Color>,
    quality: Quality,
) -> Handle<crate::fx::flash::ModelMaterial> {
    let key = (source.id(), slot, quality);
    if let Some(handle) = state.materials.get(&key) {
        return handle.clone();
    }
    let raw = gltf_materials.get(source).cloned().unwrap_or_default();
    let mut material = bevy::pbr::gltf::standard_material_from_gltf_material(&raw);
    if let Some(colour) = owner_colour {
        material.base_color = colour;
    }
    for texture in [
        &mut material.base_color_texture,
        &mut material.normal_map_texture,
        &mut material.metallic_roughness_texture,
        &mut material.occlusion_texture,
        &mut material.emissive_texture,
    ] {
        if let Some(h) = texture.as_mut() {
            *h = limited_texture(h, quality, images, &mut state.images);
        }
    }
    let handle = model_materials.add(crate::fx::flash::ModelMaterial {
        base: material,
        extension: crate::fx::flash::FlashExtension::default(),
    });
    state.materials.insert(key, handle.clone());
    handle
}

/// Most models that load at the same time. One model decodes a 2048 by 2048 texture and its meshes in one
/// task; on the browser thread the tasks of all the models together block the page.
const MAX_MODELS_LOADING: usize = 2;

/// Models replace the fallback atomically after their dependent meshes and textures are ready.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync_models(
    mut commands: Commands,
    sources: ModelSources,
    mut state: ResMut<ModelState>,
    bridge: Res<ModelGpuBridge>,
    mut library: ResMut<crate::animation::AnimationLibrary>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
    mut mesh_assets: ResMut<Assets<Mesh>>,
    material_assets: Res<Assets<StandardMaterial>>,
    mut model_materials: ResMut<Assets<crate::fx::flash::ModelMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut shared_skins: crate::animation::shared_skin::SharedSkinAssets,
    cameras: Query<(&Camera, &GlobalTransform)>,
    mut shown: Query<
        (
            Entity,
            Option<&PresentedUnit>,
            Option<&PresentedNode>,
            &mut Transform,
            Option<&mut ModelInstance>,
            Option<&mut crate::animation::UnitAnimation>,
        ),
        Or<(With<PresentedUnit>, With<PresentedNode>)>,
    >,
) {
    let Some(acquired) = sources.acquired.as_deref() else {
        return;
    };
    let Some(source) = sources.source.as_deref() else {
        return;
    };
    let presentation = &acquired.0.presentation;
    if presentation.models.is_empty() {
        return;
    }
    // Load the models one or two at a time, the ones that a shown unit needs first. A package of 41 models
    // (about 700 MB of pixels) that started all its decoders at once kept the browser thread busy for
    // longer than the 10 seconds of the connection timeout, and the client never joined.
    let mut in_flight = state
        .handles
        .iter()
        .filter(|(id, handle)| {
            !state.templates.contains_key(*id)
                && !sources.server.is_loaded_with_dependencies(*handle)
        })
        .count();
    if in_flight < MAX_MODELS_LOADING {
        let mut wanted: Vec<&String> = Vec::new();
        let shown_content = sources
            .presented
            .units
            .iter()
            .map(|unit| unit.content_id.as_str());
        let node_content = sources
            .replica
            .replica
            .as_ref()
            .into_iter()
            .flat_map(|replica| replica.nodes.values().map(|node| node.content_id.as_str()));
        for content in shown_content.chain(node_content) {
            if let Some(model) = presentation.model_visuals.get(content) {
                wanted.push(&model.asset);
                wanted.extend(model.lods.iter().map(|lod| &lod.asset));
                wanted.extend(model.attachments.iter().map(|a| &a.asset));
            }
        }
        wanted.extend(presentation.models.keys());
        for id in wanted {
            if in_flight >= MAX_MODELS_LOADING {
                break;
            }
            let Some(bytes) = presentation.models.get(id) else {
                continue;
            };
            if state.handles.contains_key(id) {
                continue;
            }
            let path = format!("{}.glb", id.replace(':', "/"));
            // Bevy's memory reader owns a Vec. Copy once when this asset first loads.
            source.0.insert_asset(Path::new(&path), bytes.to_vec());
            let handle = sources
                .server
                .load_builder()
                .with_settings(|settings: &mut GltfLoaderSettings| {
                    settings.include_source = true;
                    settings.load_animations = true;
                    settings.load_cameras = false;
                    settings.load_lights = false;
                    settings.load_materials = bevy::asset::RenderAssetUsages::MAIN_WORLD;
                })
                .load(format!("package://{path}"));
            state.handles.insert(id.clone(), handle);
            in_flight += 1;
        }
    }
    let live_tickets: std::collections::HashSet<_> = shown
        .iter()
        .filter_map(|(_, _, _, _, instance, _)| instance.map(|i| i.ticket))
        .collect();
    let live_roots: std::collections::HashSet<_> =
        shown.iter().map(|(entity, _, _, _, _, _)| entity).collect();
    if let Ok(mut bridge) = bridge.0.lock() {
        bridge.pending.retain(|ticket, request| {
            live_roots.contains(&request.root) && live_tickets.contains(ticket)
        });
        bridge
            .ready
            .retain(|ticket, root| live_roots.contains(root) && live_tickets.contains(ticket));
    }
    let now = sources.time.elapsed_secs_f64();
    let handles: Vec<_> = state
        .handles
        .iter()
        .map(|(id, h)| (id.clone(), h.clone()))
        .collect();
    for (id, handle) in handles {
        if state.templates.contains_key(&id) || !sources.server.is_loaded_with_dependencies(&handle)
        {
            continue;
        }
        let delay = state.ready_delay_ms as f64 / 1000.;
        let ready = *state.first_ready.entry(id.clone()).or_insert(now);
        if now - ready < delay {
            continue;
        }
        let Some(gltf) = sources.gltfs.get(&handle) else {
            continue;
        };
        let Some(document) = gltf.source.as_ref() else {
            continue;
        };
        // The loader has the bytes: drop the second copy that the memory reader holds.
        source
            .0
            .remove_asset(Path::new(&format!("{}.glb", id.replace(':', "/"))));
        let mut primitives = Vec::new();
        let mut complete = true;
        let scenes: Vec<_> = document
            .default_scene()
            .into_iter()
            .chain(if document.default_scene().is_none() {
                document.scenes().collect()
            } else {
                Vec::new()
            })
            .collect();
        for scene in scenes {
            for node in scene.nodes() {
                if flatten(
                    &gltf.nodes[node.index()],
                    Transform::IDENTITY,
                    &sources.nodes,
                    &sources.meshes,
                    &mut primitives,
                )
                .is_none()
                {
                    complete = false;
                }
            }
        }
        if complete && !primitives.is_empty() {
            state.templates.insert(id, primitives);
        }
    }
    let quality = sources.settings.quality;
    let mut shown_units = HashMap::with_capacity(sources.presented.units.len());
    for unit in &sources.presented.units {
        shown_units.entry(unit.unit_id).or_insert(unit);
    }
    let mut weapon_targets = HashMap::new();
    // The weapon records of the own units name their targets; the shot events show the target of any unit, so an
    // enemy unit also turns to what it shoots (API 0.2.32).
    let shot_at = shot_targets(&sources.events.raw);
    let mut shown_nodes = HashMap::new();
    if let Some(replica) = sources.replica.replica.as_ref() {
        for weapon in &replica.weapons {
            weapon_targets
                .entry(weapon.unit.0)
                .or_insert(weapon.last_target);
        }
        for node in replica.nodes.values() {
            shown_nodes.entry(node.id.0).or_insert(node);
        }
    }
    for (entity, unit, node, mut transform, mut instance, mut animation) in &mut shown {
        if let Some(instance) = instance.as_deref_mut()
            && !instance.ready
            && bridge
                .0
                .lock()
                .is_ok_and(|mut b| b.ready.remove(&instance.ticket).is_some())
        {
            instance.ready = true;
            commands
                .entity(entity)
                .remove::<Mesh3d>()
                .remove::<MeshMaterial3d<StandardMaterial>>();
            for child in instance.retired_children.drain(..) {
                commands.entity(child).despawn();
            }
        }
        let (id, content, pos, owner) = if let Some(unit) = unit {
            let Some(replica) = sources
                .replica
                .replica
                .as_ref()
                .and_then(|r| r.units.get(&unit.0))
            else {
                continue;
            };
            let Some(presented) = shown_units.get(&unit.0) else {
                continue;
            };
            (
                unit.0,
                replica.content_id.as_str(),
                Vec2::new(presented.pos.x, presented.pos.y),
                Some(replica.owner_slot),
            )
        } else if let Some(node) = node {
            let Some(node) = shown_nodes.get(&node.0) else {
                continue;
            };
            (
                node.id.0,
                node.content_id.as_str(),
                Vec2::new(node.pos.x, node.pos.y),
                None,
            )
        } else {
            continue;
        };
        let Some(model) = presentation.model_visuals.get(content) else {
            continue;
        };
        let Some((min, max)) = presentation.model_bounds.get(&model.asset) else {
            continue;
        };
        let height = (max[1] - min[1]) * model.scale;
        let ground_height = transform.translation.y
            - acquired
                .0
                .content
                .shapes
                .get(content)
                .map_or(0., crate::render::mesh_lift);
        let screen_height = cameras
            .iter()
            .next()
            .and_then(|(camera, global)| {
                let a = camera
                    .world_to_viewport(global, Vec3::new(pos.x, ground_height, pos.y))
                    .ok()?;
                let b = camera
                    .world_to_viewport(global, Vec3::new(pos.x, ground_height + height, pos.y))
                    .ok()?;
                Some((a.y - b.y).abs() / camera.logical_viewport_size()?.y)
            })
            .unwrap_or(1.0);
        if let Some(animation) = animation.as_deref_mut() {
            animation.quality = quality;
            animation.screen_height = screen_height;
            animation.visible = cameras.iter().next().is_none_or(|(camera, global)| {
                camera
                    .world_to_viewport(
                        global,
                        Vec3::new(pos.x, ground_height + height * 0.5, pos.y),
                    )
                    .ok()
                    .zip(camera.logical_viewport_size())
                    .is_some_and(|(point, size)| {
                        point.x >= -height
                            && point.y >= -height
                            && point.x <= size.x + height
                            && point.y <= size.y + height
                    })
            });
        }
        if let Some(replica) = sources.replica.replica.as_ref()
            && let Some(unit) = unit
            && let Some(progress) = replica.site_progress(unit.0)
        {
            let fraction =
                replica.site_value(unit.0).unwrap_or(0) as f32 / progress.total.max(1) as f32;
            transform.translation.y -= -crate::animation::construction_offset(height, fraction);
        }
        let level = select_lod(
            model,
            screen_height,
            quality,
            instance.as_deref().map_or(0, |i| i.level),
        );
        let wanted = if level == 0 {
            &model.asset
        } else {
            &model.lods[level - 1].asset
        };
        // Keep the shown level until the requested level is ready.
        let asset = if state.templates.contains_key(wanted) {
            wanted
        } else if instance.is_some() {
            &instance.as_deref().unwrap().asset
        } else {
            continue;
        };
        let Some(primitives) = state.templates.get(asset).cloned() else {
            continue;
        };
        if instance.as_deref().is_none_or(|i| {
            i.asset != *asset
                || i.quality != quality
                || (model.team_material.is_some() && i.owner != owner)
        }) {
            let handle = state.handles[asset].clone();
            let Some(gltf) = sources.gltfs.get(&handle) else {
                continue;
            };
            let team = model
                .team_material
                .as_ref()
                .and_then(|name| gltf.named_materials.get(name.as_str()))
                .map(|h| h.id());
            let animated = model.animations.is_some() && !gltf.animations.is_empty();
            // Attachments (API 0.2.30) wait until every attached model is ready, so that a figure
            // never shows for a moment without its weapon.
            let mut attachments = Vec::new();
            let mut waiting = false;
            if animated {
                for attachment in &model.attachments {
                    let Some(parts) = state.templates.get(&attachment.asset).cloned() else {
                        waiting = true;
                        break;
                    };
                    let mut converted = Vec::new();
                    for part in parts {
                        let material = model_material(
                            &mut state,
                            &sources,
                            &material_assets,
                            &mut model_materials,
                            &mut images,
                            &part.material,
                            None,
                            quality,
                        );
                        converted.push((part.mesh.clone(), material, part.transform));
                    }
                    // The shot starts at the node `muzzle` of the attached model, when it has one.
                    let muzzle = state
                        .handles
                        .get(&attachment.asset)
                        .and_then(|handle| sources.gltfs.get(handle))
                        .and_then(|gltf| named_node_transform(gltf, "muzzle"));
                    attachments.push(crate::animation::RigAttachment {
                        nodes: attachment_nodes(attachment),
                        parts: converted,
                        muzzle,
                    });
                }
            }
            if waiting {
                continue;
            }
            let mut rig_materials = HashMap::new();
            let mut children = Vec::new();
            let mut gpu_children = Vec::new();
            // A static model with a turret or a spinning node keeps its node tree (API 0.2.32).
            let tree = !animated && (model.turret_node.is_some() || !model.spin.is_empty());
            for primitive in &primitives {
                let slot = if team == Some(primitive.material.id()) {
                    owner
                } else {
                    None
                };
                let material = model_material(
                    &mut state,
                    &sources,
                    &material_assets,
                    &mut model_materials,
                    &mut images,
                    &primitive.material,
                    slot,
                    quality,
                );
                rig_materials.insert(primitive.material.id(), material.clone());
                if animated || tree {
                    continue;
                }
                let mut local =
                    placed_transform(primitive.transform, model.scale, model.yaw_deg, 0.0);
                local.translation.y += model_y_offset(
                    model.lift,
                    acquired
                        .0
                        .content
                        .shapes
                        .get(content)
                        .map_or(0.0, crate::render::mesh_lift),
                );
                let child = commands
                    .spawn((
                        Mesh3d(primitive.mesh.clone()),
                        MeshMaterial3d(material.clone()),
                        bevy::mesh::MeshTag::new(0),
                        local,
                        ChildOf(entity),
                    ))
                    .id();
                if let Some(unit) = unit {
                    commands
                        .entity(child)
                        .insert(crate::fx::flash::ModelFlash(unit.0));
                }
                children.push(child);
                gpu_children.push((child, primitive.mesh.id(), material.id().untyped()));
            }
            if tree {
                let base = Transform {
                    translation: Vec3::Y
                        * model_y_offset(
                            model.lift,
                            acquired
                                .0
                                .content
                                .shapes
                                .get(content)
                                .map_or(0.0, crate::render::mesh_lift),
                        ),
                    rotation: Quat::from_rotation_y(model.yaw_deg.to_radians()),
                    scale: Vec3::splat(model.scale),
                };
                let Some((tree_root, gpu)) = spawn_node_tree(
                    &mut commands,
                    entity,
                    id,
                    unit.map(|unit| unit.0),
                    gltf,
                    &sources.nodes,
                    &primitives,
                    &rig_materials,
                    model,
                    base,
                ) else {
                    continue;
                };
                children.push(tree_root);
                gpu_children = gpu;
            }
            if !animated
                && !tree
                && let Some(name) = model.muzzle_node.as_deref()
                && let Some(local) = named_node_transform(gltf, name)
            {
                let mut local = placed_transform(local, model.scale, model.yaw_deg, 0.0);
                local.translation.y += model_y_offset(
                    model.lift,
                    acquired
                        .0
                        .content
                        .shapes
                        .get(content)
                        .map_or(0., crate::render::mesh_lift),
                );
                let anchor = commands
                    .spawn((local, ChildOf(entity), crate::fx::UnitMuzzle(id)))
                    .id();
                children.push(anchor);
            }
            if animated {
                if let Some((rig, gpu)) = crate::animation::spawn_rig(
                    &mut commands,
                    entity,
                    id,
                    unit.map(|unit| unit.0),
                    pos,
                    acquired
                        .0
                        .content
                        .shapes
                        .get(content)
                        .map_or(0., crate::render::mesh_lift),
                    crate::animation::RigPose {
                        yaw_deg: model.yaw_deg,
                        lift: model.lift,
                    },
                    &attachments,
                    model.scale,
                    gltf,
                    handle.id(),
                    &sources.nodes,
                    &sources.meshes,
                    &mut mesh_assets,
                    &sources.skins,
                    &sources.bindposes,
                    &sources.clips,
                    &mut graphs,
                    &mut library,
                    &rig_materials,
                    model.animations.as_ref().unwrap(),
                    model.muzzle_node.as_deref(),
                    &mut shared_skins,
                    &model_materials,
                ) {
                    children.push(rig);
                    gpu_children = gpu;
                } else {
                    continue;
                }
            }
            let mut retired_children = Vec::new();
            if let Some(instance) = instance.as_deref() {
                retired_children.extend(instance.children.iter().copied());
                retired_children.extend(instance.retired_children.iter().copied());
            }
            state.next_gpu_ticket += 1;
            let ticket = state.next_gpu_ticket;
            if let Ok(mut bridge) = bridge.0.lock() {
                bridge.pending.insert(
                    ticket,
                    GpuRequest {
                        root: entity,
                        children: gpu_children,
                    },
                );
            }
            commands.entity(entity).insert(ModelInstance {
                asset: asset.clone(),
                level,
                quality,
                owner,
                children,
                retired_children,
                ticket,
                ready: false,
            });
        }
        if unit.is_some() && owner.is_some() {
            let mobile = turts_mod_api::ContentId::parse(content)
                .ok()
                .and_then(|id| acquired.0.content.catalog.units.get(&id))
                .is_some_and(|u| u.movement.is_some());
            if mobile {
                let initial = transform.rotation.to_euler(EulerRot::YXZ).0;
                let (previous, yaw) = state.facing.entry(id).or_insert((pos, initial));
                let mut direction = pos - *previous;
                let target = weapon_targets
                    .get(&id)
                    .copied()
                    .flatten()
                    .map(|target| target.0)
                    .or_else(|| shot_at.get(&id).copied())
                    .and_then(|target| shown_units.get(&target))
                    .map(|target| Vec2::new(target.pos.x, target.pos.y) - pos);
                direction = hull_direction(direction, target, model.turret_node.is_some());
                *yaw = turn_toward(*yaw, direction, sources.time.delta_secs());
                *previous = pos;
                let mut rotation = Quat::from_rotation_y(*yaw);
                // API 0.2.38: a rigid hull lies on the slope of a ramp (a figure with `animations` stays upright,
                // unless the visual says `slope_tilt: Some(true)`). A unit that flies never tilts.
                let catalog = &acquired.0.content.catalog;
                let tilts = tilts_to_slope(
                    model.slope_tilt,
                    model.animations.is_some(),
                    crate::render::flight_height(catalog, content),
                );
                let target = if tilts {
                    let radius = turts_mod_api::ContentId::parse(content)
                        .ok()
                        .and_then(|id| catalog.units.get(&id))
                        .map_or(0.5, |def| {
                            let turts_mod_api::Footprint::Circle { radius } = &def.footprint;
                            *radius
                        });
                    sources
                        .replica
                        .replica
                        .as_ref()
                        .and_then(|replica| replica.terrain.as_ref())
                        .map_or(Vec2::ZERO, |terrain| {
                            terrain
                                .geometry
                                .footprint_gradient(pos.x, pos.y, radius * 0.8)
                        })
                } else {
                    Vec2::ZERO
                };
                if let Some(shown) = state.slope.get_mut(&id) {
                    *shown = crate::terrain::ramp::settle_gradient(
                        *shown,
                        target,
                        sources.time.delta_secs(),
                    );
                    let shown = *shown;
                    if shown == Vec2::ZERO && target == Vec2::ZERO {
                        state.slope.remove(&id);
                    }
                    rotation = crate::terrain::ramp::gradient_tilt(shown) * rotation;
                } else if target != Vec2::ZERO {
                    // A unit that is first seen on a ramp stands on it at once.
                    state.slope.insert(id, target);
                    rotation = crate::terrain::ramp::gradient_tilt(target) * rotation;
                }
                if transform.rotation != rotation {
                    transform.rotation = rotation;
                }
            }
        }
    }
}

/// Only packages with models opt into new lighting. Older shape-only scenes stay unchanged.
pub fn quality_lighting(
    acquired: Option<Res<AcquiredPackages>>,
    settings: Res<GraphicsSettings>,
    mut lights: Query<(&mut DirectionalLight, &mut bevy::light::CascadeShadowConfig)>,
    mut configured: Local<bool>,
    mut shadow_map: ResMut<bevy::light::DirectionalLightShadowMap>,
) {
    if acquired.is_none_or(|a| a.0.presentation.models.is_empty()) {
        return;
    }
    shadow_map.size = if settings.quality == Quality::High {
        2048
    } else {
        1024
    };
    for (mut light, mut cascade) in &mut lights {
        light.shadow_maps_enabled = settings.quality != Quality::Low;
        if !*configured {
            *cascade = bevy::light::CascadeShadowConfigBuilder {
                num_cascades: 1,
                maximum_distance: 180.0,
                ..Default::default()
            }
            .build();
        }
    }
    *configured = true;
}

#[derive(Component)]
pub struct GroundSurface {
    pub base: Option<Handle<Image>>,
    pub normal: Option<Handle<Image>>,
}
pub fn sync_ground_quality(
    settings: Res<GraphicsSettings>,
    ground: Query<(&GroundSurface, &MeshMaterial3d<StandardMaterial>)>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut state: ResMut<ModelState>,
) {
    if !settings.is_changed() {
        return;
    }
    for (source, handle) in &ground {
        if let Some(mut material) = materials.get_mut(&handle.0) {
            material.base_color_texture = source
                .base
                .as_ref()
                .map(|h| limited_texture(h, settings.quality, &mut images, &mut state.images));
            material.normal_map_texture = source
                .normal
                .as_ref()
                .map(|h| limited_texture(h, settings.quality, &mut images, &mut state.images));
        }
    }
}

fn named_node_transform(gltf: &Gltf, name: &str) -> Option<Transform> {
    let source = gltf.source.as_ref()?;
    let node = source.nodes().find(|node| node.name() == Some(name))?;
    let mut parents = HashMap::new();
    let mut matrices = HashMap::new();
    for node in source.nodes() {
        matrices.insert(
            node.index(),
            Mat4::from_cols_array_2d(&node.transform().matrix()),
        );
        for child in node.children() {
            parents.insert(child.index(), node.index());
        }
    }
    let mut cursor = node.index();
    let mut matrix = matrices[&cursor];
    let mut depth = 0;
    while let Some(parent) = parents.get(&cursor) {
        depth += 1;
        if depth > 128 {
            return None;
        }
        matrix = matrices[parent] * matrix;
        cursor = *parent;
    }
    Some(Transform::from_matrix(matrix))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn md5_east_and_attack_facing_reach_target_within_half_second() {
        for target in [Vec2::X, Vec2::NEG_X, Vec2::NEG_Y] {
            let mut yaw = 0.;
            for _ in 0..30 {
                yaw = turn_toward(yaw, target, 1. / 60.);
            }
            let forward = Vec2::new(yaw.sin(), yaw.cos());
            assert!(
                forward.distance(target) < 0.0001,
                "MD5: direction {target:?}, yaw {yaw}"
            );
        }
    }
    /// API 0.2.38. Red when the default is turned round (a vehicle that stays level, a figure that tilts), when the
    /// field is ignored, or when a flying unit tilts.
    #[test]
    fn a_vehicle_tilts_and_a_figure_stays_upright_unless_the_visual_says_otherwise() {
        assert!(tilts_to_slope(None, false, 0.0), "a rigid hull tilts");
        assert!(
            !tilts_to_slope(None, true, 0.0),
            "a figure with animations stays upright"
        );
        assert!(
            tilts_to_slope(Some(true), true, 0.0),
            "the visual makes a figure tilt"
        );
        assert!(
            !tilts_to_slope(Some(false), false, 0.0),
            "the visual keeps a vehicle level"
        );
        assert!(
            !tilts_to_slope(Some(true), false, 6.0),
            "a unit that flies never tilts"
        );
        assert!(!tilts_to_slope(None, false, 6.0));
    }

    /// API 0.2.30. Red when the lift or the yaw is ignored: a model that is centred on its origin
    /// (lowest point -0.5 before the scale 6) must stand on the ground with `lift: 3`, and a front
    /// along +X must turn to +Z with `yaw_deg: -90`.
    #[test]
    fn a_static_model_is_scaled_turned_and_lifted_onto_the_ground() {
        let node = Transform::IDENTITY;
        let placed = placed_transform(node, 6.0, -90.0, 3.0);
        // The point (0.5, -0.5, 0) of the file: the front end of the lowest edge.
        let front = placed.transform_point(Vec3::new(0.5, -0.5, 0.0));
        assert!(front.x.abs() < 1e-4, "the front looks along +Z: {front:?}");
        assert!((front.z - 3.0).abs() < 1e-4, "front at +3 m: {front:?}");
        assert!(front.y.abs() < 1e-4, "the base is on the ground: {front:?}");
        assert!((placed.scale.x - 6.0).abs() < 1e-6);
        let unplaced = placed_transform(node, 6.0, 0.0, 0.0);
        assert!((unplaced.transform_point(Vec3::new(0.5, -0.5, 0.0)).y + 3.0).abs() < 1e-4);
    }
    /// Red when the attachment offset, rotation or scale is dropped or applied in the wrong order.
    #[test]
    fn an_attachment_is_placed_in_the_space_of_its_bone() {
        let attachment: turts_mod_api::ModelAttachment = ron::from_str(
            r#"(asset: "p:rifle", bone: "R_Hand", offset: (0.0, 0.1, 0.0), rotation_deg: (90.0, 0.0, 0.0), scale: 0.5)"#,
        )
        .unwrap();
        let transform = attachment_transform(&attachment);
        let point = transform.transform_point(Vec3::new(0.0, 0.0, 1.0));
        // Scale 0.5, then X 90 degrees turns +Z to -Y, then the offset 0.1 up.
        assert!(
            point.x.abs() < 1e-5 && (point.y - (0.1 - 0.5)).abs() < 1e-5 && point.z.abs() < 1e-5
        );
    }
    /// API 0.2.32. Red when the shot events are not read: an enemy unit has no weapon record, so only its `Fired`
    /// events say at which unit it shoots (and the body of the unit must turn to it).
    #[test]
    fn a_shot_event_names_the_target_of_any_shooter() {
        let event = |sequence, unit, target| crate::replica::VisualEvent {
            sequence,
            tick: 1,
            effect: turts_net_protocol::Effect::Fired {
                unit: turts_net_protocol::UnitId(unit),
                target: turts_net_protocol::UnitId(target),
                weapon: 0,
                reduced: false,
            },
        };
        let events = [
            event(1, 5, 7),
            event(2, 5, 8),
            event(3, 6, 7),
            crate::replica::VisualEvent {
                sequence: 4,
                tick: 1,
                effect: turts_net_protocol::Effect::Destroyed {
                    unit: turts_net_protocol::UnitId(7),
                },
            },
        ];
        let targets = shot_targets(&events);
        assert_eq!(targets.get(&5), Some(&8), "the last shot of unit 5");
        assert_eq!(targets.get(&6), Some(&7));
        assert_eq!(targets.len(), 2, "a destroyed event is no shot");
    }

    /// API 0.2.32. Red when a model with a turret turns its whole hull toward the target: a tank that drives
    /// east and shoots north must keep its hull east. A model with no turret keeps the old rule.
    #[test]
    fn a_hull_with_a_turret_keeps_the_way_it_moves() {
        let moving = Vec2::new(1.0, 0.0);
        let target = Some(Vec2::new(0.0, 1.0));
        assert_eq!(hull_direction(moving, target, true), moving);
        assert_eq!(hull_direction(moving, target, false), Vec2::new(0.0, 1.0));
        assert_eq!(hull_direction(moving, None, false), moving);
    }

    /// API 0.2.32. Red when an action without a node of its own does not use `bone`, or when the node of an
    /// action is ignored: a weapon rides the carry socket while the unit idles or moves, the aim socket
    /// while it attacks and dies.
    #[test]
    fn an_attachment_takes_its_node_from_the_action() {
        let attachment: turts_mod_api::ModelAttachment = ron::from_str(
            r#"(asset: "t:w", bone: "socket_R", idle: Some("socket_R_carry"), move: Some("socket_R_carry"))"#,
        )
        .unwrap();
        let names = |nodes: [(String, Transform); 4]| nodes.map(|(name, _)| name);
        assert_eq!(
            names(attachment_nodes(&attachment)),
            ["socket_R_carry", "socket_R_carry", "socket_R", "socket_R"].map(String::from)
        );
        let plain: turts_mod_api::ModelAttachment =
            ron::from_str(r#"(asset: "t:w", bone: "R_Hand")"#).unwrap();
        assert_eq!(
            names(attachment_nodes(&plain)),
            ["R_Hand"; 4].map(String::from)
        );
        // A node with its own offset takes it; the others keep the offset of the attachment.
        let placed: turts_mod_api::ModelAttachment = ron::from_str(
            r#"(asset: "t:w", bone: "socket_R", offset: (1.0, 0.0, 0.0), idle: Some((node: "socket_R_carry", offset: (0.0, 2.0, 0.0))))"#,
        )
        .unwrap();
        let nodes = attachment_nodes(&placed);
        assert_eq!(
            nodes[0].1.translation,
            Vec3::new(0.0, 2.0, 0.0),
            "idle: its own offset"
        );
        assert_eq!(
            nodes[2].1.translation,
            Vec3::new(1.0, 0.0, 0.0),
            "attack: the offset of the attachment"
        );
    }

    /// API 0.2.32. Red when the model of a site or a wreck is placed with the wrong order: the lift is in
    /// metres after the scale, the sink takes it down, the yaw turns about the vertical axis.
    #[test]
    fn a_prop_model_is_placed_on_the_ground_point() {
        let want = PropModelWant {
            key: 1,
            asset: "t:m".into(),
            at: Vec3::new(10.0, 5.0, 20.0),
            yaw_deg: -90.0,
            scale: 4.0,
            lift: 1.5,
            sink: 0.5,
            tint: None,
        };
        let transform = prop_model_transform(&want);
        assert_eq!(transform.translation, Vec3::new(10.0, 6.0, 20.0));
        assert_eq!(transform.scale, Vec3::splat(4.0));
        let front = transform.rotation * Vec3::X;
        assert!(
            front.x.abs() < 1e-5 && (front.z - 1.0).abs() < 1e-5,
            "+X turns to +Z: {front:?}"
        );
    }

    #[test]
    fn md7_lod_responds_to_screen_height_and_has_hysteresis() {
        let model = turts_mod_api::ModelDef {
            asset: "test:full".into(),
            team_material: None,
            turret_node: None,
            muzzle_node: None,
            scale: 1.,
            animations: None,
            yaw_deg: 0.,
            lift: 0.,
            attachments: Vec::new(),
            turret_rate_deg: None,
            turret_return_secs: None,
            spin: Vec::new(),
            slope_tilt: None,
            lods: vec![turts_mod_api::ModelLod {
                asset: "test:low".into(),
                below_screen_height: 0.08,
            }],
        };
        assert_eq!(select_lod(&model, 0.1, Quality::High, 1), 0, "MD7 zoom in");
        assert_eq!(
            select_lod(&model, 0.05, Quality::High, 0),
            1,
            "MD7 zoom out"
        );
        assert_eq!(select_lod(&model, 0.08, Quality::High, 0), 0);
        assert_eq!(select_lod(&model, 0.08, Quality::High, 1), 1);
    }
}

/// A render-world acknowledgement keeps the shape until the model can draw.
#[derive(Resource, Clone, Default)]
pub struct ModelGpuBridge(std::sync::Arc<std::sync::Mutex<ModelGpuRequests>>);
#[derive(Default)]
struct ModelGpuRequests {
    pending: HashMap<u64, GpuRequest>,
    ready: HashMap<u64, Entity>,
}
struct GpuRequest {
    root: Entity,
    children: crate::animation::GpuChildren,
}

impl ModelGpuBridge {
    pub(crate) fn replace_children(
        &self,
        replacements: &HashMap<Entity, (AssetId<Mesh>, bevy::asset::UntypedAssetId)>,
    ) {
        if replacements.is_empty() {
            return;
        }
        if let Ok(mut bridge) = self.0.lock() {
            for request in bridge.pending.values_mut() {
                for (entity, mesh, material) in &mut request.children {
                    if let Some((new_mesh, new_material)) = replacements.get(entity) {
                        *mesh = *new_mesh;
                        *material = *new_material;
                    }
                }
            }
        }
    }
}

pub fn register_gpu_readiness(app: &mut App) {
    let bridge = ModelGpuBridge::default();
    app.insert_resource(bridge.clone());
    if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
        render.insert_resource(bridge).add_systems(
            bevy::render::Render,
            acknowledge_models.in_set(bevy::render::RenderSystems::Cleanup),
        );
    }
}
fn acknowledge_models(
    bridge: Res<ModelGpuBridge>,
    meshes: Res<bevy::render::render_asset::RenderAssets<bevy::render::mesh::RenderMesh>>,
    materials: Res<
        bevy::render::erased_render_asset::ErasedRenderAssets<bevy::pbr::PreparedMaterial>,
    >,
    instances: Res<bevy::pbr::RenderMeshInstances>,
    pipelines: Res<bevy::render::render_resource::PipelineCache>,
) {
    if pipelines.waiting_pipelines().next().is_some() {
        return;
    }
    let Ok(mut bridge) = bridge.0.lock() else {
        return;
    };
    let ready: Vec<_> = bridge
        .pending
        .iter()
        .filter(|(_, request)| {
            request.children.iter().all(|(entity, mesh, material)| {
                meshes.get(*mesh).is_some()
                    && materials.get(*material).is_some()
                    && instances.mesh_asset_id(bevy::render::sync_world::MainEntity::from(*entity))
                        == Some(*mesh)
            })
        })
        .map(|(ticket, _)| *ticket)
        .collect();
    for ticket in ready {
        if let Some(request) = bridge.pending.remove(&ticket) {
            bridge.ready.insert(ticket, request.root);
        }
    }
}

#[cfg(test)]
mod shared_skin_readiness_tests {
    use super::*;
    #[test]
    fn a_backend_change_updates_the_actual_mesh_and_material_type_in_the_ready_request() {
        let mut world = World::new();
        let root = world.spawn_empty().id();
        let child = world.spawn_empty().id();
        let bridge = ModelGpuBridge::default();
        let mesh = Handle::<Mesh>::default().id();
        let ordinary = Handle::<crate::fx::flash::ModelMaterial>::default()
            .id()
            .untyped();
        let shared = Handle::<crate::animation::shared_skin::CrowdMaterial>::default()
            .id()
            .untyped();
        assert_ne!(ordinary, shared);
        bridge.0.lock().unwrap().pending.insert(
            1,
            GpuRequest {
                root,
                children: vec![(child, mesh, shared)],
            },
        );
        bridge.replace_children(&HashMap::from([(child, (mesh, ordinary))]));
        assert_eq!(bridge.0.lock().unwrap().pending[&1].children[0].2, ordinary);
    }
}
