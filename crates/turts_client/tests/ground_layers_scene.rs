//! API 0.2.34: the ground of a map with layers: the material, the array, the mask, and the quality changes.
use bevy::prelude::*;
use turts_client::{
    acquire::build_acquired,
    ground::GroundMaterial,
    ground_splat::{SplatGround, sync_splat_quality},
    join::{AcquiredPackages, Phase},
    models::{GraphicsSettings, ModelState, Quality},
    render::setup_scene,
};
use turts_mod_api::{GroundLayerDef, GroundLayersDef, GroundShapeDef, GroundShapeKind, WorldPos};

fn layered(layers: bool) -> App {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/skirmish");
    let archive = turts_mod_runtime::archive::PackageArchive::parse(
        &turts_mod_runtime::pack::pack_dir(&root).unwrap(),
    )
    .unwrap();
    let mut acquired = build_acquired(&[archive], String::new()).unwrap();
    let ground = acquired.presentation.ground.as_mut().unwrap();
    ground.overlay = None;
    if layers {
        ground.layers = Some(GroundLayersDef {
            layers: vec![GroundLayerDef {
                base_colour: "skirmish:ground_grass".into(),
                tile_size: 8.0,
                tint: "#ffffff".into(),
                shapes: vec![GroundShapeDef {
                    shape: GroundShapeKind::Circle {
                        centre: WorldPos { x: 20.0, y: 20.0 },
                        radius: 9.0,
                    },
                    feather: 3.0,
                    opacity: 1.0,
                    wobble: 0.0,
                    wobble_scale: 8.0,
                }],
            }],
            base_tint: "#ffffff".into(),
            variation: Default::default(),
        });
    }
    let mut app = App::new();
    app.insert_resource(Phase::Joined { slot: 0 })
        .insert_resource(AcquiredPackages(acquired))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<GroundMaterial>>()
        .init_resource::<GraphicsSettings>()
        .init_resource::<ModelState>()
        .add_systems(Update, (setup_scene, sync_splat_quality).chain());
    app
}

fn observe(app: &mut App) -> serde_json::Value {
    let handle = app
        .world_mut()
        .query::<&MeshMaterial3d<GroundMaterial>>()
        .single(app.world())
        .unwrap()
        .0
        .clone();
    let materials = app.world().resource::<Assets<GroundMaterial>>();
    let images = app.world().resource::<Assets<Image>>();
    let material = materials.get(&handle).unwrap();
    assert!(
        material.base.base_color_texture.is_none(),
        "the base ground comes from the layer array"
    );
    material.extension.observe(images)["splat"].clone()
}

/// Red when the ground of a map with layers has no array or no mask, when the array does not follow the
/// graphics quality (512 on Low, 1024 on High, one layer more than the map names), or when a quality
/// change leaves the material with the old array.
#[test]
fn a_ground_with_layers_gets_an_array_and_a_mask_and_follows_the_quality() {
    let mut app = layered(true);
    app.update();
    // The ground of the map is 64 by 48 metres with a margin of 64: the mask has 0.5 m texels.
    let splat = observe(&mut app);
    assert_eq!(splat["layers"], 2, "{splat}");
    assert_eq!(splat["side"], 1024, "{splat}");
    assert_eq!(splat["mips"], 11, "{splat}");
    assert_eq!(splat["mask"], serde_json::json!([384, 352]), "{splat}");
    for (quality, side, mips) in [(Quality::Low, 512, 10), (Quality::High, 1024, 11)] {
        app.world_mut().resource_mut::<GraphicsSettings>().quality = quality;
        app.update();
        let splat = observe(&mut app);
        assert_eq!(splat["side"], side, "{quality:?}: {splat}");
        assert_eq!(splat["mips"], mips, "{quality:?}: {splat}");
        assert_eq!(app.world().resource::<SplatGround>().quality, quality);
    }
}

/// Red when a map with no layers gets a splat resource or a layer array (the old paths must stay as they
/// were): the skirmish ground keeps its standard material.
#[test]
fn a_ground_with_no_layers_keeps_its_standard_material() {
    let mut app = layered(false);
    app.update();
    assert!(app.world().get_resource::<SplatGround>().is_none());
    let materials = app
        .world_mut()
        .query::<&MeshMaterial3d<StandardMaterial>>()
        .iter(app.world())
        .count();
    assert_eq!(materials, 1);
}
