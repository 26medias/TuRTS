//! Research effects (API 0.2.31): `StatModifier` of a technology changes a stat of a unit type for the slot that
//! researched it. Each test goes the server path: a scratch copy of `mods/showcase_research`, `pack_dir`,
//! `load_package`, then fixed ticks and order commands. A test that names "red" says what defect turns it red.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

use bevy_app::App;
use turts_mod_api::ObservationPhase;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{
    Command, CommandKind, CommandResult, OrderCommand, OrderPolicyAudit, OrderTargetSim, QueueMode,
    SlotId, Vec2, apply_command, audit_state, completed_world, headless_app,
};

const N: &str = "showcase_research";
static NEXT: AtomicU32 = AtomicU32::new(0);

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn replace_in(root: &Path, file: &str, from: &str, to: &str) {
    let path = root.join(file);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{file} lacks {from}");
    fs::write(path, text.replacen(from, to, 1)).unwrap();
}

/// What a scenario puts on the map: (unit, slot, x, y).
type Placed<'a> = &'a [(&'a str, u8, f32, f32)];

/// A scratch copy of the package whose map holds only `placed` and `nodes`.
fn scratch(placed: Placed, nodes: &[(f32, f32)], fog: bool, edit: impl FnOnce(&Path)) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "turts-research-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_research"),
        &root,
    );
    let placements: String = placed
        .iter()
        .map(|(unit, slot, x, y)| {
            format!("  (unit: \"{N}:{unit}\", owner_slot: {slot}, pos: (x: {x}, y: {y}), contents: []),\n")
        })
        .collect();
    let nodes: String = nodes
        .iter()
        .map(|(x, y)| {
            format!("  (node: \"{N}:ore_patch\", pos: (x: {x}, y: {y}), remaining: 3000),\n")
        })
        .collect();
    let visibility = if fog {
        "visibility: Some((cell_size: 2.0, sharing: OwnSlot, memory_limit: Some(4096), start_locations: [(slot: 0, pos: (x: 14.0, y: 32.0)), (slot: 1, pos: (x: 82.0, y: 32.0))])),"
    } else {
        ""
    };
    fs::write(
        root.join("maps/arena.ron"),
        format!(
            "(id: \"arena\", size: (x: 96.0, y: 64.0), {visibility}\n placements: [\n{placements}], nodes: [\n{nodes}],\n slot_economy: [(slot: 0, balances: [(balance: \"{N}:metal\", amount: 5000)]), (slot: 1, balances: [(balance: \"{N}:metal\", amount: 5000)])])\n"
        ),
    )
    .unwrap();
    edit(&root);
    root
}

fn start(placed: Placed, nodes: &[(f32, f32)], fog: bool) -> App {
    start_edited(placed, nodes, fog, |_| {})
}

fn start_edited(placed: Placed, nodes: &[(f32, f32)], fog: bool, edit: impl FnOnce(&Path)) -> App {
    let root = scratch(placed, nodes, fog, edit);
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    let mut app = headless_app(20);
    turts_pack::load_package(app.world_mut(), &archive).unwrap();
    {
        let mut slots = app.world_mut().resource_mut::<turts_sim::Slots>();
        slots.claim_at(SlotId(0), 100).unwrap();
        slots.claim_at(SlotId(1), 101).unwrap();
    }
    turts_sim::visibility::initialize_context(app.world_mut(), 1, &[0, 1]).unwrap();
    turts_sim::initialize_completed_world(app.world_mut());
    let _ = fs::remove_dir_all(&root);
    app
}

fn ticks(app: &mut App, count: u32) {
    for _ in 0..count {
        app.update();
    }
}

/// The lowest id of a unit of the slot and type.
fn unit(app: &App, slot: u8, local: &str) -> u32 {
    completed_world(app.world())
        .units
        .iter()
        .filter(|row| row.owner_slot == slot && row.content_id == format!("{N}:{local}"))
        .map(|row| row.unit_id)
        .min()
        .unwrap_or_else(|| panic!("no {local} of slot {slot}"))
}

fn units_of(app: &App, slot: u8, local: &str) -> Vec<u32> {
    let mut rows: Vec<u32> = completed_world(app.world())
        .units
        .iter()
        .filter(|row| row.owner_slot == slot && row.content_id == format!("{N}:{local}"))
        .map(|row| row.unit_id)
        .collect();
    rows.sort_unstable();
    rows
}

