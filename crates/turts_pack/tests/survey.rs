//! G9 (API 0.2.28): a ground survey. The package `showcase_industry` has one surveyor for each slot on
//! a map with seeded geology. Each test says which defect makes it red.

use std::path::PathBuf;

use bevy_app::App;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_pack::load_package_with_terrain_seed;
use turts_sim::{
    Position, Vec2, completed_world, headless_app,
    survey::{SlotSurvey, owner_survey},
    terrain::PrivateTerrainSeed,
};

fn package() -> PackageArchive {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_industry");
    PackageArchive::parse(&pack_dir(&dir).unwrap()).unwrap()
}

fn start(seed: u64) -> App {
    let mut app = headless_app(20);
    load_package_with_terrain_seed(
        app.world_mut(),
        &package(),
        Some(PrivateTerrainSeed::new(seed)),
    )
    .unwrap();
    app
}

fn ticks(app: &mut App, count: u32) {
    for _ in 0..count {
        app.update();
    }
}

fn survey(app: &App, slot: u8) -> Option<SlotSurvey> {
    owner_survey(completed_world(app.world()), slot).cloned()
}

fn surveyor(app: &App, slot: u8) -> u32 {
    completed_world(app.world())
        .units
        .iter()
        .find(|unit| unit.content_id.ends_with(":surveyor") && unit.owner_slot == slot)
        .map(|unit| unit.unit_id)
        .unwrap()
}

fn within(cell: (u32, u32), at: (f32, f32), radius: f32) -> bool {
    let centre = (cell.0 as f32 + 0.5, cell.1 as f32 + 0.5);
    ((centre.0 - at.0).powi(2) + (centre.1 - at.1).powi(2)).sqrt() <= radius + 0.001
}

/// Red when nothing is found, when a slot gets the cells of the other slot, or when the finds are
/// not the cells within the radius of the unit that scanned (a survey of the whole map).
#[test]
fn a_surveyor_that_stands_still_finds_the_deposits_around_it_for_its_owner_only() {
    let mut app = start(7);
    ticks(&mut app, 30);
    // 1.5 seconds: the unit scans, nothing is found yet.
    let early = survey(&app, 0).expect("the scanning unit is listed");
    assert!(early.view.surveyed.is_empty());
    assert_eq!(early.view.working, vec![surveyor(&app, 0)]);
    ticks(&mut app, 40);
    let mine = survey(&app, 0).expect("slot 0 surveyed");
    let theirs = survey(&app, 1).expect("slot 1 surveyed");
    assert!(mine.view.working.is_empty(), "the scan is over");
    assert!(
        mine.view.surveyed.len() > 80,
        "{}",
        mine.view.surveyed.len()
    );
    assert!(
        mine.view
            .surveyed
            .iter()
            .all(|cell| within(*cell, (46.0, 8.0), 6.0))
    );
    assert!(
        theirs
            .view
            .surveyed
            .iter()
            .all(|cell| within(*cell, (54.0, 24.0), 6.0))
    );
    assert!(
        mine.view
            .surveyed
            .iter()
            .all(|cell| !theirs.view.surveyed.contains(cell)),
        "the slots surveyed different ground"
    );
    // The seam is in the band -4..-2 of the datum, below the natural top 0 of every column.
    assert!(!mine.view.deposits.is_empty(), "no seam in 113 cells");
    for deposit in &mine.view.deposits {
        assert!(mine.view.surveyed.contains(&deposit.cell));
        for layer in &deposit.layers {
            assert_eq!(layer.material.to_string(), "showcase_industry:ore_seam");
            assert!(layer.bottom >= -4 && layer.top <= -2 && layer.bottom < layer.top);
        }
    }
}

/// Red when the clock keeps its count while the unit moves: a unit that walks past would survey.
#[test]
fn a_moving_surveyor_finds_nothing_until_it_stops() {
    let mut app = start(7);
    let unit = surveyor(&app, 0);
    for _ in 0..120 {
        let entity = turts_sim::unit_index::unit_entity(app.world(), unit).unwrap();
        app.world_mut().get_mut::<Position>(entity).unwrap().0 += Vec2::new(0.05, 0.0);
        app.update();
    }
    assert!(survey(&app, 0).is_none_or(|row| row.view.surveyed.is_empty()));
    ticks(&mut app, 70);
    assert!(!survey(&app, 0).unwrap().view.surveyed.is_empty());
}

/// Red when the geology is not the seed's: one seed gives one survey, another seed another.
#[test]
fn the_same_seed_finds_the_same_ground_and_another_seed_another() {
    let run = |seed| {
        let mut app = start(seed);
        ticks(&mut app, 80);
        survey(&app, 0).unwrap().view
    };
    assert_eq!(run(7), run(7));
    assert_ne!(run(7).deposits, run(8).deposits);
}

