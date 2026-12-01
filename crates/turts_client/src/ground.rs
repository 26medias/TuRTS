//! A bounded map material layer. All masks are presentation in world X/Z coordinates.
use bevy::{
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    reflect::TypePath,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};
use turts_mod_api::GroundOverlayDef;

pub type GroundMaterial = ExtendedMaterial<StandardMaterial, GroundExtension>;

#[derive(Clone, Copy, Default, Debug, ShaderType)]
pub struct Patch {
    centre_rotation: Vec4,
    half_size_feather_opacity: Vec4,
}
#[derive(Clone, Debug, ShaderType)]
pub struct Layer {
    colour: Vec4,
    settings: Vec4,
    patches: [Patch; 16],
}
impl Default for Layer {
    fn default() -> Self {
        Self {
            colour: Vec4::ZERO,
            settings: Vec4::new(0., 1., 1., 0.),
            patches: [Patch::default(); 16],
        }
    }
}
impl Layer {
    pub(crate) fn from_definition(definition: &GroundOverlayDef) -> Self {
        let colour = crate::widgets::primitives::parse_colour(&definition.colour)
            .unwrap_or(Color::WHITE)
            .to_linear();
        let mut layer = Self {
            colour: colour.to_vec4(),
            settings: Vec4::new(
                definition.patches.len().min(16) as f32,
                definition.tile_size,
                definition.roughness,
                0.0,
            ),
            patches: [Patch::default(); 16],
        };
        for (patch, source) in layer.patches.iter_mut().zip(&definition.patches) {
            let (sin, cos) = source.rotation_deg.to_radians().sin_cos();
            *patch = Patch {
                centre_rotation: Vec4::new(source.centre.x, source.centre.y, cos, sin),
                half_size_feather_opacity: Vec4::new(
                    source.size.x * 0.5,
                    source.size.y * 0.5,
                    source.feather,
                    source.opacity,
                ),
            };
        }
        layer
    }
}

/// API 0.2.34: the ground layers (`ground_splat.rs`). `params.x` is the number of layers with the base
/// ground, or 0 for a ground with no layers. `info` holds the tile size and the tint of each layer.
#[derive(Clone, Copy, Debug, ShaderType)]
pub struct Splat {
    pub area: Vec4,
    pub info: [Vec4; 5],
    pub params: Vec4,
}
impl Default for Splat {
    fn default() -> Self {
        Self {
            area: Vec4::ZERO,
            info: [Vec4::ONE; 5],
            params: Vec4::ZERO,
        }
    }
}

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone, Default)]
pub struct GroundExtension {
    #[uniform(100)]
    pub layer: Layer,
    #[texture(101)]
    #[sampler(102)]
    pub texture: Option<Handle<Image>>,
    #[uniform(103)]
    pub fog_grid: Vec4,
    #[texture(104)]
    #[sampler(105)]
    pub fog_texture: Option<Handle<Image>>,
    #[uniform(106)]
    pub splat: Splat,
    #[texture(107, dimension = "2d_array")]
    #[sampler(108)]
    pub splat_layers: Option<Handle<Image>>,
    #[texture(109)]
    #[sampler(110)]
    pub splat_mask: Option<Handle<Image>>,
    /// API 0.2.37: the map of the legal ground of the placement mode on a map with terrain. The ground
    /// shader paints it on the cell tops by world X and Z, so it follows the surface. `placement` is the
    /// size of the map in metres (x, y), and 1 in `z` while the overlay is on.
    #[uniform(111)]
    pub placement: Vec4,
    #[texture(112)]
    #[sampler(113)]
    pub placement_map: Option<Handle<Image>>,
}
impl GroundExtension {
    /// The material of a decoration object (API 0.2.34): the ground material with the fog of war, and the
    /// flag that the shader reads to leave the object out on ground that nobody has explored.
    pub(crate) fn decoration() -> Self {
        let mut extension = Self::default();
        extension.layer.settings.w = 1.0;
        extension
    }
    /// The material of the cliff walls (API 0.2.38): the ground material with the fog of war, with its own brightness for ground
    /// that nobody has explored (`layer.settings.w` is 2), so that a wall there reads as rock in a dark tone, and not as a black box.
    pub(crate) fn wall() -> Self {
        let mut extension = Self::default();
        extension.layer.settings.w = 2.0;
        extension
    }
    /// True for the material of a decoration object.
    pub fn hides_when_unexplored(&self) -> bool {
        self.layer.settings.w > 0.5 && self.layer.settings.w < 1.5
    }
    /// Point this material at the ground layers of the map.
    pub(crate) fn set_splat(&mut self, splat: &crate::ground_splat::SplatGround) {
        self.splat = splat.uniform;
        self.splat_layers = Some(splat.layers.clone());
        self.splat_mask = Some(splat.mask.clone());
    }

    pub fn observe(&self, images: &Assets<Image>) -> serde_json::Value {
        serde_json::json!({"patches":self.layer.settings.x as u32,"colour":self.layer.colour.to_array(),"tile_size":self.layer.settings.y,"roughness":self.layer.settings.z,"texture_size":self.texture.as_ref().and_then(|h| images.get(h)).map(|i|[i.width(),i.height()]),"splat":self.splat_layers.as_ref().and_then(|h| images.get(h)).map(|i|serde_json::json!({"layers":self.splat.params.x as u32,"side":i.width(),"mips":i.texture_descriptor.mip_level_count,"mask":self.splat_mask.as_ref().and_then(|m| images.get(m)).map(|m|[m.width(),m.height()])}))})
    }
}
impl MaterialExtension for GroundExtension {
    fn fragment_shader() -> ShaderRef {
        "embedded://turts_client/ground.wesl".into()
    }
    fn deferred_fragment_shader() -> ShaderRef {
        Self::fragment_shader()
    }
}
pub(crate) fn register(app: &mut App) {
    bevy::shader::load_shader_library!(app, "ground.wesl");
    app.add_plugins(MaterialPlugin::<GroundMaterial>::default());
    app.init_resource::<crate::fog_field::FogField>();
    app.add_systems(
        Update,
        (crate::fog_field::update_fog_field, sync_fog).chain(),
    );
}