fn pos(app: &App, unit: u32) -> Vec2 {
    completed_world(app.world())
        .units
        .iter()
        .find(|row| row.unit_id == unit)
        .unwrap()
        .pos
}

fn health(app: &App, unit: u32) -> u64 {
    completed_world(app.world())
        .m3
        .raw_healths
        .iter()
        .find(|row| row.unit == unit)
        .map_or(0, |row| row.current)
}

fn metal(app: &mut App, slot: u8) -> u64 {
    audit_state(app.world_mut())
        .economy
        .balances
        .iter()
        .find(|row| row.slot == slot && row.resource.to_string() == format!("{N}:metal"))
        .map_or(0, |row| row.on_hand)
}

fn capacity(app: &App, unit: u32) -> u64 {
    completed_world(app.world())
        .economy
        .inventories
        .iter()
        .find(|row| row.unit == unit)
        .map_or(0, |row| row.capacity)
}

fn ore_held(app: &App, unit: u32) -> u64 {
    completed_world(app.world())
        .economy
        .inventories
        .iter()
        .find(|row| row.unit == unit)
        .map_or(0, |row| row.items.iter().map(|item| item.on_hand).sum())
}

fn food(app: &App, slot: u8) -> (u64, u64) {
    completed_world(app.world())
        .operating
        .as_ref()
        .and_then(|view| {
            view.supply
                .iter()
                .find(|row| row.slot == slot && row.resource.to_string() == format!("{N}:food"))
        })
        .map_or((0, 0), |row| (row.provided, row.consumed))
}

fn researched(app: &App, slot: u8, tech: &str) -> bool {
    completed_world(app.world())
        .m3
        .research
        .iter()
        .any(|row| row.slot == slot && row.technology.to_string() == format!("{N}:{tech}"))
}

fn try_order(
    app: &mut App,
    slot: u8,
    order_id: &str,
    units: Vec<u32>,
    target: OrderTargetSim,
) -> CommandResult {
    let before = audit_state(app.world_mut());
    let definition = before
        .catalog
        .as_ref()
        .unwrap()
        .order_definitions
        .iter()
        .find(|order| order.id.to_string() == format!("{N}:{order_id}"))
        .unwrap();
    apply_command(
        app.world_mut(),
        &Command {
            slot: SlotId(slot),
            seq: 0,
            kind: CommandKind::Order(Box::new(OrderCommand {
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
                units,
                target,
                queue: QueueMode::Replace,
                group: 0,
                allowed_units: definition.units.clone(),
                queue_depth: definition.queue_depth,
            })),
        },
    )
}

fn order(app: &mut App, slot: u8, order_id: &str, units: Vec<u32>, target: OrderTargetSim) {
    let result = try_order(app, slot, order_id, units, target);
    assert!(
        result.outcome.is_ok() && result.units.refused.is_empty(),
        "{order_id}: {result:?}"
    );
}

fn content(local: &str) -> OrderTargetSim {
    OrderTargetSim::Content(turts_mod_api::ContentId::parse(&format!("{N}:{local}")).unwrap())
}

fn move_to(app: &mut App, slot: u8, units: Vec<u32>, x: f32, y: f32) {
    order(
        app,
        slot,
        "order_move",
        units,
        OrderTargetSim::Point(Vec2::new(x, y)),
    );
}

fn set_enabled(app: &mut App, slot: u8, unit: u32, enabled: bool) {
    let result = apply_command(
        app.world_mut(),
        &Command {
            slot: SlotId(slot),
            seq: 0,
            kind: CommandKind::SetEnabled {
                unit_id: unit,
                enabled,
            },
        },
    );
    assert!(result.outcome.is_ok(), "{result:?}");
}

/// Research `tech` at the lab of slot 0 and run until it is done.
fn research(app: &mut App, tech: &str) {
    let lab = unit(app, 0, "lab");
    order(app, 0, "order_research", vec![lab], content(tech));
    for _ in 0..400 {
        app.update();
        if researched(app, 0, tech) {
            return;
        }
    }
    panic!("{tech} was not researched in 400 ticks");
}

/// The ticks from the order to the tick at which a new unit of `local` of slot 0 exists.
fn ticks_to_spawn(app: &mut App, producer: &str, recipe: &str, local: &str) -> u32 {
    let producer = unit(app, 0, producer);
    let known = units_of(app, 0, local).len();
    order(app, 0, "order_produce", vec![producer], content(recipe));
    for tick in 1..=600 {
        app.update();
        if units_of(app, 0, local).len() > known {
            return tick;
        }
    }
    panic!("no new {local} in 600 ticks");
}

