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
    let placed: Vec<String> = scene
        .placed
        .iter()
        .map(|(unit, x, y)| {
            format!(
                "(unit: \"path:{unit}\", owner_slot: 0, pos: (x: {x:.1}, y: {y:.1}), contents: [])"
            )
        })
        .collect();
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
            nodes: vec![],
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
                nodes: vec![],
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
                nodes: vec![],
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
