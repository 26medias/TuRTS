//! API 0.2.27, G10: the neutral owner. The package `mods/showcase_factions` has a Hostile wolf and a
//! Passive deer (`neutral` in match.ron) that the map places with `owner_slot: 255`. Each test says
//! which defect makes it red.

use std::fs;
use std::path::{Path, PathBuf};

use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{headless_app, world_view};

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

/// The error of `turts-pack` for the showcase with one edit.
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

/// Red when the loader refuses owner 255, or gives the neutral units to a slot.
#[test]
fn the_map_places_neutral_units_for_the_neutral_owner() {
    let archive = PackageArchive::parse(&pack_dir(&showcase()).unwrap()).unwrap();
    let mut app = headless_app(20);
    turts_pack::load_package(app.world_mut(), &archive).unwrap();
    let view = world_view(app.world_mut());
    let owned = |owner: u8, unit: &str| {
        view.units
            .iter()
            .filter(|row| {
                row.owner_slot == owner && row.content_id == format!("showcase_factions:{unit}")
            })
            .count()
    };
    assert_eq!(owned(turts_mod_api::NEUTRAL_OWNER, "wolf"), 2);
    assert_eq!(owned(turts_mod_api::NEUTRAL_OWNER, "deer"), 2);
    assert_eq!(
        owned(0, "wolf") + owned(1, "wolf"),
        0,
        "no slot owns a wolf"
    );
    let rules = app.world().resource::<turts_sim::NeutralRules>();
    assert_eq!(
        rules.stance_of("showcase_factions:wolf"),
        Some(turts_mod_api::NeutralStance::Hostile)
    );
    assert_eq!(
        rules.stance_of("showcase_factions:deer"),
        Some(turts_mod_api::NeutralStance::Passive)
    );
    assert_eq!(rules.stance_of("showcase_factions:fighter"), None);
}

/// Red when a unit type that `match.ron` does not list can be placed for the neutral owner: any
/// package unit could then be an owner-less unit with no rule.
#[test]
fn a_unit_that_is_not_listed_as_neutral_cannot_have_the_neutral_owner() {
    let error = bad(
        "not_listed",
        "maps/duel.ron",
        "(unit: \"showcase_factions:wolf\", owner_slot: 255, pos: (x: 24.0, y: 21.0)",
        "(unit: \"showcase_factions:fighter\", owner_slot: 255, pos: (x: 24.0, y: 21.0)",
    );
    assert!(error.contains("is not a neutral unit"), "{error}");
}

/// Red when a neutral unit type can be given to a slot: a slot would own a creature with no economy rule.
#[test]
fn a_neutral_unit_must_be_placed_for_the_neutral_owner() {
    let error = bad(
        "owned_wolf",
        "maps/duel.ron",
        "(unit: \"showcase_factions:wolf\", owner_slot: 255, pos: (x: 24.0, y: 21.0)",
        "(unit: \"showcase_factions:wolf\", owner_slot: 0, pos: (x: 24.0, y: 21.0)",
    );
    assert!(
        error.contains("is a neutral unit; write `owner_slot: 255`"),
        "{error}"
    );
}

/// Red when a neutral unit type may have an economy (an inventory, a supply, a gatherer ...): the
/// neutral owner has no balance and no supply, so such a unit would break the accounts.
#[test]
fn a_neutral_unit_has_no_economy() {
    let error = bad(
        "neutral_inventory",
        "units/wolf.ron",
        "inventory: None, gatherer: None",
        "inventory: Some((capacity: 5, accepts: [\"showcase_factions:ore\"])), gatherer: None",
    );
    assert!(error.contains("a neutral unit has no economy"), "{error}");
}

/// Red when a hostile neutral unit can have no weapon or no acquire: it would be a hostile unit that never fights.
#[test]
fn a_hostile_neutral_unit_needs_a_weapon_and_acquire() {
    let error = bad(
        "hostile_no_acquire",
        "units/wolf.ron",
        "    acquire: Some((range: 8.0, leash: 10.0)),\n",
        "",
    );
    assert!(error.contains("a hostile neutral unit needs"), "{error}");
}

/// Red when the old API admits the neutral list.
#[test]
fn the_neutral_list_needs_the_engine_api_that_has_it() {
    let error = bad(
        "old_api_neutral",
        "manifest.ron",
        "\"^0.2.33\"",
        "\"^0.2.24\"",
    );
    assert!(error.contains("needs engine api 0.2.27"), "{error}");
}