const HOME: Placed = &[
    ("hq", 0, 14.0, 32.0),
    ("lab", 0, 20.0, 40.0),
    ("barracks", 0, 20.0, 24.0),
    ("pylon", 0, 20.0, 32.0),
    ("hq", 1, 82.0, 32.0),
];

/// A research cannot change a unit that does not move: the slot 1 rifle is not touched.
#[test]
fn move_speed_changes_the_speed_of_units_that_exist_and_of_new_units() {
    let mut placed = HOME.to_vec();
    placed.extend([("rifle", 0, 30.0, 10.0), ("rifle", 1, 30.0, 14.0)]);
    let mut app = start(&placed, &[], false);
    let mine = unit(&app, 0, "rifle");
    let theirs = unit(&app, 1, "rifle");
    let step = |app: &mut App, who: u32| {
        let before = pos(app, who);
        ticks(app, 5);
        (pos(app, who) - before).length() / 5.0
    };
    // 4.0 units each second at 20 ticks each second.
    move_to(&mut app, 0, vec![mine], 80.0, 10.0);
    ticks(&mut app, 2);
    let base = step(&mut app, mine);
    assert!((base - 0.2).abs() < 1e-3, "base step {base}");
    research(&mut app, "swift_boots");
    move_to(&mut app, 0, vec![mine], 80.0, 10.0);
    ticks(&mut app, 2);
    let after = step(&mut app, mine);
    assert!(
        (after - 0.25).abs() < 1e-3,
        "researched step {after}: red when the speed of a unit that exists does not change"
    );
    // The other slot did not research: its Rifleman keeps the base speed.
    move_to(&mut app, 1, vec![theirs], 80.0, 14.0);
    ticks(&mut app, 2);
    let other = step(&mut app, theirs);
    assert!(
        (other - 0.2).abs() < 1e-3,
        "other slot step {other}: red when a table is shared by slots"
    );
    // A new unit uses the table too.
    let barracks = unit(&app, 0, "barracks");
    order(
        &mut app,
        0,
        "order_produce",
        vec![barracks],
        content("train_rifle"),
    );
    for _ in 0..200 {
        app.update();
    }
    let fresh = *units_of(&app, 0, "rifle").last().unwrap();
    assert_ne!(fresh, mine);
    move_to(&mut app, 0, vec![fresh], 80.0, 50.0);
    ticks(&mut app, 2);
    let new_step = step(&mut app, fresh);
    assert!((new_step - 0.25).abs() < 1e-3, "new unit step {new_step}");
}

/// Red when the sight radius is read from the definition: the enemy at 14 stays hidden.
#[test]
fn sight_radius_goes_through_the_fog() {
    let mut placed = HOME.to_vec();
    placed.extend([("rifle", 0, 40.0, 32.0), ("worker", 1, 54.0, 32.0)]);
    let mut app = start(&placed, &[], true);
    let enemy = unit(&app, 1, "worker");
    let seen = |app: &App| {
        turts_sim::visibility::unit_permitted(app.world(), 0, enemy, ObservationPhase::Completed)
    };
    ticks(&mut app, 3);
    assert!(
        !seen(&app),
        "the Rifleman sees 12; the worker stands 14 away"
    );
    research(&mut app, "far_sight");
    ticks(&mut app, 3);
    assert!(seen(&app), "far_sight gives 16");
}

/// Current health moves by the same amount as the maximum (capped); a unit at full health gets the full new
/// maximum; a new unit starts at the new maximum. Red when the maximum is read from the definition.
#[test]
fn max_health_adds_the_same_amount_to_current_health_and_to_new_units() {
    let mut placed = HOME.to_vec();
    placed.extend([
        ("rifle", 0, 40.0, 10.0),
        ("rifle", 0, 40.0, 50.0),
        ("rifle", 1, 44.0, 10.0),
    ]);
    let mut app = start(&placed, &[], false);
    let hurt = unit(&app, 0, "rifle");
    let full = *units_of(&app, 0, "rifle").last().unwrap();
    let enemy = unit(&app, 1, "rifle");
    // The Rifleman hurt does not shoot back; the enemy shoots until it is disabled.
    set_enabled(&mut app, 0, hurt, false);
    ticks(&mut app, 60);
    set_enabled(&mut app, 1, enemy, false);
    let before = health(&app, hurt);
    assert!(before < 100 && before > 0, "hurt rifle has {before}");
    assert_eq!(health(&app, full), 100);
    research(&mut app, "thick_hide");
    assert_eq!(
        health(&app, hurt),
        before + 20,
        "the same amount is added to the current health"
    );
    assert_eq!(
        health(&app, full),
        120,
        "full health becomes the new maximum"
    );
    // A new unit starts at the new maximum.
    let barracks = unit(&app, 0, "barracks");
    order(
        &mut app,
        0,
        "order_produce",
        vec![barracks],
        content("train_rifle"),
    );
    ticks(&mut app, 160);
    let fresh = *units_of(&app, 0, "rifle").last().unwrap();
    assert!(fresh != hurt && fresh != full);
    assert_eq!(health(&app, fresh), 120);
}