/// Keep authored pixels separate from each quality-limited GPU image.
#[derive(Component)]
pub struct OverlaySource(pub Option<Handle<Image>>);

pub fn sync_quality(
    settings: Res<crate::models::GraphicsSettings>,
    ground: Query<(
        &crate::models::GroundSurface,
        &OverlaySource,
        &MeshMaterial3d<GroundMaterial>,
    )>,
    mut materials: ResMut<Assets<GroundMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut state: ResMut<crate::models::ModelState>,
) {
    if !settings.is_changed() {
        return;
    }
    for (source, overlay, handle) in &ground {
        let Some(mut material) = materials.get_mut(&handle.0) else {
            continue;
        };
        // A ground with layers draws its base from the layer array, so the base texture stays off.
        material.base.base_color_texture = source
            .base
            .as_ref()
            .filter(|_| material.extension.splat_layers.is_none())
            .map(|h| state.texture(h, settings.quality, &mut images));
        material.base.normal_map_texture = source
            .normal
            .as_ref()
            .map(|h| state.texture(h, settings.quality, &mut images));
        material.extension.texture = overlay
            .0
            .as_ref()
            .map(|h| state.texture(h, settings.quality, &mut images));
    }
}

fn stale_materials(
    materials: &Assets<GroundMaterial>,
    grid: Vec4,
    texture: &Option<Handle<Image>>,
) -> Vec<AssetId<GroundMaterial>> {
    materials
        .iter()
        .filter(|(_, material)| {
            material.extension.fog_grid != grid || &material.extension.fog_texture != texture
        })
        .map(|(id, _)| id)
        .collect()
}

/// Point every ground material at the shared fog field (fog_field.rs). A material is written
/// only when its fog settings differ, so a still frame marks no material changed.
fn sync_fog(field: Res<crate::fog_field::FogField>, mut materials: ResMut<Assets<GroundMaterial>>) {
    let (grid, texture) = match field.world.as_ref() {
        Some(texture) => (field.grid, Some(texture.clone())),
        None => (Vec4::ZERO, None),
    };
    for id in stale_materials(&materials, grid, &texture) {
        if let Some(mut material) = materials.get_mut(id) {
            material.extension.fog_grid = grid;
            material.extension.fog_texture = texture.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fog_field::FogField, ingest::ReplicaState};
    use std::sync::Arc;
    use turts_mod_api::{
        ContentId, KnowledgeBasis, KnowledgeSnapshot, ObservationPhase, VisibilityGrid, WorldPos,
    };

    fn knowledge() -> KnowledgeSnapshot {
        KnowledgeSnapshot {
            basis: KnowledgeBasis {
                match_id: 1,
                map: ContentId::parse("test:map").unwrap(),
                tick: 1,
                phase: ObservationPhase::Completed,
            },
            viewer: 0,
            grid: VisibilityGrid {
                size: WorldPos { x: 6.0, y: 4.0 },
                cell_size: 2.0,
                columns: 3,
                rows: 2,
            },
            observed: vec![1],
            explored: vec![3],
            remembered_units: vec![],
            remembered_nodes: vec![],
            retention_truncated: false,
        }
    }

    /// Defect: the ground still gets a strip-packed texture (3 x 2 cells become 6 x 1), or the
    /// material is rewritten every frame, or it keeps a texture after the knowledge is gone.
    #[test]
    fn ground_materials_read_the_shared_field_and_are_written_once() {
        let mut replica = crate::replica::Replica::new(20);
        replica.knowledge = Some(Arc::new(knowledge()));
        let mut app = App::new();
        app.insert_resource(ReplicaState {
            replica: Some(replica),
            ..default()
        })
        .init_resource::<Time>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<GroundMaterial>>()
        .init_resource::<FogField>()
        .add_systems(
            Update,
            (crate::fog_field::update_fog_field, sync_fog).chain(),
        );
        let handle = app
            .world_mut()
            .resource_mut::<Assets<GroundMaterial>>()
            .add(GroundMaterial {
                base: default(),
                extension: GroundExtension::default(),
            });
        app.update();
        let texture = app.world().resource::<FogField>().world.clone().unwrap();
        let materials = app.world().resource::<Assets<GroundMaterial>>();
        let extension = &materials.get(&handle).unwrap().extension;
        assert_eq!(extension.fog_grid, Vec4::new(2.0, 3.0, 2.0, 1.0));
        assert_eq!(extension.fog_texture.as_ref(), Some(&texture));
        let image = app
            .world()
            .resource::<Assets<Image>>()
            .get(&texture)
            .unwrap();
        assert_eq!((image.width(), image.height()), (3, 2));
        // After one frame no material is stale, so a still frame writes none.
        let field = app.world().resource::<FogField>();
        let stale = stale_materials(
            app.world().resource::<Assets<GroundMaterial>>(),
            field.grid,
            &field.world,
        );
        assert!(stale.is_empty());
        {
            let mut state = app.world_mut().resource_mut::<ReplicaState>();
            state.replica.as_mut().unwrap().knowledge = None;
        }
        app.update();
        let materials = app.world().resource::<Assets<GroundMaterial>>();
        let extension = &materials.get(&handle).unwrap().extension;
        assert_eq!(extension.fog_grid.w, 0.0);
        assert!(extension.fog_texture.is_none());
    }
}
