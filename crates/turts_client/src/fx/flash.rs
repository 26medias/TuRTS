//! Model flashes use an instance tag. Shape fallbacks retain shared white materials.
use super::*;
use bevy::{
    mesh::{MeshTag, MeshVertexBufferLayoutRef},
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    reflect::TypePath,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};

pub type ModelMaterial = ExtendedMaterial<StandardMaterial, FlashExtension>;

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone, Default)]
pub struct FlashExtension {}

impl MaterialExtension for FlashExtension {
    fn fragment_shader() -> ShaderRef {
        "embedded://turts_client/fx/flash.wesl".into()
    }
    fn deferred_fragment_shader() -> ShaderRef {
        Self::fragment_shader()
    }
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor
            .vertex
            .shader_defs
            .push("VERTEX_OUTPUT_INSTANCE_INDEX".into());
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment
                .shader_defs
                .push("VERTEX_OUTPUT_INSTANCE_INDEX".into());
        }
        Ok(())
    }
}

#[derive(Component)]
pub struct ModelFlash(pub u32);

pub fn register(app: &mut App) {
    bevy::shader::load_shader_library!(app, "flash.wesl");
    app.add_plugins(MaterialPlugin::<ModelMaterial>::default());
}
/// The colour that a hit tint moves toward, and how far (the fraction of the way). The shader of
/// the models (`flash.wesl`, `FLASH_STRENGTH`) uses the same strength.
const FLASH_TINT: Color = Color::srgb(1.0, 0.85, 0.65);
const FLASH_MIX: f32 = 0.22;
#[derive(Resource, Default)]
pub struct FlashMaterials {
    white: HashMap<AssetId<StandardMaterial>, Handle<StandardMaterial>>,
    originals: HashMap<Entity, Handle<StandardMaterial>>,
}
#[derive(Resource, Clone, Copy)]
pub struct EffectSettings {
    pub flashes: bool,
    pub shake: Shake,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Shake {
    Off,
    #[default]
    Half,
    Full,
}
impl Shake {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Half => "Half",
            Self::Full => "Full",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Half,
            Self::Half => Self::Full,
            Self::Full => Self::Off,
        }
    }
    pub fn gain(self) -> f32 {
        match self {
            Self::Off => 0.,
            Self::Half => 0.5,
            Self::Full => 1.,
        }
    }
}
impl Default for EffectSettings {
    fn default() -> Self {
        Self {
            flashes: true,
            shake: Shake::Half,
        }
    }
}
#[allow(clippy::too_many_arguments)]
pub fn flash_models(
    fx: Res<CombatPresentation>,
    settings: Res<EffectSettings>,
    roots: Query<(Entity, &crate::render::PresentedUnit)>,
    parents: Query<&ChildOf>,
    mut meshes: Query<(Entity, &mut MeshMaterial3d<StandardMaterial>)>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut cache: ResMut<FlashMaterials>,
    mut tagged: Query<(&ModelFlash, &mut MeshTag)>,
) {
    for (unit, mut tag) in &mut tagged {
        let value =
            (tag.value & !1) | u32::from(settings.flashes && fx.flashes.contains_key(&unit.0));
        if tag.value != value {
            tag.value = value;
        }
    }
    if (fx.flashes.is_empty() || !settings.flashes) && cache.originals.is_empty() {
        return;
    }
    let roots: HashMap<_, _> = roots.iter().map(|(entity, id)| (entity, id.0)).collect();
    let mut live = HashSet::new();
    for (entity, mut material) in &mut meshes {
        live.insert(entity);
        let original = cache
            .originals
            .get(&entity)
            .cloned()
            .unwrap_or_else(|| material.0.clone());
        let mut cursor = entity;
        let mut unit = None;
        for _ in 0..130 {
            if let Some(id) = roots.get(&cursor) {
                unit = Some(*id);
                break;
            }
            let Ok(parent) = parents.get(cursor) else {
                break;
            };
            cursor = parent.parent();
        }
        let flashing = settings.flashes && unit.is_some_and(|id| fx.flashes.contains_key(&id));
        if flashing {
            let white = if let Some(handle) = cache.white.get(&original.id()) {
                handle.clone()
            } else {
                let Some(mut source) = materials.get(&original).cloned() else {
                    continue;
                };
                // A partial tint: the colour moves a little toward warm white and the surface
                // glows a little, so the shape stays readable (never a white fill).
                source.base_color = source.base_color.mix(&FLASH_TINT, FLASH_MIX);
                source.emissive = source.emissive
                    + LinearRgba::rgb(FLASH_MIX, FLASH_MIX * 0.7, FLASH_MIX * 0.45);
                let handle = materials.add(source);
                cache.white.insert(original.id(), handle.clone());
                handle
            };
            cache.originals.insert(entity, original);
            if material.0 != white {
                material.0 = white;
            }
        } else if let Some(original) = cache.originals.remove(&entity) {
            material.0 = original;
        }
    }
    cache.originals.retain(|entity, _| live.contains(entity));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red when the shader or the fallback fills a model with white again: the strength must stay
    /// a partial tint (at most 0.35), and both paths must read the same number.
    #[test]
    fn the_tint_strength_is_partial_and_the_shader_and_the_fallback_agree() {
        let shader = include_str!("flash.wesl");
        let line = shader
            .lines()
            .find(|line| line.contains("const FLASH_STRENGTH"))
            .expect("the shader names its strength");
        let strength: f32 = line
            .split('=')
            .nth(1)
            .and_then(|rest| rest.trim().trim_end_matches(';').trim().parse().ok())
            .expect("a number");
        assert!(strength > 0.0 && strength <= 0.35, "strength {strength}");
        assert_eq!(strength, FLASH_MIX);
        assert!(
            !shader.contains("vec4<f32>(3.0, 3.0, 3.0, 0.0)"),
            "no white emissive fill"
        );
    }

    /// Red when the cached tint material of a shape is a white fill.
    #[test]
    fn the_shape_tint_keeps_the_colour_of_the_material() {
        let base = Color::srgb(0.1, 0.2, 0.9);
        let tinted = base.mix(&FLASH_TINT, FLASH_MIX).to_srgba();
        let source = base.to_srgba();
        assert!(tinted.blue > 0.7 && tinted.blue < 1.0, "{tinted:?}");
        assert!(tinted.red < 0.4, "still blue, not white: {tinted:?}");
        assert!(tinted.red > source.red);
    }

    #[test]
    fn model_hit_flags_change_without_changing_materials_and_settings_clear_them() {
        let mut app = App::new();
        app.init_resource::<CombatPresentation>()
            .init_resource::<EffectSettings>()
            .init_resource::<FlashMaterials>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<ModelMaterial>>()
            .add_systems(Update, flash_models);
        let material = app
            .world_mut()
            .resource_mut::<Assets<ModelMaterial>>()
            .add(ModelMaterial {
                base: StandardMaterial {
                    base_color: Color::srgb(0., 0., 1.),
                    ..default()
                },
                extension: FlashExtension::default(),
            });
        let entity = app
            .world_mut()
            .spawn((
                ModelFlash(7),
                MeshTag::new(0),
                MeshMaterial3d(material.clone()),
            ))
            .id();
        app.update();
        app.world_mut().clear_trackers();
        app.world_mut()
            .resource_mut::<CombatPresentation>()
            .flashes
            .insert(7, 1.);
        app.update();
        assert_eq!(app.world().get::<MeshTag>(entity).unwrap().value, 1);
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<ModelMaterial>>(entity)
                .unwrap()
                .0,
            material
        );
        assert!(
            !app.world()
                .entity(entity)
                .get_ref::<MeshMaterial3d<ModelMaterial>>()
                .unwrap()
                .is_changed()
        );
        app.world_mut().resource_mut::<EffectSettings>().flashes = false;
        app.update();
        assert_eq!(app.world().get::<MeshTag>(entity).unwrap().value, 0);
        app.world_mut().resource_mut::<EffectSettings>().flashes = true;
        app.update();
        assert_eq!(app.world().get::<MeshTag>(entity).unwrap().value, 1);
        app.world_mut()
            .resource_mut::<CombatPresentation>()
            .flashes
            .clear();
        app.update();
        assert_eq!(app.world().get::<MeshTag>(entity).unwrap().value, 0);
        let base = &app
            .world()
            .resource::<Assets<ModelMaterial>>()
            .get(&material)
            .unwrap()
            .base;
        assert_eq!(base.base_color, Color::srgb(0., 0., 1.));
    }

    #[test]
    fn flash_updates_preserve_the_shared_palette_address() {
        let mut app = App::new();
        app.init_resource::<CombatPresentation>()
            .init_resource::<EffectSettings>()
            .init_resource::<FlashMaterials>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, flash_models);
        let entity = app
            .world_mut()
            .spawn((ModelFlash(7), MeshTag::new(44 << 1)))
            .id();
        app.world_mut()
            .resource_mut::<CombatPresentation>()
            .flashes
            .insert(7, 1.);
        app.update();
        assert_eq!(
            app.world().get::<MeshTag>(entity).unwrap().value,
            (44 << 1) | 1
        );
        app.world_mut().resource_mut::<EffectSettings>().flashes = false;
        app.update();
        assert_eq!(app.world().get::<MeshTag>(entity).unwrap().value, 44 << 1);
        app.world_mut().resource_mut::<EffectSettings>().flashes = true;
        app.update();
        assert_eq!(
            app.world().get::<MeshTag>(entity).unwrap().value,
            (44 << 1) | 1
        );
    }
}