/// A smaller maximum cuts the current health to it (never to 0). Red when the cut is missing.
#[test]
fn a_smaller_maximum_health_cuts_current_health_to_it() {
    let mut placed = HOME.to_vec();
    placed.push(("rifle", 0, 40.0, 10.0));
    let mut app = start_edited(&placed, &[], false, |root| {
        replace_in(
            root,
            "technologies/thick_hide.ron",
            "op: Add(20)",
            "op: Percent(-50)",
        );
    });
    let rifle = unit(&app, 0, "rifle");
    research(&mut app, "thick_hide");
    assert_eq!(health(&app, rifle), 50);
}

/// Protocol 16: the view of the sim has the maximum health that research gives to the owner of each unit:
/// 150 for a Rifleman of the slot that researched +50 %, 100 for the Rifleman of the other slot, and 150
/// for a unit that is made after the research. Red when the view gives the base maximum for every unit (the
/// bar of an enemy unit is then wrong) or the maximum of the researching slot for every unit.
#[test]
fn the_view_gives_each_unit_the_maximum_health_of_its_owner() {
    let mut placed = HOME.to_vec();
    placed.extend([("rifle", 0, 40.0, 10.0), ("rifle", 1, 44.0, 10.0)]);
    let mut app = start_edited(&placed, &[], false, |root| {
        replace_in(
            root,
            "technologies/thick_hide.ron",
            "op: Add(20)",
            "op: Percent(50)",
        );
    });
    let max_of = |app: &App, unit: u32| {
        completed_world(app.world())
            .m3
            .raw_healths
            .iter()
            .find(|row| row.unit == unit)
            .map(|row| (row.current, row.max))
            .unwrap()
    };
    let own = unit(&app, 0, "rifle");
    let enemy = unit(&app, 1, "rifle");
    // The two Riflemen fight, so only the maximum is compared.
    assert_eq!(max_of(&app, own).1, 100);
    assert_eq!(max_of(&app, enemy).1, 100);
    research(&mut app, "thick_hide");
    ticks(&mut app, 2);
    assert_eq!(max_of(&app, own).1, 150);
    assert_eq!(max_of(&app, enemy).1, 100, "the other slot has no research");
}

/// The weapon fires from farther away after `long_barrel` (6.0 + 1.5 of reach, TargetSurface). The Rifleman
/// walks along a line toward the target and fires on the move: the first hit is at 6.5 with the base range and at
/// 8.0 with the longer range. Red when the range is read from the definition.
#[test]
fn weapon_range_changes_where_a_unit_starts_to_fire() {
    let fire_distance = |tech: Option<&str>| {
        let mut app = start(
            &[
                ("hq", 0, 14.0, 32.0),
                ("lab", 0, 14.0, 40.0),
                ("rifle", 0, 30.0, 10.0),
                ("worker", 1, 50.0, 10.0),
                ("hq", 1, 82.0, 32.0),
            ],
            &[],
            false,
        );
        let rifle = unit(&app, 0, "rifle");
        let target = unit(&app, 1, "worker");
        if let Some(tech) = tech {
            research(&mut app, tech);
        } else {
            ticks(&mut app, 130);
        }
        let full = health(&app, target);
        move_to(&mut app, 0, vec![rifle], 42.5, 10.0);
        for _ in 0..400 {
            app.update();
            if health(&app, target) < full {
                return (pos(&app, rifle) - pos(&app, target)).length();
            }
        }
        panic!("the rifle never hit the worker");
    };
    let base = fire_distance(None);
    let long = fire_distance(Some("long_barrel"));
    // TargetSurface: range + the radius of the target (0.5): 6.5 and 8.0 (a unit fires on the move).
    assert!((base - 6.5).abs() < 0.1, "base distance {base}");
    assert!((long - 8.0).abs() < 0.1, "long distance {long}");
}

