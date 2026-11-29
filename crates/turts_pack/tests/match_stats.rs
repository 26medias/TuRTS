//! The match statistics (design 6.7.9): the counters of `turts_sim::MatchStatistics` after a scripted
//! sequence equal the numbers that a person counts by hand. The package is a scratch copy of
//! `mods/holdfast` whose castle gets a strong weapon, with an enemy villager in its range. The test
//! goes the server path: `pack_dir`, `PackageArchive`, `load_package`, then ticks and order envelopes.
//!
//! The sequence (slot 0 is the player, slot 1 stands still):
//!
//! - slot 0 queues two villagers (50 credits each) and one tower (100 credits);
//! - a villager of slot 0 gathers wood from the nearest tree and delivers it to the castle (10 wood is
//!   10 credits for each delivery);
//! - the castle shoots the enemy villager at once (one shot kills it).
//!
//! Hand count: slot 0 trained 2 villagers, completed 1 structure, destroyed 1 unit, lost nothing,
//! spent 200 credits, gathered a multiple of 10 credits that equals its balance at the end (it
//! started with 200 and spent 200). Slot 1 lost 1 unit and did everything else 0 times.
use std::{
    fs,
    path::{Path, PathBuf},
};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{
    Command, CommandKind, MatchStatistics, OrderCommand, OrderPolicyAudit, OrderTargetSim,
    QueueMode, SlotId, apply_command, assign_gather, audit_state, completed_world, headless_app,
};

const CREDITS: &str = "holdfast:credits";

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

fn replace_in(path: &Path, from: &str, to: &str) {
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains(from), "{} lacks {from}", path.display());
    fs::write(path, text.replacen(from, to, 1)).unwrap();
}

/// A scratch copy of holdfast: the castle has a weapon that kills a villager with one shot, and an
/// enemy villager stands in its range.
fn scratch_package(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("turts-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast"),
        &root,
    );
    replace_in(
        &root.join("units/base.ron"),
        "build_area: Some(16.0),",
        "build_area: Some(16.0), acquire: Some((range: 9.0, leash: 0.0)), weapon: Some((range: 9.0, range_mode: TargetSurface, cooldown_ms: 900, damage: 1000, damage_type: Some(\"holdfast:pierce\"), ammo: None, targets: (slots: Enemy))),",
    );
    replace_in(
        &root.join("maps/field.ron"),
        "(unit: \"holdfast:base\", owner_slot: 1,",
        "(unit: \"holdfast:worker\", owner_slot: 1, pos: (x: 17.0, y: 40.0), contents: []),\n  (unit: \"holdfast:base\", owner_slot: 1,",
    );
    root
}

fn order(
    app: &mut bevy_app::App,
    seq: u32,
    order_id: &str,
    units: Vec<u32>,
    target: OrderTargetSim,
) {
    let before = audit_state(app.world_mut());
    let definition = before
        .catalog
        .as_ref()
        .unwrap()
        .order_definitions
        .iter()
        .find(|order| order.id.to_string() == order_id)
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
                queue: QueueMode::Append,
                group: 0,
                allowed_units: definition.units.clone(),
                queue_depth: definition.queue_depth,
            })),
        },
    );
    assert!(result.outcome.is_ok(), "{order_id}: {result:?}");
}

fn credits_of(app: &mut bevy_app::App, slot: u8) -> u64 {
    audit_state(app.world_mut())
        .economy
        .balances
        .iter()
        .find(|balance| balance.slot == slot && balance.resource.to_string() == CREDITS)
        .map_or(0, |balance| balance.on_hand)
}

fn count(stats: &MatchStatistics, slot: usize, resource: &str, gathered: bool) -> u64 {
    let row = &stats.slots[slot];
    let map = if gathered { &row.gathered } else { &row.spent };
    map.get(resource).copied().unwrap_or(0)
}

