//! API 0.2.34: ground layers and decoration. Both validation paths (content and model checks), and the
//! raw version presence of the two fields.
mod common;
use turts_mod_api::{
    DecorKeepOutDef, DecorModelDef, DecorationDef, GroundLayerDef, GroundLayersDef, GroundShapeDef,
    GroundShapeKind, MapDef, MapSize, WorldPos,
};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_files};

fn disc(x: f32, y: f32, radius: f32) -> GroundShapeDef {
    GroundShapeDef {
        shape: GroundShapeKind::Circle {
            centre: WorldPos { x, y },
            radius,
        },
        feather: 2.0,
        opacity: 1.0,
        wobble: 1.0,
        wobble_scale: 8.0,
    }
}
fn layers() -> GroundLayersDef {
    GroundLayersDef {
        layers: vec![GroundLayerDef {
            base_colour: "skirmish:ground_grass".into(),
            tile_size: 8.0,
            tint: "#cccccc".into(),
            shapes: vec![
                disc(10.0, 24.0, 8.0),
                GroundShapeDef {
                    shape: GroundShapeKind::Path {
                        points: vec![WorldPos { x: 10.0, y: 24.0 }, WorldPos { x: 54.0, y: 24.0 }],
                        width: 4.0,
                    },
                    feather: 1.0,
                    opacity: 0.8,
                    wobble: 0.0,
                    wobble_scale: 8.0,
                },
            ],
        }],
        base_tint: "#ffffff".into(),
        variation: Default::default(),
    }
}
fn decoration() -> DecorationDef {
    DecorationDef {
        id: "trees".into(),
        models: vec![DecorModelDef {
            asset: "skirmish:trees_glb".into(),
            weight: 1.0,
            scale: 1.0,
            yaw_deg: 0.0,
        }],
        count: 40,
        seed: 5,
        scale_range: (0.8, 1.2),
        min_spacing: 2.0,
        area: vec![disc(32.0, 24.0, 20.0)],
        exclude: vec![],
        keep_out: DecorKeepOutDef {
            start_places: 6.0,
            nodes: 3.0,
            placements: 3.0,
        },
        sink: 0.0,
        shadow: false,
        terrain: Default::default(),
    }
}
fn archive(api: &str, edit: impl FnOnce(&mut MapDef)) -> PackageArchive {
    let mut files = common::read_files(&common::package_dir("skirmish"));
    let text = String::from_utf8(files["manifest.ron"].clone()).unwrap();
    let manifest: turts_mod_api::Manifest = ron::from_str(&text).unwrap();
    files.insert(
        "manifest.ron".into(),
        text.replace(&manifest.engine_api, api).into_bytes(),
    );
    let mut map: MapDef =
        ron::from_str(std::str::from_utf8(&files["maps/field.ron"]).unwrap()).unwrap();
    edit(&mut map);
    files.insert(
        "maps/field.ron".into(),
        ron::ser::to_string(&map).unwrap().into_bytes(),
    );
    PackageArchive::parse(&pack_files(&files).unwrap()).unwrap()
}
fn both_accept(a: &PackageArchive) {
    a.content().unwrap_or_else(|e| panic!("content: {e}"));
    turts_mod_runtime::models::validate_models(a).unwrap_or_else(|e| panic!("models: {e}"));
}

/// Red when a version-table row is missing: the package then packs at `^0.2.33`. Red when the check
/// does not read the raw map file (the field is written but not seen).
#[test]
fn layers_and_decoration_need_api_0_2_34() {
    let set = |map: &mut MapDef| {
        let ground = map.ground.as_mut().unwrap();
        ground.layers = Some(layers());
        ground.decoration = vec![decoration()];
    };
    both_accept(&archive("^0.2.34", set));
    let layers_only = |map: &mut MapDef| map.ground.as_mut().unwrap().layers = Some(layers());
    let error = archive("^0.2.33", layers_only)
        .content()
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("`ground.layers` needs engine api 0.2.34"),
        "{error}"
    );
    let decor_only =
        |map: &mut MapDef| map.ground.as_mut().unwrap().decoration = vec![decoration()];
    let error = archive("^0.2.33", decor_only)
        .content()
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("`ground.decoration` needs engine api 0.2.34"),
        "{error}"
    );
}