/// The time between two hits is the cooldown in ticks: 16 at 800 ms, 12 at 600 ms. Red when the cooldown is read
/// from the definition.
#[test]
fn weapon_cooldown_changes_the_time_between_two_hits() {
    let gaps = |tech: Option<&str>| {
        let mut app = start(
            &[
                ("hq", 0, 14.0, 32.0),
                ("lab", 0, 14.0, 40.0),
                ("rifle", 0, 30.0, 10.0),
                ("barracks", 1, 36.0, 10.0),
                ("hq", 1, 82.0, 32.0),
            ],
            &[],
            false,
        );
        let rifle = unit(&app, 0, "rifle");
        let target = unit(&app, 1, "barracks");
        set_enabled(&mut app, 0, rifle, false);
        if let Some(tech) = tech {
            research(&mut app, tech);
        } else {
            ticks(&mut app, 130);
        }
        set_enabled(&mut app, 0, rifle, true);
        let mut last = health(&app, target);
        let mut hits = Vec::new();
        for tick in 0..200 {
            app.update();
            let now = health(&app, target);
            if now < last {
                hits.push(tick);
            }
            last = now;
        }
        hits.windows(2)
            .map(|pair| pair[1] - pair[0])
            .collect::<Vec<_>>()
    };
    let base = gaps(None);
    let quick = gaps(Some("quick_trigger"));
    assert!(
        base.len() > 5 && base.iter().all(|gap| *gap == 16),
        "{base:?}"
    );
    assert!(
        quick.len() > 5 && quick.iter().all(|gap| *gap == 12),
        "{quick:?}"
    );
}

/// `fast_drill` takes 30 percent from every recipe of the Barracks and 20 percent from the one recipe
/// `train_worker` of the Command post, and nothing from `train_medic`. Red when the time is read from the
/// recipe, when the recipe filter is ignored, or when the producer filter is ignored.
#[test]
fn production_time_changes_all_recipes_of_a_producer_or_one_recipe() {
    let measure = |tech: Option<&str>| {
        let mut app = start(HOME, &[], false);
        if let Some(tech) = tech {
            research(&mut app, tech);
        }
        (
            ticks_to_spawn(&mut app, "barracks", "train_rifle", "rifle"),
            ticks_to_spawn(&mut app, "hq", "train_worker", "worker"),
            ticks_to_spawn(&mut app, "hq", "train_medic", "medic"),
        )
    };
    let base = measure(None);
    let fast = measure(Some("fast_drill"));
    // 6000 ms is 120 ticks and 4200 ms is 84; 5000 ms is 100 ticks and 4000 ms is 80; 5000 ms stays 100.
    assert_eq!(base.0 - fast.0, 36, "{base:?} {fast:?}");
    assert_eq!(base.1 - fast.1, 20, "{base:?} {fast:?}");
    assert_eq!(base.2, fast.2, "{base:?} {fast:?}");
}

/// `bulk_buying` cuts the metal of `train_rifle` from 50 to 40 at the Barracks. The cost of the job is
/// what the job pays and what a cancel gives back. Red when the cost is read from the recipe, or when a
/// cancel refunds the authored cost (a double refund).
#[test]
fn recipe_cost_changes_what_a_job_pays_and_refunds() {
    let mut app = start(HOME, &[], false);
    research(&mut app, "bulk_buying");
    let barracks = unit(&app, 0, "barracks");
    let hq = unit(&app, 0, "hq");
    let before = metal(&mut app, 0);
    order(
        &mut app,
        0,
        "order_produce",
        vec![barracks],
        content("train_rifle"),
    );
    ticks(&mut app, 1);
    assert_eq!(before - metal(&mut app, 0), 40, "the rifle costs 40");
    let queued_cost = metal(&mut app, 0);
    order(
        &mut app,
        0,
        "order_produce",
        vec![hq],
        content("train_worker"),
    );
    ticks(&mut app, 1);
    assert_eq!(
        queued_cost - metal(&mut app, 0),
        40,
        "the worker keeps its cost of 40"
    );
    // A job that waits in the queue (the Barracks runs one job at a time) refunds what it paid.
    let before_second = metal(&mut app, 0);
    order(
        &mut app,
        0,
        "order_produce",
        vec![barracks],
        content("train_rifle"),
    );
    assert_eq!(before_second - metal(&mut app, 0), 40);
    let job = turts_sim::world_view(app.world_mut())
        .economy
        .queues
        .iter()
        .find(|queue| queue.producer == barracks)
        .and_then(|queue| queue.jobs.last())
        .map(|job| turts_sim::JobId(job.id))
        .unwrap();
    let result = apply_command(
        app.world_mut(),
        &Command {
            slot: SlotId(0),
            seq: 0,
            kind: CommandKind::CancelProduction {
                producer_id: barracks,
                job_id: job,
            },
        },
    );
    assert!(result.outcome.is_ok(), "{result:?}");
    assert_eq!(
        metal(&mut app, 0),
        before_second,
        "the cancel gives back the 40 that the job paid, no more"
    );
}

