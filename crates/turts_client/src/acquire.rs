//! Package acquisition: the checks between the bytes on the wire and the data the client uses.
//!
//! These are pure functions. The phase machine of the client calls them in this order:
//! `check_advertisement`, `check_lockfile`, `packages_to_fetch`, `accept_package` for each
//! package, `build_acquired` (design 4.4 and 5).

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use crate::content::ClientContent;
use turts_mod_api::{AssetsDef, InterfaceDef};
use turts_mod_api::{ContentId, ENGINE_API_VERSION, ExecutionContext, LockEntry, Lockfile, Shape};
use turts_mod_runtime::archive::PackageArchive;
use turts_mod_runtime::hash::verify_hash;
use turts_mod_runtime::lock::read_lockfile;
use turts_net_protocol::{Advertisement, NET_PROTOCOL_VERSION};

/// What the client keeps after it has accepted the server's packages.
#[derive(Clone, Debug, PartialEq)]
pub struct Acquired {
    /// The hash that `Hello` carries.
    pub lockfile_hash: String,
    /// The visual shape of each unit, by full content id.
    pub visuals: HashMap<String, Shape>,
    /// The size of the map on the ground plane.
    pub map_size: (f32, f32),
    /// The display name of each unit, by full content id.
    pub unit_names: HashMap<String, String>,
    pub content: ClientContent,
    pub presentation: PresentationContent,
    /// Root package identity copied from the verified lockfile. Test-only archives built without
    /// an accepted advertisement/lockfile deliberately leave this absent.
    pub verified_root_mod: Option<VerifiedRootMod>,
}

/// Root identity established by a hash-verified lockfile and its advertised package ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedRootMod {
    pub id: String,
    pub version: String,
}
/// Authored interface and immutable accepted package payloads.
/// API 0.2.39: the look of one item (`VisualTarget::Resource`).
#[derive(Clone, Debug, PartialEq)]
pub struct ItemVisual {
    pub shape: turts_mod_api::Shape,
    pub model: Option<turts_mod_api::ModelDef>,
}

/// Metadata clones share raw bytes. Decoders own their derived buffers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PresentationContent {
    pub effects: BTreeMap<String, turts_mod_api::VisualEffectDef>,
    pub effect_visuals: BTreeMap<String, turts_mod_api::VisualEffectRefs>,
    pub models: BTreeMap<String, std::sync::Arc<[u8]>>,
    pub model_visuals: BTreeMap<String, turts_mod_api::ModelDef>,
    /// API 0.2.39: the look of one item, by the qualified id of its resource. An item with no entry gets
    /// the default box (`belts::DEFAULT_ITEM_SHAPE`).
    pub item_visuals: BTreeMap<String, ItemVisual>,
    /// API 0.2.40: the look of the belt pieces of one unit type (the carrying height and the moving
    /// surface), by the qualified id of the unit.
    pub belt_looks: BTreeMap<String, turts_mod_api::BeltLookDef>,
    /// API 0.2.28: the work prop, the site look and the wreck of each unit, by qualified id.
    pub props: BTreeMap<String, UnitProps>,
    pub model_bounds: BTreeMap<String, ([f32; 3], [f32; 3])>,
    pub ground: Option<turts_mod_api::GroundDef>,
    /// API 0.2.34: the places of the selected map that the decoration keeps clear.
    pub decor_anchors: crate::decor::DecorAnchors,
    /// Selected map needs the ground shader's authoritative visibility mask.
    pub requires_fog: bool,
    pub environment: Option<turts_mod_api::EnvironmentDef>,
    pub interface: Option<InterfaceDef>,
    pub interface_package: Option<String>,
    /// The `title` of the manifest of the root package (API 0.2.22), for the lobby title.
    pub root_title: Option<String>,
    pub images: BTreeMap<String, PresentationImage>,
    pub fonts: BTreeMap<String, std::sync::Arc<[u8]>>,
    pub sounds: BTreeMap<String, std::sync::Arc<[u8]>>,
    /// API 0.2.19: music tracks and stingers (`assets.music`), by qualified id.
    pub music: BTreeMap<String, std::sync::Arc<[u8]>>,
    pub cursor_assets: BTreeMap<String, (String, (u16, u16))>,
    pub cursors: BTreeMap<String, (String, (u16, u16))>,
}

