//! Gather approach (operator play, 2026-11-30): gatherers that drop cargo at a wide drop-off must drive
//! straight to a free place at its wall, and not turn on the spot, queue for the same point, or
//! shake. The test runs a full gather cycle (node, drop-off, node) of 4 and 8 gatherers of two types
//! for 180 s, and measures each trip from the sim state alone.
//!
//! The package is the fixture `tests/fixtures/gather` (the numbers of the trucks of `mods/hvm` of
//! 2026-11-30, frozen), so that the bounds do not move when the balance of a game changes. One smoke test
//! reads the real `mods/hvm`: it must pack and its trucks must deliver cargo; it has no bounds.
//!
//! Cause (measured with this file): the flock treats two own bodies on the way as bodies. Its
//! separation, push and stop rules turn a crowd of gatherers at one wall into a queue that shakes.
//! The repair is `gatherer.pass_own_gatherers` (API 0.2.35): gatherers of one owner on a gather
//! order pass through each other, and each takes its own place on the ring round its node or drop-off.
//!
//! Each test says which defect makes it red.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bevy_app::App;
use turts_mod_api::{ContentId, SlotOptions};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_files};
use turts_pack::load_package_with_options;
use turts_sim::{
    Command, CommandKind, GatherStage, NodeId, SlotId, apply_command, audit_state, completed_world,
    headless_app, interrupt_order, terrain::PrivateTerrainSeed,
};

const TICK_HZ: u16 = 20;
/// Radius of the gatherer footprint and of the drop-off footprint of the fixture.
const UNIT_R: f32 = 2.0;
const DROP_R: f32 = 6.0;
/// A trip is "near" the drop-off when the body is within two truck lengths of its wall.
const NEAR: f32 = 4.0 * UNIT_R;
/// 180 s of play: about 15 trips for each gatherer.
const CYCLE_TICKS: u32 = 20 * 180;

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

/// The start places for up to 8 gatherers of slot 0 (the order of the map of the fixture).
const PLACES: [(f32, f32); 8] = [
    (52.0, 96.0),
    (46.0, 105.0),
    (46.0, 87.0),
    (46.0, 112.0),
    (46.0, 80.0),
    (54.0, 106.0),
    (54.0, 86.0),
    (38.0, 112.0),
];

/// The fixture with `count` gatherers for slot 0 (of the unit `gatherer`: `truck` or `hauler`) and the
/// text edits `edits`: (file, from, to).
fn package(gatherer: &str, count: usize, edits: &[(&str, &str, &str)]) -> PackageArchive {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gather");
    let mut source = BTreeMap::new();
    files(&root, &root, &mut source);
    source.remove("README.md");
    let mut text = String::from_utf8(source["maps/field.ron"].clone()).unwrap();
    let line = |x: f32, y: f32| {
        format!(
            "(unit: \"gather:truck\", owner_slot: 0, pos: (x: {x:.1}, y: {y:.1}), contents: [])"
        )
    };
    for (x, y) in &PLACES[count..] {
        let old = format!(", {}", line(*x, *y));
        assert!(text.contains(&old), "the map lacks {old}");
        text = text.replacen(&old, "", 1);
    }
    if gatherer == "hauler" {
        text = text.replace("gather:truck", "gather:hauler");
    }
    source.insert("maps/field.ron".into(), text.into_bytes());
    for (file, from, to) in edits {
        let text = String::from_utf8(source[*file].clone()).unwrap();
        assert!(text.contains(from), "{file} lacks {from}");
        source.insert((*file).into(), text.replacen(from, to, 1).into_bytes());
    }
    let bytes =
        pack_files(&source).unwrap_or_else(|error| panic!("the fixture does not pack: {error}"));
    PackageArchive::parse(&bytes).unwrap()
}

