//! API 0.2.40: the `belt` block of a visual, tested on the repository package `forge` (its unit
//! `belt` has `conveyor` and a footprint radius of 0.5, so the pitch of the belt is 1). Each refusal
//! names the file and the field.
//!
//! The control test packs `forge` with a correct block. Each other test changes one thing.

mod common;

use common::{package_dir, read_files};
use turts_mod_api::ModError;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_files, visuals::visuals_by_content};

const BELT: &str = "visuals/belt.ron";
const DRILL: &str = "visuals/drill.ron";
const VEIN: &str = "visuals/ore_vein.ron";

/// The package `forge` at `engine_api`, with the text of the visual file `path` replaced by `text`.
fn forge(engine_api: &str, path: &str, text: &str) -> PackageArchive {
    let mut files = read_files(&package_dir("forge"));
    let manifest = String::from_utf8(files["manifest.ron"].clone()).unwrap();
    let start = manifest
        .find("engine_api: \"")
        .expect("the manifest has engine_api");
    let end = start + manifest[start..].find('\n').expect("the line ends");
    let manifest = format!(
        "{}engine_api: \"{engine_api}\",{}",
        &manifest[..start],
        &manifest[end..]
    );
    files.insert("manifest.ron".into(), manifest.into_bytes());
    assert!(files.contains_key(path), "`forge` has {path}");
    files.insert(path.to_string(), text.as_bytes().to_vec());
    PackageArchive::parse(&pack_files(&files).expect("pack in memory")).expect("package parses")
}

/// The visual of the belt of `forge` with the block `belt`.
fn belt_visual(belt: &str) -> String {
    format!(
        r#"(target: Unit("forge:belt"), shape: Capsule(radius: 0.5, height: 1.0), belt: {belt})"#
    )
}

fn accepted(belt: &str) {
    visuals_by_content(&[forge("^0.2.40", BELT, &belt_visual(belt))])
        .unwrap_or_else(|error| panic!("`{belt}` is correct: {error}"));
}

fn refused(path: &str, text: &str) -> ModError {
    visuals_by_content(&[forge("^0.2.40", path, text)]).expect_err("the package must be refused")
}

fn refused_belt(belt: &str) -> ModError {
    let error = refused(BELT, &belt_visual(belt));
    assert_eq!(error.file.as_deref(), Some(BELT), "{belt}");
    error
}

/// The control: a full block, each part alone, and the ends of each range.
#[test]
fn a_belt_block_on_a_belt_visual_is_accepted() {
    accepted(
        r##"Some((carry_height: Some(0.3), surface: Some((width: 0.7, colour: Some("#2a2d33"), mark: Some("#7B838F")))))"##,
    );
    accepted("Some(())");
    accepted("Some((carry_height: Some(0.0)))");
    accepted("Some((carry_height: Some(50.0)))");
    accepted("Some((surface: Some((width: 1.0))))");
    accepted("Some((surface: Some((width: 0.01))))");
}

/// Red when the row `visual.belt` is not in the version table: the package then packs at `^0.2.39`.
#[test]
fn a_belt_block_needs_api_0_2_40() {
    let visual = belt_visual("Some((carry_height: Some(0.3)))");
    let old = forge("^0.2.39", BELT, &visual);
    old.content()
        .unwrap_or_else(|error| panic!("the server path does not read a visual: {error}"));
    let error = old.visuals().expect_err("^0.2.39 admits an older API");
    assert_eq!(
        error.to_string(),
        format!(
            "forge/manifest.ron: engine_api: `visual.belt` needs engine api 0.2.40; `^0.2.39` admits 0.2.39 (written in {BELT}: belt)"
        )
    );
    forge("^0.2.40", BELT, &visual)
        .visuals()
        .unwrap_or_else(|error| panic!("the belt block at ^0.2.40: {error}"));
}

/// Red when the check does not ask for `conveyor`: a drill and a node then take the block.
#[test]
fn a_belt_block_on_a_visual_that_is_not_of_a_belt_is_refused() {
    for (path, target, text) in [
        (
            DRILL,
            "forge:drill",
            r#"(target: Unit("forge:drill"), shape: Capsule(radius: 1.2, height: 1.0), belt: Some(()))"#,
        ),
        (
            VEIN,
            "forge:ore_vein",
            r#"(target: Node("forge:ore_vein"), shape: Cuboid(x: 2.0, y: 2.0, z: 0.5), belt: Some((carry_height: Some(0.2))))"#,
        ),
    ] {
        let error = refused(path, text);
        assert_eq!(error.file.as_deref(), Some(path));
        assert_eq!(error.field_path, "belt");
        assert_eq!(
            error.message,
            format!(
                "`belt` applies only to the visual of a unit with `conveyor`; `{target}` is not such a unit"
            )
        );
    }
}

/// Red when one end of the range of `carry_height` is not checked.
#[test]
fn a_carry_height_out_of_range_is_refused() {
    for (value, shown) in [
        ("-0.1", "-0.1"),
        ("50.5", "50.5"),
        ("inf", "inf"),
        ("NaN", "NaN"),
    ] {
        let error = refused_belt(&format!("Some((carry_height: Some({value})))"));
        assert_eq!(error.field_path, "belt.carry_height", "{value}");
        assert_eq!(
            error.message,
            format!("must be a number from 0 to 50, got {shown}")
        );
    }
}

/// Red when one end of the range of `surface.width` is not checked. The pitch of the belt is 1.
#[test]
fn a_surface_width_out_of_range_is_refused() {
    for (value, shown) in [
        ("0.0", "0"),
        ("-0.5", "-0.5"),
        ("1.01", "1.01"),
        ("NaN", "NaN"),
    ] {
        let error = refused_belt(&format!("Some((surface: Some((width: {value}))))"));
        assert_eq!(error.field_path, "belt.surface.width", "{value}");
        assert_eq!(
            error.message,
            format!(
                "must be above 0 and at most 1 (the pitch of the belt: two times the footprint radius), got {shown}"
            )
        );
    }
}

/// Red when one of the two colours is not checked, or when a form that is not `#RRGGBB` passes.
#[test]
fn a_surface_colour_that_is_not_rrggbb_is_refused() {
    for field in ["colour", "mark"] {
        for value in ["red", "#12345", "#12345G", "#11223344", "112233"] {
            let error = refused_belt(&format!(
                r#"Some((surface: Some((width: 0.7, {field}: Some("{value}")))))"#
            ));
            assert_eq!(error.field_path, format!("belt.surface.{field}"), "{value}");
            assert_eq!(error.message, format!("must be #RRGGBB, got `{value}`"));
        }
    }
}

/// An unknown field of the block or of its surface is a parse error that names the file.
#[test]
fn an_unknown_field_of_the_belt_block_is_refused() {
    for belt in [
        "Some((corner: None))",
        "Some((surface: Some((width: 0.7, speed: 2.0))))",
    ] {
        let error = forge("^0.2.40", BELT, &belt_visual(belt))
            .visuals()
            .expect_err(belt);
        assert_eq!(error.file.as_deref(), Some(BELT), "{belt}");
    }
}