/// The props of one visual (API 0.2.28): client presentation only.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnitProps {
    pub work_prop: Option<turts_mod_api::WorkPropDef>,
    pub site: Option<turts_mod_api::SiteLookDef>,
    pub wreck: Option<turts_mod_api::WreckDef>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PresentationImage {
    pub bytes: std::sync::Arc<[u8]>,
    pub nine_slice: Option<(u16, u16, u16, u16)>,
}

/// Read the advertisement and check that the client can talk to this server: the same wire
/// protocol version and the same engine API version.
pub fn check_advertisement(bytes: &[u8]) -> Result<Advertisement, String> {
    let ad: Advertisement =
        serde_json::from_slice(bytes).map_err(|error| format!("advertisement: {error}"))?;
    if ad.protocol_version != NET_PROTOCOL_VERSION {
        return Err(format!(
            "advertisement: the server speaks protocol version {} but this client speaks {NET_PROTOCOL_VERSION}",
            ad.protocol_version
        ));
    }
    if ad.engine_version != ENGINE_API_VERSION {
        return Err(format!(
            "advertisement: the server runs engine version {} but this client runs {ENGINE_API_VERSION}",
            ad.engine_version
        ));
    }
    Ok(ad)
}

/// Read the lockfile. The bytes are checked against the advertised hash first, and are not
/// parsed when the hash differs (design 5).
pub fn check_lockfile(
    bytes: &[u8],
    advertised_hash: &str,
    advertised_mod_id: &str,
) -> Result<Lockfile, String> {
    verify_hash(bytes, advertised_hash)
        .map_err(|error| format!("lockfile hash mismatch: {}", error.message))?;
    let lockfile = read_lockfile(bytes).map_err(|error| error.to_string())?;
    let mut seen = HashSet::new();
    for entry in &lockfile.packages {
        if !seen.insert(entry.id.as_str()) {
            return Err(format!("lockfile: package `{}` has two entries", entry.id));
        }
    }
    if !seen.contains(advertised_mod_id) {
        return Err(format!(
            "lockfile: the advertised package `{advertised_mod_id}` has no entry"
        ));
    }
    Ok(lockfile)
}

/// The packages the client downloads: context `Client` or `Shared`. A `Server` package is never
/// requested (spec 6.5).
pub fn packages_to_fetch(lock: &Lockfile) -> Vec<&LockEntry> {
    lock.packages
        .iter()
        .filter(|entry| entry.context != ExecutionContext::Server)
        .collect()
}

/// Accept downloaded package bytes. The bytes are checked against the lock entry hash before
/// they are parsed. Then the parsed package must match the rest of the entry.
pub fn accept_package(bytes: &[u8], entry: &LockEntry) -> Result<PackageArchive, String> {
    verify_hash(bytes, &entry.hash).map_err(|mut error| {
        error.package = entry.id.clone();
        error.to_string()
    })?;
    let archive = PackageArchive::parse(bytes).map_err(|error| error.to_string())?;
    archive
        .check_against_lock(entry)
        .map_err(|error| error.to_string())?;
    Ok(archive)
}

/// Build what the client keeps from the accepted packages. Every unit has exactly one visual,
/// and every visual names a defined unit, else this is an error that names the file and the
/// field (design 4.4; `turts_mod_runtime::visuals::visuals_by_content`). The map is the first map
/// of the verified root package. Tests without a verified root use the first package that has a map.
pub fn build_acquired(
    archives: &[PackageArchive],
    lockfile_hash: String,
) -> Result<Acquired, String> {
    build_acquired_with_root(archives, lockfile_hash, None)
}

