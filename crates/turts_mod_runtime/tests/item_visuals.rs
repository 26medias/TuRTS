//! API 0.2.39: the visual of an item (`VisualTarget::Resource`), tested on the repository package
//! `cedar` (its resource `wood` is an item). Each refusal names the file and the field.
//!
//! The control test packs `cedar` with a correct item visual. Each other test changes one thing, so a
//! test that passes for another reason shows in the field or in the message.

mod common;

use common::{package_dir, read_files};
use turts_mod_api::ModError;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_files, visuals::visuals_by_content};

const LOG: &str = "visuals/log.ron";
const LOG_VISUAL: &str =
    r#"(target: Resource("cedar:wood"), shape: Cuboid(x: 0.3, y: 0.3, z: 0.2))"#;

/// The package `cedar` at `engine_api` with the files `added` (visuals and resources), each one listed in
/// its export group after the files of `cedar`, in the order of `added`.
fn cedar(engine_api: &str, added: &[(&str, &str)]) -> PackageArchive {
    let mut files = read_files(&package_dir("cedar"));
    let mut manifest = String::from_utf8(files["manifest.ron"].clone()).unwrap();
    let mut replace = |old: &str, new: String| {
        assert_eq!(manifest.matches(old).count(), 1, "`{old}` occurs once");
        manifest = manifest.replacen(old, &new, 1);
    };
    replace(
        r#"engine_api: "^0.2.3""#,
        format!(r#"engine_api: "{engine_api}""#),
    );
    // Each file goes in directly after the last file of `cedar`, so the last one goes in first.
    for (path, text) in added.iter().rev() {
        let last = if path.starts_with("visuals/") {
            r#""visuals/grove.ron""#
        } else {
            r#""resources/wood.ron""#
        };
        replace(last, format!(r#"{last}, "{path}""#));
        files.insert((*path).to_string(), text.as_bytes().to_vec());
    }
    files.insert("manifest.ron".into(), manifest.into_bytes());
    PackageArchive::parse(&pack_files(&files).expect("pack in memory")).expect("package parses")
}

fn refused(added: &[(&str, &str)]) -> ModError {
    visuals_by_content(&[cedar("^0.2.40", added)]).expect_err("the package must be refused")
}

#[test]
fn an_item_visual_is_accepted_and_is_not_a_unit_shape() {
    let shapes = visuals_by_content(&[cedar("^0.2.39", &[(LOG, LOG_VISUAL)])])
        .unwrap_or_else(|error| panic!("the item visual is correct: {error}"));
    let mut ids: Vec<&str> = shapes.keys().map(String::as_str).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["cedar:depot", "cedar:grove", "cedar:worker"]);
}

/// The control of the optional visual: `cedar` has an item and no item visual, and it packs.
#[test]
fn an_item_needs_no_visual() {
    visuals_by_content(&[cedar("^0.2.39", &[])])
        .unwrap_or_else(|error| panic!("an item visual is optional: {error}"));
}

/// Red when the row `visual.target.Resource` is not in the version table (the package then packs at
/// `^0.2.38`), and when the client path does not read the variant of the parsed visual.
#[test]
fn an_item_visual_needs_api_0_2_39() {
    let old = cedar("^0.2.38", &[(LOG, LOG_VISUAL)]);
    old.content()
        .unwrap_or_else(|error| panic!("the server path does not read a visual: {error}"));
    let error = old.visuals().expect_err("^0.2.38 admits an older API");
    assert_eq!(
        error.to_string(),
        format!(
            "cedar/manifest.ron: engine_api: `visual.target.Resource` needs engine api 0.2.39; `^0.2.38` admits 0.2.38 (written in {LOG}: target)"
        )
    );
    cedar("^0.2.39", &[(LOG, LOG_VISUAL)])
        .visuals()
        .unwrap_or_else(|error| panic!("the item visual at ^0.2.39: {error}"));
}

#[test]
fn an_item_visual_of_a_resource_that_is_not_an_item_is_refused() {
    let error = refused(&[
        (
            "resources/gold.ron",
            r#"(id: "gold", name: "Gold", unit_name: "coin", kind: Balance)"#,
        ),
        (
            LOG,
            r#"(target: Resource("cedar:gold"), shape: Cuboid(x: 0.3, y: 0.3, z: 0.2))"#,
        ),
    ]);
    assert_eq!(error.file.as_deref(), Some(LOG));
    assert_eq!(error.field_path, "target");
    assert_eq!(
        error.message,
        "visual target `cedar:gold` is a resource of kind Balance; only a resource of `kind: Item` has a visual"
    );
}

#[test]
fn an_item_visual_of_an_unknown_resource_is_refused() {
    let error = refused(&[(
        LOG,
        r#"(target: Resource("cedar:ghost"), shape: Cuboid(x: 0.3, y: 0.3, z: 0.2))"#,
    )]);
    assert_eq!(error.file.as_deref(), Some(LOG));
    assert_eq!(error.field_path, "target");
    assert_eq!(
        error.message,
        "visual target `cedar:ghost` is not defined as a resource by the archives"
    );
}

#[test]
fn a_second_visual_for_an_item_names_the_second_file() {
    let error = refused(&[(LOG, LOG_VISUAL), ("visuals/log_two.ron", LOG_VISUAL)]);
    assert_eq!(error.file.as_deref(), Some("visuals/log_two.ron"));
    assert_eq!(error.field_path, "target");
    assert_eq!(
        error.message,
        format!("target `cedar:wood` already has a visual in `{LOG}`; a target has exactly one")
    );
}

/// One case for each of the 15 fields that an item visual cannot have: the 5 fields of the visual
/// and the 10 fields of the model. Red when the row of one field is removed from the check: the case
/// of that field then packs (a field of the visual) or fails on the unknown asset (a field of the
/// model).
#[test]
fn a_field_that_only_a_unit_has_is_refused_on_an_item_visual() {
    let visual_fields = [
        ("effects", "effects: Some(())"),
        (
            "work_prop",
            r##"work_prop: Some((when: Gather, prop: (shape: Cuboid(x: 0.1, y: 0.1, z: 0.1), colour: "#ffffff")))"##,
        ),
        ("site", "site: Some((outline: true))"),
        (
            "wreck",
            r##"wreck: Some((prop: (shape: Cuboid(x: 1.0, y: 1.0, z: 1.0), colour: "#808080"), secs: 5))"##,
        ),
        ("belt", "belt: Some((carry_height: Some(0.2)))"),
    ];
    let model_fields = [
        (
            "lods",
            r#"lods: [(asset: "cedar:x", below_screen_height: 50.0)]"#,
        ),
        ("animations", "animations: Some((idle: None))"),
        ("team_material", r#"team_material: Some("m")"#),
        ("turret_node", r#"turret_node: Some("x")"#),
        ("muzzle_node", r#"muzzle_node: Some("x")"#),
        (
            "attachments",
            r#"attachments: [(asset: "cedar:x", bone: "b")]"#,
        ),
        ("turret_rate_deg", "turret_rate_deg: Some(90.0)"),
        ("turret_return_secs", "turret_return_secs: Some(1.0)"),
        ("spin", r#"spin: [(node: "n", deg_per_sec: 10.0)]"#),
        ("slope_tilt", "slope_tilt: Some(true)"),
    ];
    const HEAD: &str = r#"target: Resource("cedar:wood"), shape: Cuboid(x: 0.3, y: 0.3, z: 0.2)"#;
    let cases: Vec<(String, String)> = visual_fields
        .into_iter()
        .map(|(field, text)| (field.to_owned(), format!("({HEAD}, {text})")))
        .chain(model_fields.into_iter().map(|(field, text)| {
            (
                format!("model.{field}"),
                format!(r#"({HEAD}, model: Some((asset: "cedar:x", {text})))"#),
            )
        }))
        .collect();
    assert_eq!(cases.len(), 15);
    for (field, text) in &cases {
        let error = refused(&[(LOG, text)]);
        assert_eq!(error.file.as_deref(), Some(LOG), "{field}");
        assert_eq!(&error.field_path, field);
        assert_eq!(
            error.message,
            format!(
                "`{field}` does not apply to the visual of a resource; an item has `shape`, and `model` with `asset`, `scale`, `yaw_deg` and `lift`"
            )
        );
    }
}
