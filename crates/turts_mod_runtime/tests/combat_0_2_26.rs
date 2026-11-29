//! API 0.2.26: the packer checks of flight, status effects, take control and fields.
//!
//! Each case changes one line of `mods/showcase_combat` (the example package of these features), packs
//! the files in memory and reads the refusal of the content check. A case is red when the check of its
//! field is missing: the changed package would then load.
use std::collections::BTreeMap;
use std::path::PathBuf;

use turts_mod_runtime::{archive::PackageArchive, pack::pack_files};

fn files() -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &std::path::Path, dir: &std::path::Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let key = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                out.insert(key, std::fs::read(&path).unwrap());
            }
        }
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_combat");
    let mut out = BTreeMap::new();
    walk(&root, &root, &mut out);
    out
}

/// The package with `from` replaced by `to` in `file`. The `from` text must exist.
fn changed(file: &str, from: &str, to: &str) -> PackageArchive {
    let mut files = files();
    let text = String::from_utf8(files[file].clone()).unwrap();
    assert!(text.contains(from), "{file} has no {from}");
    files.insert(file.to_string(), text.replacen(from, to, 1).into_bytes());
    PackageArchive::parse(&pack_files(&files).expect("pack in memory"))
        .expect("the manifest parses")
}

fn error_of(archive: &PackageArchive) -> String {
    archive
        .content()
        .expect_err("the check must refuse this package")
        .to_string()
}

#[test]
fn the_showcase_package_loads_and_keeps_every_new_field() {
    let archive = PackageArchive::parse(&pack_files(&files()).unwrap()).unwrap();
    let content = archive.content().expect("the showcase package loads");
    let unit = |name: &str| {
        content
            .units
            .iter()
            .find(|(id, _)| id.to_string() == format!("showcase_combat:{name}"))
            .map(|(_, unit)| unit.clone())
            .unwrap_or_else(|| panic!("unit {name}"))
    };
    assert!(unit("drone").movement.unwrap().is_air());
    assert_eq!(
        unit("flak").weapon.unwrap().targets.layers,
        turts_mod_api::TargetLayers::Air
    );
    assert_eq!(unit("sapper").weapon.unwrap().on_hit.len(), 2);
    assert!(unit("hacker").weapon.unwrap().convert.is_some());
    assert_eq!(unit("pylon").field.unwrap().weapon_damage, 6);
}

#[test]
fn a_flight_height_must_be_above_zero_and_at_most_fifty() {
    for (height, text) in [("0.0", "must be finite and > 0"), ("80.0", "<= 50")] {
        let error = error_of(&changed(
            "units/drone.ron",
            "layer: Air(height: 5.0)",
            &format!("layer: Air(height: {height})"),
        ));
        assert!(
            error.contains("movement.layer.Air.height") && error.contains(text),
            "{error}"
        );
    }
}

#[test]
fn a_status_effect_needs_a_real_duration_percent_and_filter() {
    let cases = [
        (
            "duration_ms: 3000",
            "duration_ms: 0",
            "weapon.on_hit[0].duration_ms: must be between 1 and 600000",
        ),
        (
            "Slow(percent: 50)",
            "Slow(percent: 0)",
            "effect.Slow.percent: must be between 1 and 99",
        ),
        (
            "Slow(percent: 50)",
            "Slow(percent: 100)",
            "effect.Slow.percent: must be between 1 and 99",
        ),
        (
            "against: [\"showcase_combat:machine\"]),\n            (effect: Slow",
            "against: [\"showcase_combat:machin\"]),\n            (effect: Slow",
            "did you mean `showcase_combat:machine`",
        ),
    ];
    for (from, to, expected) in cases {
        let error = error_of(&changed("units/sapper.ron", from, to));
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn a_converter_has_a_channel_and_no_shots_and_no_hit_effects() {
    let cases = [
        (
            "channel_ms: 4000",
            "channel_ms: 0",
            "weapon.convert.channel_ms: must be between 1 and 600000",
        ),
        (
            "targets: (slots: Enemy),\n",
            "targets: (slots: Enemy), on_hit: [(effect: Stun, duration_ms: 1000)],\n",
            "a converter does not hit",
        ),
        (
            "against: [\"showcase_combat:machine\"]))))",
            "against: [\"showcase_combat:robot\"]))))",
            "weapon.convert.against[0]: unknown armour class or tag",
        ),
    ];
    for (from, to, expected) in cases {
        let error = error_of(&changed("units/hacker.ron", from, to));
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn a_field_needs_a_radius_and_an_effect() {
    let radius = error_of(&changed("units/pylon.ron", "radius: 9.0", "radius: 900.0"));
    assert!(
        radius.contains("field.radius: must be above 0 and at most 100"),
        "{radius}"
    );
    let nothing = error_of(&changed(
        "units/pylon.ron",
        "weapon_damage: 6,\n        armour: [(stat: Flat, add: 3)],\n        repair: Some((amount: 5, period_ms: 1000)),",
        "",
    ));
    assert!(nothing.contains("field: does nothing"), "{nothing}");
    let affects = error_of(&changed(
        "units/pylon.ron",
        "affects: [\"showcase_combat:machine\"]",
        "affects: [\"showcase_combat:robot\"]",
    ));
    assert!(
        affects.contains("field.affects[0]: unknown armour class or tag"),
        "{affects}"
    );
}

/// The row of each field is tested alone in `version_table.rs`
/// (`the_combat_fields_require_api_0_2_26`). Here the whole package: at `^0.2.24` it is refused.
#[test]
fn the_showcase_package_needs_api_0_2_26() {
    let mut files = files();
    let text = String::from_utf8(files["manifest.ron"].clone()).unwrap();
    files.insert(
        "manifest.ron".into(),
        text.replace("^0.2.26", "^0.2.24").into_bytes(),
    );
    let archive = PackageArchive::parse(&pack_files(&files).unwrap()).unwrap();
    let error = error_of(&archive);
    assert!(
        error.contains("needs engine api 0.2.26; `^0.2.24` admits 0.2.24"),
        "{error}"
    );
}