/// Build acquired client data while preserving the root identity from the successfully verified
/// lockfile entry selected by the accepted advertisement.
pub fn build_acquired_with_root(
    archives: &[PackageArchive],
    lockfile_hash: String,
    verified_root_mod: Option<VerifiedRootMod>,
) -> Result<Acquired, String> {
    let mut content = ClientContent::from_archives_for_root(
        archives,
        verified_root_mod.as_ref().map(|root| root.id.as_str()),
    )
    .map_err(|error| error.to_string())?;
    let presentation = presentation_from_archives(archives, verified_root_mod.as_ref())?;
    for (id, model) in &presentation.model_visuals {
        if let Some((min, max)) = presentation.model_bounds.get(&model.asset) {
            content
                .model_pick_shapes
                .insert(id.clone(), model_pick_shape(model, min, max));
        }
    }
    let visuals = content.shapes.clone();
    let mut unit_names = HashMap::new();
    let mut map_size = None;
    for archive in archives {
        let package = archive.id();
        for (_, unit) in archive.units().map_err(|error| error.to_string())? {
            unit_names.insert(ContentId::new(&package, &unit.id).to_string(), unit.name);
        }
        if map_size.is_none()
            && verified_root_mod
                .as_ref()
                .is_none_or(|root| archive.manifest.id == root.id)
        {
            let maps = archive.maps().map_err(|error| error.to_string())?;
            map_size = maps.first().map(|(_, map)| (map.size.x, map.size.y));
        }
    }
    let map_size = map_size.ok_or_else(|| "the packages have no map".to_string())?;
    Ok(Acquired {
        lockfile_hash,
        visuals,
        map_size,
        unit_names,
        content,
        presentation,
        verified_root_mod,
    })
}

/// The box that a click on a model hits: the horizontal extent after the turn (`yaw_deg`) and the
/// top of the model above the ground (`lift` included). API 0.2.30 moved the model; the old box
/// assumed that the model stands on its own origin.
pub(crate) fn model_pick_shape(
    model: &turts_mod_api::ModelDef,
    min: &[f32; 3],
    max: &[f32; 3],
) -> Shape {
    let half_x = min[0].abs().max(max[0].abs()) * model.scale;
    let half_z = min[2].abs().max(max[2].abs()) * model.scale;
    let (sin, cos) = model.yaw_deg.to_radians().sin_cos();
    Shape::Cuboid {
        x: 2.0 * (cos.abs() * half_x + sin.abs() * half_z),
        y: 2.0 * (sin.abs() * half_x + cos.abs() * half_z),
        z: max[1] * model.scale + model.lift,
    }
}