/// Red when a value passes that the client cannot draw (a NaN centre, a feather wider than the shape, a
/// fifth layer, a bad tint, a spacing of -1): each case must fail the content path and the model path
/// with the name of its field.
#[test]
fn bad_values_fail_both_paths_with_their_field() {
    type Case = (&'static str, Box<dyn Fn(&mut MapDef)>);
    let layer = |f: fn(&mut GroundLayersDef)| -> Box<dyn Fn(&mut MapDef)> {
        Box::new(move |map| {
            let mut value = layers();
            f(&mut value);
            map.ground.as_mut().unwrap().layers = Some(value);
        })
    };
    let decor = |f: fn(&mut DecorationDef)| -> Box<dyn Fn(&mut MapDef)> {
        Box::new(move |map| {
            let mut value = decoration();
            f(&mut value);
            map.ground.as_mut().unwrap().decoration = vec![value];
        })
    };
    let cases: Vec<Case> = vec![
        ("layers", layer(|l| l.layers.clear())),
        ("layers", layer(|l| l.layers = vec![l.layers[0].clone(); 5])),
        ("base_tint", layer(|l| l.base_tint = "white".into())),
        ("tint", layer(|l| l.layers[0].tint = "#12345g".into())),
        ("tile_size", layer(|l| l.layers[0].tile_size = 0.0)),
        ("tile_size", layer(|l| l.layers[0].tile_size = f32::NAN)),
        (
            "macro_strength",
            layer(|l| l.variation.macro_strength = 1.5),
        ),
        ("macro_scale", layer(|l| l.variation.macro_scale = 0.0)),
        ("feather", layer(|l| l.layers[0].shapes[0].feather = 0.0)),
        ("feather", layer(|l| l.layers[0].shapes[0].feather = 9.0)),
        ("opacity", layer(|l| l.layers[0].shapes[0].opacity = 2.0)),
        ("wobble", layer(|l| l.layers[0].shapes[0].wobble = f32::NAN)),
        (
            "shape",
            layer(|l| {
                l.layers[0].shapes[0].shape = GroundShapeKind::Circle {
                    centre: WorldPos {
                        x: f32::NAN,
                        y: 0.0,
                    },
                    radius: 3.0,
                }
            }),
        ),
        (
            "shape",
            layer(|l| {
                l.layers[0].shapes[0].shape = GroundShapeKind::Polygon {
                    points: vec![WorldPos { x: 0.0, y: 0.0 }, WorldPos { x: 1.0, y: 1.0 }],
                }
            }),
        ),
        (
            "shape",
            layer(|l| {
                l.layers[0].shapes[0].shape = GroundShapeKind::Rect {
                    centre: WorldPos { x: 0.0, y: 0.0 },
                    size: MapSize { x: -1.0, y: 4.0 },
                    rotation_deg: 0.0,
                }
            }),
        ),
        (
            "shapes",
            layer(|l| l.layers[0].shapes = vec![disc(1.0, 1.0, 3.0); 513]),
        ),
        ("count", decor(|d| d.count = 0)),
        ("count", decor(|d| d.count = 5001)),
        ("models", decor(|d| d.models.clear())),
        ("weight", decor(|d| d.models[0].weight = 0.0)),
        ("scale_range", decor(|d| d.scale_range = (2.0, 1.0))),
        ("min_spacing", decor(|d| d.min_spacing = -1.0)),
        ("sink", decor(|d| d.sink = f32::INFINITY)),
        ("keep_out", decor(|d| d.keep_out.nodes = -2.0)),
        ("id", decor(|d| d.id = String::new())),
        ("area", decor(|d| d.area = vec![disc(1.0, 1.0, 3.0); 513])),
    ];
    for (field, edit) in cases {
        let a = archive("^0.2.34", edit);
        let content = a.content().unwrap_err().to_string();
        assert!(content.contains(field), "{field}: {content}");
        let models = turts_mod_runtime::models::validate_models(&a)
            .unwrap_err()
            .to_string();
        assert!(models.contains(field), "{field}: {models}");
    }
}

/// Red when an unknown image or model passes (the client would show nothing), when a decoration entry
/// reuses an id, or when the total is over 8000.
#[test]
fn unknown_names_and_totals_are_refused() {
    let a = archive("^0.2.34", |map| {
        let mut value = layers();
        value.layers[0].base_colour = "skirmish:missing".into();
        map.ground.as_mut().unwrap().layers = Some(value);
    });
    let content = a.content().unwrap_err().to_string();
    assert!(content.contains("unknown ground image"), "{content}");
    let models = turts_mod_runtime::models::validate_models(&a)
        .unwrap_err()
        .to_string();
    assert!(models.contains("unknown ground image"), "{models}");
    let a = archive("^0.2.34", |map| {
        let mut value = decoration();
        value.models[0].asset = "skirmish:missing_glb".into();
        map.ground.as_mut().unwrap().decoration = vec![value];
    });
    let models = turts_mod_runtime::models::validate_models(&a)
        .unwrap_err()
        .to_string();
    assert!(models.contains("unknown model asset"), "{models}");
    let a = archive("^0.2.34", |map| {
        let mut second = decoration();
        second.id = "trees2".into();
        map.ground.as_mut().unwrap().decoration = vec![decoration(), second];
    });
    both_accept(&a);
    let a = archive("^0.2.34", |map| {
        map.ground.as_mut().unwrap().decoration = vec![decoration(), decoration()];
    });
    assert!(
        a.content()
            .unwrap_err()
            .to_string()
            .contains("different for each entry")
    );
    let a = archive("^0.2.34", |map| {
        let many = (0..2)
            .map(|i| {
                let mut d = decoration();
                d.id = format!("e{i}");
                d.count = 4001;
                d
            })
            .collect();
        map.ground.as_mut().unwrap().decoration = many;
    });
    assert!(a.content().unwrap_err().to_string().contains("8000"));
}

/// Red when the largest accepted values stop packing (a limit that moved).
#[test]
fn the_largest_accepted_values_pack() {
    let a = archive("^0.2.34", |map| {
        let mut value = layers();
        value.layers = vec![value.layers[0].clone(); 4];
        value.layers[0].shapes = vec![disc(10.0, 10.0, 5.0); 512];
        map.ground.as_mut().unwrap().layers = Some(value);
        let mut d = decoration();
        d.count = 5000;
        d.models = vec![d.models[0].clone(); 8];
        map.ground.as_mut().unwrap().decoration = vec![d];
    });
    both_accept(&a);
}

/// API 0.2.37: the cliff look, the ramps and the terrain rules of the decoration each have a row of the
/// version table. Red when a row is missing: the package then packs at `^0.2.36`. (The map is flat here,
/// so the models check refuses it after the version check: the order shows in the message.)
#[test]
fn cliff_ramps_and_decoration_terrain_need_api_0_2_37() {
    let cliff = |map: &mut MapDef| {
        map.ground.as_mut().unwrap().cliff = Some(turts_mod_api::CliffDef {
            base_colour: "skirmish:ground_grass".into(),
            tile_size: 4.0,
            tint: "#ffffff".into(),
            foot_shade: 0.4,
            foot_height: 1.0,
        });
    };
    let ramps = |map: &mut MapDef| {
        map.ground.as_mut().unwrap().ramps = vec![turts_mod_api::RampDef {
            cells: turts_mod_api::TerrainRect {
                min: turts_mod_api::TerrainCell { x: 1, y: 1 },
                max: turts_mod_api::TerrainCell { x: 2, y: 2 },
            },
        }];
    };
    let rule = |map: &mut MapDef| {
        let mut value = decoration();
        value.terrain.step_clearance = 2.5;
        map.ground.as_mut().unwrap().decoration = vec![value];
    };
    type Edit<'a> = &'a dyn Fn(&mut MapDef);
    let cases: [(&str, Edit); 3] = [
        ("ground.cliff", &cliff),
        ("ground.ramps", &ramps),
        ("ground.decoration.terrain", &rule),
    ];
    for (name, edit) in cases {
        let error = archive("^0.2.36", edit).content().unwrap_err().to_string();
        assert!(
            error.contains(&format!("`{name}` needs engine api 0.2.37")),
            "{name}: {error}"
        );
        // At 0.2.37 the row passes; the flat map then fails the check of the field itself.
        let a = archive("^0.2.37", edit);
        let error = a.content().err().map(|e| e.to_string()).unwrap_or_default();
        assert!(!error.contains("needs engine api"), "{name}: {error}");
    }
}
