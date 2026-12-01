//! Static bodies on the way (operator play, 2026-12-01): a unit with a move, a gather or an attack-move
//! order must go round a building, a site, a resource node or a unit on Hold when a path exists, on a
//! flat map and on a map with terrain. An order must never end as Done when the unit is not at its goal:
//! it fails with the reason Blocked when the goal cannot be reached.
//!
//! The package is the fixture `tests/fixtures/path` (the start base of `mods/hvm` of 2026-11-30 and its unit
//! sizes, frozen, so that the tests do not move when the design agent changes the game). The flat map is the
//! fixture as it is; the relief map is the same map with the terrain block of `mods/hvm`
//! (`tests/fixtures/path_relief.txt`: a plateau west of x 62, a ramp, trenches), a movement class and a material.
//! The scenes stand in the flat middle of the map (x 72 to 118, y 62 to 132, elevation 0 on both maps), away from
//! the start base. Each test names the defect that makes it red.
//!
//! Cause (measured with this file): the flock steers on the straight line to the goal on a flat map and
//! on the terrain field, which has no static body in it. A body on the line stops the unit, and the arrival
//! rule `at_solid` of `flock.rs` ends the move at that body after 40 ticks, far from the goal, as Done.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bevy_app::App;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_files};
use turts_pack::load_package_with_options;
use turts_sim::Position;
use turts_sim::{
    Command, CommandKind, GatherStage, NodeId, OrderCommand, OrderPolicyAudit, OrderTargetSim,
    QueueMode, RejectReason, SlotId, UnitOrders, Vec2, apply_command, audit_state, completed_world,
    headless_app, terrain::PrivateTerrainSeed, unit_entity,
};

const TICK_HZ: u16 = 20;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Flat,
    Relief,
}
const KINDS: [Kind; 2] = [Kind::Flat, Kind::Relief];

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

