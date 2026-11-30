//! API 0.2.27, G1: lobby options, start sets and the options of a bot profile and of the HUD.
//!
//! The package `mods/showcase_factions` has the option `faction` (Builders or Rushers). Each test says
//! which defect makes it red.

use std::fs;
use std::path::{Path, PathBuf};

use turts_mod_api::{ContentId, SLOT_COUNT, SlotOptions};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_pack::{check_package, load_package_with_options};
use turts_sim::{SlotId, headless_app, world_view};

fn showcase() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_factions")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// The error that `turts-pack` gives for a scratch copy of the showcase with one edit of one file.
fn bad(test: &str, file: &str, from: &str, to: &str) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(test)
        .join("showcase_factions");
    let _ = fs::remove_dir_all(dir.parent().unwrap());
    copy_dir(&showcase(), &dir);
    let path = dir.join(file);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "the edit must hit: {from}");
    fs::write(&path, text.replacen(from, to, 1)).unwrap();
    turts_pack::pack_checked(&dir)
        .expect_err("the edited package must be refused")
        .to_string()
}

fn archive() -> PackageArchive {
    PackageArchive::parse(&pack_dir(&showcase()).unwrap()).unwrap()
}

/// The count of the units of a type that an owner has after the load.
fn count(world: &mut bevy_ecs::world::World, slot: u8, unit: &str) -> usize {
    world_view(world)
        .units
        .iter()
        .filter(|row| {
            row.owner_slot == slot && row.content_id == format!("showcase_factions:{unit}")
        })
        .count()
}

fn credits(world: &bevy_ecs::world::World, slot: u8) -> u64 {
    let id = ContentId::parse("showcase_factions:credits").unwrap();
    turts_sim::balance_view(world, SlotId(slot), &id)
        .unwrap()
        .on_hand
}

fn load(rows: Vec<Vec<u8>>) -> bevy_app::App {
    let mut app = headless_app(20);
    let options = SlotOptions::from_rows(rows);
    load_package_with_options(app.world_mut(), &archive(), Some(&options), None).unwrap();
    app
}

/// Red when the loader ignores the choices: both slots would get the same start whatever they pick.
#[test]
fn each_choice_gives_its_own_start_units_and_balances() {
    // Slot 0 Rushers (1), slot 1 Builders (0).
    let mut app = load(vec![vec![1], vec![0]]);
    let world = app.world_mut();
    assert_eq!(
        count(world, 0, "hq"),
        1,
        "the shared part of the map is placed for each slot"
    );
    assert_eq!(count(world, 1, "hq"), 1);
    assert_eq!(count(world, 0, "fighter"), 3);
    assert_eq!(count(world, 0, "worker"), 1);
    assert_eq!(count(world, 1, "fighter"), 0);
    assert_eq!(count(world, 1, "worker"), 2);
    assert_eq!(credits(world, 0), 100);
    assert_eq!(credits(world, 1), 250);
    // The other way round.
    let mut app = load(vec![vec![0], vec![1]]);
    let world = app.world_mut();
    assert_eq!(count(world, 0, "fighter"), 0);
    assert_eq!(count(world, 1, "fighter"), 3);
    assert_eq!(credits(world, 0), 250);
    assert_eq!(credits(world, 1), 100);
}

/// Red when a mirror is refused or when it mixes the two start sets: Rushers against Rushers
/// must give both slots three fighters (a mirror is legal unless the package forbids it).
#[test]
fn a_mirror_match_is_legal_and_each_slot_gets_its_own_set() {
    let mut app = load(vec![vec![1], vec![1]]);
    let world = app.world_mut();
    assert_eq!(count(world, 0, "fighter"), 3);
    assert_eq!(count(world, 1, "fighter"), 3);
    assert_eq!(credits(world, 0), 100);
    assert_eq!(credits(world, 1), 100);
}

/// Red when the default load is not the default choice: a package with options but no pick loads
/// Builders for both slots (the default of `match.ron`).
#[test]
fn no_pick_loads_the_default_choice_for_every_slot() {
    let mut app = headless_app(20);
    turts_pack::load_package(app.world_mut(), &archive()).unwrap();
    let world = app.world_mut();
    assert_eq!(count(world, 0, "worker"), 2);
    assert_eq!(count(world, 1, "worker"), 2);
    assert_eq!(count(world, 0, "fighter"), 0);
    let options = world.resource::<turts_sim::MatchOptions>();
    assert_eq!(options.choice_key(0, "faction"), Some("builders"));
    assert_eq!(options.pairs(1), vec![("faction", "builders")]);
}

