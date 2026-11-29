//! G9 (API 0.2.28): the survey view on the wire. A slot gets what its own units surveyed and nothing
//! of another slot. Each test says which defect makes it red.
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{CompletedWorld, SlotId};

fn package_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_industry")
}

fn copy_tree(source: &Path, destination: &Path) {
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

fn app(dir: &Path, seed: u64) -> App {
    let archive = PackageArchive::parse(&pack_dir(dir).unwrap()).unwrap();
    let mut app = turts_sim::headless_app(20);
    turts_pack::load_package_with_terrain_seed(
        app.world_mut(),
        &archive,
        Some(turts_sim::terrain::PrivateTerrainSeed::new(seed)),
    )
    .unwrap();
    turts_sim::visibility::initialize_context(
        app.world_mut(),
        9001,
        &(0..turts_mod_api::SLOT_COUNT).collect::<Vec<_>>(),
    )
    .unwrap();
    turts_sim::initialize_completed_world(app.world_mut());
    app
}

fn view(app: &App) -> &turts_sim::WorldView {
    &app.world().resource::<CompletedWorld>().0
}

/// Red when a snapshot of one slot holds a cell or a layer that another slot found, or when the
/// slot of a client that surveyed nothing gets a survey view at all.
#[test]
fn a_slot_gets_its_own_finds_and_a_slot_with_none_gets_nothing() {
    let mut app = app(&package_dir(), 7);
    for _ in 0..80 {
        app.update();
    }
    let mine = crate::export::snapshot_for(view(&app), SlotId(0))
        .records
        .surveys
        .expect("slot 0");
    let theirs = crate::export::snapshot_for(view(&app), SlotId(1))
        .records
        .surveys
        .expect("slot 1");
    assert!(!mine.surveyed.is_empty() && !theirs.surveyed.is_empty());
    assert!(
        mine.surveyed
            .iter()
            .all(|cell| !theirs.surveyed.contains(cell))
    );
    assert!(
        mine.deposits
            .iter()
            .all(|row| mine.surveyed.contains(&row.cell))
    );
    assert!(
        theirs
            .deposits
            .iter()
            .all(|row| theirs.surveyed.contains(&row.cell))
    );
    assert!(!mine.deposits.is_empty());

    // The same match with no surveyor for slot 1: its client receives no survey record at all.
    let copy = std::env::temp_dir().join(format!("turts-g9-wire-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&copy);
    copy_tree(&package_dir(), &copy);
    let map = copy.join("maps/yard.ron");
    let text = std::fs::read_to_string(&map).unwrap();
    let second = "        (unit: \"showcase_industry:surveyor\", owner_slot: 1, pos: (x: 54.0, y: 24.0), contents: []),\n";
    assert!(text.contains(second));
    std::fs::write(&map, text.replace(second, "")).unwrap();
    let mut app = self::app(&copy, 7);
    for _ in 0..80 {
        app.update();
    }
    let slot_one = crate::export::snapshot_for(view(&app), SlotId(1));
    assert_eq!(slot_one.records.surveys, None);
    // The names of the materials are public (the terrain dictionary); the place of a deposit is not.
    let records = serde_json::to_string(&slot_one.records).unwrap();
    assert!(
        !records.contains("deposits"),
        "a deposit row reached a slot that found none"
    );
    assert!(
        crate::export::snapshot_for(view(&app), SlotId(0))
            .records
            .surveys
            .is_some()
    );
    let _ = std::fs::remove_dir_all(&copy);
}

/// Red when a delta repeats the view on every tick (a survey that changed nothing must cost no
/// bytes), or when the delta of the tick of a find is empty.
#[test]
fn a_delta_carries_the_survey_view_only_on_the_tick_that_changed_it() {
    let mut app = app(&package_dir(), 7);
    let mut changed = Vec::new();
    for _ in 0..90 {
        app.update();
        let tick = view(&app).tick;
        if crate::export::export_surveys::delta(view(&app), SlotId(0), tick).is_some() {
            changed.push(tick);
        }
    }
    // One change when the scan starts (the unit is listed), one when it ends (the finds).
    assert_eq!(changed.len(), 2, "{changed:?}");
    assert_eq!(
        changed[1], 60,
        "the finds come when the 3 seconds are over (20 ticks a second)"
    );
}

fn deposits_for_bot(app: &App, slot: u8) -> Vec<turts_bot::DepositObservation> {
    use turts_bot::{BotQueries, DepositQuery, Query, QueryData};
    let archive = PackageArchive::parse(&pack_dir(&package_dir()).unwrap()).unwrap();
    let permissions = crate::permissions::completed(app.world());
    let projected = super::projection::project(
        view(app),
        slot,
        77,
        std::sync::Arc::new(archive.content().unwrap()),
        vec![0, 1],
        turts_mod_api::WorldPos { x: 64., y: 32. },
        permissions.0.as_ref(),
    );
    let mut lease = super::observation::CandidateLease::new(projected.basis, 0);
    let mut queries = lease.queries(
        "survey-test",
        turts_mod_api::BotQuota {
            queries: 8,
            candidates: 4096,
            rows: 4096,
            proposals: 0,
        },
    );
    let query = Query::Deposits(DepositQuery { material: None });
    let (mut rows, mut cursor) = (Vec::new(), None);
    for _ in 0..40 {
        let page = queries.query(query.clone(), cursor.take(), 64).unwrap();
        let QueryData::Deposits(mut part) = page.data else {
            panic!("not a deposit page");
        };
        rows.append(&mut part);
        match page.state {
            turts_bot::PageState::Complete => return rows,
            turts_bot::PageState::More(next) => cursor = Some(next),
            turts_bot::PageState::UnresolvedTie(_) => panic!("a deposit page has no tie"),
        }
    }
    panic!("the deposit pages did not end")
}

/// Red when the bot query returns another slot's deposits, or none of the own slot's: the bot
/// reads the same finds as the human of the slot (the wire record), and a slot that surveyed
/// nothing gets an empty page.
#[test]
fn the_bot_query_for_deposits_returns_the_finds_of_its_own_slot_only() {
    let mut app = app(&package_dir(), 7);
    for _ in 0..80 {
        app.update();
    }
    for slot in [0u8, 1] {
        let wire = crate::export::snapshot_for(view(&app), SlotId(slot))
            .records
            .surveys
            .unwrap();
        let rows = deposits_for_bot(&app, slot);
        assert!(!rows.is_empty());
        assert_eq!(rows.len(), wire.deposits.len());
        for (row, record) in rows.iter().zip(&wire.deposits) {
            assert_eq!((row.cell.x, row.cell.y), (record.cell.x, record.cell.y));
            assert_eq!(row.layers.len(), record.layers.len());
        }
    }
    // Nothing is found yet at tick 5: both pages are empty.
    let mut early = self::app(&package_dir(), 7);
    for _ in 0..5 {
        early.update();
    }
    assert!(deposits_for_bot(&early, 0).is_empty());
}
