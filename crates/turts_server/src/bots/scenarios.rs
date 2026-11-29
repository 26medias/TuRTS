#![cfg(test)]
//! Native scenarios use the same package profiles and factory registry as server startup.
use super::*;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{SlotId, Slots};

pub(super) fn archive_lockfile_hash(archive: &PackageArchive) -> String {
    let package_file = format!("{}-{}.tar", archive.manifest.id, archive.manifest.version);
    let bytes = turts_mod_runtime::lock::write_lockfile(&turts_mod_api::Lockfile {
        packages: vec![
            archive.lock_entry(vec![format!("http://bot.test/packages/{package_file}")]),
        ],
    });
    turts_mod_runtime::hash::sha256_hex(&bytes)
}

fn package_app() -> App {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/stockyard");
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    let mut app = turts_sim::headless_app(20);
    turts_pack::load_package(app.world_mut(), &archive).unwrap();
    app.insert_resource(ServerCatalog(archive.content().unwrap()));
    app.insert_resource(session::Advertised {
        lockfile_hash: archive_lockfile_hash(&archive),
        tick_hz: 20,
    });
    turts_sim::initialize_completed_world(app.world_mut());
    app
}
fn config(slot: u8) -> BotConfig {
    BotConfig {
        slot,
        profile: "stockyard:opponent".into(),
        seed: 42,
    }
}

#[test]
fn unavailable_factory_and_invalid_install_batch_leave_claims_unchanged() {
    let mut app = package_app();
    let before = app.world().resource::<Slots>().owners();
    let error =
        install_with_registry(&mut app, &[config(1)], &ControllerRegistry::new()).unwrap_err();
    assert!(error.contains("controllers[0].factory"), "{error}");
    assert_eq!(app.world().resource::<Slots>().owners(), before);
    assert!(!app.world().contains_resource::<BotHost>());
    assert!(
        install(&mut app, &[config(1), config(1)])
            .unwrap_err()
            .contains("duplicate")
    );
    assert_eq!(app.world().resource::<Slots>().owners(), before);
    app.world_mut()
        .resource_mut::<Slots>()
        .claim_at(SlotId(0), 7)
        .unwrap();
    let before = app.world().resource::<Slots>().owners();
    assert!(install(&mut app, &[config(1), config(0)]).is_err());
    assert_eq!(
        app.world().resource::<Slots>().owners(),
        before,
        "a later invalid slot must not claim the earlier valid slot"
    );
}
#[test]
fn two_profiles_create_independent_instances_and_recorded_mode_cannot_generate() {
    let mut app = package_app();
    install(&mut app, &[config(0), config(1)]).unwrap();
    let host = app.world().resource::<BotHost>();
    assert_eq!(host.actors().len(), 2);
    assert_ne!(
        host.bots[0].controllers[0].seed,
        host.bots[1].controllers[0].seed
    );
    assert_eq!(host.bots[0].clock.active, 0);
    app.world_mut().resource_mut::<BotExecution>().mode = BotExecutionMode::RecordedCommands;
    drive(app.world_mut());
    assert_eq!(app.world().resource::<BotHost>().decisions, 0);
    assert!(app.world().resource::<BotExecution>().generated.is_empty());
    assert!(
        app.world()
            .resource::<BotHost>()
            .bots
            .iter()
            .all(|bot| bot.coordinator.pending().is_empty())
    );
}
#[test]
fn regenerated_presence_pauses_and_retains_pending_state_without_reading_live_sessions() {
    let mut app = package_app();
    app.world_mut()
        .resource_mut::<ServerCatalog>()
        .0
        .bots
        .get_mut(&ContentId::parse("stockyard:opponent").unwrap())
        .unwrap()
        .start_when = BotStartWhen::HumanPresent;
    install(&mut app, &[config(1)]).unwrap();
    {
        let mut execution = app.world_mut().resource_mut::<BotExecution>();
        execution.mode = BotExecutionMode::RegenerateAndCompare;
        for (tick, present, ended) in [
            (0, true, false),
            (1, false, false),
            (2, false, false),
            (3, true, false),
            (4, true, true),
        ] {
            execution.inputs.insert(
                tick,
                LifecycleInput {
                    scheduler_tick: tick,
                    human_present: present,
                    running: true,
                    ended,
                    defeated: vec![],
                },
            );
        }
    }
    for (tick, active) in [(0, 1), (1, 1), (2, 1), (3, 2), (4, 2)] {
        app.world_mut().resource_mut::<Tick>().0 = tick;
        drive(app.world_mut());
        assert_eq!(
            app.world().resource::<BotHost>().bots[0].clock.active,
            active
        );
        assert_eq!(
            app.world().resource::<BotExecution>().input_trace.len(),
            1,
            "only the current lifecycle input is buffered"
        );
    }
    assert!(app.world().resource::<BotExecution>().generated.is_empty());
}

