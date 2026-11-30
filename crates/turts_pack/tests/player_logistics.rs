//! G7 (API 0.2.28): a player builds drills, belts and arms. The package `showcase_industry` starts
//! with one builder and 200 credits on an empty map. Each test says which defect makes it red.

use std::path::PathBuf;

use bevy_app::App;
use turts_mod_api::{ContentId, Facing};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_pack::load_package_with_terrain_seed;
use turts_sim::{
    AuditState, RejectReason, SlotId, Vec2, audit_state, completed_world,
    economy::construction::{cancel_site, construct_facing},
    headless_app,
};

fn cid(local: &str) -> ContentId {
    ContentId::parse(&format!("showcase_industry:{local}")).unwrap()
}

fn package() -> PackageArchive {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_industry");
    PackageArchive::parse(&pack_dir(&dir).unwrap()).unwrap()
}

fn start() -> App {
    let mut app = headless_app(20);
    load_package_with_terrain_seed(
        app.world_mut(),
        &package(),
        Some(turts_sim::terrain::PrivateTerrainSeed::new(7)),
    )
    .unwrap();
    app
}

fn find(app: &App, local: &str) -> u32 {
    completed_world(app.world())
        .units
        .iter()
        .find(|unit| unit.content_id == cid(local).to_string())
        .map(|unit| unit.unit_id)
        .unwrap_or_else(|| panic!("no unit {local}"))
}

fn build(
    app: &mut App,
    local: &str,
    x: f32,
    y: f32,
    facing: Option<Facing>,
) -> Result<(), RejectReason> {
    let builder = find(app, "builder");
    construct_facing(
        app.world_mut(),
        SlotId(0),
        builder,
        cid(&format!("build_{local}")),
        Vec2::new(x, y),
        facing,
    )
    .map(|_| ())
}

fn credits(app: &mut App) -> u64 {
    audit_state(app.world_mut())
        .economy
        .balances
        .iter()
        .find(|row| row.slot == 0 && row.resource == cid("credits"))
        .map_or(0, |row| row.on_hand)
}

fn ticks(app: &mut App, count: u32) {
    for _ in 0..count {
        app.update();
    }
}

fn idle(app: &mut App) -> bool {
    let state = audit_state(app.world_mut());
    state.economy.construction.sites.is_empty() && state.economy.construction.held.is_empty()
}

fn settle(app: &mut App) {
    for _ in 0..2000 {
        if idle(app) {
            // An arm that finished before its neighbours looks again every fifth tick.
            for _ in 0..10 {
                app.update();
            }
            return;
        }
        app.update();
    }
    panic!("the sites did not finish");
}

/// The forge loop of `mods/forge`, as a player lays it: a drill beside the ore vein, an arm, a belt
/// with one corner, an arm, a press, an arm and a turret.
fn lay_loop(app: &mut App) {
    build(app, "drill", 13.0, 16.0, None).unwrap();
    build(app, "arm", 15.0, 16.0, Some(Facing::PosX)).unwrap();
    for x in 16..=20 {
        build(app, "belt", x as f32, 16.0, Some(Facing::PosX)).unwrap();
    }
    build(app, "belt", 21.0, 16.0, Some(Facing::PosY)).unwrap();
    for y in 17..=19 {
        build(app, "belt", 21.0, y as f32, Some(Facing::PosY)).unwrap();
    }
    build(app, "arm", 21.0, 20.0, Some(Facing::PosY)).unwrap();
    build(app, "press", 21.0, 22.0, None).unwrap();
    build(app, "arm", 23.0, 22.0, Some(Facing::PosX)).unwrap();
    build(app, "turret", 25.0, 22.0, None).unwrap();
}

fn state(app: &mut App) -> AuditState {
    audit_state(app.world_mut())
}

fn position(state: &AuditState, unit: u32) -> (f32, f32) {
    let row = state
        .raw_units
        .iter()
        .find(|row| row.unit_id == unit)
        .unwrap();
    (row.pos.x, row.pos.y)
}

/// Red when a constructor still refuses a drill, an arm or a belt piece (the 0.2.24 behaviour:
/// `construct` returned `NotApplicable`), or when the finished pieces do not join into one line
/// with the corner in the right place, or when an arm finishes with no ends.
#[test]
fn a_player_builds_the_whole_forge_loop_and_it_kills_the_drone() {
    let mut app = start();
    lay_loop(&mut app);
    // 20 + 5 + 9 + 5 + 30 + 5 + 40 credits.
    assert_eq!(credits(&mut app), 200 - 114);
    settle(&mut app);
    let state = state(&mut app);
    assert_eq!(state.raw_belts.len(), 1, "nine pieces make one line");
    let line = &state.raw_belts[0];
    assert_eq!(line.pieces.len(), 9);
    let path: Vec<(f32, f32)> = line
        .pieces
        .iter()
        .map(|piece| position(&state, piece.unit))
        .collect();
    let expected: Vec<(f32, f32)> = (16..=21)
        .map(|x| (x as f32, 16.0))
        .chain((17..=19).map(|y| (21.0, y as f32)))
        .collect();
    assert_eq!(path, expected, "the line follows the corner");
    assert_eq!(state.raw_inserters.len(), 3);
    for arm in &state.raw_inserters {
        assert!(arm.source.is_some(), "arm {} has no source", arm.unit);
        assert!(
            arm.destination.is_some(),
            "arm {} has no destination",
            arm.unit
        );
    }
    assert_eq!(state.raw_extractors.len(), 1);
    assert!(state.raw_extractors[0].node.is_some());
    // The loop works: ore from the vein becomes shells, the turret kills the drone (30 health, 10 a shell).
    let drone = find(&app, "drone");
    let mut killed = false;
    for _ in 0..6000 {
        app.update();
        if !completed_world(app.world())
            .units
            .iter()
            .any(|unit| unit.unit_id == drone)
        {
            killed = true;
            break;
        }
    }
    assert!(
        killed,
        "the loop that the player built did not kill the drone"
    );
}