/// Red when a second load keeps the units of the first: the lobby reloads the package at the start.
#[test]
fn a_second_load_replaces_the_world_of_the_first() {
    let mut app = load(vec![vec![0], vec![0]]);
    // Without the reset the second load is refused: a package is already installed.
    let options = SlotOptions::from_rows(vec![vec![1], vec![1]]);
    let error = load_package_with_options(app.world_mut(), &archive(), Some(&options), None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("already installed"), "{error}");
    turts_sim::clear_installed_package(app.world_mut());
    let options = SlotOptions::from_rows(vec![vec![1], vec![1]]);
    load_package_with_options(app.world_mut(), &archive(), Some(&options), None).unwrap();
    let world = app.world_mut();
    assert_eq!(count(world, 0, "fighter"), 3);
    assert_eq!(count(world, 0, "worker"), 1);
    assert_eq!(
        world_view(world).units.len(),
        2 + 5 + 5 + 4,
        "2 HQ, 5 and 5 start units (Barracks, Worker, 3 Fighters), 4 neutral units"
    );
    // The reloaded world is the world of a fresh boot: same unit identifiers, same types. A replay
    // boots fresh, so a different identifier would make its state hash differ.
    let reloaded: Vec<(u32, String, u8)> = world_view(world)
        .units
        .iter()
        .map(|row| (row.unit_id, row.content_id.clone(), row.owner_slot))
        .collect();
    let mut fresh = load(vec![vec![1], vec![1]]);
    let expected: Vec<(u32, String, u8)> = world_view(fresh.world_mut())
        .units
        .iter()
        .map(|row| (row.unit_id, row.content_id.clone(), row.owner_slot))
        .collect();
    assert_eq!(reloaded, expected);
}

/// Red when `check_package` loads only the default choice: a start set that overlaps a placement of
/// the map would pass the packer and fail in the lobby.
#[test]
fn the_packer_loads_every_combination_of_choices() {
    check_package(&archive()).expect("the showcase is valid for all four combinations");
    // The Rushers start set of slot 1 puts a fighter on the Headquarters of the map: only the
    // combination in which slot 1 picks Rushers is wrong, and the packer must still find it.
    let error = bad(
        "overlap",
        "match.ron",
        "pos: (x: 36.0, y: 14.0)",
        "pos: (x: 40.0, y: 16.0)",
    );
    assert!(error.contains("overlaps"), "{error}");
    assert!(
        error.contains("faction=rushers"),
        "the message names the combination: {error}"
    );
}

/// Red when the validator lets a start set place a unit for the other slot: a choice of one player
/// could then change the army of the other player.
#[test]
fn a_start_set_places_only_units_of_its_own_slot() {
    let error = bad(
        "foreign_owner",
        "match.ron",
        "(unit: \"showcase_factions:barracks\", owner_slot: 0, pos: (x: 13.0, y: 9.0), contents: []),\n            (unit: \"showcase_factions:worker\", owner_slot: 0, pos: (x: 12.0, y: 20.0), contents: []),\n            (unit: \"showcase_factions:worker\", owner_slot: 0, pos: (x: 14.0, y: 22.0)",
        "(unit: \"showcase_factions:barracks\", owner_slot: 1, pos: (x: 13.0, y: 9.0), contents: []),\n            (unit: \"showcase_factions:worker\", owner_slot: 0, pos: (x: 12.0, y: 20.0), contents: []),\n            (unit: \"showcase_factions:worker\", owner_slot: 0, pos: (x: 14.0, y: 22.0)",
    );
    assert!(
        error.contains("start_sets[0].placements[0].owner_slot"),
        "{error}"
    );
}

/// Red when a start set can name a choice that does not exist (a typo would give the slot no start).
#[test]
fn a_start_set_for_an_unknown_choice_is_refused_with_a_hint() {
    let error = bad(
        "when_choice",
        "match.ron",
        "(slot: 0, when: (option: \"faction\", is: \"rushers\")",
        "(slot: 0, when: (option: \"faction\", is: \"rusher\")",
    );
    assert!(error.contains("start_sets[1].when.is"), "{error}");
    assert!(error.contains("did you mean `rushers`"), "{error}");
}

/// Red when a HUD predicate can name an option that the package does not declare: the widget
/// would stay hidden for ever and nobody would know why.
#[test]
fn a_hud_predicate_for_an_unknown_option_is_refused() {
    let error = bad(
        "hud_option",
        "interface/hud.ron",
        "SlotOption(option: \"faction\", is: \"builders\")]",
        "SlotOption(option: \"side\", is: \"builders\")]",
    );
    assert!(error.contains("unknown option `side`"), "{error}");
    assert!(
        error.contains("faction"),
        "the allowed options are listed: {error}"
    );
}

/// Red when a bot profile can name a choice that does not exist.
#[test]
fn a_bot_profile_for_an_unknown_choice_is_refused() {
    let error = bad(
        "bot_option",
        "bots/opponent_rushers.ron",
        "is: \"rushers\"",
        "is: \"raiders\"",
    );
    assert!(error.contains("for_option.is"), "{error}");
}

/// Red when the default of an option is not one of its choices.
#[test]
fn the_default_of_an_option_is_one_of_its_choices() {
    let error = bad(
        "bad_default",
        "match.ron",
        "default: \"builders\"",
        "default: \"builder\"",
    );
    assert!(error.contains("options[0].default"), "{error}");
    assert!(error.contains("did you mean `builders`"), "{error}");
    assert_eq!(SLOT_COUNT, 2);
}

/// Red when the old API admits the new fields: a package that writes `options` with `^0.2.24`
/// would load on an engine that does not know the field.
#[test]
fn the_new_fields_need_the_engine_api_that_has_them() {
    let error = bad("old_api", "manifest.ron", "\"^0.2.33\"", "\"^0.2.24\"");
    assert!(error.contains("needs engine api 0.2.27"), "{error}");
}