/// `rich_pylons` adds 2 food to every Pylon of the slot: to the one that stands, to one that is built after
/// the research, and the removal of a Pylon takes back what that Pylon gave. Red when the supply is read from the
/// definition, when only new units get it, or when a removal takes the authored amount.
#[test]
fn supply_provided_changes_units_that_stand_and_units_built_later() {
    let mut app = start(HOME, &[], false);
    assert_eq!(food(&app, 0).0, 8 + 6);
    research(&mut app, "rich_pylons");
    ticks(&mut app, 2);
    assert_eq!(food(&app, 0).0, 8 + 8, "the Pylon that stands gives 8");
    let hq = unit(&app, 0, "hq");
    order(
        &mut app,
        0,
        "order_construct",
        vec![hq],
        OrderTargetSim::ContentAtPoint {
            content: turts_mod_api::ContentId::parse(&format!("{N}:build_pylon")).unwrap(),
            point: Vec2::new(14.0, 24.0),
            facing: None,
        },
    );
    for _ in 0..400 {
        app.update();
        if units_of(&app, 0, "pylon").len() == 2 && food(&app, 0).0 > 16 {
            break;
        }
    }
    assert_eq!(
        food(&app, 0).0,
        8 + 8 + 8,
        "the Pylon that was built later gives 8"
    );
    let built = *units_of(&app, 0, "pylon").last().unwrap();
    let result = apply_command(
        app.world_mut(),
        &Command {
            slot: SlotId(0),
            seq: 0,
            kind: CommandKind::Remove { unit_id: built },
        },
    );
    assert!(result.outcome.is_ok(), "{result:?}");
    ticks(&mut app, 2);
    assert_eq!(food(&app, 0).0, 8 + 8, "the removed Pylon took back its 8");
}

/// `wide_survey` adds 10 to the build radius of the Command post: a Pylon 20 from it is refused before and
/// accepted after. Red when the radius is read from the definition.
#[test]
fn build_radius_changes_where_a_site_can_be_placed() {
    let mut app = start(
        &[
            ("hq", 0, 14.0, 32.0),
            ("lab", 0, 14.0, 44.0),
            ("hq", 1, 82.0, 32.0),
        ],
        &[],
        false,
    );
    let hq = unit(&app, 0, "hq");
    let place = |app: &mut App| {
        try_order(
            app,
            0,
            "order_construct",
            vec![hq],
            OrderTargetSim::ContentAtPoint {
                content: turts_mod_api::ContentId::parse(&format!("{N}:build_pylon")).unwrap(),
                point: Vec2::new(14.0, 12.0),
                facing: None,
            },
        )
    };
    let refused = place(&mut app);
    assert!(
        refused.outcome.is_err() || !refused.units.refused.is_empty(),
        "20 from the centre is outside 2 + 14: {refused:?}"
    );
    research(&mut app, "wide_survey");
    let accepted = place(&mut app);
    assert!(
        accepted.outcome.is_ok() && accepted.units.refused.is_empty(),
        "{accepted:?}"
    );
}