fn copy_tree(source: &std::path::Path, destination: &std::path::Path) {
    std::fs::create_dir_all(destination).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn rewrite(dir: &std::path::Path, file: &str, edit: impl Fn(String) -> String) {
    let path = dir.join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    let next = edit(text.clone());
    assert_ne!(text, next, "the strip of {file} changed nothing");
    std::fs::write(path, next).unwrap();
}

fn strip_lines(text: String, marker: &str) -> String {
    text.lines()
        .filter(|line| !line.contains(marker))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// Red when a feature of API 0.2.28 has no row in the version table: the package that says
/// `^0.2.24` would pack with it. The test takes the features out one at a time, in the order of
/// the first refusal, and each refusal must name a feature and the version 0.2.28.
#[test]
fn each_new_feature_of_api_0_2_28_has_its_version_row() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_industry");
    let dir = std::env::temp_dir().join(format!("turts-g9-rows-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_tree(&source, &dir);
    rewrite(&dir, "manifest.ron", |text| {
        text.replace("^0.2.28", "^0.2.24")
    });
    let mut named = Vec::new();
    for _ in 0..12 {
        let result = PackageArchive::parse(&pack_dir(&dir).unwrap())
            .unwrap()
            .content()
            .map(|_| ())
            .and_then(|()| {
                PackageArchive::parse(&pack_dir(&dir).unwrap())
                    .unwrap()
                    .visuals()
                    .map(|_| ())
            });
        let Err(error) = result else {
            break;
        };
        let text = error.to_string();
        assert!(text.contains("needs engine api 0.2.28"), "{text}");
        let name = [
            "engine action rotate",
            "placement.gap: 0.0",
            "constructor builds a drill, an arm or a belt",
            "vision.survey",
            "terrain material survey_marker",
            "visual.work_prop",
            "visual.site",
            "visual.wreck",
        ]
        .into_iter()
        .find(|name| text.contains(name))
        .unwrap_or_else(|| panic!("an unknown feature row: {text}"));
        named.push(name);
        match name {
            "engine action rotate" => rewrite(&dir, "input/bindings.ron", |t| {
                t.replace("engine_overrides: [(name: \"rotate\", bindings: [Key(code: \"KeyR\", mods: [])])]", "engine_overrides: []")
            }),
            "placement.gap: 0.0" => {
                for unit in ["drill", "belt", "arm", "press", "turret"] {
                    rewrite(&dir, &format!("units/{unit}.ron"), |t| {
                        t.replace("gap: 0.0", "gap: 1.4")
                    });
                }
            }
            "constructor builds a drill, an arm or a belt" => {
                // The three units become plain buildings: no drill, no belt, no arm.
                rewrite(&dir, "units/drill.ron", |t| {
                    strip_lines(t, "extractor: Some")
                });
                rewrite(&dir, "units/belt.ron", |t| strip_lines(t, "conveyor: Some"));
                rewrite(&dir, "units/arm.ron", |t| strip_lines(t, "inserter: Some"));
            }
            "vision.survey" => rewrite(&dir, "units/surveyor.ron", |t| {
                t.replace(", survey: Some((radius: 6.0, duration_ms: 3000))", "")
            }),
            "terrain material survey_marker" => rewrite(&dir, "materials/ore_seam.ron", |t| {
                t.replace(
                    ", survey_marker: Some((colour: \"#ffcc33\", label: \"Ore seam\"))",
                    "",
                )
            }),
            "visual.work_prop" => rewrite(&dir, "visuals/surveyor.ron", |t| {
                strip_lines(t, "work_prop")
            }),
            "visual.site" => {
                for unit in ["drill", "press", "turret"] {
                    rewrite(&dir, &format!("visuals/{unit}.ron"), |t| {
                        strip_lines(t, "site: Some")
                    });
                }
            }
            "visual.wreck" => rewrite(&dir, "visuals/drone.ron", |t| strip_lines(t, "wreck: Some")),
            _ => unreachable!(),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        named.len(),
        8,
        "the features that the table named: {named:?}"
    );
}

/// Red when the packer accepts a survey that cannot work (radius 0, no time) or a prop with a bad
/// colour: the match would run with a value that the client cannot draw.
#[test]
fn a_bad_survey_or_prop_is_refused_with_its_field() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_industry");
    for (file, from, to, expect) in [
        (
            "units/surveyor.ron",
            "survey: Some((radius: 6.0, duration_ms: 3000))",
            "survey: Some((radius: 0.0, duration_ms: 3000))",
            "vision.survey.radius",
        ),
        (
            "units/surveyor.ron",
            "duration_ms: 3000",
            "duration_ms: 0",
            "vision.survey.duration_ms",
        ),
        (
            "materials/ore_seam.ron",
            "colour: \"#ffcc33\"",
            "colour: \"yellow\"",
            "survey_marker.colour",
        ),
        (
            "visuals/surveyor.ron",
            "colour: \"#ffcc33\"",
            "colour: \"gold\"",
            "work_prop.prop.colour",
        ),
        ("visuals/drone.ron", "secs: 20", "secs: 0", "wreck.secs"),
    ] {
        let dir = std::env::temp_dir().join(format!("turts-g9-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        copy_tree(&source, &dir);
        rewrite(&dir, file, |t| t.replace(from, to));
        let archive = PackageArchive::parse(&pack_dir(&dir).unwrap()).unwrap();
        let error = archive
            .content()
            .map(|_| ())
            .and_then(|()| archive.visuals().map(|_| ()))
            .unwrap_err()
            .to_string();
        assert!(error.contains(expect), "{expect}: {error}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