pub(super) fn live_package(package: &str) -> App {
    live_package_with_guard(package, None)
}
pub(super) fn live_package_with_guard(package: &str, guard: Option<BotStartWhen>) -> App {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../mods")
        .join(package);
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    live_archive(&archive, &format!("{package}:opponent"), guard)
}
fn live_archive(archive: &PackageArchive, profile: &str, guard: Option<BotStartWhen>) -> App {
    live_archive_edited(archive, profile, |bot| {
        if let Some(guard) = guard {
            bot.start_when = guard;
        }
    })
}
/// Like `live_archive`; `edit` changes the profile before the host installs it.
fn live_archive_edited(
    archive: &PackageArchive,
    profile: &str,
    edit: impl FnOnce(&mut turts_mod_api::BotDef),
) -> App {
    live_archive_seeded(archive, profile, 42, edit)
}
/// Like `live_archive_edited`, with the seed of the bot.
pub(super) fn live_archive_seeded(
    archive: &PackageArchive,
    profile: &str,
    seed: u64,
    edit: impl FnOnce(&mut turts_mod_api::BotDef),
) -> App {
    let mut app = turts_sim::headless_app(20);
    turts_pack::load_package(app.world_mut(), archive).unwrap();
    app.insert_resource(ServerCatalog(archive.content().unwrap()));
    edit(
        app.world_mut()
            .resource_mut::<ServerCatalog>()
            .0
            .bots
            .get_mut(&ContentId::parse(profile).unwrap())
            .unwrap(),
    );
    app.init_resource::<crate::stats::Stats>();
    app.insert_resource(crate::stats::MatchId(1));
    session::install(
        &mut app,
        session::Advertised {
            lockfile_hash: archive_lockfile_hash(archive),
            tick_hz: 20,
        },
    );
    // A fog map needs its real sight context before the host installs the bots (main.rs does it).
    if !turts_sim::visibility::context_ready(app.world()) {
        turts_sim::visibility::initialize_context(app.world_mut(), 1, &[0, 1]).unwrap();
    }
    app.world_mut()
        .resource_mut::<Slots>()
        .claim_at(SlotId(0), 7)
        .unwrap();
    app.world_mut().spawn(session::Session {
        last_seq: None,
        slot: SlotId(0),
        player_id: 7,
    });
    install(
        &mut app,
        &[BotConfig {
            slot: 1,
            profile: profile.to_owned(),
            seed,
        }],
    )
    .unwrap();
    turts_sim::initialize_completed_world(app.world_mut());
    app
}
#[test]
fn public_balance_and_inventory_profiles_build_gather_produce_and_attack() {
    use turts_sim::economy::events::EconomyEventKind;
    for package in ["skirmish", "stockyard", "different_game"] {
        let mut app = if package == "different_game" {
            live_archive(&renamed_archive(), "different_game:rival", None)
        } else {
            live_package(package)
        };
        let mut built = false;
        let mut gathered = false;
        let mut produced = false;
        let mut attacked = false;
        let mut commands = 0;
        for _ in 0..4100 {
            app.update();
            let view = turts_sim::completed_world(app.world());
            built |= view
                .construction
                .sites
                .values()
                .any(|site| site.owner_slot == 1);
            for event in &turts_sim::committed_tick(app.world()).events {
                if event.owner_slot != 1 {
                    continue;
                }
                match event.kind {
                    EconomyEventKind::Extracted { .. } => gathered = true,
                    EconomyEventKind::ProductionCompleted { .. } => produced = true,
                    EconomyEventKind::Fired { .. } => attacked = true,
                    _ => {}
                }
            }
            commands += app.world().resource::<BotExecution>().generated.len();
            if built && gathered && produced && attacked {
                break;
            }
            if view
                .match_outcomes
                .as_ref()
                .is_some_and(|outcomes| outcomes.end_tick.is_some())
            {
                break;
            }
        }
        let view = turts_sim::completed_world(app.world());
        let host = app.world().resource::<BotHost>();
        assert!(
            built && gathered && produced && attacked,
            "{package}: tick{} built{built} gathered{gathered} produced{produced} attacked{attacked} generated{commands} diagnostic{:?}",
            view.tick,
            host.bots[0].last_diagnostic
        );
        assert!(
            commands > 0,
            "the profile must submit ordinary public orders"
        );
        assert!(app.world().resource::<BotExecution>().error.is_none());
    }
}

#[test]
fn normal_skirmish_profile_finishes_defenses_and_trains_a_warrior() {
    let mut app = live_package("skirmish");
    let mut tower = false;
    let mut warrior = false;
    for _ in 0..2400 {
        app.update();
        let view = turts_sim::completed_world(app.world());
        for unit in &view.units {
            if unit.owner_slot == 1 {
                tower |= unit.content_id == "skirmish:tower"
                    && !view.construction.sites.contains_key(&unit.unit_id);
                warrior |= unit.content_id == "skirmish:warrior";
            }
        }
        if tower && warrior {
            eprintln!("completed tower and trained Warrior at tick {}", view.tick);
            return;
        }
    }
    panic!("normal profile: tower={tower} warrior={warrior}");
}