/// What a scene adds to the fixture map: buildings and units of slot 0, and nodes. The start base and the
/// node of the map stay, except that the node of the map is taken out when `nodes` is not empty.
#[derive(Default, Clone)]
struct Scene {
    /// (unit, x, y)
    placed: Vec<(&'static str, f32, f32)>,
    /// (x, y): an ore node. A scene with nodes drops the nodes of the map.
    nodes: Vec<(f32, f32)>,
    /// (unit, x, y): buildings and units of slot 1.
    enemy: Vec<(&'static str, f32, f32)>,
    /// The map gets a visibility block (fog of war, cell 4, own slot) and every unit of the fixture this vision radius.
    fog: Option<f32>,
}

fn package(kind: Kind, scene: &Scene) -> PackageArchive {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/path");
    let mut source = BTreeMap::new();
    files(&root, &root, &mut source);
    source.remove("README.md");
    let edit = |source: &mut BTreeMap<String, Vec<u8>>, file: &str, from: &str, to: &str| {
        let text = String::from_utf8(source[file].clone()).unwrap();
        assert!(text.contains(from), "{file} lacks {from}");
        source.insert(file.into(), text.replacen(from, to, 1).into_bytes());
    };
    if kind == Kind::Relief {
        for unit in ["truck", "trooper"] {
            edit(
                &mut source,
                &format!("units/{unit}.ron"),
                "movement: Some(",
                "terrain_class: Some(\"path:ground\"), movement: Some(",
            );
        }
        for unit in ["hq", "barracks", "workshop", "turret"] {
            edit(
                &mut source,
                &format!("units/{unit}.ron"),
                "movement: None,",
                "terrain_foundation: Some(ForbidEdit), movement: None,",
            );
        }
        edit(
            &mut source,
            "manifest.ron",
            "visuals: [],",
            "terrain_materials: [\"materials/rock.ron\"], terrain_movement_classes: [\"classes/ground.ron\"], visuals: [],",
        );
        source.insert(
            "materials/rock.ron".into(),
            b"(id: \"rock\", name: \"Rock\", surface_color: \"#8a7f6e\", hardness: 9, work_per_world_cube: (numerator: 64, denominator: 1), natural_outputs: [], fill_inputs: [], placed_removal: NoYield)\n".to_vec(),
        );
        source.insert(
            "classes/ground.ron".into(),
            b"(id: \"ground\", name: \"Ground\", max_step: 1, max_grade: (numerator: 1, denominator: 1))\n".to_vec(),
        );
        edit(
            &mut source,
            "maps/field.ron",
            "size: (x: 256.0, y: 192.0), ",
            &format!(
                "size: (x: 256.0, y: 192.0), {}",
                include_str!("fixtures/path_relief.txt").trim()
            ),
        );
    }
    let mut placed: Vec<String> = scene
        .placed
        .iter()
        .map(|(unit, x, y)| {
            format!(
                "(unit: \"path:{unit}\", owner_slot: 0, pos: (x: {x:.1}, y: {y:.1}), contents: [])"
            )
        })
        .collect();
    for (unit, x, y) in &scene.enemy {
        placed.push(format!(
            "(unit: \"path:{unit}\", owner_slot: 1, pos: (x: {x:.1}, y: {y:.1}), contents: [])"
        ));
    }
    if !placed.is_empty() {
        edit(
            &mut source,
            "maps/field.ron",
            "placements: [",
            &format!("placements: [{}, ", placed.join(", ")),
        );
    }
    if !scene.nodes.is_empty() {
        let text = String::from_utf8(source["maps/field.ron"].clone()).unwrap();
        let from = text.find("nodes: [").expect("the nodes");
        let to = text.find("slot_economy").expect("the economy");
        let nodes: Vec<String> = scene
            .nodes
            .iter()
            .map(|(x, y)| {
                format!("(node: \"path:ore_node\", pos: (x: {x:.1}, y: {y:.1}), remaining: 2000)")
            })
            .collect();
        let mut text = text;
        text.replace_range(from..to, &format!("nodes: [{}], ", nodes.join(", ")));
        source.insert("maps/field.ron".into(), text.into_bytes());
    }
    if let Some(radius) = scene.fog {
        for unit in ["truck", "trooper", "hq", "barracks", "workshop", "turret"] {
            edit(
                &mut source,
                &format!("units/{unit}.ron"),
                "footprint:",
                &format!("vision: Some((radius: {radius})), footprint:"),
            );
        }
        edit(
            &mut source,
            "maps/field.ron",
            "slot_economy",
            "visibility: Some((cell_size: 4.0, sharing: OwnSlot, memory_limit: Some(4096), start_locations: [(slot: 0, pos: (x: 32.0, y: 96.0)), (slot: 1, pos: (x: 224.0, y: 96.0))])), slot_economy",
        );
    }
    let bytes =
        pack_files(&source).unwrap_or_else(|error| panic!("the scene does not pack: {error}"));
    PackageArchive::parse(&bytes).unwrap()
}

fn start(kind: Kind, scene: &Scene) -> App {
    let mut app: App = headless_app(TICK_HZ);
    load_package_with_options(
        app.world_mut(),
        &package(kind, scene),
        None,
        Some(PrivateTerrainSeed::new(7)),
    )
    .unwrap();
    turts_sim::visibility::initialize_context(app.world_mut(), 1, &[0, 1]).unwrap();
    app.update();
    app
}

fn units_of(app: &App, content: &str, near: Option<(f32, f32)>) -> Vec<(u32, Vec2)> {
    let mut found: Vec<(u32, Vec2)> = completed_world(app.world())
        .units
        .iter()
        .filter(|unit| unit.owner_slot == 0 && unit.content_id == content)
        .filter(|unit| {
            near.is_none_or(|(x, y)| (unit.pos.x - x).abs() < 0.2 && (unit.pos.y - y).abs() < 0.2)
        })
        .map(|unit| (unit.unit_id, unit.pos))
        .collect();
    found.sort_by_key(|unit| unit.0);
    found
}

fn position_of(app: &App, id: u32) -> Vec2 {
    completed_world(app.world())
        .units
        .iter()
        .find(|unit| unit.unit_id == id)
        .map(|unit| unit.pos)
        .expect("the unit")
}

/// The move order of the game (the order that the client sends): the same order definition as the
/// `move` order of `mods/hvm`, a point as its target.
fn move_to(app: &mut App, unit_ids: Vec<u32>, target: Vec2) {
    let before = audit_state(app.world_mut());
    let definition = before
        .catalog
        .as_ref()
        .unwrap()
        .order_definitions
        .iter()
        .find(|order| order.id.local == "order_move")
        .expect("the move order")
        .clone();
    order(
        app,
        CommandKind::Order(Box::new(OrderCommand {
            order: definition.id.clone(),
            behaviour: definition.behaviour,
            target_kind: definition.target,
            policy: Some(OrderPolicyAudit {
                id: definition.id.clone(),
                behaviour: definition.behaviour,
                target: definition.target,
                fire: definition.fire,
                engage: definition.engage,
                units: definition.units.clone(),
                queue_depth: definition.queue_depth,
                unit_capabilities: definition.unit_capabilities.clone(),
            }),
            units: unit_ids,
            target: OrderTargetSim::Point(target),
            queue: QueueMode::Replace,
            group: 0,
            allowed_units: definition.units.clone(),
            queue_depth: definition.queue_depth,
        })),
    );
}

fn order(app: &mut App, kind: CommandKind) {
    let result = apply_command(
        app.world_mut(),
        &Command {
            slot: SlotId(0),
            seq: 1,
            kind,
        },
    );
    assert!(result.outcome.is_ok(), "{result:?}");
}

/// How the order of one unit stands.
#[derive(Clone, Debug, PartialEq)]
enum End {
    Running,
    Done,
    Failed(RejectReason),
}

fn end_of(app: &App, id: u32) -> End {
    let world = app.world();
    let entity = unit_entity(world, id).expect("the unit");
    let Some(orders) = world.get::<UnitOrders>(entity) else {
        return End::Running;
    };
    if let Some(failure) = &orders.last_failure {
        return End::Failed(failure.reason);
    }
    if orders.current.is_none() && world.get::<turts_sim::MoveTarget>(entity).is_none() {
        End::Done
    } else {
        End::Running
    }
}

/// The result of one run, for one unit.
#[derive(Clone, Debug)]
struct Outcome {
    end: End,
    /// The distance to the goal at the end.
    distance: f32,
    /// The tick at which the order ended (or the last tick).
    ticks: u32,
    /// The path that the unit walked.
    path: f32,
    /// The shortest path of a body of the radius of the unit round the discs of the scene.
    shortest: f32,
    /// A hash of the positions of the unit in each tick (FNV-1a over the bits).
    trace: u64,
}

impl Outcome {
    fn summary(&self) -> String {
        format!(
            "{:?}, {:.2} m from the goal after {} ticks, path {:.1} m against {:.1} m ({:.2})",
            self.end,
            self.distance,
            self.ticks,
            self.path,
            self.shortest,
            self.path / self.shortest.max(1.0e-3)
        )
    }
}

/// The length of the shortest path of a body of `radius` from `from` to `to` that keeps out of the
/// discs (a visibility graph over points on the discs, grown by the radius).
fn shortest_path(from: Vec2, to: Vec2, radius: f32, discs: &[(Vec2, f32)]) -> f32 {
    let grown: Vec<(Vec2, f32)> = discs.iter().map(|(at, r)| (*at, r + radius)).collect();
    let mut nodes = vec![from, to];
    for (at, r) in &grown {
        for step in 0..64 {
            let angle = step as f32 / 64.0 * std::f32::consts::TAU;
            let point = *at + Vec2::from_angle(angle) * (r + 0.02);
            if grown
                .iter()
                .all(|(other, reach)| point.distance(*other) >= reach - 0.01)
            {
                nodes.push(point);
            }
        }
    }
    let clear = |a: Vec2, b: Vec2| {
        grown.iter().all(|(at, reach)| {
            let line = b - a;
            let part = if line.length_squared() > 0.0 {
                ((*at - a).dot(line) / line.length_squared()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (a + line * part).distance(*at) >= reach - 0.03
        })
    };
    let mut best = vec![f32::MAX; nodes.len()];
    let mut done = vec![false; nodes.len()];
    best[0] = 0.0;
    loop {
        let Some(here) = (0..nodes.len())
            .filter(|&i| !done[i] && best[i] < f32::MAX)
            .min_by(|&a, &b| best[a].total_cmp(&best[b]))
        else {
            return f32::MAX;
        };
        if here == 1 {
            return best[1];
        }
        done[here] = true;
        for next in 0..nodes.len() {
            let length = nodes[here].distance(nodes[next]);
            if !done[next] && best[here] + length < best[next] && clear(nodes[here], nodes[next]) {
                best[next] = best[here] + length;
            }
        }
    }
}

/// Run `ticks` ticks, or until all the units have ended their orders. One outcome for each unit.
fn run(
    app: &mut App,
    ids: &[u32],
    goal: Vec2,
    discs: &[(Vec2, f32)],
    radius: f32,
    ticks: u32,
) -> Vec<Outcome> {
    let starts: Vec<Vec2> = ids.iter().map(|id| position_of(app, *id)).collect();
    let mut last = starts.clone();
    let mut path = vec![0.0f32; ids.len()];
    let mut trace = vec![0xcbf2_9ce4_8422_2325u64; ids.len()];
    let mut ended: Vec<Option<(End, u32)>> = vec![None; ids.len()];
    for tick in 1..=ticks {
        app.update();
        for (i, id) in ids.iter().enumerate() {
            let at = position_of(app, *id);
            if ended[i].is_none() {
                path[i] += at.distance(last[i]);
                for bits in [at.x.to_bits(), at.y.to_bits()] {
                    trace[i] = (trace[i] ^ u64::from(bits)).wrapping_mul(0x0100_0000_01b3);
                }
            }
            last[i] = at;
            let end = end_of(app, *id);
            if tick > 3 && end != End::Running && ended[i].is_none() {
                ended[i] = Some((end, tick));
            }
        }
        // The order system records a failure one tick after the movement ends the move: wait 3 ticks.
        if ended
            .iter()
            .all(|e| e.as_ref().is_some_and(|(_, at)| tick >= at + 3))
        {
            break;
        }
    }
    ids.iter()
        .enumerate()
        .map(|(i, _)| {
            let (_, ticks) = ended[i].clone().unwrap_or((End::Running, ticks));
            let end = end_of(app, ids[i]);
            Outcome {
                end,
                distance: last[i].distance(goal),
                ticks,
                path: path[i],
                shortest: shortest_path(starts[i], goal, radius, discs),
                trace: trace[i],
            }
        })
        .collect()
}

fn at(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

/// One truck from (76, 96) to (112, 96), with `placed` buildings on the way.
fn truck_run(kind: Kind, placed: &[(&'static str, f32, f32)], goal: Vec2) -> Outcome {
    let mut all = vec![("truck", 76.0, 96.0)];
    all.extend_from_slice(placed);
    let mut app = start(
        kind,
        &Scene {
            placed: all,
            ..Default::default()
        },
    );
    let truck = units_of(&app, "path:truck", Some((76.0, 96.0)))[0].0;
    let discs: Vec<(Vec2, f32)> = placed
        .iter()
        .map(|(unit, x, y)| (at(*x, *y), radius_of(unit)))
        .collect();
    move_to(&mut app, vec![truck], goal);
    let outcome = run(&mut app, &[truck], goal, &discs, 2.0, 900).remove(0);
    eprintln!(
        "{kind:?} truck to ({}, {}): {}",
        goal.x,
        goal.y,
        outcome.summary()
    );
    outcome
}

fn radius_of(unit: &str) -> f32 {
    match unit {
        "turret" => 1.8,
        "barracks" => 4.5,
        "hq" => 6.0,
        "workshop" => 5.0,
        other => panic!("no radius for {other}"),
    }
}

/// A move ends as Done only near its goal, and a path that is not longer than a bound.
fn assert_reaches(outcome: &Outcome, tolerance: f32, ratio: f32) {
    assert_eq!(
        outcome.end,
        End::Done,
        "the order did not end as Done: {}",
        outcome.summary()
    );
    assert!(
        outcome.distance <= tolerance,
        "the order is Done {:.2} m from its goal: {}",
        outcome.distance,
        outcome.summary()
    );
    assert!(
        outcome.path <= outcome.shortest * ratio + 2.0,
        "the path is too long: {}",
        outcome.summary()
    );
}

/// RED when the flock has no path round a static body: a truck at (76, 96) that goes to (112, 96)
/// through a gun turret at (94, 96) (the defect of the start base: a truck of radius 2.0 and a turret of
/// radius 1.8 ended Done 3.8 m from the turret).
#[test]
fn a_truck_goes_round_one_building() {
    for kind in KINDS {
        let outcome = truck_run(kind, &[("turret", 94.0, 96.0)], at(112.0, 96.0));
        assert_reaches(&outcome, 1.0, 1.25);
    }
}

/// RED when a unit that the body stops ends its order as Done at the body (the arrival rule).
#[test]
fn a_truck_goes_round_a_barracks() {
    for kind in KINDS {
        let outcome = truck_run(kind, &[("barracks", 94.0, 96.0)], at(112.0, 96.0));
        assert_reaches(&outcome, 1.0, 1.25);
    }
}

/// RED when the way round a row of three buildings is not found. The gaps are 1.0 m, too narrow for
/// the truck (radius 2.0): the path goes round the row.
#[test]
fn a_truck_goes_round_a_row_of_three_buildings_with_narrow_gaps() {
    for kind in KINDS {
        let row = [
            ("turret", 94.0, 91.4),
            ("turret", 94.0, 96.0),
            ("turret", 94.0, 100.6),
        ];
        let outcome = truck_run(kind, &row, at(112.0, 96.0));
        assert_reaches(&outcome, 1.0, 1.25);
    }
}

/// RED when the order of a unit ends as Done at the turret of the start base: the truck of the start
/// base at (52, 96) goes to (80, 96) through the turret at (60, 96) (the defect as the operator saw it).
#[test]
fn the_start_truck_passes_the_start_turret() {
    for kind in KINDS {
        let discs = [(at(32.0, 96.0), 6.0), (at(60.0, 96.0), 1.8)];
        for goal in [at(80.0, 96.0), at(80.0, 104.0), at(80.0, 101.0)] {
            let outcome = {
                let mut app = start(kind, &Scene::default());
                let truck = units_of(&app, "path:truck", Some((52.0, 96.0)))[0].0;
                move_to(&mut app, vec![truck], goal);
                run(&mut app, &[truck], goal, &discs, 2.0, 900).remove(0)
            };
            eprintln!(
                "{kind:?} start truck to ({}, {}): {}",
                goal.x,
                goal.y,
                outcome.summary()
            );
            assert_reaches(&outcome, 1.0, 1.3);
        }
    }
}

/// RED when a group of 12 does not pass a base (a headquarters, two production buildings and a turret
/// in a wall from y 80.9 to 115.8): each unit must end Done in the goal area (a disc that holds the
/// group), none far from the goal.
#[test]
fn twelve_infantry_pass_a_base() {
    for kind in KINDS {
        let mut placed = vec![
            ("hq", 94.0, 96.0),
            ("barracks", 94.0, 85.4),
            ("workshop", 94.0, 107.1),
            ("turret", 94.0, 114.0),
        ];
        let mut infantry = Vec::new();
        for column in 0..3 {
            for row in 0..4 {
                infantry.push((
                    "trooper",
                    74.0 + 2.4 * column as f32,
                    91.0 + 3.4 * row as f32,
                ));
            }
        }
        placed.extend(infantry.iter().copied());
        let mut app = start(
            kind,
            &Scene {
                placed: placed.clone(),
                ..Default::default()
            },
        );
        let mut ids: Vec<u32> = units_of(&app, "path:trooper", None)
            .into_iter()
            .filter(|(_, pos)| pos.x < 80.0 && pos.x > 70.0)
            .map(|unit| unit.0)
            .collect();
        ids.sort_unstable();
        assert_eq!(ids.len(), 12);
        let goal = at(114.0, 96.0);
        let discs: Vec<(Vec2, f32)> = placed
            .iter()
            .filter(|(unit, ..)| *unit != "trooper")
            .map(|(unit, x, y)| (at(*x, *y), radius_of(unit)))
            .collect();
        move_to(&mut app, ids.clone(), goal);
        let outcomes = run(&mut app, &ids, goal, &discs, 0.95, 1200);
        let mut worst = 0.0f32;
        for (id, outcome) in ids.iter().zip(&outcomes) {
            eprintln!("{kind:?} infantry {id}: {}", outcome.summary());
            worst = worst.max(outcome.distance);
        }
        for outcome in &outcomes {
            assert_eq!(
                outcome.end,
                End::Done,
                "a unit of the group did not end Done: {}",
                outcome.summary()
            );
        }
        assert!(
            worst <= 8.0,
            "a unit of the group ended {worst:.2} m from the goal"
        );
    }
}

/// RED when a gatherer whose node is behind a building does not reach the node: the node at (112, 96), a
/// barracks at (94, 96) between the truck and the node. The truck must start to gather in 40 s.
#[test]
fn a_gatherer_reaches_a_node_behind_a_building() {
    for kind in KINDS {
        let mut app = start(
            kind,
            &Scene {
                placed: vec![("truck", 76.0, 96.0), ("barracks", 94.0, 96.0)],
                nodes: vec![(112.0, 96.0)],
                ..Default::default()
            },
        );
        let truck = units_of(&app, "path:truck", Some((76.0, 96.0)))[0].0;
        let node: NodeId = completed_world(app.world()).nodes[0].id;
        order(
            &mut app,
            CommandKind::Gather {
                unit_id: truck,
                node_id: node,
            },
        );
        let mut stage = None;
        let mut reached = None;
        for tick in 1..=800u32 {
            app.update();
            stage = audit_state(app.world_mut())
                .raw_orders
                .iter()
                .find(|row| row.unit == truck)
                .map(|row| row.stage);
            if stage == Some(GatherStage::Gathering) {
                reached = Some(tick);
                break;
            }
        }
        let at_truck = position_of(&app, truck);
        eprintln!(
            "{kind:?} gatherer: stage {stage:?}, tick {reached:?}, at ({:.1}, {:.1})",
            at_truck.x, at_truck.y
        );
        assert!(
            reached.is_some(),
            "the gatherer never started to gather: stage {stage:?} at {at_truck:?}"
        );
    }
}

/// The turrets of a ring of radius `ring` round (96, 96).
fn ring(unit: &'static str, count: usize, ring: f32) -> Vec<(&'static str, f32, f32)> {
    (0..count)
        .map(|k| {
            let angle = k as f32 / count as f32 * std::f32::consts::TAU;
            (unit, 96.0 + ring * angle.cos(), 96.0 + ring * angle.sin())
        })
        .collect()
}

/// RED when a move to a goal inside a ring of buildings ends as Done (the truck stops at the ring, 16 m
/// from its goal) or never ends. The ring of 10 turrets leaves a pocket that the truck could stand in
/// (free radius 4.2); the ring of 4 barracks leaves none (free radius 2.0 less the margin, and the clefts between the barracks are 9 m from the goal). Both
/// moves must fail with the reason Blocked in 700 ticks (35 s).
#[test]
fn a_goal_inside_a_ring_of_buildings_fails_with_the_reason_blocked() {
    for kind in KINDS {
        for (unit, count, size) in [("turret", 10usize, 6.0f32), ("barracks", 4, 6.5)] {
            let outcome = truck_run(kind, &ring(unit, count, size), at(96.0, 96.0));
            assert_eq!(
                outcome.end,
                End::Failed(RejectReason::Blocked),
                "ring of {count}: {}",
                outcome.summary()
            );
            assert!(
                outcome.ticks <= 700,
                "ring of {count}: the failure comes late: {}",
                outcome.summary()
            );
        }
    }
}

/// A truck with a free line reaches its goal (the control). It is green on every build.
#[test]
fn a_truck_with_a_free_line_reaches_its_goal() {
    for kind in KINDS {
        let outcome = truck_run(kind, &[("turret", 94.0, 112.0)], at(112.0, 96.0));
        assert_reaches(&outcome, 1.0, 1.05);
    }
}

/// A match with no static body on any path keeps its movement exactly: the trace hash of a truck and of
/// a group, with the turret far from the lines, is the hash of the build before this change. RED when
/// a change moves a unit that no body stops.
#[test]
fn a_move_with_no_body_in_the_way_keeps_its_trace() {
    let mut hashes = Vec::new();
    for kind in KINDS {
        let placed = vec![
            ("turret", 94.0, 118.0),
            ("truck", 76.0, 96.0),
            ("trooper", 76.0, 70.0),
            ("trooper", 76.0, 72.5),
            ("trooper", 78.5, 70.0),
            ("trooper", 78.5, 72.5),
        ];
        let mut app = start(
            kind,
            &Scene {
                placed,
                ..Default::default()
            },
        );
        let truck = units_of(&app, "path:truck", Some((76.0, 96.0)))[0].0;
        let mut group: Vec<u32> = units_of(&app, "path:trooper", None)
            .into_iter()
            .filter(|(_, pos)| pos.x > 70.0 && pos.x < 80.0)
            .map(|unit| unit.0)
            .collect();
        group.sort_unstable();
        move_to(&mut app, vec![truck], at(112.0, 96.0));
        move_to(&mut app, group.clone(), at(112.0, 71.0));
        let mut ids = vec![truck];
        ids.extend(group);
        let outcomes = run(&mut app, &ids, at(112.0, 96.0), &[], 0.95, 400);
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for outcome in &outcomes {
            hash = (hash ^ outcome.trace).wrapping_mul(0x0100_0000_01b3);
        }
        eprintln!("{kind:?} trace hash {hash:#018x}");
        hashes.push(hash);
    }
    assert_eq!(
        hashes,
        GOLDEN_FREE_TRACE.to_vec(),
        "the trace of a free move changed"
    );
}

/// The trace hashes (flat, relief) of the build before the change (commit 3493f680, measured with this test).
const GOLDEN_FREE_TRACE: [u64; 2] = [0xad06_a394_11f2_1ee0, 0x2137_2b47_e5dd_486f];

// ---------- standing bodies that are not static: a unit goes round them, or the order fails ----------

fn teleport(app: &mut App, id: u32, to: Vec2) {
    let entity = unit_entity(app.world(), id).expect("the unit");
    app.world_mut()
        .get_mut::<Position>(entity)
        .expect("a position")
        .0 = to;
}

fn owned(app: &App, owner: u8, content: &str) -> Vec<(u32, Vec2)> {
    let mut found: Vec<(u32, Vec2)> = completed_world(app.world())
        .units
        .iter()
        .filter(|unit| unit.owner_slot == owner && unit.content_id == content)
        .map(|unit| (unit.unit_id, unit.pos))
        .collect();
    found.sort_by_key(|unit| unit.0);
    found
}

/// The hold order of the fixture (the unit stands where it is and does not move).
fn hold(app: &mut App, unit_ids: Vec<u32>) {
    let before = audit_state(app.world_mut());
    let definition = before
        .catalog
        .as_ref()
        .unwrap()
        .order_definitions
        .iter()
        .find(|order| order.id.local == "order_hold")
        .expect("the hold order")
        .clone();
    order(
        app,
        CommandKind::Order(Box::new(OrderCommand {
            order: definition.id.clone(),
            behaviour: definition.behaviour,
            target_kind: definition.target,
            policy: Some(OrderPolicyAudit {
                id: definition.id.clone(),
                behaviour: definition.behaviour,
                target: definition.target,
                fire: definition.fire,
                engage: definition.engage,
                units: definition.units.clone(),
                queue_depth: definition.queue_depth,
                unit_capabilities: definition.unit_capabilities.clone(),
            }),
            units: unit_ids,
            target: OrderTargetSim::None,
            queue: QueueMode::Replace,
            group: 0,
            allowed_units: definition.units.clone(),
            queue_depth: definition.queue_depth,
        })),
    );
}

/// One truck from (76, 96) to `goal` in `scene` (the scene holds the truck). The end of its order.
fn truck_scene(kind: Kind, scene: Scene, goal: Vec2, ticks: u32, discs: &[(Vec2, f32)]) -> Outcome {
    let mut app = start(kind, &scene);
    let truck = units_of(&app, "path:truck", Some((76.0, 96.0)))[0].0;
    move_to(&mut app, vec![truck], goal);
    run(&mut app, &[truck], goal, discs, 2.0, ticks).remove(0)
}

/// A move ends as Done only within `tolerance` of its goal, or fails: it never ends far from the goal as Done, and
/// it does not run on after `ticks`.
fn assert_done_near_or_failed(label: &str, outcome: &Outcome, tolerance: f32) {
    assert!(
        outcome.end != End::Running,
        "{label}: the order still runs: {}",
        outcome.summary()
    );
    assert!(
        outcome.end != End::Done || outcome.distance <= tolerance,
        "{label}: Done far from the goal: {}",
        outcome.summary()
    );
}

/// RED when an arrival rule ends a move at a standing body far from the goal (the near-goal limit of `at_solid`, or a rule
/// that is like it) or when a truck that a standing unit stops presses on it for ever (the side step of a body dead ahead).
/// An enemy unit stands in the line of a truck, and the goal is 6 m behind it (and nearer).
#[test]
fn a_standing_enemy_unit_dead_ahead_is_gone_round() {
    for kind in KINDS {
        let scene = Scene {
            placed: vec![("truck", 76.0, 96.0)],
            enemy: vec![("trooper", 106.0, 96.0)],
            ..Default::default()
        };
        let outcome = truck_scene(kind, scene, at(112.0, 96.0), 600, &[]);
        eprintln!("{kind:?} enemy trooper dead ahead: {}", outcome.summary());
        assert_reaches(&outcome, 1.0, 100.0);
        assert!(
            outcome.ticks <= 250,
            "{kind:?}: the truck is late: {}",
            outcome.summary()
        );
    }
}

/// The same with an own unit on Hold in the line.
#[test]
fn an_own_unit_on_hold_dead_ahead_is_gone_round() {
    for kind in KINDS {
        let mut app = start(
            kind,
            &Scene {
                placed: vec![("truck", 76.0, 96.0), ("trooper", 106.0, 96.0)],
                ..Default::default()
            },
        );
        let truck = units_of(&app, "path:truck", Some((76.0, 96.0)))[0].0;
        let holder = units_of(&app, "path:trooper", None)[0].0;
        hold(&mut app, vec![holder]);
        app.update();
        let goal = at(112.0, 96.0);
        move_to(&mut app, vec![truck], goal);
        let outcome = run(&mut app, &[truck], goal, &[], 2.0, 600).remove(0);
        eprintln!(
            "{kind:?} own trooper on Hold dead ahead: {}",
            outcome.summary()
        );
        assert_reaches(&outcome, 1.0, 100.0);
        assert!(
            outcome.ticks <= 250,
            "{kind:?}: the truck is late: {}",
            outcome.summary()
        );
    }
}

/// RED when a standing unit near the goal stops the move far from the goal as Done: an enemy unit at 100, 106, 109, 111 or
/// 112 m on the line to the goal (112, 96), and an own unit on Hold at 100, 106 or 109. Done is allowed within 6.6 m of the goal
/// (two goal areas of a truck). A failure is allowed; a move that still runs after 75 s is not.
#[test]
fn a_standing_unit_near_the_goal_does_not_end_the_move_far_from_it() {
    for kind in KINDS {
        for x in [100.0f32, 106.0, 109.0, 111.0, 112.0] {
            let scene = Scene {
                placed: vec![("truck", 76.0, 96.0)],
                enemy: vec![("trooper", x, 96.0)],
                ..Default::default()
            };
            let outcome = truck_scene(kind, scene, at(112.0, 96.0), 1500, &[]);
            eprintln!("{kind:?} enemy trooper at {x}: {}", outcome.summary());
            assert_done_near_or_failed(&format!("{kind:?} enemy at {x}"), &outcome, 6.6);
        }
        for x in [100.0f32, 106.0, 109.0] {
            let mut app = start(
                kind,
                &Scene {
                    placed: vec![("truck", 76.0, 96.0), ("trooper", x, 96.0)],
                    ..Default::default()
                },
            );
            let truck = units_of(&app, "path:truck", Some((76.0, 96.0)))[0].0;
            let holder = units_of(&app, "path:trooper", None)[0].0;
            hold(&mut app, vec![holder]);
            app.update();
            let goal = at(112.0, 96.0);
            move_to(&mut app, vec![truck], goal);
            let outcome = run(&mut app, &[truck], goal, &[], 2.0, 1500).remove(0);
            eprintln!("{kind:?} own trooper on Hold at {x}: {}", outcome.summary());
            assert_done_near_or_failed(&format!("{kind:?} hold at {x}"), &outcome, 6.6);
        }
    }
}

/// RED when an enemy wall of units across the whole row ends the move of a truck far from its goal as Done, or leaves it
/// running: the wall is shut (the troopers stand 2 m apart, the truck is 4 m wide); the move fails after a bounded try.
#[test]
fn an_enemy_wall_across_the_row_fails_the_move_and_does_not_end_it_as_done() {
    for kind in KINDS {
        let mut enemy = Vec::new();
        let mut y = 58.0;
        while y < 136.0 {
            enemy.push(("trooper", 100.0, y));
            y += 2.0;
        }
        let scene = Scene {
            placed: vec![("truck", 76.0, 96.0)],
            enemy,
            ..Default::default()
        };
        let outcome = truck_scene(kind, scene, at(112.0, 96.0), 1500, &[]);
        eprintln!("{kind:?} enemy wall at x 100: {}", outcome.summary());
        assert_done_near_or_failed(&format!("{kind:?} wall"), &outcome, 6.6);
    }
}

/// A building that comes where the truck must pass after the field of the truck was built (a body is moved to (100, 96) 25 ticks after the
/// order): the field is rebuilt for the new body and the truck goes round it. RED when a static body that comes later is not taken into account.
#[test]
fn a_building_that_appears_after_the_field_was_built_is_gone_round() {
    for kind in KINDS {
        for (label, reach) in [("turret", 1.8f32), ("barracks", 4.5)] {
            let mut app = start(
                kind,
                &Scene {
                    placed: vec![("truck", 70.0, 96.0), (label, 100.0, 64.0)],
                    ..Default::default()
                },
            );
            let truck = units_of(&app, "path:truck", Some((70.0, 96.0)))[0].0;
            let body = units_of(&app, &format!("path:{label}"), Some((100.0, 64.0)))[0].0;
            let goal = at(116.0, 96.0);
            move_to(&mut app, vec![truck], goal);
            for _ in 0..25 {
                app.update();
            }
            teleport(&mut app, body, at(100.0, 96.0));
            let outcome = run(
                &mut app,
                &[truck],
                goal,
                &[(at(100.0, 96.0), reach)],
                2.0,
                1500,
            )
            .remove(0);
            eprintln!(
                "{kind:?} {label} appears on the line: {}",
                outcome.summary()
            );
            assert_reaches(&outcome, 1.0, 1.3);
        }
    }
}

// ---------- standing units in the only gap of a ring ----------

/// 14 turrets round (96, 96) at radius 10, with a gap of two turret places that faces east.
fn gate_ring() -> Vec<(&'static str, f32, f32)> {
    (2..16)
        .map(|k| {
            let angle = k as f32 / 16.0 * std::f32::consts::TAU;
            (
                "turret",
                96.0 + 10.0 * angle.cos(),
                96.0 + 10.0 * angle.sin(),
            )
        })
        .collect()
}

/// Three places in the gap of the ring.
fn gap_positions() -> Vec<(f32, f32)> {
    let step = 11.5f32.to_radians();
    let middle = 11.25f32.to_radians();
    (0..3)
        .map(|k| {
            let angle = middle + (k as f32 - 1.0) * step;
            (96.0 + 10.0 * angle.cos(), 96.0 + 10.0 * angle.sin())
        })
        .collect()
}

/// 12 own troopers east of the ring go to (96, 96) inside it; three units of the enemy (or three own units on Hold) stand in the only
/// gap. The end of each order and its tick after `ticks` ticks, with a line for each 400 ticks when `trace` is set.
fn crowd_at_a_shut_gap(
    kind: Kind,
    hold_own: bool,
    ticks: u32,
    trace: bool,
) -> Vec<(End, u32, f32)> {
    let mut placed = gate_ring();
    let mut enemy = Vec::new();
    for (x, y) in gap_positions() {
        if hold_own {
            placed.push(("trooper", x, y));
        } else {
            enemy.push(("trooper", x, y));
        }
    }
    for column in 0..3 {
        for row in 0..4 {
            placed.push((
                "trooper",
                122.0 + 2.4 * column as f32,
                90.0 + 3.0 * row as f32,
            ));
        }
    }
    let mut app = start(
        kind,
        &Scene {
            placed,
            enemy,
            ..Default::default()
        },
    );
    let all = units_of(&app, "path:trooper", None);
    let group: Vec<u32> = all
        .iter()
        .filter(|(_, p)| p.x > 118.0)
        .map(|u| u.0)
        .collect();
    let holders: Vec<u32> = all
        .iter()
        .filter(|(_, p)| p.x <= 118.0)
        .map(|u| u.0)
        .collect();
    assert_eq!(group.len(), 12);
    if hold_own {
        hold(&mut app, holders);
    }
    let goal = at(96.0, 96.0);
    move_to(&mut app, group.clone(), goal);
    let mut ended: Vec<Option<u32>> = vec![None; group.len()];
    for tick in 1..=ticks {
        app.update();
        for (i, id) in group.iter().enumerate() {
            if ended[i].is_none() && tick > 3 && end_of(&app, *id) != End::Running {
                ended[i] = Some(tick);
            }
        }
        if trace && tick % 400 == 0 {
            let running = ended.iter().filter(|e| e.is_none()).count();
            let mean = group
                .iter()
                .map(|id| position_of(&app, *id).distance(goal))
                .sum::<f32>()
                / 12.0;
            eprintln!(
                "  {kind:?} hold {hold_own}: tick {tick}: running {running}, mean distance {mean:.1}"
            );
        }
    }
    group
        .iter()
        .enumerate()
        .map(|(i, id)| {
            (
                end_of(&app, *id),
                ended[i].unwrap_or(ticks),
                position_of(&app, *id).distance(goal),
            )
        })
        .collect()
}

/// RED when an order of a crowd runs on for ever at a gap that standing units shut (the clock of "no progress" of 5a548e7c kept 11 of 12 orders
/// running after 12,000 ticks: units that go in and out of the line of a body change the source of the figure of the clock, and that was taken for a
/// better figure that kept the clock of the units near them at zero). Three enemy units, or three own units on Hold, stand in the only gap of a ring of
/// turrets; 12 troopers go to a goal inside the ring. Every order must have ended after 4,000 ticks (200 s), as Failed(Blocked) or as Done within two
/// goal areas (11 m) of the goal, on the flat map and on the relief map.
#[test]
fn a_crowd_at_a_gap_that_standing_units_shut_ends_every_order() {
    for kind in KINDS {
        for hold_own in [false, true] {
            let ends = crowd_at_a_shut_gap(kind, hold_own, 4000, false);
            let running = ends.iter().filter(|end| end.0 == End::Running).count();
            let last = ends.iter().map(|end| end.1).max().unwrap();
            let failed = ends
                .iter()
                .filter(|end| matches!(end.0, End::Failed(_)))
                .count();
            eprintln!(
                "{kind:?} own units on Hold {hold_own}: running {running}, failed {failed}, last order ended at tick {last}"
            );
            assert_eq!(
                running, 0,
                "{kind:?} hold {hold_own}: orders still run after 4000 ticks"
            );
            for (end, _, distance) in &ends {
                assert!(
                    matches!(end, End::Failed(RejectReason::Blocked))
                        || (*end == End::Done && *distance <= 11.2),
                    "{kind:?} hold {hold_own}: {end:?} at {distance:.1} m"
                );
            }
        }
    }
}

/// RED when the 60 s limit of the clock "no better figure" (`HARD_STUCK_TICKS` of `flock.rs`, 1200 ticks) is removed. One trooper goes to a
/// goal inside the gate ring, and three enemy units shut the only gap. Two own troopers shuttle near it (a short walk, a new order
/// at each arrival: a convoy that passes by). The shuttle keeps the other clock (`STUCK_TICKS`, 400 ticks) at zero, because an own
/// unit near it still makes a better figure, so only the 60 s limit can end the order. Measured on this build: the order fails at tick 1298;
/// with the limit set to `u16::MAX` it still runs at tick 4000. It must fail with the reason Blocked in 1200 to 1400 ticks: a failure before
/// 1200 means that the shuttle no longer isolates the limit (the other clock ended the order, as it does on the relief map, where the order
/// fails at tick 483 with the same shuttle), and a later one means that the limit is gone or has grown. The flat map only.
#[test]
fn a_move_at_a_shut_gap_with_a_walking_neighbour_fails_after_the_sixty_second_limit() {
    let mut placed = gate_ring();
    let enemy: Vec<_> = gap_positions()
        .into_iter()
        .map(|(x, y)| ("trooper", x, y))
        .collect();
    placed.push(("trooper", 122.0, 96.0));
    placed.push(("trooper", 110.0, 98.5));
    placed.push(("trooper", 112.0, 99.5));
    let mut app = start(
        Kind::Flat,
        &Scene {
            placed,
            enemy,
            ..Default::default()
        },
    );
    let all = units_of(&app, "path:trooper", None);
    let stuck = all.iter().find(|(_, at)| at.x > 118.0).unwrap().0;
    let walkers: Vec<u32> = all
        .iter()
        .filter(|(_, at)| at.x > 105.0 && at.x < 118.0 && at.y > 98.0)
        .map(|unit| unit.0)
        .collect();
    assert_eq!(walkers.len(), 2);
    move_to(&mut app, vec![stuck], at(96.0, 96.0));
    let spots = [at(110.0, 98.5), at(112.0, 99.5)];
    let mut turn = 0;
    let mut ended = None;
    for tick in 1..=1500u32 {
        app.update();
        for (i, walker) in walkers.iter().enumerate() {
            if tick == 1 || end_of(&app, *walker) == End::Done {
                move_to(&mut app, vec![*walker], spots[(turn + i) % 2]);
                turn += 1;
            }
        }
        if ended.is_none() && tick > 3 && end_of(&app, stuck) != End::Running {
            ended = Some((tick, end_of(&app, stuck)));
        }
    }
    eprintln!("the order of the stuck trooper ended: {ended:?}");
    let (tick, _) = ended.expect("the order still runs after 1500 ticks: the 60 s limit is gone");
    assert_eq!(
        end_of(&app, stuck),
        End::Failed(RejectReason::Blocked),
        "the order did not fail with the reason Blocked"
    );
    assert!(
        (1200..=1400).contains(&tick),
        "the order ended at tick {tick}, not between 1200 and 1400"
    );
}

// ---------- a crowd past one large body: no order fails that has a path ----------

/// `count` troopers (8 columns) at x 72 to 86 go to (135, 96) past a headquarters (radius 6) at (124, 96) and a turret. The
/// relief map has a corridor there (y 88 to 104) in which the headquarters leaves a gap of exactly one trooper on each side,
/// and a long way round through a ramp. Returns the end of each order and its tick.
fn crowd_past_a_headquarters(kind: Kind, count: usize, ticks: u32) -> Vec<(End, u32, f32)> {
    let mut placed = vec![("turret", 112.0, 112.0), ("hq", 124.0, 96.0)];
    let rows = count / 8;
    for column in 0..8 {
        for row in 0..rows {
            placed.push((
                "trooper",
                72.0 + 2.0 * column as f32,
                96.0 - rows as f32 + 2.0 * row as f32,
            ));
        }
    }
    let mut app = start(
        kind,
        &Scene {
            placed,
            ..Default::default()
        },
    );
    let ids: Vec<u32> = units_of(&app, "path:trooper", None)
        .iter()
        .filter(|(_, at)| at.x > 70.0 && at.x < 90.0)
        .map(|unit| unit.0)
        .collect();
    assert_eq!(ids.len(), count);
    let goal = at(135.0, 96.0);
    move_to(&mut app, ids.clone(), goal);
    let mut ended: Vec<Option<u32>> = vec![None; ids.len()];
    for tick in 1..=ticks {
        app.update();
        for (i, id) in ids.iter().enumerate() {
            if ended[i].is_none() && tick > 3 && end_of(&app, *id) != End::Running {
                ended[i] = Some(tick);
            }
        }
        if ended.iter().all(Option::is_some) && tick > ended.iter().flatten().max().unwrap() + 3 {
            break;
        }
    }
    ids.iter()
        .enumerate()
        .map(|(i, id)| {
            (
                end_of(&app, *id),
                ended[i].unwrap_or(ticks),
                position_of(&app, *id).distance(goal),
            )
        })
        .collect()
}

/// The ticks at which the last order of a crowd ended, on the build before the stuck clock measured the cost of the field
/// (commit 34c7a15b, which failed 12 of 32 units on the relief map) and on the build before the path fields had static bodies
/// (commit 3493f680): (kind, count, ticks on 3493f680).
const CROWD_BASELINE: [(Kind, usize, u32); 4] = [
    (Kind::Flat, 32, 481),
    (Kind::Flat, 56, 561),
    (Kind::Relief, 32, 542),
    (Kind::Relief, 56, 690),
];

/// RED when a unit of a crowd fails with the reason Blocked while a way exists (the build 34c7a15b: 12 of 32 on the relief
/// map: the way round the headquarters is long, so the distance to the goal does not fall for 20 s, and the clock took that for
/// a shut way), or when the crowd is slow: the last unit must be Done in 1.4 times the ticks of the build before the path
/// fields took static bodies, plus 3 s (that build ended 12 of 32 units far from the goal, so it is early).
#[test]
fn a_crowd_past_one_large_body_has_no_failed_order_and_is_not_slow() {
    let mut broken = Vec::new();
    for (kind, count, baseline) in CROWD_BASELINE {
        let ends = crowd_past_a_headquarters(kind, count, 2400);
        let failed = ends
            .iter()
            .filter(|(end, ..)| matches!(end, End::Failed(_)))
            .count();
        let running = ends.iter().filter(|(end, ..)| *end == End::Running).count();
        let last = ends.iter().map(|(_, tick, _)| *tick).max().unwrap();
        let farthest = ends
            .iter()
            .map(|(_, _, distance)| *distance)
            .fold(0.0, f32::max);
        eprintln!(
            "{kind:?} crowd of {count}: failed {failed}, running {running}, last order ended at tick {last} (build 3493f680: {baseline}), farthest from the goal {farthest:.1} m"
        );
        if failed > 0 || running > 0 {
            broken.push(format!(
                "{kind:?} {count}: failed {failed}, running {running}"
            ));
        }
        if f64::from(last) > f64::from(baseline) * 1.4 + 60.0 {
            broken.push(format!(
                "{kind:?} {count}: slow, {last} ticks against {baseline}"
            ));
        }
    }
    assert!(broken.is_empty(), "{broken:#?}");
}

/// A long way round: a wall of 14 headquarters (x 100, y 20 to 180, closed) between a trooper at (76, 96) and its goal (112, 96). The
/// way round is about 200 m long, and the distance to the goal grows for the first 25 s of it. RED when a rule takes "no progress to
/// the goal" for "no way" (the stuck clock of 34c7a15b measured the distance, and ended the order after 20 s): the move must end Done
/// at the goal, in a path that is at most 1.1 times the shortest path. A flat map: the map of the relief has trenches in the way.
#[test]
fn a_long_way_round_a_wall_is_no_failure() {
    let mut discs = Vec::new();
    let mut placed = vec![("trooper", 76.0, 96.0)];
    let mut y = 20.0f32;
    while y < 181.0 {
        placed.push(("hq", 100.0, y));
        discs.push((at(100.0, y), 6.0));
        y += 12.2;
    }
    let mut app = start(
        Kind::Flat,
        &Scene {
            placed,
            ..Default::default()
        },
    );
    let trooper = units_of(&app, "path:trooper", Some((76.0, 96.0)))[0].0;
    let goal = at(112.0, 96.0);
    move_to(&mut app, vec![trooper], goal);
    let outcome = run(&mut app, &[trooper], goal, &discs, 0.95, 3000).remove(0);
    eprintln!(
        "a trooper round a wall of 14 headquarters: {}",
        outcome.summary()
    );
    assert_reaches(&outcome, 1.0, 1.1);
}

// ---------- fog of war: the owner's path knows only the bodies that the owner may see ----------

fn visible_to_zero(app: &App, id: u32) -> bool {
    turts_sim::visibility::active_basis(app.world()).is_none_or(|basis| basis.unit_permitted(0, id))
}

/// A truck from (76, 96) to `goal` with an enemy barracks at `enemy_at` and a sight of `fog` m for every unit. The positions
/// of the truck in each tick, the tick at which the barracks comes in sight, the end and the distance to the goal.
fn fog_trace(
    kind: Kind,
    enemy_at: (f32, f32),
    fog: f32,
    goal: Vec2,
    ticks: u32,
) -> (Vec<Vec2>, Option<usize>, End, f32) {
    let mut app = start(
        kind,
        &Scene {
            placed: vec![("truck", 76.0, 96.0)],
            enemy: vec![("barracks", enemy_at.0, enemy_at.1)],
            fog: Some(fog),
            ..Default::default()
        },
    );
    let truck = units_of(&app, "path:truck", Some((76.0, 96.0)))[0].0;
    let enemy = owned(&app, 1, "path:barracks")[0].0;
    move_to(&mut app, vec![truck], goal);
    let mut trace = Vec::new();
    let mut first_visible = None;
    let mut end = End::Running;
    let mut ended_at: Option<usize> = None;
    for tick in 0..ticks as usize {
        app.update();
        if first_visible.is_none() && visible_to_zero(&app, enemy) {
            first_visible = Some(tick);
        }
        trace.push(position_of(&app, truck));
        end = end_of(&app, truck);
        if tick > 5 && end != End::Running && ended_at.is_none() {
            ended_at = Some(tick);
        }
        if ended_at.is_some_and(|at| tick >= at + 3) {
            break;
        }
    }
    let distance = position_of(&app, truck).distance(goal);
    (trace, first_visible, end, distance)
}

/// RED when the path of a unit knows an enemy building that the owner cannot see (the filter `unit_permitted` of the static
/// bodies of the owner in `flock.rs`): a hidden barracks on the line of a truck (96, 96) and the same barracks off the line (96, 64)
/// give the same positions of the truck until the first one comes in sight, and then the truck goes round it and arrives. The sight
/// is 12 m; the fixture has a visibility block.
#[test]
fn a_hidden_enemy_building_does_not_shape_the_path_until_it_is_seen() {
    for kind in KINDS {
        let goal = at(116.0, 96.0);
        let (on_line, seen_on_line, end, distance) = fog_trace(kind, (96.0, 96.0), 12.0, goal, 900);
        let (off_line, seen_off_line, ..) = fog_trace(kind, (96.0, 64.0), 12.0, goal, 900);
        let first = seen_on_line.expect("the building comes in sight in the run");
        assert!(
            seen_off_line.is_none(),
            "the far building is never in sight"
        );
        let diverge = (0..first.min(on_line.len()).min(off_line.len()))
            .find(|&tick| on_line[tick] != off_line[tick]);
        eprintln!(
            "{kind:?}: sight at tick {first}, first difference {diverge:?}, end {end:?} {distance:.2} m"
        );
        assert!(
            diverge.is_none(),
            "{kind:?}: a hidden building changed the path at tick {diverge:?}, before sight at tick {first}"
        );
        assert_eq!(
            end,
            End::Done,
            "{kind:?}: the path must repair itself: {distance}"
        );
        assert!(distance < 2.5, "{kind:?}: {distance}");
    }
}

/// An enemy building in sight is a body (no fog: all visible) and so is a neutral ore node.
#[test]
fn a_visible_enemy_building_and_a_neutral_node_are_bodies() {
    for kind in KINDS {
        let scene = Scene {
            placed: vec![("truck", 76.0, 96.0)],
            enemy: vec![("barracks", 94.0, 96.0)],
            ..Default::default()
        };
        let outcome = truck_scene(kind, scene, at(116.0, 96.0), 900, &[(at(94.0, 96.0), 4.5)]);
        eprintln!("{kind:?} enemy barracks: {}", outcome.summary());
        assert_reaches(&outcome, 1.0, 1.1);
        let scene = Scene {
            placed: vec![("truck", 76.0, 96.0)],
            nodes: vec![(94.0, 96.0)],
            ..Default::default()
        };
        let outcome = truck_scene(kind, scene, at(116.0, 96.0), 900, &[(at(94.0, 96.0), 2.5)]);
        eprintln!("{kind:?} ore node: {}", outcome.summary());
        assert_reaches(&outcome, 1.0, 1.1);
    }
}

/// The owner saw an enemy barracks, left its sight, and the barracks died out of sight: the next move goes straight (RED when the
/// path keeps a body that the owner no longer sees).
#[test]
fn a_building_that_died_out_of_sight_is_no_more_a_body() {
    for kind in KINDS {
        let mut app = start(
            kind,
            &Scene {
                placed: vec![("truck", 90.0, 96.0)],
                enemy: vec![("barracks", 96.0, 100.0)],
                fog: Some(12.0),
                ..Default::default()
            },
        );
        let truck = units_of(&app, "path:truck", Some((90.0, 96.0)))[0].0;
        let enemy = owned(&app, 1, "path:barracks")[0].0;
        for _ in 0..4 {
            app.update();
        }
        let seen = visible_to_zero(&app, enemy);
        move_to(&mut app, vec![truck], at(76.0, 60.0));
        run(&mut app, &[truck], at(76.0, 60.0), &[], 2.0, 900);
        let after_leaving = visible_to_zero(&app, enemy);
        assert!(
            seen && !after_leaving,
            "the scene: seen {seen}, then {after_leaving}"
        );
        let entity = unit_entity(app.world(), enemy).unwrap();
        app.world_mut().despawn(entity);
        app.update();
        let goal = at(116.0, 96.0);
        move_to(&mut app, vec![truck], goal);
        let second = run(&mut app, &[truck], goal, &[], 2.0, 900).remove(0);
        eprintln!(
            "{kind:?} second move after the building died: {}",
            second.summary()
        );
        assert_eq!(second.end, End::Done);
        assert!(second.distance < 2.5);
        assert!(
            second.path <= second.shortest * 1.02 + 1.0,
            "the path round a dead building: {}",
            second.summary()
        );
    }
}
