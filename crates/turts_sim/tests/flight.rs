//! API 0.2.26 (flight): units in the Air layer fly over ground obstacles and ground units, keep
//! their own spacing, and do not change the movement of ground units.
//!
//! Each test names the defect that makes it red:
//! - `flyer_crosses_a_wall_that_stops_a_walker`: red when an air unit goes through the flock.
//! - `walker_passes_under_parked_flyers`: red when an air unit is a body of the flock.
//! - `flyers_keep_their_spacing`: red when the air step has no separation.
//! - `an_air_step_never_moves_farther_than_the_speed`: red when the separation adds to the step.
//! - `a_mixed_group_arrives_and_ground_units_keep_the_flock`: red when a group with an air unit
//!   fails, or when the ground units stop arriving.

use turts_mod_api::{
    Footprint, MapDef, MapSize, MovementDef, MovementLayer, PackageId, Placement, UnitDef,
    UnitRegistry, WorldPos,
};
use turts_sim::{
    Command, CommandKind, CommandQueue, SlotId, UnitTypes, Vec2, headless_app, load_map, snapshot,
};

const ORIGIN: &str = "fixture_pkg";
const SPEED: f32 = 3.0;

fn unit_def(id: &str, movement: Option<MovementDef>, radius: f32) -> UnitDef {
    UnitDef {
        terrain_class: None,
        terrain_cargo: None,
        terrain_foundation: None,
        terrain_tools: Vec::new(),
        vision: None,
        id: id.into(),
        name: id.into(),
        movement,
        inventory: None,
        gatherer: None,
        drop_off: None,
        producer: None,
        footprint: Footprint::Circle { radius },
        output_inventory: None,
        extractor: None,
        conveyor: None,
        inserter: None,
        machine: None,
        research: None,
        health: None,
        weapon: None,
        removal: None,
        armour: None,
        acquire: None,
        provides: Vec::new(),
        consumes: Vec::new(),
        income: None,
        upkeep: Vec::new(),
        powered_by: None,
        spawn_order: None,
        constructor: None,
        placement: None,
        build_area: None,
        repairer: None,
        field: None,
    }
}

/// Place `(kind, x, y)` rows on a 64 by 64 map. Kinds: `walker`, `flyer`, `wall` (a building).
fn app_with(rows: &[(&str, f32, f32)]) -> bevy_app::App {
    let mut app = headless_app(20);
    let origin = PackageId(ORIGIN.to_owned());
    for def in [
        unit_def("walker", Some(MovementDef::ground(SPEED)), 0.5),
        unit_def(
            "flyer",
            Some(MovementDef {
                speed: SPEED,
                layer: MovementLayer::Air { height: 4.0 },
            }),
            0.5,
        ),
        unit_def("wall", None, 2.0),
    ] {
        app.world_mut()
            .resource_mut::<UnitTypes>()
            .register_unit_type(&origin, def)
            .unwrap();
    }
    let map = MapDef {
        terrain: None,
        visibility: None,
        environment: None,
        ground: None,
        id: "field".into(),
        size: MapSize { x: 64.0, y: 64.0 },
        placements: rows
            .iter()
            .map(|&(kind, x, y)| Placement {
                // A kind with the prefix `enemy_` belongs to slot 1: the flock does not push it.
                unit: format!("{ORIGIN}:{}", kind.trim_start_matches("enemy_")),
                owner_slot: u8::from(kind.starts_with("enemy_")),
                pos: WorldPos { x, y },
                contents: Vec::new(),
                facing: None,
                start_order: None,
            })
            .collect(),
        nodes: Vec::new(),
        slot_economy: Vec::new(),
        belts: Vec::new(),
    };
    load_map(app.world_mut(), &origin, &map).unwrap();
    app
}

fn ids_of(app: &mut bevy_app::App, kind: &str) -> Vec<u32> {
    let full = format!("{ORIGIN}:{kind}");
    snapshot(app.world_mut())
        .into_iter()
        .filter(|unit| unit.content_id == full)
        .map(|unit| unit.unit_id)
        .collect()
}