fn presentation_from_archives(
    archives: &[PackageArchive],
    root: Option<&VerifiedRootMod>,
) -> Result<PresentationContent, String> {
    let mut presentation = PresentationContent::default();
    let mut selected_map = false;
    for archive in archives {
        if presentation.root_title.is_none()
            && root.is_some_and(|root| archive.manifest.id == root.id)
        {
            presentation.root_title =
                Some(archive.manifest.title.clone()).filter(|title| !title.is_empty());
        }
        for (_, visual) in archive.visuals().map_err(|e| e.to_string())? {
            let target = match visual.target {
                turts_mod_api::VisualTarget::Unit(id) | turts_mod_api::VisualTarget::Node(id) => id,
                turts_mod_api::VisualTarget::Resource(id) => {
                    presentation.item_visuals.insert(
                        id,
                        ItemVisual {
                            shape: visual.shape,
                            model: visual.model,
                        },
                    );
                    continue;
                }
            };
            if let Some(belt) = &visual.belt {
                presentation.belt_looks.insert(target.clone(), belt.clone());
            }
            if visual.work_prop.is_some() || visual.site.is_some() || visual.wreck.is_some() {
                presentation.props.insert(
                    target.clone(),
                    UnitProps {
                        work_prop: visual.work_prop.clone(),
                        site: visual.site.clone(),
                        wreck: visual.wreck.clone(),
                    },
                );
            }
            if let Some(model) = visual.model {
                presentation.model_visuals.insert(target.clone(), model);
            }
            if let Some(mut effects) = visual.effects {
                let qualify = |id: &mut String| {
                    if !id.contains(':') {
                        *id = format!("{}:{id}", archive.id().0);
                    }
                };
                for id in [
                    &mut effects.fire,
                    &mut effects.hit,
                    &mut effects.hit_reduced,
                    &mut effects.death,
                    &mut effects.projectile,
                    &mut effects.work,
                    &mut effects.site,
                ]
                .into_iter()
                .flatten()
                {
                    qualify(id);
                }
                if let Some(damaged) = effects.damaged.as_mut() {
                    match damaged {
                        turts_mod_api::DamagedEffects::Single(condition) => {
                            qualify(&mut condition.effect)
                        }
                        turts_mod_api::DamagedEffects::Multiple(conditions) => {
                            for condition in conditions {
                                qualify(&mut condition.effect);
                            }
                        }
                    }
                }
                presentation.effect_visuals.insert(target, effects);
            }
        }
        for (_, group) in archive
            .visual_effect_defs()
            .map_err(|error| error.to_string())?
        {
            for mut effect in group.effects {
                let qualify = |id: &mut String| {
                    if !id.contains(':') {
                        *id = format!("{}:{id}", archive.id().0);
                    }
                };
                if let Some(sound) = effect.sound.as_mut() {
                    qualify(sound);
                }
                for layer in &mut effect.layers {
                    if let Some(image) = layer.image.as_mut() {
                        qualify(image);
                    }
                    match &mut layer.kind {
                        turts_mod_api::EffectLayerKind::Debris { model, image, .. } => {
                            if let Some(model) = model {
                                qualify(model);
                            }
                            if let Some(image) = image {
                                qualify(image);
                            }
                        }
                        turts_mod_api::EffectLayerKind::Projectile {
                            model,
                            image,
                            trail,
                            ..
                        } => {
                            if let Some(model) = model {
                                qualify(model);
                            }
                            if let Some(image) = image {
                                qualify(image);
                            }
                            if let Some(trail) = trail {
                                qualify(trail);
                            }
                        }
                        turts_mod_api::EffectLayerKind::Decal {
                            image: Some(image), ..
                        } => {
                            qualify(image);
                        }
                        _ => {}
                    }
                }
                presentation
                    .effects
                    .insert(qualified_asset_id(&archive.id().0, &effect.id), effect);
            }
        }
        if !selected_map
            && root.is_none_or(|root| archive.manifest.id == root.id)
            && let Some((_, map)) = archive
                .maps()
                .map_err(|error| error.to_string())?
                .into_iter()
                .next()
        {
            presentation.requires_fog = map.visibility.is_some();
            presentation.decor_anchors = crate::decor::DecorAnchors {
                start_places: map
                    .visibility
                    .iter()
                    .flat_map(|visibility| &visibility.start_locations)
                    .map(|start| bevy::math::Vec2::new(start.pos.x, start.pos.y))
                    .collect(),
                nodes: map
                    .nodes
                    .iter()
                    .map(|node| bevy::math::Vec2::new(node.pos.x, node.pos.y))
                    .collect(),
                placements: map
                    .placements
                    .iter()
                    .map(|placement| bevy::math::Vec2::new(placement.pos.x, placement.pos.y))
                    .collect(),
            };
            presentation.ground = map.ground;
            presentation.environment = map.environment;
            selected_map = true;
        }
        if presentation.interface.is_none()
            && let Some((_, interface)) = archive
                .interfaces()
                .map_err(|error| error.to_string())?
                .into_iter()
                .next()
        {
            presentation.interface = Some(interface);
            presentation.interface_package = Some(archive.id().0);
        }
        for (_, assets) in archive.assets().map_err(|error| error.to_string())? {
            merge_asset_bytes(archive, assets, &mut presentation)?;
        }
    }
    crate::fx::validate::resolved_effects(&presentation)?;
    if let Some(interface) = presentation.interface.as_ref() {
        let interface_package = presentation
            .interface_package
            .as_deref()
            .expect("selected interface must retain its archive owner");
        presentation.cursors = interface
            .cursors
            .iter()
            .filter_map(|(context, asset)| {
                let local_cursor_key = qualified_asset_id(interface_package, asset);
                let cursor = presentation.cursor_assets.get(&local_cursor_key).cloned();
                cursor.map(|value| (context.clone(), value))
            })
            .collect();
    }
    Ok(presentation)
}

