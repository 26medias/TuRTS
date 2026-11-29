//! API 0.2.20: a unit with `producer` and `weapon` (design 4.2, composition). The package is a
//! scratch copy of `mods/holdfast` whose castle gets a weapon. The test goes the server path:
//! `pack_dir`, `PackageArchive`, `load_package`, then ticks with an order envelope.
use std::{
    fs,
    path::{Path, PathBuf},
};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{
    Command, CommandKind, OrderCommand, OrderPolicyAudit, OrderTargetSim, QueueMode, SlotId,
    apply_command, audit_state, completed_world, headless_app,
};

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

/// A scratch copy of holdfast: the castle has a weak weapon, and an enemy villager stands in its
/// range. `engine_api` is the requirement of the copy.
fn scratch_package(name: &str, engine_api: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("turts-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast"),
        &root,
    );
    replace_in(
        &root.join("manifest.ron"),
        "engine_api: \"^0.2.24\"",
        &format!("engine_api: \"{engine_api}\""),
    );
    // The title needs API 0.2.22; these tests are about the weapon and the older requirements.
    replace_in(&root.join("manifest.ron"), " title: \"Holdfast\",", "");
    // The bot variation needs API 0.2.23; these tests are about the weapon and the older requirements.
    replace_in(
        &root.join("bots/opponent.ron"),
        " variation: (start_delay_ms: 30000, squad_size_percent: 18, choose_ties: true),\n",
        "",
    );
    // Damage 1 and a slow cooldown: the enemy villager (45 health) lives for the whole job.
    replace_in(
        &root.join("units/base.ron"),
        "build_area: Some(16.0),",
        "build_area: Some(16.0), acquire: Some((range: 9.0, leash: 0.0)), weapon: Some((range: 9.0, range_mode: TargetSurface, cooldown_ms: 900, damage: 1, damage_type: Some(\"holdfast:pierce\"), ammo: None, targets: (slots: Enemy))),",
    );
    replace_in(
        &root.join("maps/field.ron"),
        "(unit: \"holdfast:base\", owner_slot: 1,",
        "(unit: \"holdfast:worker\", owner_slot: 1, pos: (x: 17.0, y: 40.0), contents: []),\n  (unit: \"holdfast:base\", owner_slot: 1,",
    );
    root
}

fn health_of(app: &mut bevy_app::App, unit: u32) -> u64 {
    audit_state(app.world_mut())
        .raw_healths
        .iter()
        .find(|health| health.unit == unit)
        .map_or(0, |health| health.current)
}

fn train(app: &mut bevy_app::App, castle: u32) {
    let before = audit_state(app.world_mut());
    let definition = before
        .catalog
        .as_ref()
        .unwrap()
        .order_definitions
        .iter()
        .find(|order| order.id.to_string() == "holdfast:order_produce")
        .unwrap();
    let result = apply_command(
        app.world_mut(),
        &Command {
            slot: SlotId(0),
            seq: 1,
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
                units: vec![castle],
                target: OrderTargetSim::Content(
                    turts_mod_api::ContentId::parse("holdfast:train_worker").unwrap(),
                ),
                queue: QueueMode::Replace,
                group: 0,
                allowed_units: definition.units.clone(),
                queue_depth: definition.queue_depth,
            })),
        },
    );
    assert!(result.outcome.is_ok(), "{result:?}");
}

fn workers_of(app: &bevy_app::App, slot: u8) -> usize {
    completed_world(app.world())
        .units
        .iter()
        .filter(|unit| unit.owner_slot == slot && unit.content_id == "holdfast:worker")
        .count()
}

/// Red on a build that refuses `weapon` beside `producer` (the package does not load), and red
/// on a build whose weapon stops while the queue runs (no damage before the new villager).
#[test]
fn a_castle_with_a_weapon_trains_a_villager_while_it_shoots_an_enemy_in_range() {
    let root = scratch_package("producer-weapon", "^0.2.24");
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
            .find(|unit| unit.owner_slot == slot && unit.content_id == content)
            .unwrap()
            .unit_id
    };
    let castle = unit_of(&app, 0, "holdfast:base");
    let enemy = unit_of(&app, 1, "holdfast:worker");
    let health_at_start = health_of(&mut app, enemy);
    assert_eq!(health_at_start, 45);
    // The castle already shoots when the order comes: 30 ticks is one shot or two.
    for _ in 0..30 {
        app.update();
    }
    let health_at_order = health_of(&mut app, enemy);
    assert!(
        health_at_order < health_at_start,
        "the castle did not shoot before the order: {health_at_order}"
    );
    let villagers_at_start = workers_of(&app, 0);
    train(&mut app, castle);
    let mut spawn_tick = None;
    let mut health_at_spawn = 0;
    let mut health_at_end = 0;
    for tick in 1..=400u32 {
        app.update();
        let health = health_of(&mut app, enemy);
        if spawn_tick.is_none() && workers_of(&app, 0) > villagers_at_start {
            spawn_tick = Some(tick);
            health_at_spawn = health;
        }
        health_at_end = health;
    }
    let spawn_tick = spawn_tick.expect("the castle never trained the villager");
    // The job lasts 12 s: 240 ticks at 20 ticks a second.
    assert!(spawn_tick >= 240, "the job ended too early: {spawn_tick}");
    // One shot each 900 ms (18 ticks) of 1 damage: about 13 shots in 240 ticks.
    assert!(
        health_at_spawn + 10 <= health_at_order,
        "the weapon stopped while the queue ran: {health_at_order} at the order, {health_at_spawn} at tick {spawn_tick}"
    );
    assert!(
        health_at_end < health_at_spawn,
        "the weapon stopped after the villager came out"
    );
    let _ = fs::remove_dir_all(&root);
}

/// The version table row: a package that says `^0.2.19` cannot use the combination.
#[test]
fn the_combination_needs_api_0_2_20() {
    let root = scratch_package("producer-weapon-old", "^0.2.19");
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap());
    let message = match archive.and_then(|archive| archive.content().map(|_| ())) {
        Ok(()) => panic!("a ^0.2.19 package used a weapon beside a producer"),
        Err(error) => error.to_string(),
    };
    assert!(
        message
            .contains("`weapon beside producer` needs engine api 0.2.20; `^0.2.19` admits 0.2.19"),
        "{message}"
    );
    let _ = fs::remove_dir_all(&root);
}