fn position_of(app: &mut bevy_app::App, id: u32) -> Vec2 {
    let unit = snapshot(app.world_mut())
        .into_iter()
        .find(|unit| unit.unit_id == id)
        .expect("the unit exists");
    Vec2::new(unit.pos.x, unit.pos.y)
}

fn move_to(app: &mut bevy_app::App, seq: u32, unit_ids: Vec<u32>, target: Vec2) {
    app.world_mut()
        .resource_mut::<CommandQueue>()
        .0
        .push_back(Command {
            slot: SlotId(0),
            seq,
            kind: CommandKind::MoveTo { unit_ids, target },
        });
}

/// A wall of buildings across the whole map at x = 20 (radius 2, touching: no gap).
fn wall() -> Vec<(&'static str, f32, f32)> {
    (0..16)
        .map(|index| ("wall", 20.0, 2.0 + index as f32 * 4.0))
        .collect()
}

#[test]
fn flyer_crosses_a_wall_that_stops_a_walker() {
    let mut rows = wall();
    rows.push(("walker", 10.0, 20.0));
    rows.push(("flyer", 10.0, 40.0));
    let mut app = app_with(&rows);
    let walker = ids_of(&mut app, "walker")[0];
    let flyer = ids_of(&mut app, "flyer")[0];
    move_to(&mut app, 1, vec![walker], Vec2::new(30.0, 20.0));
    move_to(&mut app, 2, vec![flyer], Vec2::new(30.0, 40.0));
    for _ in 0..200 {
        app.update();
    }
    let walker = position_of(&mut app, walker);
    let flyer = position_of(&mut app, flyer);
    assert!(
        walker.x < 20.0,
        "the wall must stop the walker: it stands at {walker:?}"
    );
    assert!(
        (flyer - Vec2::new(30.0, 40.0)).length() < 1e-3,
        "the flyer must cross the wall and land on its point: it stands at {flyer:?}"
    );
}

#[test]
fn walker_passes_under_parked_flyers() {
    // A line of flyers across the way of the walker, at x = 20.
    // The gaps are too narrow for a walker: it would be stopped by bodies of the ground layer.
    let mut rows: Vec<(&str, f32, f32)> = (0..52)
        .map(|index| ("enemy_flyer", 20.0, 0.6 + index as f32 * 1.2))
        .collect();
    rows.push(("walker", 10.0, 20.0));
    let mut app = app_with(&rows);
    let walker = ids_of(&mut app, "walker")[0];
    move_to(&mut app, 1, vec![walker], Vec2::new(30.0, 20.0));
    for _ in 0..200 {
        app.update();
    }
    let walker = position_of(&mut app, walker);
    assert!(
        (walker - Vec2::new(30.0, 20.0)).length() < 1.5,
        "parked flyers must not stop a walker: it stands at {walker:?}"
    );
}

#[test]
fn flyers_keep_their_spacing() {
    // Two flyers that fly head on, along one line, and swap places.
    let mut app = app_with(&[("flyer", 10.0, 30.0), ("flyer", 30.0, 30.0)]);
    let flyers = ids_of(&mut app, "flyer");
    move_to(&mut app, 1, vec![flyers[0]], Vec2::new(30.0, 30.0));
    move_to(&mut app, 2, vec![flyers[1]], Vec2::new(10.0, 30.0));
    let mut closest = f32::MAX;
    for _ in 0..400 {
        app.update();
        let a = position_of(&mut app, flyers[0]);
        let b = position_of(&mut app, flyers[1]);
        closest = closest.min(a.distance(b));
    }
    assert!(
        closest >= 0.6,
        "two flyers went through each other: the closest they came was {closest}"
    );
    let a = position_of(&mut app, flyers[0]);
    let b = position_of(&mut app, flyers[1]);
    assert!(
        a.distance(Vec2::new(30.0, 30.0)) < 1.5,
        "the first flyer stands at {a:?}"
    );
    assert!(
        b.distance(Vec2::new(10.0, 30.0)) < 1.5,
        "the second flyer stands at {b:?}"
    );
}