/// `fast_hands` is 6 ore each second instead of 4: the Worker gets 4 in 20 ticks, then 6. Red when the rate
/// is read from the definition.
#[test]
fn gather_rate_changes_what_a_worker_gathers() {
    let held = |tech: Option<&str>| {
        let mut app = start(
            &[
                ("hq", 0, 14.0, 32.0),
                ("lab", 0, 14.0, 44.0),
                ("worker", 0, 60.0, 30.0),
                ("hq", 1, 82.0, 32.0),
            ],
            &[(60.0, 27.5)],
            false,
        );
        if let Some(tech) = tech {
            research(&mut app, tech);
        } else {
            ticks(&mut app, 130);
        }
        let worker = unit(&app, 0, "worker");
        let node = completed_world(app.world()).nodes[0].id;
        turts_sim::assign_gather(app.world_mut(), SlotId(0), worker, node).unwrap();
        ticks(&mut app, 10);
        let first = ore_held(&app, worker);
        ticks(&mut app, 20);
        ore_held(&app, worker) - first
    };
    assert_eq!(held(None), 4);
    assert_eq!(held(Some("fast_hands")), 6);
}

/// `big_backpack` adds 10 to the capacity of a Worker: the one that stands and a new one. Red when the capacity
/// is read from the definition, or when only a new unit gets it.
#[test]
fn carry_amount_changes_the_capacity_of_workers_that_stand_and_new_workers() {
    let mut app = start(
        &[
            ("hq", 0, 14.0, 32.0),
            ("lab", 0, 14.0, 44.0),
            ("worker", 0, 20.0, 32.0),
            ("hq", 1, 82.0, 32.0),
        ],
        &[],
        false,
    );
    let old = unit(&app, 0, "worker");
    assert_eq!(capacity(&app, old), 10);
    research(&mut app, "big_backpack");
    assert_eq!(capacity(&app, old), 20);
    let hq = unit(&app, 0, "hq");
    order(
        &mut app,
        0,
        "order_produce",
        vec![hq],
        content("train_worker"),
    );
    ticks(&mut app, 120);
    let fresh = *units_of(&app, 0, "worker").last().unwrap();
    assert_ne!(fresh, old);
    assert_eq!(capacity(&app, fresh), 20);
}

/// `field_medicine` adds 2 health each second to the 4 of a Medic: 8 in 40 ticks, then 12. Red when the
/// rate is read from the definition.
#[test]
fn repair_rate_changes_what_a_medic_heals() {
    let healed = |tech: Option<&str>| {
        let mut app = start(
            &[
                ("hq", 0, 14.0, 32.0),
                ("lab", 0, 14.0, 44.0),
                ("medic", 0, 40.5, 30.0),
                ("rifle", 0, 40.0, 32.0),
                ("rifle", 1, 44.0, 32.0),
                ("hq", 1, 82.0, 32.0),
            ],
            &[],
            false,
        );
        let hurt = unit(&app, 0, "rifle");
        let medic = unit(&app, 0, "medic");
        let enemy = unit(&app, 1, "rifle");
        // The enemy Rifleman hurts this one for 40 ticks; nobody shoots after that.
        set_enabled(&mut app, 0, hurt, false);
        ticks(&mut app, 40);
        set_enabled(&mut app, 1, enemy, false);
        if let Some(tech) = tech {
            research(&mut app, tech);
        } else {
            ticks(&mut app, 130);
        }
        let hurt_at = health(&app, hurt);
        assert!(hurt_at < 100 && hurt_at > 0, "hurt rifle has {hurt_at}");
        order(
            &mut app,
            0,
            "order_repair",
            vec![medic],
            OrderTargetSim::Unit(hurt),
        );
        ticks(&mut app, 10);
        let start = health(&app, hurt);
        ticks(&mut app, 40);
        health(&app, hurt) - start
    };
    assert_eq!(healed(None), 8);
    assert_eq!(healed(Some("field_medicine")), 12);
}

/// Two technologies on one stat give the same value in any order: (100 + 20) x 110 / 100 = 132, never
/// 110 + 20 = 130. Red when the percent is applied in the order of research, or when it is applied before the sum
/// of the additions.
#[test]
fn the_order_of_research_never_changes_the_result() {
    let run = |first: &str, second: &str| {
        let mut placed = HOME.to_vec();
        placed.push(("rifle", 0, 40.0, 10.0));
        let mut app = start_edited(&placed, &[], false, |root| {
            fs::write(
                root.join("technologies/tough.ron"),
                format!(
                    "(id: \"tough\", name: \"Tough\", prerequisites: [], duration_ms: 6000, costs: [(resource: \"{N}:metal\", amount: 60, source: SlotBalance)], payment: ChargeOnQueue, cancel_refunds: (queued: (numerator: 1, denominator: 1), running: (numerator: 1, denominator: 2), output_blocked: (numerator: 1, denominator: 2)), effects: [StatModifier(stat: MaxHealth, unit: \"{N}:rifle\", op: Percent(10))])\n"
                ),
            )
            .unwrap();
            replace_in(
                root,
                "manifest.ron",
                "\"technologies/thick_hide.ron\",",
                "\"technologies/thick_hide.ron\", \"technologies/tough.ron\",",
            );
            replace_in(
                root,
                "units/lab.ron",
                "\"showcase_research:thick_hide\",",
                "\"showcase_research:thick_hide\", \"showcase_research:tough\",",
            );
        });
        let rifle = unit(&app, 0, "rifle");
        research(&mut app, first);
        research(&mut app, second);
        health(&app, rifle)
    };
    assert_eq!(run("thick_hide", "tough"), 132);
    assert_eq!(run("tough", "thick_hide"), 132);
}