fn merge_asset_bytes(
    archive: &PackageArchive,
    assets: AssetsDef,
    presentation: &mut PresentationContent,
) -> Result<(), String> {
    for model in assets.models {
        let bytes = archive
            .file(&model.path)
            .ok_or_else(|| format!("missing model {}", model.path))?;
        let info = turts_mod_runtime::models::inspect_glb(&archive.id().0, &model.path, bytes)
            .map_err(|e| e.to_string())?;
        let key = qualified_asset_id(&archive.id().0, &model.id);
        let bounds = presentation
            .model_visuals
            .values()
            .find(|model| model.asset == key)
            .map_or((info.min, info.max), |model| {
                turts_mod_runtime::models::visual_bounds(&info, model)
            });
        presentation.model_bounds.insert(key.clone(), bounds);
        presentation.models.insert(key, bytes.into());
    }
    for image in assets.images {
        let bytes = archive
            .file(&image.path)
            .ok_or_else(|| format!("{}: missing image asset {}", archive.id().0, image.path))?;
        presentation.images.insert(
            qualified_asset_id(&archive.id().0, &image.id),
            PresentationImage {
                bytes: bytes.into(),
                nine_slice: image.nine_slice,
            },
        );
    }
    for font in assets.fonts {
        let bytes = archive
            .file(&font.path)
            .ok_or_else(|| format!("{}: missing font asset {}", archive.id().0, font.path))?;
        presentation
            .fonts
            .insert(qualified_asset_id(&archive.id().0, &font.id), bytes.into());
    }
    for sound in assets.sounds {
        let bytes = archive
            .file(&sound.path)
            .ok_or_else(|| format!("{}: missing sound asset {}", archive.id().0, sound.path))?;
        presentation
            .sounds
            .insert(qualified_asset_id(&archive.id().0, &sound.id), bytes.into());
    }
    for track in assets.music {
        let bytes = archive
            .file(&track.path)
            .ok_or_else(|| format!("{}: missing music asset {}", archive.id().0, track.path))?;
        presentation
            .music
            .insert(qualified_asset_id(&archive.id().0, &track.id), bytes.into());
    }
    for cursor in assets.cursors {
        presentation.cursor_assets.insert(
            qualified_asset_id(&archive.id().0, &cursor.id),
            (
                qualified_asset_id(&archive.id().0, &cursor.image),
                cursor.hotspot,
            ),
        );
    }
    Ok(())
}