/// The counters after the scripted sequence equal the hand count. Red when any one of these is
/// missing or wrong: the production completion (trained), the site completion (structures), the
/// destroyed fact with its killer slot (lost, destroyed), the delivery credit (gathered), the
/// cost lines of the payments (spent). The mutation run of the report removes one update.
#[test]
fn the_counters_after_a_scripted_sequence_equal_the_hand_count() {
    let root = scratch_package("match-stats");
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
    let unit_of = |app: &bevy_app::App, slot: u8, content: &str| {
        completed_world(app.world())
            .units
            .iter()
            .filter(|unit| unit.owner_slot == slot && unit.content_id == content)
            .map(|unit| unit.unit_id)
            .min()
            .unwrap()
    };
    let castle = unit_of(&app, 0, "holdfast:base");
    let villager = unit_of(&app, 0, "holdfast:worker");
    let nodes = completed_world(app.world()).nodes.clone();
    let tree = nodes
        .iter()
        .filter(|node| node.pos.x < 40.0 && node.pos.y < 60.0)
        .min_by(|a, b| {
            let da = (a.pos.x - 21.0).powi(2) + (a.pos.y - 41.0).powi(2);
            let db = (b.pos.x - 21.0).powi(2) + (b.pos.y - 41.0).powi(2);
            da.total_cmp(&db)
        })
        .expect("a tree near the first villager");
    assert_eq!(credits_of(&mut app, 0), 200);
    // The statistics start at zero: the units of the map are not trained and not built.
    {
        let stats = app.world().resource::<MatchStatistics>();
        assert_eq!(stats.slots[0], Default::default());
        assert_eq!(stats.slots[1], Default::default());
    }
    let train = |app: &mut bevy_app::App, seq| {
        order(
            app,
            seq,
            "holdfast:order_produce",
            vec![castle],
            OrderTargetSim::Content(
                turts_mod_api::ContentId::parse("holdfast:train_worker").unwrap(),
            ),
        )
    };
    train(&mut app, 1);
    train(&mut app, 2);
    order(
        &mut app,
        3,
        "holdfast:order_construct",
        vec![castle],
        OrderTargetSim::ContentAtPoint {
            content: turts_mod_api::ContentId::parse("holdfast:build_tower").unwrap(),
            point: turts_sim::Vec2::new(8.0, 48.0),
            facing: None,
        },
    );
    assign_gather(app.world_mut(), SlotId(0), villager, tree.id).expect("the gather order");
    let mut deliveries = 0u64;
    let mut delivered = 0u64;
    for _ in 0..800 {
        app.update();
        for event in &turts_sim::committed_tick(app.world()).events {
            if let turts_sim::EconomyEventKind::Converted { credited, .. } = &event.kind {
                deliveries += 1;
                delivered += credited;
            }
        }
    }
    let stats = app.world().resource::<MatchStatistics>().clone();
    let mine = &stats.slots[0];
    let theirs = &stats.slots[1];
    assert!(
        deliveries >= 2,
        "the villager made {deliveries} unload steps"
    );
    assert_eq!(mine.units_trained, 2, "{mine:?}");
    assert_eq!(mine.structures_completed, 1, "{mine:?}");
    assert_eq!(mine.units_destroyed, 1, "{mine:?}");
    assert_eq!(mine.units_lost, 0, "{mine:?}");
    assert_eq!(mine.structures_lost, 0, "{mine:?}");
    assert_eq!(mine.structures_destroyed, 0, "{mine:?}");
    assert_eq!(count(&stats, 0, CREDITS, false), 200, "{mine:?}");
    // The hand count of the deliveries: 10 wood is 10 credits for each trip; the balance at the end
    // is what the villager brought, because the start 200 was spent in full.
    assert_eq!(count(&stats, 0, CREDITS, true), delivered, "{mine:?}");
    // Each trip carries a full load of 10 wood, so the count is a multiple of 10.
    assert!(
        delivered >= 20 && delivered.is_multiple_of(10),
        "{delivered}"
    );
    assert_eq!(
        count(&stats, 0, CREDITS, true),
        credits_of(&mut app, 0),
        "gathered minus spent plus the start equals the balance: {mine:?}"
    );
    assert_eq!(theirs.units_lost, 1, "{theirs:?}");
    assert_eq!(theirs.units_trained, 0, "{theirs:?}");
    assert_eq!(theirs.structures_completed, 0, "{theirs:?}");
    assert_eq!(theirs.units_destroyed, 0, "{theirs:?}");
    assert!(
        theirs.gathered.is_empty() && theirs.spent.is_empty(),
        "{theirs:?}"
    );
    let _ = fs::remove_dir_all(&root);
}
