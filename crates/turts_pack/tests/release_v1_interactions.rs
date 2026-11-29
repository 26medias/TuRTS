//! Release v1 merge: interactions of lane E logistics (API 0.2.28) with lane E economy (0.2.25) and
//! the neutral owner (0.2.27). Each test says which defect makes it red.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bevy_app::App;
use turts_mod_api::{ContentId, Facing, NEUTRAL_OWNER};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_files};
use turts_pack::load_package_with_terrain_seed;
use turts_sim::{
    RejectReason, SlotId, Vec2, completed_world, economy::construction::construct_facing,
    headless_app, survey::owner_survey, terrain::PrivateTerrainSeed,
};

fn cid(local: &str) -> ContentId {
    ContentId::parse(&format!("showcase_industry:{local}")).unwrap()
}

fn files(root: &Path, here: &Path, output: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(here).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(root, &path, output);
        } else {
            output.insert(
                path.strip_prefix(root).unwrap().to_str().unwrap().into(),
                std::fs::read(path).unwrap(),
            );
        }
    }
}

/// `showcase_industry` with text edits: (file, from, to), and the files in `adds`.
fn package(edits: &[(&str, &str, &str)], adds: &[(&str, String)]) -> PackageArchive {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_industry");
    let mut source = BTreeMap::new();
    files(&root, &root, &mut source);
    for (file, text) in adds {
        source.insert((*file).into(), text.clone().into_bytes());
    }
    for (file, from, to) in edits {
        let text = String::from_utf8(source[*file].clone()).unwrap();
        assert!(text.contains(from), "{file} lacks {from}");
        source.insert((*file).into(), text.replacen(from, to, 1).into_bytes());
    }
    PackageArchive::parse(&pack_files(&source).unwrap()).unwrap()
}

fn start(archive: &PackageArchive) -> App {
    let mut app = headless_app(20);
    load_package_with_terrain_seed(app.world_mut(), archive, Some(PrivateTerrainSeed::new(7)))
        .unwrap();
    app
}

fn find(app: &App, local: &str, owner: u8) -> u32 {
    completed_world(app.world())
        .units
        .iter()
        .find(|unit| unit.content_id == cid(local).to_string() && unit.owner_slot == owner)
        .map(|unit| unit.unit_id)
        .unwrap_or_else(|| panic!("no unit {local}"))
}

fn build(app: &mut App, local: &str, x: f32, y: f32, facing: Facing) -> Result<(), RejectReason> {
    let builder = find(app, "builder", 0);
    construct_facing(
        app.world_mut(),
        SlotId(0),
        builder,
        cid(&format!("build_{local}")),
        Vec2::new(x, y),
        Some(facing),
    )
    .map(|_| ())
}

fn ticks(app: &mut App, count: u32) {
    for _ in 0..count {
        app.update();
    }
}

/// Interaction 7 (G11 `requires` with G7 logistics). The recipe of a belt piece can ask for a
/// unit: the constructor refuses it with `PrerequisitesMissing` until the slot has a finished
/// press, and then lays the belt. Red when a recipe of a belt skips `requires` (the first order is
/// accepted), or when the check refuses it for ever.
#[test]
fn a_belt_recipe_with_requires_waits_for_the_unit_it_names() {
    let archive = package(
        &[(
            "production/build_belt.ron",
            "id: \"build_belt\",",
            "id: \"build_belt\", requires: [\"showcase_industry:press\"],",
        )],
        &[],
    );
    let mut app = start(&archive);
    assert_eq!(
        build(&mut app, "belt", 16.0, 16.0, Facing::PosX),
        Err(RejectReason::PrerequisitesMissing)
    );
    build(&mut app, "press", 21.0, 22.0, Facing::PosX).unwrap();
    ticks(&mut app, 100);
    assert_eq!(
        build(&mut app, "belt", 16.0, 16.0, Facing::PosX),
        Ok(()),
        "the press stands: the belt piece is accepted"
    );
}

/// Interaction 9 (the survey with the neutral owner). The map places a neutral `scout` that has the
/// same `vision.survey` as the surveyor. It never surveys: the engine keeps no survey view for owner
/// 255, and the surveyor of slot 0 is not changed. Red when a view for 255 exists.
#[test]
fn a_neutral_unit_never_has_a_survey_view() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_industry");
    let scout = std::fs::read_to_string(root.join("units/surveyor.ron"))
        .unwrap()
        .replace("\"surveyor\"", "\"scout\"");
    let archive = package(
        &[
            (
                "manifest.ron",
                "\"units/surveyor.ron\",",
                "\"units/surveyor.ron\", \"units/scout.ron\",",
            ),
            (
                "maps/yard.ron",
                "(unit: \"showcase_industry:surveyor\", owner_slot: 1,",
                "(unit: \"showcase_industry:scout\", owner_slot: 255,",
            ),
            (
                "match.ron",
                "open_sites_per_slot: Some(64),",
                "open_sites_per_slot: Some(64),\n    neutral: (units: [(unit: \"showcase_industry:scout\", stance: Passive)]),",
            ),
        ],
        &[("units/scout.ron", scout)],
    );
    let mut app = start(&archive);
    ticks(&mut app, 90);
    let view = completed_world(app.world());
    assert!(
        view.units
            .iter()
            .any(|unit| unit.owner_slot == NEUTRAL_OWNER && unit.content_id.ends_with(":scout")),
        "the map placed the neutral scout"
    );
    assert!(
        owner_survey(view, NEUTRAL_OWNER).is_none(),
        "a neutral scout has no view"
    );
    let mine = owner_survey(view, 0).expect("slot 0 surveyed");
    assert!(!mine.view.surveyed.is_empty());
}