/// The edit that sets `pass_own_gatherers` on the gatherer type (API 0.2.35). This is the text that the
/// package author writes in the unit file.
fn pass_edits(gatherer: &str) -> Vec<(&'static str, &'static str, &'static str)> {
    let unit = if gatherer == "hauler" {
        "units/hauler.ron"
    } else {
        "units/truck.ron"
    };
    vec![(
        unit,
        "interaction_range: 2.5)",
        "interaction_range: 2.5, pass_own_gatherers: true)",
    )]
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Leg {
    ToDrop,
    ToNode,
}

/// One finished trip: the leg that ends when the gatherer starts to unload (or to gather).
#[derive(Clone, Debug)]
struct Trip {
    leg: Leg,
    ticks: u32,
    path: f32,
    straight: f32,
    near_ticks: u32,
    /// Two steps of one tick in a row (each at least 5 cm) that differ in heading by more than 90
    /// degrees: the shake that a player sees, and the turn of a model that follows it.
    wiggles: u32,
    /// The same shake and the path ratio for the last part of a drop trip: from the first point
    /// within `NEAR` of the wall of the drop-off to the point of the deposit.
    near_wiggles: u32,
    near_ratio: f32,
}

#[derive(Debug, Default)]
struct Report {
    trips: Vec<Trip>,
    /// Ticks in which two gatherers overlap by more than a quarter radius.
    overlap_ticks: u32,
    /// The same, while both stand at their work (Gathering or Unloading): a stack that does not clear.
    stacked_at_work: u32,
    /// The longest run of ticks in which one pair overlaps by more than a quarter radius.
    longest_overlap_run: u32,
    income_per_minute: f64,
    delivered: u64,
    /// FNV-1a over the position bits of every gatherer in every tick.
    trace_hash: u64,
}

impl Report {
    fn of(&self, leg: Leg) -> Vec<&Trip> {
        self.trips.iter().filter(|trip| trip.leg == leg).collect()
    }
    fn worst(&self, leg: Leg, value: impl Fn(&Trip) -> f32) -> f32 {
        self.of(leg).into_iter().map(value).fold(0.0, f32::max)
    }
    fn summary(&self, label: &str) -> String {
        format!(
            "{label}: drop trips {} (max path ratio {:.2}, max wiggles {}, max near ticks {}, max near wiggles {}, max near ratio {:.2}, max ticks {}); node trips {} (max path ratio {:.2}, max wiggles {}); overlap ticks {} (at work {}, longest run {}); income {:.1}/min, delivered {}",
            self.of(Leg::ToDrop).len(),
            self.worst(Leg::ToDrop, ratio),
            self.worst(Leg::ToDrop, |trip| trip.wiggles as f32),
            self.worst(Leg::ToDrop, |trip| trip.near_ticks as f32),
            self.worst(Leg::ToDrop, |trip| trip.near_wiggles as f32),
            self.worst(Leg::ToDrop, |trip| trip.near_ratio),
            self.worst(Leg::ToDrop, |trip| trip.ticks as f32),
            self.of(Leg::ToNode).len(),
            self.worst(Leg::ToNode, ratio),
            self.worst(Leg::ToNode, |trip| trip.wiggles as f32),
            self.overlap_ticks,
            self.stacked_at_work,
            self.longest_overlap_run,
            self.income_per_minute,
            self.delivered,
        )
    }
    /// The bounds of a clean trip (API 0.2.35). The list holds each bound that this run breaks.
    fn broken_bounds(&self) -> Vec<String> {
        let mut broken = Vec::new();
        let mut check = |name: &str, value: f32, bound: f32| {
            if value > bound {
                broken.push(format!("{name} {value:.2} > {bound:.2}"));
            }
        };
        check("drop path ratio", self.worst(Leg::ToDrop, ratio), 1.15);
        check(
            "drop wiggles",
            self.worst(Leg::ToDrop, |t| t.wiggles as f32),
            6.0,
        );
        check(
            "near ticks",
            self.worst(Leg::ToDrop, |t| t.near_ticks as f32),
            35.0,
        );
        check(
            "near wiggles",
            self.worst(Leg::ToDrop, |t| t.near_wiggles as f32),
            6.0,
        );
        check(
            "near path ratio",
            self.worst(Leg::ToDrop, |t| t.near_ratio),
            1.5,
        );
        check("node path ratio", self.worst(Leg::ToNode, ratio), 1.1);
        check(
            "node wiggles",
            self.worst(Leg::ToNode, |t| t.wiggles as f32),
            2.0,
        );
        broken
    }
}

fn ratio(trip: &Trip) -> f32 {
    trip.path / trip.straight.max(1.0e-3)
}

/// The world of one run: the app, the gatherers, the node and the position of the drop-off.
struct Run {
    app: App,
    ids: Vec<u32>,
    drop: (f32, f32),
}

/// Load `archive` and give the gatherers of `gatherer_id` (slot 0, `count` of them) the order to gather
/// at the node nearest to the drop-off of slot 0 (the unit at (32, 96)).
fn start(
    archive: &PackageArchive,
    gatherer_id: &str,
    count: Option<usize>,
    options: Option<&SlotOptions>,
) -> Run {
    let mut app: App = headless_app(TICK_HZ);
    load_package_with_options(
        app.world_mut(),
        archive,
        options,
        Some(PrivateTerrainSeed::new(7)),
    )
    .unwrap();
    // The room finalizes the sight context before the first tick (a host step). One tick then
    // computes the sight of the slot, so the node is known.
    turts_sim::visibility::initialize_context(app.world_mut(), 1, &[0, 1]).unwrap();
    app.update();
    let world = completed_world(app.world());
    let mut ids: Vec<u32> = world
        .units
        .iter()
        .filter(|unit| unit.owner_slot == 0 && unit.content_id == gatherer_id)
        .map(|unit| unit.unit_id)
        .collect();
    ids.sort_unstable();
    if let Some(count) = count {
        assert_eq!(ids.len(), count);
    }
    assert!(!ids.is_empty(), "no gatherer {gatherer_id}");
    let drop = world
        .units
        .iter()
        .find(|unit| unit.owner_slot == 0 && unit.pos.x == 32.0 && unit.pos.y == 96.0)
        .expect("the drop-off")
        .pos;
    // The node nearest to the drop-off (two nodes are equally near: the first is taken).
    let node: NodeId = world
        .nodes
        .iter()
        .min_by(|a, b| {
            let d = |n: &turts_sim::economy::views::NodeView| {
                (n.pos.x - drop.x).powi(2) + (n.pos.y - drop.y).powi(2)
            };
            d(a).total_cmp(&d(b))
        })
        .unwrap()
        .id;
    for (seq, unit_id) in ids.iter().enumerate() {
        let result = apply_command(
            app.world_mut(),
            &Command {
                slot: SlotId(0),
                seq: seq as u32 + 1,
                kind: CommandKind::Gather {
                    unit_id: *unit_id,
                    node_id: node,
                },
            },
        );
        assert!(result.outcome.is_ok(), "{result:?}");
    }
    Run {
        app,
        ids,
        drop: (drop.x, drop.y),
    }
}

fn metals(app: &mut App, balance: &str) -> u64 {
    let metals = ContentId::parse(balance).unwrap();
    audit_state(app.world_mut())
        .economy
        .balances
        .iter()
        .find(|row| row.slot == 0 && row.resource == metals)
        .unwrap()
        .on_hand
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// Run `ticks` ticks of a gather cycle of `count` gatherers on the node nearest to the drop-off.
fn run(archive: &PackageArchive, gatherer: &str, count: usize, ticks: u32) -> Report {
    let Run { mut app, ids, drop } =
        start(archive, &format!("gather:{gatherer}"), Some(count), None);
    let start_balance = metals(&mut app, "gather:metals");
    let mut report = Report {
        trace_hash: 0xcbf2_9ce4_8422_2325,
        ..Report::default()
    };
    // Per gatherer: the stage of the last tick, and the positions of the running leg.
    let mut stage: BTreeMap<u32, GatherStage> = BTreeMap::new();
    let mut leg: BTreeMap<u32, Vec<(f32, f32)>> = BTreeMap::new();
    let mut runs: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for _ in 0..ticks {
        app.update();
        let state = audit_state(app.world_mut());
        let at: BTreeMap<u32, (f32, f32)> = state
            .raw_units
            .iter()
            .filter(|unit| ids.contains(&unit.unit_id))
            .map(|unit| (unit.unit_id, (unit.pos.x, unit.pos.y)))
            .collect();
        for (unit, position) in &at {
            for bits in [*unit, position.0.to_bits(), position.1.to_bits()] {
                report.trace_hash =
                    (report.trace_hash ^ u64::from(bits)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        for order in &state.raw_orders {
            if !ids.contains(&order.unit) {
                continue;
            }
            let position = at[&order.unit];
            let before = stage.insert(order.unit, order.stage);
            let moving = matches!(
                order.stage,
                GatherStage::MovingToReceiver | GatherStage::MovingToNode
            );
            if moving && before != Some(order.stage) {
                leg.insert(order.unit, vec![position]);
            } else if moving {
                leg.entry(order.unit).or_default().push(position);
            } else if let Some(mut points) = leg.remove(&order.unit) {
                points.push(position);
                let kind = match before {
                    Some(GatherStage::MovingToReceiver) => Some(Leg::ToDrop),
                    Some(GatherStage::MovingToNode) => Some(Leg::ToNode),
                    _ => None,
                };
                if let Some(kind) = kind
                    && matches!(order.stage, GatherStage::Unloading | GatherStage::Gathering)
                {
                    report.trips.push(trip(kind, &points, drop));
                }
            }
        }
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                let overlap = (2.0 * UNIT_R - distance(at[a], at[b])) / UNIT_R;
                if overlap > 0.25 {
                    report.overlap_ticks += 1;
                    let at_work = |unit: &u32| {
                        matches!(
                            stage.get(unit),
                            Some(GatherStage::Gathering | GatherStage::Unloading)
                        )
                    };
                    if at_work(a) && at_work(b) {
                        report.stacked_at_work += 1;
                    }
                    let run = runs.entry((*a, *b)).or_default();
                    *run += 1;
                    report.longest_overlap_run = report.longest_overlap_run.max(*run);
                } else {
                    runs.remove(&(*a, *b));
                }
            }
        }
    }
    report.delivered = metals(&mut app, "gather:metals") - start_balance;
    report.income_per_minute =
        report.delivered as f64 * 60.0 / (f64::from(ticks) / f64::from(TICK_HZ));
    report
}

/// The number of times that a path turns by more than 90 degrees between two steps of 5 cm or more.
fn wiggles_of(points: &[(f32, f32)]) -> u32 {
    let mut wiggles = 0;
    let mut previous: Option<(f32, f32)> = None;
    for pair in points.windows(2) {
        let step = (pair[1].0 - pair[0].0, pair[1].1 - pair[0].1);
        if step.0.hypot(step.1) < 0.05 {
            continue;
        }
        if let Some(before) = previous
            && before.0 * step.0 + before.1 * step.1 < 0.0
        {
            wiggles += 1;
        }
        previous = Some(step);
    }
    wiggles
}

fn trip(leg: Leg, points: &[(f32, f32)], drop: (f32, f32)) -> Trip {
    let path: f32 = points
        .windows(2)
        .map(|pair| distance(pair[0], pair[1]))
        .sum();
    let straight = distance(points[0], *points.last().unwrap());
    let zone_start = points
        .iter()
        .position(|point| distance(*point, drop) <= DROP_R + NEAR);
    let (mut near_wiggles, mut near_ratio, mut near_ticks) = (0, 1.0, 0);
    if leg == Leg::ToDrop
        && let Some(entry) = zone_start
    {
        let zone = &points[entry..];
        let zone_path: f32 = zone.windows(2).map(|pair| distance(pair[0], pair[1])).sum();
        near_ratio = zone_path / distance(zone[0], *zone.last().unwrap()).max(1.0e-3);
        near_wiggles = wiggles_of(zone);
        near_ticks = zone.len() as u32;
    }
    Trip {
        leg,
        ticks: points.len() as u32 - 1,
        path,
        straight,
        near_ticks,
        wiggles: wiggles_of(points),
        near_wiggles,
        near_ratio,
    }
}

const FACTIONS: [(&str, &str); 2] = [("truck", "trucks"), ("hauler", "haulers")];

/// Golden hashes of the fixture without `pass_own_gatherers` (4 gatherers, 180 s). A package that does not
/// set the field must move exactly as before (byte for byte). The summary numbers of these runs (trips, path
/// ratios, income) are the same as those measured on `mods/hvm` before the field existed: 590 and 618 items
/// delivered. Red when any code path of the default movement or of the gather cycle changes.
const GOLDEN_DEFAULT: [(&str, usize, u64); 2] = [
    ("truck", 4, 0x39cc_240d_ece4_72a8),
    ("hauler", 4, 0xf9d0_7c58_91b6_ab5c),
];

#[test]
fn a_package_without_the_field_moves_exactly_as_before() {
    let hashes: Vec<u64> = GOLDEN_DEFAULT
        .iter()
        .map(|(gatherer, count, _)| {
            let report = run(
                &package(gatherer, *count, &[]),
                gatherer,
                *count,
                CYCLE_TICKS,
            );
            eprintln!("{gatherer} x{count}: hash {:#018x}", report.trace_hash);
            report.trace_hash
        })
        .collect();
    let golden: Vec<u64> = GOLDEN_DEFAULT.iter().map(|row| row.2).collect();
    assert_eq!(hashes, golden, "the default movement changed");
}

/// The bounds hold for 4 and 8 gatherers of both factions with the field set. Red on a build where the
/// gatherers still push each other (path ratio, wiggles and near ticks break), where they take one
/// point (near ticks), or where the field does not exist (the package does not pack).
#[test]
fn gatherers_that_pass_through_each_other_drive_straight_to_their_own_place() {
    for (gatherer, label) in FACTIONS {
        for count in [4, 8] {
            let default = run(&package(gatherer, count, &[]), gatherer, count, CYCLE_TICKS);
            let passing = run(
                &package(gatherer, count, &pass_edits(gatherer)),
                gatherer,
                count,
                CYCLE_TICKS,
            );
            eprintln!("{}", default.summary(&format!("{label} x{count} default")));
            eprintln!("{}", passing.summary(&format!("{label} x{count} pass")));
            assert_eq!(
                passing.broken_bounds(),
                Vec::<String>::new(),
                "{label} x{count}"
            );
            assert!(
                passing.income_per_minute >= default.income_per_minute * 1.03,
                "{label} x{count}: income {:.1} against {:.1} a minute",
                passing.income_per_minute,
                default.income_per_minute
            );
        }
    }
}

/// With room on the ring, each gatherer has its own place: 4 gatherers on one node never stand
/// on each other at work, and they overlap on the way only while they cross (under 3 s).
/// Red when two gatherers take one point of the ring.
#[test]
fn four_gatherers_never_stand_on_each_other_at_work() {
    for (gatherer, label) in FACTIONS {
        let report = run(
            &package(gatherer, 4, &pass_edits(gatherer)),
            gatherer,
            4,
            CYCLE_TICKS,
        );
        assert_eq!(
            report.stacked_at_work,
            0,
            "{label}: {}",
            report.summary(label)
        );
        assert!(
            report.longest_overlap_run <= 60,
            "{label}: {}",
            report.summary(label)
        );
    }
}

/// The instrument can go red: the default package breaks the bounds with 8 gatherers (the problem of
/// the operator, 2026-11-30). When the default movement gets repaired, this test goes red and the
/// repair is proven by the test above for the default package too.
#[test]
fn the_bounds_are_broken_by_the_default_movement_with_8_gatherers() {
    for (gatherer, label) in FACTIONS {
        let report = run(&package(gatherer, 8, &[]), gatherer, 8, CYCLE_TICKS);
        let broken = report.broken_bounds();
        assert!(
            broken.len() >= 2,
            "{label}: the default movement keeps the bounds: {}",
            report.summary(label)
        );
    }
}

/// A gatherer that leaves its gather order is a body again: two that overlap come apart (the existing
/// separation). Red when `gather_pass` stays on for a unit with no order (the stack does not clear).
#[test]
fn gatherers_that_leave_the_order_come_apart() {
    let archive = package("truck", 8, &pass_edits("truck"));
    let Run { mut app, ids, .. } = start(&archive, "gather:truck", Some(8), None);
    let overlaps = |app: &mut App| -> f32 {
        let state = audit_state(app.world_mut());
        let at: Vec<(f32, f32)> = state
            .raw_units
            .iter()
            .filter(|unit| ids.contains(&unit.unit_id))
            .map(|unit| (unit.pos.x, unit.pos.y))
            .collect();
        let mut worst = 0.0f32;
        for (i, a) in at.iter().enumerate() {
            for b in &at[i + 1..] {
                worst = worst.max((2.0 * UNIT_R - distance(*a, *b)) / UNIT_R);
            }
        }
        worst
    };
    // Run until two gatherers stand on each other deeper than a radius (8 on one node do).
    let mut stacked = false;
    for _ in 0..CYCLE_TICKS {
        app.update();
        if overlaps(&mut app) > 1.0 {
            stacked = true;
            break;
        }
    }
    assert!(stacked, "the setup never stacked two gatherers");
    for unit in &ids {
        interrupt_order(app.world_mut(), SlotId(0), *unit).unwrap();
    }
    for _ in 0..200 {
        app.update();
    }
    let worst = overlaps(&mut app);
    assert!(
        worst <= 0.25,
        "gatherers with no order still overlap by {worst:.2} radii"
    );
}

/// The real game: `mods/hvm` packs on the server path and on the client path, and its start gatherers deliver
/// cargo in 60 s. No bound and no hash: its balance changes each day. Red when the game does not pack
/// (a field the engine does not know, a version it does not have) or when its gatherers cannot finish a trip.
#[test]
fn the_real_hvm_packs_and_its_gatherers_deliver_cargo() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/hvm");
    turts_pack::pack_checked(&root).expect("mods/hvm packs");
    let mut source = BTreeMap::new();
    files(&root, &root, &mut source);
    let archive = PackageArchive::parse(&pack_files(&source).unwrap()).unwrap();
    let Run { mut app, .. } = start(&archive, "hvm:supply_truck", None, None);
    let before = metals(&mut app, "hvm:metals");
    for _ in 0..60 * u32::from(TICK_HZ) {
        app.update();
    }
    let after = metals(&mut app, "hvm:metals");
    assert!(
        after > before,
        "no cargo reached the drop-off in 60 s: {before} then {after}"
    );
}