/// A group of 200 keeps the movement rules with a changed speed: no unit goes farther in a tick than its speed
/// permits (0.20 each tick, 0.25 after `swift_boots`), the group arrives, and bodies at rest overlap by
/// at most 10 percent of the smaller radius (rule 4, `SETTLE_OVERLAP`). The same run twice gives the same positions.
/// Red when the flock reads a speed that it stored at the start (the step then stays 0.20), and red when a
/// speed above the stored one breaks the bound on the step.
fn group_run(tech: Option<&str>) -> (f32, f32, f32, Vec<(u32, u32, u32)>) {
    let mut placed = vec![
        ("hq", 0u8, 14.0f32, 56.0f32),
        ("lab", 0, 8.0, 56.0),
        ("hq", 1, 84.0, 56.0),
    ];
    for row in 0..10 {
        for column in 0..20 {
            placed.push((
                "rifle",
                0,
                6.0 + column as f32 * 1.5,
                6.0 + row as f32 * 1.5,
            ));
        }
    }
    let mut app = start(&placed, &[], false);
    if let Some(tech) = tech {
        research(&mut app, tech);
    }
    let group = units_of(&app, 0, "rifle");
    assert_eq!(group.len(), 200);
    move_to(&mut app, 0, group.clone(), 70.0, 30.0);
    let mut previous: Vec<Vec2> = group.iter().map(|id| pos(&app, *id)).collect();
    let mut worst_step = 0.0f32;
    for _ in 0..700 {
        app.update();
        let now: Vec<Vec2> = group.iter().map(|id| pos(&app, *id)).collect();
        for (a, b) in previous.iter().zip(&now) {
            worst_step = worst_step.max(a.distance(*b));
        }
        previous = now;
    }
    let target = Vec2::new(70.0, 30.0);
    let farthest = previous
        .iter()
        .map(|p| p.distance(target))
        .fold(0.0f32, f32::max);
    let mut deepest = 0.0f32;
    for (i, a) in previous.iter().enumerate() {
        for b in &previous[i + 1..] {
            deepest = deepest.max(1.2 - a.distance(*b));
        }
    }
    let bits = previous
        .iter()
        .map(|p| (0, p.x.to_bits(), p.y.to_bits()))
        .collect();
    (worst_step, farthest, deepest, bits)
}

#[test]
fn a_group_of_two_hundred_keeps_the_movement_rules_with_a_changed_speed() {
    let (base_step, base_far, base_overlap, _) = group_run(None);
    let (fast_step, fast_far, fast_overlap, first) = group_run(Some("swift_boots"));
    let (_, _, _, second) = group_run(Some("swift_boots"));
    eprintln!(
        "base step {base_step} far {base_far} overlap {base_overlap}; fast step {fast_step} far {fast_far} overlap {fast_overlap}"
    );
    assert!(base_step <= 0.2 + 1e-4, "base step {base_step}");
    assert!(fast_step <= 0.25 + 1e-4, "fast step {fast_step}");
    assert!(
        fast_step > 0.2 + 1e-3,
        "the researched group never went faster than the base speed: {fast_step}"
    );
    // 200 bodies of radius 0.6 stand in a blob of about 15 around the point.
    assert!(
        fast_far <= 18.0 && base_far <= 18.0,
        "the group arrives: {base_far} {fast_far}"
    );
    // 10 percent of the smaller radius (0.6) is 0.06.
    assert!(
        base_overlap <= 0.06 + 1e-3 && fast_overlap <= 0.06 + 1e-3,
        "rest overlap {base_overlap} {fast_overlap}"
    );
    assert_eq!(first, second, "the same run gives the same positions");
}
