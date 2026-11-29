//! Start orders (design 6.5, rows M3 and U8): a unit that begins the match with an order, or that
//! gets one when it is trained. The package is a scratch copy of `mods/holdfast`; the test goes
//! the server path (`pack_dir`, `PackageArchive`, `load_package`) and ticks the world.
use std::{
    fs,
    path::{Path, PathBuf},
};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{
    Command, CommandKind, NodeId, OrderCommand, OrderPolicyAudit, OrderTargetSim, QueueMode,
    SlotId, apply_command, audit_state, completed_world, economy::views::node_view, headless_app,
};

const START_ORDER: &str =
    "start_order: Some((order: \"holdfast:order_gather\", target: NearestNode))";
const SHIPPED_START_ORDER: &str = START_ORDER;
const SPAWN_ORDER: &str =
    "spawn_order: Some((order: \"holdfast:order_gather\", target: NearestNode))";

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
    fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

/// A scratch copy of holdfast with the edits of one test; the caller removes the folder.
fn scratch_package(name: &str, edits: &[(&str, &str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("turts-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast"),
        &root,
    );
    // The shipped map gives its villagers a start order (StarCraft 2 practice). These tests are about
    // the engine mechanism, so they begin from a map with no start orders.
    let map = root.join("maps/field.ron");
    let text = fs::read_to_string(&map).unwrap();
    assert!(
        text.contains(SHIPPED_START_ORDER),
        "the shipped map lost its start orders"
    );
    fs::write(&map, text.replace(&format!(", {SHIPPED_START_ORDER}"), "")).unwrap();
    for (file, from, to) in edits {
        replace_in(&root, file, from, to);
    }
    root
}

fn load(root: &Path) -> bevy_app::App {
    let archive = PackageArchive::parse(&pack_dir(root).unwrap()).unwrap();
    let mut app = headless_app(20);
    turts_pack::load_package(app.world_mut(), &archive).unwrap();
    {
        let mut slots = app.world_mut().resource_mut::<turts_sim::Slots>();
        slots.claim_at(SlotId(0), 100).unwrap();
        slots.claim_at(SlotId(1), 101).unwrap();
    }
    turts_sim::visibility::initialize_context(app.world_mut(), 1, &[0, 1]).unwrap();
    turts_sim::initialize_completed_world(app.world_mut());
    app
}

/// The units of a slot and a content id, in id order.
fn units_of(app: &bevy_app::App, slot: u8, content: &str) -> Vec<u32> {
    let mut ids: Vec<u32> = completed_world(app.world())
        .units
        .iter()
        .filter(|unit| unit.owner_slot == slot && unit.content_id == content)
        .map(|unit| unit.unit_id)
        .collect();
    ids.sort_unstable();
    ids
}

/// The node that a unit gathers from, if its gather order has one.
fn gather_node(app: &mut bevy_app::App, unit: u32) -> Option<NodeId> {
    audit_state(app.world_mut())
        .raw_orders
        .iter()
        .find(|order| order.unit == unit)
        .and_then(|order| order.node)
}

fn node_position(app: &bevy_app::App, node: NodeId) -> (f32, f32) {
    let node = node_view(app.world(), node).unwrap();
    (node.pos.x, node.pos.y)
}

fn order(app: &mut bevy_app::App, id: &str, units: Vec<u32>, target: OrderTargetSim, seq: u32) {
    let before = audit_state(app.world_mut());
    let definition = before
        .catalog
        .as_ref()
        .unwrap()
        .order_definitions
        .iter()
        .find(|order| order.id.to_string() == id)
        .unwrap();
    let result = apply_command(
        app.world_mut(),
        &Command {
            slot: SlotId(0),
            seq,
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
    );
    assert!(result.outcome.is_ok(), "{id}: {result:?}");
}

const WORKER_0: &str =
    "(unit: \"holdfast:worker\", owner_slot: 0, pos: (x: 23.0, y: 44.0), contents: [])";

/// A placed unit with a `start_order` gathers from the first tick, from the nearest node; its
/// neighbours with no start order stay idle. Red when the order is not given at the start tick.
#[test]
fn a_placed_villager_with_a_start_order_gathers_from_the_first_tick() {
    let root = scratch_package(
        "start-order",
        &[(
            "maps/field.ron",
            WORKER_0,
            &format!(
                "(unit: \"holdfast:worker\", owner_slot: 0, pos: (x: 23.0, y: 44.0), contents: [], {START_ORDER})"
            ),
        )],
    );
    let mut app = load(&root);
    let workers = units_of(&app, 0, "holdfast:worker");
    let (eager, idle) = (workers[0], workers[1]);
    assert_eq!(
        gather_node(&mut app, eager),
        None,
        "no order before the first tick"
    );
    app.update();
    let node = gather_node(&mut app, eager).expect("the start order was not given at tick 1");
    // The nearest of the stands to (23, 44): the stand at (26, 41), 4.2 away; the next is 11.4.
    assert_eq!(node_position(&app, node), (26.0, 41.0));
    assert_eq!(
        gather_node(&mut app, idle),
        None,
        "a villager with no start order stays idle"
    );
    let credits_before = completed_world(app.world()).economy.balances.clone();
    for _ in 0..800 {
        app.update();
    }
    assert!(
        node_view(app.world(), node).unwrap().remaining < 1500,
        "the villager never cut the stand"
    );
    assert_ne!(
        completed_world(app.world()).economy.balances,
        credits_before,
        "nothing came home"
    );
    assert_eq!(gather_node(&mut app, idle), None);
    let _ = fs::remove_dir_all(&root);
}

/// A `spawn_order` on the unit type: the placed villagers and the trained villager gather with no
/// player order, and a rally on a stand applies in place of it. Red when a produced unit gets no
/// order, or when the spawn order wins over the rally on a stand.
#[test]
fn a_spawn_order_sends_placed_and_trained_villagers_to_work_and_a_stand_rally_wins() {
    let root = scratch_package(
        "spawn-order",
        &[(
            "units/worker.ron",
            "flat: 0)))",
            &format!("flat: 0)), {SPAWN_ORDER})"),
        )],
    );
    let mut app = load(&root);
    let workers = units_of(&app, 0, "holdfast:worker");
    app.update();
    for worker in &workers {
        assert!(
            gather_node(&mut app, *worker).is_some(),
            "placed villager {worker} idle at tick 1"
        );
    }
    let castle = units_of(&app, 0, "holdfast:base")[0];
    // Rally on the stand at (11, 68); the stand nearest to the castle exit is another one.
    let far = (0..13u32)
        .map(NodeId)
        .find(|node| {
            node_view(app.world(), *node).is_ok_and(|n| (n.pos.x, n.pos.y) == (11.0, 68.0))
        })
        .expect("the stand at (11, 68)");
    let train = |app: &mut bevy_app::App, seq| {
        order(
            app,
            "holdfast:order_produce",
            vec![castle],
            OrderTargetSim::Content(
                turts_mod_api::ContentId::parse("holdfast:train_worker").unwrap(),
            ),
            seq,
        )
    };
    // First villager: no rally. It takes the spawn order and goes to the nearest stand.
    train(&mut app, 1);
    let mut first = None;
    for _ in 0..400 {
        app.update();
        let now = units_of(&app, 0, "holdfast:worker");
        if now.len() > workers.len() {
            first = now.into_iter().find(|id| !workers.contains(id));
            break;
        }
    }
    let first = first.expect("no villager came out");
    let node = gather_node(&mut app, first).expect("the trained villager got no spawn order");
    assert_ne!(node, far);
    // Second villager: the castle has a rally on the far stand, which applies in place.
    order(
        &mut app,
        "holdfast:order_rally_node",
        vec![castle],
        OrderTargetSim::Node(far),
        2,
    );
    train(&mut app, 3);
    let known: Vec<u32> = units_of(&app, 0, "holdfast:worker");
    let mut second = None;
    for _ in 0..400 {
        app.update();
        let now = units_of(&app, 0, "holdfast:worker");
        if now.len() > known.len() {
            second = now.into_iter().find(|id| !known.contains(id));
            break;
        }
    }
    let second = second.expect("no second villager came out");
    assert_eq!(
        gather_node(&mut app, second),
        Some(far),
        "the stand rally did not win"
    );
    let _ = fs::remove_dir_all(&root);
}

/// No package data, no order: the engine gives nothing by itself.
#[test]
fn a_package_without_start_orders_leaves_every_unit_idle() {
    let root = scratch_package("no-start-order", &[]);
    let mut app = load(&root);
    for _ in 0..40 {
        app.update();
    }
    for worker in units_of(&app, 0, "holdfast:worker") {
        assert_eq!(gather_node(&mut app, worker), None);
    }
    let _ = fs::remove_dir_all(&root);
}