fn renamed_archive() -> PackageArchive {
    fn visit(
        root: &std::path::Path,
        path: &std::path::Path,
        files: &mut std::collections::BTreeMap<String, Vec<u8>>,
    ) {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(root, &path, files)
            } else {
                let key = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned();
                let bytes = std::fs::read(&path).unwrap();
                let bytes = if key.ends_with(".ron") {
                    let mut text = String::from_utf8(bytes)
                        .unwrap()
                        .replace("stockyard", "different_game");
                    for (old, new) in [
                        ("base", "citadel"),
                        ("barracks", "hall"),
                        ("builder", "carpenter"),
                        ("worker", "porter"),
                        ("soldier", "archer"),
                        ("swordsman", "guard"),
                        ("warrior", "giant"),
                        ("tower", "beacon"),
                        ("wood", "timber"),
                        ("credits", "coins"),
                        ("beds", "lodging"),
                        ("trees", "grove"),
                        ("train_worker", "recruit_porter"),
                        ("train_soldier", "recruit_archer"),
                        ("train_swordsman", "recruit_guard"),
                        ("train_warrior", "recruit_giant"),
                        ("build_barracks", "raise_hall"),
                        ("build_tower", "raise_beacon"),
                        ("order_gather", "collect"),
                        ("order_attack", "assault"),
                        ("order_move", "travel"),
                        ("order_produce", "recruit"),
                        ("order_construct", "raise"),
                        ("home", "anchor"),
                        ("workers", "porters"),
                        ("builders", "carpenters"),
                        ("trainers", "halls"),
                        ("worker_trainers", "porter_halls"),
                        ("defenses", "beacons"),
                        ("ranged", "archers"),
                        ("melee", "guards"),
                        ("heavy", "giants"),
                        ("army", "troops"),
                        ("opponent", "rival"),
                    ] {
                        text = text
                            .replace(
                                &format!("\"different_game:{old}\""),
                                &format!("\"different_game:{new}\""),
                            )
                            .replace(&format!("\"{old}\""), &format!("\"{new}\""));
                    }
                    text.into_bytes()
                } else {
                    bytes
                };
                files.insert(key, bytes);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/stockyard");
    let mut files = std::collections::BTreeMap::new();
    visit(&root, &root, &mut files);
    let bytes = turts_mod_runtime::pack::pack_files(&files).unwrap();
    let archive = PackageArchive::parse(&bytes).unwrap();
    let catalog = archive.content().unwrap();
    assert!(
        catalog
            .bots
            .contains_key(&ContentId::parse("different_game:rival").unwrap())
    );
    assert!(!catalog.units.keys().any(|id| {
        [
            "base",
            "barracks",
            "builder",
            "worker",
            "soldier",
            "swordsman",
            "warrior",
            "tower",
        ]
        .contains(&id.local.as_str())
    }));
    archive
}

fn allocated_profile(archive: &PackageArchive, map: turts_mod_api::MapDef) -> App {
    allocated_catalog(
        archive.content().unwrap(),
        map,
        archive.match_defs().unwrap()[0]
            .1
            .open_sites_per_slot
            .unwrap(),
    )
}
fn allocated_catalog(
    catalog: turts_mod_api::ContentCatalog,
    map: turts_mod_api::MapDef,
    construction_limit: u16,
) -> App {
    let mut app = turts_sim::headless_app(20);
    let staged = turts_sim::stage_package(
        app.world(),
        catalog.clone(),
        turts_mod_api::SourceDef {
            file: "maps/allocator-inversion.ron".into(),
            value: map,
        },
        20,
    )
    .unwrap();
    turts_sim::install_package(app.world_mut(), staged);
    app.insert_resource(turts_sim::economy::construction::ConstructionLimit(
        construction_limit,
    ));
    app.insert_resource(ServerCatalog(catalog));
    app.init_resource::<crate::stats::Stats>();
    app.insert_resource(crate::stats::MatchId(1));
    session::install(
        &mut app,
        session::Advertised {
            lockfile_hash: turts_mod_runtime::hash::sha256_hex(b"public-bot-allocator-fixture"),
            tick_hz: 20,
        },
    );
    app.world_mut()
        .resource_mut::<Slots>()
        .claim_at(SlotId(0), 7)
        .unwrap();
    app.world_mut().spawn(session::Session {
        last_seq: None,
        slot: SlotId(0),
        player_id: 7,
    });
    install(&mut app, &[config(1)]).unwrap();
    turts_sim::initialize_completed_world(app.world_mut());
    app
}
fn physical_unit(view: &turts_sim::WorldView, id: u32) -> serde_json::Value {
    let unit = view.units.iter().find(|unit| unit.unit_id == id).unwrap();
    serde_json::json!({"content":unit.content_id,"owner":unit.owner_slot,"x_bits":unit.pos.x.to_bits(),"y_bits":unit.pos.y.to_bits()})
}
fn physical_decisions(
    view: &turts_sim::WorldView,
    commands: &[EmittedCommand],
) -> Vec<serde_json::Value> {
    commands.iter().map(|command|{
        let target=match &command.order.target {
            BotTarget::Unit(id)=>serde_json::json!({"unit":physical_unit(view,*id)}),
            BotTarget::Node(id)=>{let node=view.nodes.iter().find(|node|node.id.0==*id).unwrap();serde_json::json!({"node":node.content_id,"x_bits":node.pos.x.to_bits(),"y_bits":node.pos.y.to_bits()})},
            BotTarget::Point(point)=>serde_json::json!({"point":[point.x.to_bits(),point.y.to_bits()]}),
            BotTarget::ContentAtPoint{content,point}=>serde_json::json!({"content":content,"point":[point.x.to_bits(),point.y.to_bits()]}),
            BotTarget::Content(content)=>serde_json::json!({"content":content}),
            BotTarget::None=>serde_json::Value::Null,
            BotTarget::Job(id)=>serde_json::json!({"job":id}),
            BotTarget::TerrainWork{tool,cells,target_elevation}=>serde_json::json!({"tool":tool,"cells":cells,"target_elevation":target_elevation}),
        };
        // Keep emitted command and actor order. Only opaque subject identifiers are normalized.
        serde_json::json!({"sequence":command.sequence,"controller":command.task.controller,"goal":command.task.goal,"order":command.order.content,"queue":command.order.queue,"group":command.order.group,"actors":command.units.iter().map(|id|physical_unit(view,*id)).collect::<Vec<_>>(),"target":target})
    }).collect()
}
#[test]
fn real_allocator_inversion_preserves_public_profile_physical_choices() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/stockyard");
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    let map = archive.maps().unwrap().remove(0).1;
    let mut bindings = Vec::new();
    let mut choices = Vec::new();
    for reversed in [false, true] {
        let mut map = map.clone();
        if reversed {
            map.placements.reverse();
        }
        let mut app = allocated_profile(&archive, map);
        let before = turts_sim::completed_world(app.world()).clone();
        bindings.push(
            before
                .units
                .iter()
                .map(|unit| {
                    (
                        (
                            unit.content_id.clone(),
                            unit.owner_slot,
                            unit.pos.x.to_bits(),
                            unit.pos.y.to_bits(),
                        ),
                        unit.unit_id,
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>(),
        );
        for _ in 0..6 {
            app.update();
            if !app.world().resource::<BotExecution>().generated.is_empty() {
                break;
            }
        }
        let commands = &app.world().resource::<BotExecution>().generated;
        assert!(
            !commands.is_empty(),
            "public profile must emit a real first decision"
        );
        choices.push(physical_decisions(&before, commands));
    }
    assert_eq!(
        bindings[0].keys().collect::<Vec<_>>(),
        bindings[1].keys().collect::<Vec<_>>()
    );
    assert!(
        bindings[0]
            .iter()
            .any(|(physical, id)| bindings[1][physical] != *id),
        "map reversal must change actual allocated unit identifiers"
    );
    assert_eq!(
        choices[0], choices[1],
        "actual ID allocation cannot change ordered physical/content choices"
    );
    // The authoritative map boundary refuses coincident footprints. The framework's
    // hypothetical exact-rank tie remains covered by the controller tie regression.
    let mut overlapping = map;
    let source = overlapping
        .placements
        .iter()
        .find(|unit| unit.owner_slot == 1 && unit.unit == "stockyard:barracks")
        .unwrap()
        .clone();
    overlapping.placements.push(source);
    let app = turts_sim::headless_app(20);
    let error = turts_sim::stage_package(
        app.world(),
        archive.content().unwrap(),
        turts_mod_api::SourceDef {
            file: "maps/coincident-source.ron".into(),
            value: overlapping,
        },
        20,
    )
    .expect_err("coincident sources must be refused before allocation");
    assert!(error.to_string().contains("overlap"), "{error}");
}

#[test]
fn ordinary_enemy_weapon_losses_restore_worker_and_supply_without_overlapping_paid_work() {
    use turts_net_protocol::{OrderEnvelope, OrderTarget, PlayerCommand, QueueMode, UnitId};
    use turts_sim::{AuditTrail, economy::events::EconomyEventKind};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/stockyard");
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    let mut catalog = archive.content().unwrap();
    // Keep optional expansion active without pre-queuing the worker recovery.
    // A pending opening worker already satisfies the recovery minimum, so the
    // controller must not submit a duplicate recovery task for that same role.
    let expansion = catalog
        .bots
        .get_mut(&ContentId::parse("stockyard:opponent").unwrap())
        .unwrap()
        .knowledge
        .opening
        .iter_mut()
        .find(|goal| goal.key == "expand_workers")
        .unwrap();
    expansion.key = "expand_ranged_fixture".into();
    expansion.action = turts_mod_api::BotGoalAction::EnsureUnits {
        role: "ranged".into(),
        count: 6,
        recipe: "ranged".into(),
    };
    let mut raider = catalog.units[&ContentId::parse("stockyard:soldier").unwrap()].clone();
    raider.id = ContentId::parse("stockyard:raider").unwrap();
    raider.health.as_mut().unwrap().max = 1_000_000;
    raider.weapon.as_mut().unwrap().damage = 10_000;
    raider.weapon.as_mut().unwrap().range = 128.0;
    raider.acquire = None;
    for order in catalog
        .orders
        .values_mut()
        .filter(|order| order.units.contains(&"stockyard:soldier".to_owned()))
    {
        order.units.push(raider.id.to_string());
    }
    let mut hold = catalog.orders[&ContentId::parse("stockyard:order_stop").unwrap()].clone();
    hold.id = "raider_hold".into();
    hold.behaviour = turts_mod_api::Behaviour::Hold;
    hold.fire = Some(turts_mod_api::FirePolicy::Never);
    hold.engage = Some(turts_mod_api::EngagePolicy::None);
    hold.units = vec![raider.id.to_string()];
    catalog
        .orders
        .insert(ContentId::parse("stockyard:raider_hold").unwrap(), hold);
    catalog.units.insert(raider.id.clone(), raider);
    let mut map = archive.maps().unwrap().remove(0).1;
    map.placements
        .iter_mut()
        .find(|unit| unit.owner_slot == 0 && unit.unit == "stockyard:soldier")
        .unwrap()
        .unit = "stockyard:raider".into();
    let mut extra = map
        .placements
        .iter()
        .find(|unit| unit.owner_slot == 1 && unit.unit == "stockyard:tower")
        .unwrap()
        .clone();
    extra.pos = turts_mod_api::WorldPos { x: 58., y: 36. };
    map.placements.push(extra);
    let mut app = allocated_catalog(
        catalog,
        map,
        archive.match_defs().unwrap()[0]
            .1
            .open_sites_per_slot
            .unwrap(),
    );
    let initial = turts_sim::completed_world(app.world()).clone();
    let worker = initial
        .units
        .iter()
        .find(|unit| unit.owner_slot == 1 && unit.content_id == "stockyard:worker")
        .unwrap()
        .unit_id;
    let mut victims = vec![worker];
    victims.extend(
        initial
            .units
            .iter()
            .filter(|unit| unit.owner_slot == 1 && unit.content_id == "stockyard:tower")
            .map(|unit| unit.unit_id),
    );
    assert_eq!(victims.len(), 3);
    let attacker = initial
        .units
        .iter()
        .find(|unit| unit.content_id == "stockyard:raider")
        .unwrap()
        .unit_id;
    let connection = app
        .world_mut()
        .query_filtered::<Entity, With<session::Session>>()
        .single(app.world())
        .unwrap();
    let directory = std::env::var_os("TURTS_BOT_EVIDENCE_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("turts-public-bot-host-{}", std::process::id()))
        });
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("ordinary-worker-provider-loss.jsonl");
    app.world_mut().resource_mut::<AuditTrail>().enable();
    let state = turts_sim::audit_state(app.world_mut());
    let sink = crate::economylog::EconomyLogSink::create(
        &path,
        app.world().resource::<AuditTrail>(),
        state,
    )
    .unwrap();
    app.insert_resource(sink);
    app.add_systems(
        FixedLast,
        crate::economylog::capture_completed_tick.after(session::ParticipantTraceComplete),
    );
    let attack = |app: &mut App, index: usize| {
        app.world_mut()
            .resource_mut::<session::StagedPlayerCommands>()
            .0
            .push_back(session::StagedPlayerCommand {
                connection,
                slot: SlotId(0),
                envelope: PlayerCommand {
                    seq: index as u32 + 1,
                    order: OrderEnvelope {
                        order: "stockyard:order_attack".into(),
                        units: vec![UnitId(attacker)],
                        target: OrderTarget::Unit(UnitId(victims[index])),
                        queue: QueueMode::Replace,
                        group: 0,
                    },
                },
            })
    };
    attack(&mut app, 0);
    let mut destroyed = 0;
    let mut hits = std::collections::BTreeSet::new();
    let mut recovery = BTreeMap::<String, usize>::new();
    let mut worker_absent = false;
    let mut supply_below_target = false;
    let mut restored = false;
    let mut loss_ticks = Vec::new();
    for _ in 0..2400 {
        let before = turts_sim::completed_world(app.world());
        let active_before = app.world().resource::<BotHost>().bots[0]
            .coordinator
            .pending()
            .into_iter()
            .filter(|pending| {
                pending.work.as_ref().is_some_and(|work| match work.kind {
                    turts_bot::WorkKind::Production => before.economy.queues.iter().any(|queue| {
                        queue.producer == work.unit
                            && queue.jobs.iter().any(|job| job.id == work.id)
                    }),
                    turts_bot::WorkKind::Construction => before
                        .construction
                        .sites
                        .get(&work.unit)
                        .is_some_and(|site| site.job.0 == work.id),
                    _ => false,
                })
            })
            .map(|pending| (pending.task, pending.request.unit))
            .collect::<std::collections::BTreeSet<_>>();
        app.update();
        let view = turts_sim::completed_world(app.world());
        for event in &turts_sim::committed_tick(app.world()).events {
            if let EconomyEventKind::Fired { weapon, target, .. } = event.kind
                && weapon == attacker
            {
                assert!(
                    victims.contains(&target),
                    "controlled ordinary attack hit unintended unit {target}"
                );
                hits.insert(target);
            }
        }
        for command in &app.world().resource::<BotExecution>().generated {
            if ["restore_beds", "recover_worker"].contains(&command.task.goal.as_str()) {
                *recovery.entry(command.task.goal.clone()).or_default() += 1;
                for unit in &command.units {
                    assert!(
                        !active_before.contains(&(command.task.clone(), *unit)),
                        "a paid recovery cannot be resubmitted while its exact prior COT work remains active"
                    );
                }
            }
        }
        let owned_workers = view
            .units
            .iter()
            .filter(|unit| unit.owner_slot == 1 && unit.content_id == "stockyard:worker")
            .count();
        worker_absent |= owned_workers == 0;
        let spare = view
            .operating
            .as_ref()
            .and_then(|operating| {
                operating
                    .supply
                    .iter()
                    .find(|row| row.slot == 1 && row.resource.to_string() == "stockyard:beds")
            })
            .map_or(0, |row| row.provided.saturating_sub(row.consumed));
        supply_below_target |= spare < 4;
        let pending = app.world().resource::<BotHost>().bots[0]
            .coordinator
            .pending();
        let mut task_members = std::collections::BTreeSet::new();
        let mut works = std::collections::BTreeSet::new();
        for commitment in pending {
            assert!(
                task_members.insert((commitment.task.clone(), commitment.request.unit)),
                "duplicate task allocation for one actor"
            );
            if let Some(work) = commitment.work {
                assert!(
                    works.insert(work),
                    "the same authoritative COT work cannot be counted twice"
                );
            }
        }
        if destroyed < victims.len()
            && !view
                .units
                .iter()
                .any(|unit| unit.unit_id == victims[destroyed])
        {
            loss_ticks.push(view.tick);
            destroyed += 1;
            if destroyed < victims.len() {
                attack(&mut app, destroyed);
            } else {
                app.world_mut()
                    .resource_mut::<session::StagedPlayerCommands>()
                    .0
                    .push_back(session::StagedPlayerCommand {
                        connection,
                        slot: SlotId(0),
                        envelope: PlayerCommand {
                            seq: 4,
                            order: OrderEnvelope {
                                order: "stockyard:raider_hold".into(),
                                units: vec![UnitId(attacker)],
                                target: OrderTarget::None,
                                queue: QueueMode::Replace,
                                group: 0,
                            },
                        },
                    });
            }
        }
        let view = turts_sim::completed_world(app.world());
        if destroyed == 3
            && worker_absent
            && supply_below_target
            && owned_workers >= 1
            && spare >= 4
            && recovery
                .get("recover_worker")
                .is_some_and(|count| *count > 0)
            && recovery.get("restore_beds").is_some_and(|count| *count > 0)
        {
            assert!(view.units.iter().any(|unit| unit.owner_slot == 1
                && unit.content_id == "stockyard:worker"
                && unit.unit_id != worker));
            assert!(view.units.iter().any(|unit| unit.owner_slot == 1
                && unit.content_id == "stockyard:tower"
                && !victims.contains(&unit.unit_id)));
            assert!(
                view.units
                    .iter()
                    .filter(|unit| unit.owner_slot == 1 && unit.content_id == "stockyard:soldier")
                    .count()
                    < 6,
                "optional opening ranged expansion is still unfinished when recovery succeeds"
            );
            restored = true;
            break;
        }
    }
    assert!(
        restored,
        "ordinary losses did not trigger both recoveries: destroyed{destroyed} worker_absent{worker_absent} supply_short{supply_below_target} recovery{recovery:?}"
    );
    assert_eq!(
        hits.len(),
        3,
        "every lost unit must have a real ordinary enemy shot witness"
    );
    assert!(
        app.world()
            .resource::<crate::economylog::EconomyLogSink>()
            .error
            .is_none()
    );
    drop(app);
    let records = turts_audit::read_jsonl_file(&path).unwrap();
    turts_audit::validate_records(&records).unwrap();
    println!(
        "BF4_RECOVERY {}",
        serde_json::json!({"evidence":path,"ordinary_enemy_loss_ticks":loss_ticks,"recovery_submissions":recovery,"inflight_paid_duplicates":0,"optional_opening_still_pending":true})
    );
}

/// Holdfast on the real server path. Slot 0 is a claimed human slot that never acts. Slot 1 is
/// the Holdfast bot. The map has fog and the two castles are 92 units apart with sight 26, so
/// the bot has no sight of the player at tick 0.
fn holdfast_idle_player(search_starts: bool) -> App {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    live_archive_edited(&archive, "holdfast:opponent", |bot| {
        for rule in &mut bot.knowledge.squads {
            rule.search_starts = search_starts;
        }
    })
}

/// Every unit row that the bot can read must lie in its own sight. The reach is the largest sight
/// radius of an own unit, plus two cells for the grid. A unit of the player 92 units away fails it.
pub(super) fn assert_no_hidden_unit_in_observation(app: &App, tick: u32) {
    let host = app.world().resource::<BotHost>();
    let Some(lease) = host.bots[0].lease.as_ref() else {
        return;
    };
    let basis = lease.basis();
    let reaches: Vec<(WorldPos, f32)> = basis
        .units
        .iter()
        .filter(|own| own.own.is_some())
        .map(|own| {
            let vision = basis
                .catalog
                .units
                .get(&own.content)
                .and_then(|def| def.vision)
                .map_or(0.0, |vision| vision.radius);
            (own.position, vision + 4.0)
        })
        .collect();
    for row in basis.units.iter().filter(|row| row.own.is_none()) {
        let seen = reaches.iter().any(|(at, radius)| {
            (at.x - row.position.x).hypot(at.y - row.position.y) <= radius + row.radius
        });
        assert!(
            seen,
            "tick {tick}: the bot observes unit {} of slot {} at ({}, {}) outside the sight of its units",
            row.unit, row.owner_slot, row.position.x, row.position.y
        );
    }
}

struct HoldfastRun {
    first_shot: Option<u32>,
    end: Option<u32>,
    outcomes: Vec<Option<turts_sim::outcome::SlotOutcome>>,
    enemy_rows_seen: usize,
    diagnostic: Option<String>,
}
/// Run the match for at most `limit` ticks. Each tick, no observed unit may lie outside the sight
/// of the bot (`assert_no_hidden_unit_in_observation`).
fn play_holdfast(search_starts: bool, limit: u32) -> HoldfastRun {
    use turts_sim::economy::events::EconomyEventKind;
    let mut app = holdfast_idle_player(search_starts);
    let mut run = HoldfastRun {
        first_shot: None,
        end: None,
        outcomes: vec![],
        enemy_rows_seen: 0,
        diagnostic: None,
    };
    for _ in 0..limit {
        app.update();
        let view = turts_sim::completed_world(app.world());
        assert_no_hidden_unit_in_observation(&app, view.tick);
        if let Some(lease) = app.world().resource::<BotHost>().bots[0].lease.as_ref() {
            run.enemy_rows_seen += lease
                .basis()
                .units
                .iter()
                .filter(|row| row.own.is_none())
                .count();
        }
        if run.first_shot.is_none()
            && turts_sim::committed_tick(app.world())
                .events
                .iter()
                .any(|event| {
                    event.owner_slot == 1 && matches!(event.kind, EconomyEventKind::Fired { .. })
                })
        {
            run.first_shot = Some(view.tick);
        }
        if let Some(tick) = view
            .match_outcomes
            .as_ref()
            .and_then(|outcomes| outcomes.end_tick)
        {
            run.end = Some(tick);
            break;
        }
    }
    let view = turts_sim::completed_world(app.world());
    run.outcomes = view
        .match_outcomes
        .as_ref()
        .map_or_else(Vec::new, |outcomes| outcomes.slots.clone());
    run.diagnostic = app.world().resource::<BotHost>().bots[0]
        .last_diagnostic
        .clone();
    assert!(app.world().resource::<BotExecution>().error.is_none());
    run
}

/// Red without the squad search (see the control test below): with fog and no initial sight of
/// the enemy the army never leaves home. Green with it: the army reaches the enemy start, attacks,
/// and slot 0 is defeated. The same seed gives the same ticks two times.
#[test]
fn holdfast_bot_finds_a_player_under_fog_by_the_start_locations_and_wins() {
    let run = play_holdfast(true, 16_000);
    eprintln!(
        "holdfast search: first shot {:?}, end {:?}, outcomes {:?}",
        run.first_shot, run.end, run.outcomes
    );
    assert!(
        run.end.is_some(),
        "the match must end: {:?}",
        run.diagnostic
    );
    assert_eq!(
        run.outcomes[0].map(|o| o.outcome),
        Some(turts_sim::outcome::Outcome::Defeat)
    );
    assert_eq!(
        run.outcomes[1].map(|o| o.outcome),
        Some(turts_sim::outcome::Outcome::Victory)
    );
    assert!(
        run.enemy_rows_seen > 0,
        "the bot must see the player once its army arrives"
    );
    let again = play_holdfast(true, 16_000);
    assert_eq!((again.first_shot, again.end), (run.first_shot, run.end));
}

/// The control of the test above: the same package and map with `search_starts: false` in
/// both squad rules. It cannot find the player, so it never fires and the match runs on.
#[test]
fn without_the_search_the_same_bot_never_finds_a_player_it_cannot_see() {
    let run = play_holdfast(false, 16_000);
    assert_eq!((run.first_shot, run.end), (None, None));
    assert_eq!(run.enemy_rows_seen, 0);
}

/// The tick at which a Holdfast match of the bot against an idle player ends, for one seed of the
/// bot. `vary` false removes the variation of the profile.
fn holdfast_end_tick(seed: u64, vary: bool) -> Option<u32> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    let mut app = live_archive_seeded(&archive, "holdfast:opponent", seed, |bot| {
        // The package holdfast declares a variation. `vary` false removes it (the default
        // value); `vary` true writes the one of the guide.
        bot.variation = if vary {
            turts_mod_api::BotVariation {
                start_delay_ms: 6000,
                squad_size_percent: 20,
                choose_ties: true,
            }
        } else {
            turts_mod_api::BotVariation::default()
        };
    });
    for _ in 0..40_000 {
        app.update();
        if let Some(tick) = turts_sim::completed_world(app.world())
            .match_outcomes
            .as_ref()
            .and_then(|outcomes| outcomes.end_tick)
        {
            return Some(tick);
        }
    }
    None
}

/// The seed of a bot with a `variation` makes a different match, the same seed makes the same
/// match, and a profile with no variation ignores the seed. Red when the controllers do not read
/// the seed (every seed gives one end tick), when the draw is not a function of the seed (the
/// same seed gives two end ticks), or when the default reads the seed (the second case).
#[test]
fn holdfast_variation_changes_the_match_by_seed_and_repeats_for_a_seed() {
    let ends: Vec<Option<u32>> = [1, 2, 3, 4]
        .map(|seed| holdfast_end_tick(seed, true))
        .into();
    eprintln!("holdfast end ticks with variation, seeds 1 to 4: {ends:?}");
    assert!(
        ends.iter().all(Option::is_some),
        "every match ends: {ends:?}"
    );
    let distinct: std::collections::BTreeSet<_> = ends.iter().collect();
    assert!(
        distinct.len() >= 3,
        "at least 3 different end ticks: {ends:?}"
    );
    assert_eq!(
        holdfast_end_tick(1, true),
        ends[0],
        "the same seed, the same match"
    );
    let plain = [holdfast_end_tick(1, false), holdfast_end_tick(2, false)];
    assert!(plain[0].is_some());
    assert_eq!(plain[0], plain[1], "no variation: the seed changes nothing");
}

/// The files of `mods/holdfast`, read from disk, for a test that changes the map.
fn holdfast_files() -> std::collections::BTreeMap<String, Vec<u8>> {
    fn visit(
        root: &std::path::Path,
        path: &std::path::Path,
        files: &mut std::collections::BTreeMap<String, Vec<u8>>,
    ) {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(root, &path, files)
            } else {
                let key = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned();
                files.insert(key, std::fs::read(&path).unwrap());
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
    let mut files = std::collections::BTreeMap::new();
    visit(&root, &root, &mut files);
    files
}

/// Holdfast with a map that the test changes: the three timber stands near the castle of slot 1
/// hold 30 each, a stand of 3000 stands at (72, 48) outside the sight of the castle, and a
/// crossbowman of slot 1 stands at (83, 48), so the slot sees the far stand once. A villager of
/// the player (slot 0) at (66, 48) takes wood from the far stand for the whole match, so the live
/// amount falls under the amount that slot 1 saw. The player gives no other order. No other stand is
/// in the file than the two of slot 0 and these four.
fn holdfast_with_far_stand() -> App {
    let mut files = holdfast_files();
    let map = String::from_utf8(files["maps/field.ron"].clone()).unwrap();
    let from = map.find(" nodes: [").expect("the nodes list of the map");
    let to = map
        .find("], slot_economy")
        .expect("the end of the nodes list");
    let mut map = format!(
        "{} nodes: [\n (node: \"holdfast:trees\", pos: (x: 26.0, y: 41.0), remaining: 1500),\n \
         (node: \"holdfast:trees\", pos: (x: 26.0, y: 55.0), remaining: 1500),\n \
         (node: \"holdfast:trees\", pos: (x: 102.0, y: 41.0), remaining: 30),\n \
         (node: \"holdfast:trees\", pos: (x: 102.0, y: 55.0), remaining: 30),\n \
         (node: \"holdfast:trees\", pos: (x: 117.0, y: 68.0), remaining: 30),\n \
         (node: \"holdfast:trees\", pos: (x: 72.0, y: 48.0), remaining: 3000),\n {}",
        &map[..from],
        &map[to..]
    );
    let soldier =
        "(unit: \"holdfast:soldier\", owner_slot: 1, pos: (x: 107.0, y: 56.0), contents: [])";
    assert!(
        map.contains(soldier),
        "the crossbowman of slot 1 in the map"
    );
    map = map.replace(
        soldier,
        &format!(
            "{soldier},\n (unit: \"holdfast:soldier\", owner_slot: 1, pos: (x: 83.0, y: 48.0), contents: []),\n \
             (unit: \"holdfast:worker\", owner_slot: 0, pos: (x: 66.0, y: 48.0), contents: [])"
        ),
    );
    files.insert("maps/field.ron".into(), map.into_bytes());
    let archive =
        PackageArchive::parse(&turts_mod_runtime::pack::pack_files(&files).unwrap()).unwrap();
    live_archive_edited(&archive, "holdfast:opponent", |_| {})
}

/// The amounts that slot 1 saw for each node, in every phase of every tick so far. A remembered
/// row may carry one of these and nothing else: a number that the slot never saw is a leak.
type SeenAmounts = std::collections::BTreeMap<u32, std::collections::BTreeSet<u64>>;

fn record_seen_amounts(app: &App, seen: &mut SeenAmounts) {
    use turts_mod_api::ObservationPhase::{Completed, Start, Tactical};
    for phase in [Start, Tactical, Completed] {
        let Some(basis) = turts_sim::visibility::basis(app.world(), phase) else {
            continue;
        };
        for node in &turts_sim::completed_world(app.world()).nodes {
            if let Some(row) = basis.permitted_node(1, node.id.0) {
                seen.entry(node.id.0).or_default().insert(row.remaining);
            }
        }
    }
}

/// The fog audit of nodes, for the bot of slot 1 and one tick. Each node row that the bot reads
/// lies in the sight of its units; each remembered row carries an amount that the slot saw
/// (`SeenAmounts`) and names a node that it does not see now. Returns the number of remembered rows.
fn assert_node_rows_are_permitted(app: &App, tick: u32, seen: &SeenAmounts) -> usize {
    let host = app.world().resource::<BotHost>();
    let Some(lease) = host.bots[0].lease.as_ref() else {
        return 0;
    };
    let basis = lease.basis();
    let reaches: Vec<(WorldPos, f32)> = basis
        .units
        .iter()
        .filter(|own| own.own.is_some())
        .map(|own| {
            let vision = basis
                .catalog
                .units
                .get(&own.content)
                .and_then(|def| def.vision)
                .map_or(0.0, |vision| vision.radius);
            (own.position, vision + 4.0)
        })
        .collect();
    for row in &basis.nodes {
        assert!(
            reaches.iter().any(|(at, radius)| {
                (at.x - row.position.x).hypot(at.y - row.position.y) <= radius + row.radius
            }),
            "tick {tick}: the bot reads node {} at ({}, {}) outside the sight of its units",
            row.node,
            row.position.x,
            row.position.y
        );
    }
    let remembered = basis
        .knowledge
        .as_ref()
        .map_or(&[][..], |knowledge| knowledge.remembered_nodes.as_slice());
    for row in remembered {
        assert!(
            !basis.nodes.iter().any(|visible| visible.node == row.node),
            "tick {tick}: node {} is both in sight and remembered",
            row.node
        );
        assert!(
            seen.get(&row.node)
                .is_some_and(|amounts| amounts.contains(&row.remaining)),
            "tick {tick}: the remembered node {} holds {}, an amount that the slot never saw (saw {:?})",
            row.node,
            row.remaining,
            seen.get(&row.node)
        );
    }
    remembered.len()
}

/// The near stands of the bot run empty; it knows the far stand only from one earlier sight, and a
/// villager of the player takes wood from it unseen. The idle workers walk to it and gather. Each tick passes the node audit. Red when the controller
/// does not read the memory (the far stand keeps its 3000), when the engine refuses a gather order
/// or interrupts a cycle for a stand out of sight (the same), when the proposal check refuses a
/// node that is not in sight (NotObserved), and when a remembered row carries a live amount (the audit).
#[test]
fn holdfast_bot_goes_on_to_a_remembered_stand_when_the_near_stands_run_empty() {
    let mut app = holdfast_with_far_stand();
    let mut seen = SeenAmounts::new();
    let (mut near_empty, mut remembered_far, mut far_reached) = (None, None, None);
    let mut remembered_rows = 0;
    let soldier_id = turts_sim::completed_world(app.world())
        .units
        .iter()
        .find(|unit| unit.owner_slot == 1 && unit.pos.x == 83.0)
        .map(|unit| unit.unit_id)
        .expect("the crossbowman at (83, 48)");
    // The villager of the player at (66, 48) is ordered to gather at the far stand.
    let view = turts_sim::completed_world(app.world());
    let villager = view
        .units
        .iter()
        .find(|unit| unit.owner_slot == 0 && unit.pos.x == 66.0)
        .map(|unit| unit.unit_id)
        .expect("the villager of the player at (69, 48)");
    let far_node = view
        .nodes
        .iter()
        .find(|node| node.pos.x == 72.0)
        .unwrap()
        .id;
    turts_sim::apply_command(
        app.world_mut(),
        &turts_sim::Command {
            slot: turts_sim::SlotId(0),
            seq: 1,
            kind: turts_sim::CommandKind::Gather {
                unit_id: villager,
                node_id: far_node,
            },
        },
    )
    .outcome
    .expect("the gather order of the player");
    for step in 0..16_000 {
        if step == 60 {
            // The crossbowman has seen the far stand. It walks home (a scout that goes back).
            let soldier = soldier_id;
            turts_sim::apply_command(
                app.world_mut(),
                &turts_sim::Command {
                    slot: turts_sim::SlotId(1),
                    seq: 1,
                    kind: turts_sim::CommandKind::MoveTo {
                        unit_ids: vec![soldier],
                        target: turts_sim::Vec2::new(104.0, 48.0),
                    },
                },
            )
            .outcome
            .expect("the move of the crossbowman");
        }
        app.update();
        record_seen_amounts(&app, &mut seen);
        let view = turts_sim::completed_world(app.world());
        remembered_rows += assert_node_rows_are_permitted(&app, view.tick, &seen);
        let near: u64 = view
            .nodes
            .iter()
            .filter(|node| node.pos.x >= 100.0)
            .map(|node| node.remaining)
            .sum();
        if near_empty.is_none() && near == 0 {
            near_empty = Some(view.tick);
        }
        if remembered_far.is_none() && near_empty.is_some() {
            let host = app.world().resource::<BotHost>();
            let knowledge = host.bots[0]
                .lease
                .as_ref()
                .and_then(|lease| lease.basis().knowledge.clone());
            let row = knowledge
                .as_ref()
                .and_then(|k| k.remembered_nodes.iter().find(|n| n.position.x == 72.0));
            if let Some(row) = row {
                let live = view
                    .nodes
                    .iter()
                    .find(|n| n.pos.x == 72.0)
                    .unwrap()
                    .remaining;
                // A leak of the live amount would show: the live stand holds less than the slot saw.
                assert!(
                    live < row.remaining,
                    "live {live}, remembered {}",
                    row.remaining
                );
                remembered_far = Some(view.tick);
            }
        }
        if far_reached.is_none()
            && near_empty.is_some()
            && view.units.iter().any(|unit| {
                unit.owner_slot == 1
                    && unit.pos.distance(turts_sim::Vec2::new(72.0, 48.0)) < 3.5
                    && unit.unit_id != soldier_id
            })
        {
            far_reached = Some(view.tick);
            break;
        }
    }
    eprintln!(
        "far stand: near stands empty at {near_empty:?}, far stand remembered at {remembered_far:?}, \
         first worker of slot 1 at it {far_reached:?}, remembered rows read {remembered_rows}"
    );
    assert!(near_empty.is_some(), "the near stands run empty");
    assert!(
        remembered_far.is_some(),
        "the bot remembers the far stand (the crossbowman saw it once)"
    );
    assert!(
        far_reached.is_some(),
        "an idle worker goes on to the remembered stand"
    );
}