#[test]
fn an_air_step_never_moves_farther_than_the_speed() {
    // The audit bound: no unit goes farther in one tick than speed * dt, push included.
    let mut app = app_with(&[
        ("flyer", 30.0, 30.0),
        ("flyer", 31.0, 30.0),
        ("flyer", 30.0, 31.0),
        ("flyer", 10.0, 10.0),
    ]);
    let flyers = ids_of(&mut app, "flyer");
    move_to(&mut app, 1, flyers.clone(), Vec2::new(40.0, 40.0));
    let limit = SPEED / 20.0 * 1.001 + 1e-6;
    let mut before: Vec<Vec2> = flyers.iter().map(|id| position_of(&mut app, *id)).collect();
    for tick in 0..120 {
        app.update();
        let after: Vec<Vec2> = flyers.iter().map(|id| position_of(&mut app, *id)).collect();
        for (index, (a, b)) in before.iter().zip(&after).enumerate() {
            assert!(
                a.distance(*b) <= limit,
                "flyer {index} moved {} in tick {tick}; the limit is {limit}",
                a.distance(*b)
            );
        }
        before = after;
    }
}

#[test]
fn a_mixed_group_arrives_and_ground_units_keep_the_flock() {
    let mut rows = vec![];
    for index in 0..4 {
        rows.push(("walker", 8.0, 10.0 + index as f32 * 2.0));
        rows.push(("flyer", 6.0, 10.0 + index as f32 * 2.0));
    }
    let mut app = app_with(&rows);
    let mut group = ids_of(&mut app, "walker");
    group.extend(ids_of(&mut app, "flyer"));
    let target = Vec2::new(40.0, 16.0);
    move_to(&mut app, 1, group.clone(), target);
    for _ in 0..400 {
        app.update();
    }
    for id in &group {
        let at = position_of(&mut app, *id);
        assert!(
            at.distance(target) < 6.0,
            "unit {id} stands at {at:?}, far from {target:?}"
        );
    }
    // The ground units still form a crowd with no overlap (the flock rule).
    let walkers = ids_of(&mut app, "walker");
    let at: Vec<Vec2> = walkers
        .iter()
        .map(|id| position_of(&mut app, *id))
        .collect();
    for (a, first) in at.iter().enumerate() {
        for second in &at[a + 1..] {
            assert!(
                first.distance(*second) >= 1.0 - 0.15,
                "two walkers overlap: {first:?} {second:?}"
            );
        }
    }
}

#[test]
fn a_flyer_is_placed_over_a_building_and_flies_to_a_point_inside_one() {
    // The flyer starts over a wall (the placement check must allow it) and is ordered to the centre of
    // another wall: an air group forms its slots with no regard for ground bodies, so it lands exactly
    // on the point. A walker ordered to the same point stays outside the wall.
    let mut app = app_with(&[
        ("wall", 20.0, 20.0),
        ("flyer", 20.0, 20.0),
        ("wall", 40.0, 20.0),
        ("walker", 30.0, 10.0),
    ]);
    let flyer = ids_of(&mut app, "flyer")[0];
    let walker = ids_of(&mut app, "walker")[0];
    move_to(&mut app, 1, vec![flyer], Vec2::new(40.0, 20.0));
    move_to(&mut app, 2, vec![walker], Vec2::new(40.0, 20.0));
    for _ in 0..300 {
        app.update();
    }
    let flyer = position_of(&mut app, flyer);
    let walker = position_of(&mut app, walker);
    assert!(
        flyer.distance(Vec2::new(40.0, 20.0)) < 0.01,
        "the flyer lands on the point inside the wall: {flyer:?}"
    );
    assert!(
        walker.distance(Vec2::new(40.0, 20.0)) >= 2.0 + 0.5 - 0.01,
        "the walker stays outside the wall: {walker:?}"
    );
}