fn qualified_asset_id(package: &str, local_id: &str) -> String {
    format!("{package}:{local_id}")
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use turts_mod_runtime::pack::pack_dir;

    /// API 0.2.30. Red when a click box ignores `lift` (the box would be 3 m too low for a centred
    /// model) or ignores `yaw_deg` (the long side of a tank that is turned 90 degrees would stay on X).
    #[test]
    fn the_click_box_of_a_model_follows_its_yaw_and_lift() {
        let mut model: turts_mod_api::ModelDef =
            ron::from_str(r#"(asset: "p:tank", scale: 6.0, yaw_deg: -90.0, lift: 1.8)"#).unwrap();
        let (min, max) = ([-0.5, -0.3, -0.25], [0.5, 0.3, 0.25]);
        let Shape::Cuboid { x, y, z } = model_pick_shape(&model, &min, &max) else {
            panic!("a box");
        };
        assert!(
            (x - 3.0).abs() < 1e-4 && (y - 6.0).abs() < 1e-4,
            "turned: {x} {y}"
        );
        assert!((z - 3.6).abs() < 1e-4, "top of the model: {z}");
        model.yaw_deg = 0.0;
        model.lift = 0.0;
        let Shape::Cuboid { x, y, z } = model_pick_shape(&model, &min, &max) else {
            panic!("a box");
        };
        assert!((x - 6.0).abs() < 1e-4 && (y - 3.0).abs() < 1e-4 && (z - 1.8).abs() < 1e-4);
    }

    #[test]
    fn accepted_payloads_survive_owner_drop_and_metadata_clones_share_bytes_only() {
        use std::sync::Arc;
        let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let signature = |p: &PresentationContent| {
            p.models
                .iter()
                .map(|(id, b)| (format!("model:{id}"), b.as_ref()))
                .chain(
                    p.images
                        .iter()
                        .map(|(id, i)| (format!("image:{id}"), i.bytes.as_ref())),
                )
                .chain(
                    p.fonts
                        .iter()
                        .map(|(id, b)| (format!("font:{id}"), b.as_ref())),
                )
                .chain(
                    p.sounds
                        .iter()
                        .map(|(id, b)| (format!("sound:{id}"), b.as_ref())),
                )
                .map(|(id, bytes)| (id, turts_mod_runtime::hash::sha256_hex(bytes)))
                .collect::<BTreeMap<_, _>>()
        };
        for path in [
            workspace.join("mods/skirmish"),
            workspace.join("crates/turts_pack/tests/fixtures/muster_hud1"),
        ] {
            let archive = PackageArchive::parse(&pack_dir(&path).unwrap()).unwrap();
            let acquired = build_acquired(std::slice::from_ref(&archive), String::new()).unwrap();
            let original = &acquired.presentation;
            let mut copy = original.clone();
            let before = signature(original);
            assert!(!before.is_empty());
            // Compare accepted bytes directly with their declared archive paths.
            for (_, assets) in archive.assets().unwrap() {
                for asset in assets.models {
                    let id = format!("{}:{}", archive.id().0, asset.id);
                    assert_eq!(
                        copy.models[&id].as_ref(),
                        archive.file(&asset.path).unwrap()
                    );
                    assert!(Arc::ptr_eq(&original.models[&id], &copy.models[&id]));
                }
                for asset in assets.images {
                    let id = format!("{}:{}", archive.id().0, asset.id);
                    assert_eq!(
                        copy.images[&id].bytes.as_ref(),
                        archive.file(&asset.path).unwrap()
                    );
                    assert!(Arc::ptr_eq(
                        &original.images[&id].bytes,
                        &copy.images[&id].bytes
                    ));
                }
                for asset in assets.fonts {
                    let id = format!("{}:{}", archive.id().0, asset.id);
                    assert_eq!(copy.fonts[&id].as_ref(), archive.file(&asset.path).unwrap());
                    assert!(Arc::ptr_eq(&original.fonts[&id], &copy.fonts[&id]));
                }
                for asset in assets.sounds {
                    let id = format!("{}:{}", archive.id().0, asset.id);
                    assert_eq!(
                        copy.sounds[&id].as_ref(),
                        archive.file(&asset.path).unwrap()
                    );
                    assert!(Arc::ptr_eq(&original.sounds[&id], &copy.sounds[&id]));
                }
            }
            copy.cursors
                .insert("test-independent".into(), ("test:image".into(), (1, 2)));
            assert!(!original.cursors.contains_key("test-independent"));
            if let Some((id, image)) = copy.images.iter_mut().next() {
                let old = original.images[id].nine_slice;
                image.nine_slice = Some((1, 2, 3, 4));
                assert_eq!(original.images[id].nine_slice, old);
            }
            drop(acquired);
            drop(archive);
            assert_eq!(signature(&copy), before);
        }
    }

    fn copy_tree(source: &Path, destination: &Path) {
        fs::create_dir_all(destination).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let source_path = entry.path();
            let destination_path = destination.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&source_path, &destination_path);
            } else {
                fs::copy(source_path, destination_path).unwrap();
            }
        }
    }

    fn rewrite_package_refs(directory: &Path) {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                rewrite_package_refs(&path);
            } else if path.extension().is_some_and(|extension| extension == "ron") {
                let source = fs::read_to_string(&path).unwrap();
                fs::write(path, source.replace("muster:", "other:")).unwrap();
            }
        }
    }

    #[test]
    fn interface_assets_keep_their_package_provenance_when_local_ids_collide() {
        let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fixture = workspace.join("crates/turts_pack/tests/fixtures/muster_hud1");
        let alternate_image = workspace.join("mods/muster/assets/images/cursor_move.png");
        let alternate_font = workspace.join("mods/muster/assets/fonts/Roboto-Regular.ttf");
        let temp = std::env::temp_dir().join(format!(
            "turts-presentation-collision-{}-{}",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));
        let first_dir = temp.join("muster");
        let second_dir = temp.join("other");
        copy_tree(&fixture, &first_dir);
        copy_tree(&fixture, &second_dir);

        let manifest_path = second_dir.join("manifest.ron");
        let manifest = fs::read_to_string(&manifest_path).unwrap();
        fs::write(
            &manifest_path,
            manifest.replacen("id: \"muster\"", "id: \"other\"", 1),
        )
        .unwrap();
        rewrite_package_refs(&second_dir);

        // Keep the same local names but make the dependency payloads observably different.
        let mut other_font = fs::read(alternate_font).unwrap();
        other_font.extend_from_slice(b"other-package-font-padding");
        fs::write(
            second_dir.join("assets/fonts/Roboto-Regular.ttf"),
            other_font,
        )
        .unwrap();
        fs::copy(
            &alternate_image,
            second_dir.join("assets/images/icon_attack.png"),
        )
        .unwrap();
        fs::copy(
            &alternate_image,
            second_dir.join("assets/images/cursor_attack.png"),
        )
        .unwrap();

        for (directory, nine_slice, hotspot) in [
            (&first_dir, "Some((1, 2, 3, 4))", "(12, 12)"),
            (&second_dir, "Some((5, 6, 7, 8))", "(3, 4)"),
        ] {
            let assets_path = directory.join("assets/assets.ron");
            let mut assets = fs::read_to_string(&assets_path).unwrap();
            assets = assets.replacen(
                "(id: \"muster_icon_attack\", path: \"assets/images/icon_attack.png\", nine_slice: None)",
                &format!("(id: \"muster_icon_attack\", path: \"assets/images/icon_attack.png\", nine_slice: {nine_slice})"),
                1,
            );
            if hotspot != "(12, 12)" {
                assets = assets.replace("hotspot: (12, 12)", &format!("hotspot: {hotspot}"));
            }
            fs::write(assets_path, assets).unwrap();
        }

        let first = PackageArchive::parse(&pack_dir(&first_dir).unwrap()).unwrap();
        let second = PackageArchive::parse(&pack_dir(&second_dir).unwrap()).unwrap();
        let acquired = build_acquired(&[first, second], String::new())
            .expect("both namespace-correct packages are valid accepted content");
        let presentation = acquired.presentation;

        assert_eq!(presentation.interface_package.as_deref(), Some("muster"));
        assert_eq!(
            presentation.images["muster:muster_icon_attack"].nine_slice,
            Some((1, 2, 3, 4))
        );
        assert_eq!(
            presentation.images["other:muster_icon_attack"].nine_slice,
            Some((5, 6, 7, 8))
        );
        assert_ne!(
            presentation.images["muster:muster_icon_attack"].bytes,
            presentation.images["other:muster_icon_attack"].bytes
        );
        assert_ne!(
            presentation.fonts["muster:muster_ui"],
            presentation.fonts["other:muster_ui"]
        );
        assert_eq!(
            presentation.cursors["attack"].0,
            "muster:muster_cursor_attack"
        );
        assert_eq!(presentation.cursors["attack"].1, (12, 12));
        assert_eq!(
            presentation.cursor_assets["other:muster_cursor_attack"].1,
            (3, 4)
        );
        assert_ne!(
            presentation.cursor_assets["muster:muster_cursor_attack"].0,
            presentation.cursor_assets["other:muster_cursor_attack"].0
        );

        let mut decoded_images = bevy::asset::Assets::<bevy::prelude::Image>::default();
        let mut decoded_fonts = bevy::asset::Assets::<bevy::prelude::Font>::default();
        let decoded = crate::widgets::assets::load_presentation_assets(
            &presentation,
            &mut decoded_images,
            &mut decoded_fonts,
            None,
        )
        .expect("both accepted archives also decode as renderer assets");
        let selected_pixels = decoded_images
            .get(decoded.image("muster:muster_icon_attack").unwrap().id())
            .unwrap()
            .data
            .as_ref()
            .unwrap();
        let dependency_pixels = decoded_images
            .get(decoded.image("other:muster_icon_attack").unwrap().id())
            .unwrap()
            .data
            .as_ref()
            .unwrap();
        assert_ne!(selected_pixels, dependency_pixels);
        assert_ne!(
            decoded_images
                .get(
                    decoded
                        .cursor_image_for("muster:muster_cursor_attack", (12, 12))
                        .unwrap()
                        .id()
                )
                .unwrap()
                .data,
            decoded_images
                .get(
                    decoded
                        .cursor_image_for("other:muster_cursor_attack", (3, 4))
                        .unwrap()
                        .id()
                )
                .unwrap()
                .data
        );
        assert_ne!(
            decoded_fonts
                .get(decoded.font("muster:muster_ui").unwrap().id())
                .unwrap()
                .data,
            decoded_fonts
                .get(decoded.font("other:muster_ui").unwrap().id())
                .unwrap()
                .data,
        );

        fs::remove_dir_all(temp).unwrap();
    }
}