/// Red when the belt pieces of a drag do not join in drag order: the line must end where the drag
/// ends, whatever the order in which the sites finish.
#[test]
fn a_belt_dragged_backwards_still_flows_the_way_its_pieces_face() {
    let mut app = start();
    // Placed from the end to the start, facing PosX.
    for x in (16..=20).rev() {
        build(&mut app, "belt", x as f32, 16.0, Some(Facing::PosX)).unwrap();
    }
    settle(&mut app);
    let state = state(&mut app);
    assert_eq!(state.raw_belts.len(), 1);
    let path: Vec<f32> = state.raw_belts[0]
        .pieces
        .iter()
        .map(|piece| position(&state, piece.unit).0)
        .collect();
    assert_eq!(path, vec![16.0, 17.0, 18.0, 19.0, 20.0]);
}

/// Red when two belt pieces that face apart join anyway (crossing is not connection).
#[test]
fn belt_pieces_that_do_not_face_each_other_stay_apart() {
    let mut app = start();
    build(&mut app, "belt", 16.0, 16.0, Some(Facing::PosY)).unwrap();
    build(&mut app, "belt", 17.0, 16.0, Some(Facing::PosX)).unwrap();
    settle(&mut app);
    assert_eq!(state(&mut app).raw_belts.len(), 2);
}

/// Red when the engine decides at placement time (and not at work time) which end an arm has:
/// the arm is laid first, the belt and the drill after it.
#[test]
fn an_arm_laid_before_its_neighbours_finds_them_later() {
    let mut app = start();
    build(&mut app, "arm", 15.0, 16.0, Some(Facing::PosX)).unwrap();
    settle(&mut app);
    let first = state(&mut app);
    assert_eq!(first.raw_inserters.len(), 1);
    assert_eq!(first.raw_inserters[0].source, None);
    assert_eq!(first.raw_inserters[0].destination, None);
    build(&mut app, "drill", 13.0, 16.0, None).unwrap();
    build(&mut app, "belt", 16.0, 16.0, Some(Facing::PosX)).unwrap();
    settle(&mut app);
    ticks(&mut app, 10);
    let second = state(&mut app);
    assert!(second.raw_inserters[0].source.is_some());
    assert!(second.raw_inserters[0].destination.is_some());
}

/// Red when a drill is accepted with no ore in reach, or an arm with no facing.
#[test]
fn a_drill_needs_ore_and_an_arm_needs_a_facing() {
    let mut app = start();
    let before = credits(&mut app);
    assert_eq!(
        build(&mut app, "drill", 30.0, 5.0, None),
        Err(RejectReason::TargetInvalid)
    );
    assert_eq!(
        build(&mut app, "arm", 15.0, 16.0, None),
        Err(RejectReason::TargetInvalid)
    );
    assert_eq!(
        build(&mut app, "belt", 16.0, 16.0, None),
        Err(RejectReason::TargetInvalid)
    );
    assert_eq!(credits(&mut app), before, "a refusal costs nothing");
}

/// Red when a cancelled site keeps its whole cost or loses it all: the recipe says that a
/// running site gives back one half.
#[test]
fn each_belt_piece_has_its_own_cost_and_a_cancel_refunds_by_the_recipe() {
    let mut app = start();
    for x in 16..=20 {
        build(&mut app, "belt", x as f32, 16.0, Some(Facing::PosX)).unwrap();
    }
    assert_eq!(credits(&mut app), 200 - 5, "one credit for each piece");
    build(&mut app, "drill", 13.0, 16.0, None).unwrap();
    assert_eq!(credits(&mut app), 200 - 25);
    let site = *audit_state(app.world_mut())
        .economy
        .construction
        .sites
        .iter()
        .find(|(_, site)| site.recipe == cid("build_drill"))
        .unwrap()
        .0;
    app.update();
    cancel_site(app.world_mut(), SlotId(0), site).unwrap();
    assert_eq!(
        credits(&mut app),
        200 - 5 - 10,
        "half of 20 credits comes back"
    );
}

/// Red when the same inputs give another line or another state: the join is part of the match.
#[test]
fn the_same_orders_give_the_same_state_two_times() {
    let run = || {
        let mut app = start();
        lay_loop(&mut app);
        settle(&mut app);
        ticks(&mut app, 400);
        let state = state(&mut app);
        (
            state.raw_belts.clone(),
            state.raw_inserters.clone(),
            state.raw_extractors.clone(),
        )
    };
    assert_eq!(run(), run());
}
