//! Real public-package commands, plus independent coherent-tamper counterexamples.
use turts_audit::{EconomyLogRecord, validate_records};
use turts_mod_api::*;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{
    AuditState, AuditTrail, Command, CommandKind, CommandQueue, EconomyEventKind, OrderTargetSim,
    QueueMode, SlotId,
};
fn id(local: &str) -> ContentId {
    ContentId::parse(&format!("quarry:{local}")).unwrap()
}
fn rect() -> TerrainRect {
    TerrainRect {
        min: TerrainCell { x: 3, y: 1 },
        max: TerrainCell { x: 4, y: 2 },
    }
}
struct Fixture {
    app: bevy_app::App,
    unit: u32,
    seq: u32,
}
impl Fixture {
    fn new(reverse: bool) -> Self {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/quarry");
        let archive = PackageArchive::parse(&pack_dir(&path).unwrap()).unwrap();
        let catalog = archive.content().unwrap();
        let (file, mut map) = archive.maps().unwrap().remove(0);
        map.visibility = None; // Economic-step replay is independent of the separate sight model.
        // Small public map normalization avoids retaining repeated 768-column snapshots.
        // Definitions still come from the real packaged mod and pass its runtime validator.
        map.size = MapSize { x: 8.0, y: 8.0 };
        let mut chosen = std::collections::BTreeSet::new();
        map.placements.retain(|row| {
            row.owner_slot == 0
                && (row.unit == id("walker").to_string() || row.unit == id("depot").to_string())
                && chosen.insert(row.unit.clone())
        });
        for placement in &mut map.placements {
            placement.pos = if placement.unit == id("walker").to_string() {
                WorldPos { x: 1.5, y: 1.5 }
            } else {
                WorldPos { x: 1.5, y: 3.5 }
            };
        }
        let terrain = map.terrain.as_mut().unwrap();
        terrain.columns = 8;
        terrain.rows = 8;
        terrain.initial_heights.clear();
        let TerrainGenerationDef::Version1 { bands } = &mut terrain.generation;
        bands.last_mut().unwrap().top = 0;
        if reverse {
            map.placements.reverse();
        }
        let resolved = turts_mod_runtime::terrain::validate_terrain_map(
            &PackageId("quarry".into()),
            &file,
            &map,
            &catalog,
        )
        .unwrap();
        let mut app = turts_sim::headless_app(20);
        let staged = turts_sim::stage_package_with_terrain(
            app.world(),
            catalog,
            SourceDef { file, value: map },
            20,
            id("field"),
            resolved,
            Some(turts_sim::terrain::PrivateTerrainSeed::new(17)),
        )
        .unwrap();
        turts_sim::install_package(app.world_mut(), staged);
        turts_sim::visibility::initialize_context(app.world_mut(), 91, &[0, 1]).unwrap();
        app.update();
        let unit = turts_sim::audit_state(app.world_mut())
            .raw_units
            .iter()
            .find(|unit| unit.owner_slot == 0 && unit.pos == WorldPos { x: 1.5, y: 1.5 })
            .unwrap()
            .unit_id;
        app.world_mut().resource_mut::<AuditTrail>().enable();
        Self { app, unit, seq: 0 }
    }
    fn work(&mut self, tool: &str, elevation: i32) {
        self.order(
            "order_work",
            OrderTargetSim::TerrainWork {
                tool: id(tool),
                cells: rect(),
                target_elevation: elevation,
            },
            QueueMode::Replace,
        );
    }
    fn order(&mut self, local: &str, target: OrderTargetSim, queue: QueueMode) {
        let state = turts_sim::audit_state(self.app.world_mut());
        let policy = state
            .catalog
            .as_ref()
            .unwrap()
            .order_definitions
            .iter()
            .find(|row| row.id == id(local))
            .unwrap();
        self.seq += 1;
        let command = Command {
            slot: SlotId(0),
            seq: self.seq,
            kind: CommandKind::Order(Box::new(turts_sim::OrderCommand {
                order: policy.id.clone(),
                behaviour: policy.behaviour,
                target_kind: policy.target,
                policy: Some(turts_sim::OrderPolicyAudit {
                    id: policy.id.clone(),
                    behaviour: policy.behaviour,
                    target: policy.target,
                    fire: policy.fire,
                    engage: policy.engage,
                    units: policy.units.clone(),
                    queue_depth: policy.queue_depth,
                    unit_capabilities: policy.unit_capabilities.clone(),
                }),
                units: vec![self.unit],
                target,
                queue,
                group: 0,
                allowed_units: policy.units.clone(),
                queue_depth: policy.queue_depth,
            })),
        };
        self.app
            .world_mut()
            .resource_mut::<CommandQueue>()
            .0
            .push_back(command);
    }
    fn tick(&mut self, records: &mut Vec<EconomyLogRecord>, count: u32) {
        for _ in 0..count {
            self.app.update();
            let mut trail = self.app.world_mut().resource_mut::<AuditTrail>();
            records.extend(
                trail
                    .drain_commands()
                    .into_iter()
                    .map(EconomyLogRecord::CommandBoundary),
            );
            records.extend(
                trail
                    .drain_operations()
                    .into_iter()
                    .map(EconomyLogRecord::Operation),
            );
            records.extend(
                trail
                    .drain_ticks()
                    .into_iter()
                    .map(EconomyLogRecord::from_tick),
            );
        }
    }
}
fn captured(reverse: bool) -> (Vec<EconomyLogRecord>, u32) {
    let mut fixture = Fixture::new(reverse);
    let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
        fixture.app.world_mut(),
    ))];
    for (tool, height, ticks) in [
        ("spade", -1, 35),
        ("backfill", 0, 15),
        ("spade", -1, 35),
        ("backfill", 0, 15),
    ] {
        fixture.work(tool, height);
        fixture.tick(&mut records, ticks);
    }
    (records, fixture.unit)
}
fn save(name: &str, records: &[EconomyLogRecord]) {
    if let Some(root) = std::env::var_os("TURTS_TERRAIN_AUDIT_OUT") {
        let root = std::path::PathBuf::from(root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join(format!("{name}.jsonl")),
            records
                .iter()
                .map(|record| serde_json::to_string(record).unwrap() + "\n")
                .collect::<String>(),
        )
        .unwrap();
    }
}
fn states(record: &mut EconomyLogRecord, change: &mut impl FnMut(&mut AuditState)) {
    match record {
        EconomyLogRecord::Initial(state) => change(state),
        EconomyLogRecord::CommandBoundary(command) => {
            change(&mut command.before);
            change(&mut command.after);
        }
        EconomyLogRecord::Operation(operation) => {
            change(&mut operation.before);
            change(&mut operation.after);
        }
        EconomyLogRecord::Tick { before, state, .. } => {
            change(before);
            change(state);
        }
        _ => {}
    }
}
fn final_state(records: &[EconomyLogRecord]) -> &AuditState {
    records
        .iter()
        .rev()
        .find_map(|record| {
            if let EconomyLogRecord::Tick { state, .. } = record {
                Some(state)
            } else {
                None
            }
        })
        .unwrap()
}
#[test]
fn actual_package_terrain_steps_conserve_resources_depletion_and_failed_fill() {
    let (records, unit) = captured(false);
    save("ordinary-dig-fill-noyield-failed-fill", &records);
    validate_records(&records).unwrap_or_else(|error| panic!("terrain stream: {error}"));
    let steps = records
        .iter()
        .filter_map(|record| {
            if let EconomyLogRecord::Operation(operation) = record {
                Some(&operation.events)
            } else {
                None
            }
        })
        .flatten()
        .filter(|event| matches!(event.kind, EconomyEventKind::TerrainStepCommitted { .. }))
        .count();
    assert_eq!(steps, 3);
    let final_state = final_state(&records);
    let column = final_state
        .raw_terrain
        .as_ref()
        .unwrap()
        .columns_state
        .iter()
        .find(|column| column.cell == rect().min)
        .unwrap();
    assert_eq!(
        (
            column.initial_surface,
            column.natural_top,
            column.surface,
            column.revision
        ),
        (0, -1, -1, 3)
    );
    assert!(column.placed.is_empty());
    let soil = final_state
        .economy
        .inventories
        .iter()
        .find(|inventory| inventory.unit == unit)
        .unwrap()
        .items
        .iter()
        .find(|item| item.resource == id("soil"))
        .map_or(0, |item| item.on_hand);
    assert_eq!(soil, 0);
}
/// The real stream with one coherent forgery in every state (the same in the whole log): kind 0 one soil more
/// in the inventory of the worker and one more in each yield, kind 1 a depletion cursor two prisms lower, kind 2
/// a revision that is one too high.
fn coherent_forgery(records: &[EconomyLogRecord], unit: u32, kind: u32) -> Vec<EconomyLogRecord> {
    let mut tampered = records.to_vec();
    for record in &mut tampered {
        states(record, &mut |state| {
            let raw = state.raw_terrain.as_mut().unwrap();
            let index = raw
                .columns_state
                .iter()
                .position(|column| column.cell == rect().min)
                .unwrap();
            let column = raw.columns_state.column_mut(index);
            if column.revision == 0 {
                return;
            }
            match kind {
                0 => {
                    if let Some(item) = state
                        .economy
                        .inventories
                        .iter_mut()
                        .find(|inventory| inventory.unit == unit)
                        .unwrap()
                        .items
                        .iter_mut()
                        .find(|item| item.resource == id("soil"))
                    {
                        item.on_hand += 1;
                    }
                }
                1 => {
                    column.natural_top = -2;
                    column.natural = column
                        .natural
                        .iter()
                        .filter_map(|run| {
                            let top = run.top.min(-2);
                            (top > run.bottom).then(|| turts_sim::terrain::TerrainIntervalAudit {
                                bottom: run.bottom,
                                top,
                                material: run.material.clone(),
                            })
                        })
                        .collect();
                    if let Some(first) = column.placed.first_mut() {
                        first.bottom = -2;
                    } else {
                        column
                            .placed
                            .push(turts_sim::terrain::TerrainIntervalAudit {
                                bottom: -2,
                                top: column.surface,
                                material: id("soil_layer"),
                            });
                    }
                }
                _ => {
                    column.revision += 1;
                    for work in &mut raw.work {
                        if work.unit == unit
                            && work.source_revision.is_some_and(|revision| revision > 0)
                        {
                            work.source_revision = work
                                .source_revision
                                .and_then(|revision| revision.checked_add(1));
                        }
                    }
                }
            }
        });
        let change_events = |events: &mut Vec<turts_sim::EconomyEvent>| {
            if kind == 0 {
                for event in events {
                    if let EconomyEventKind::TerrainStepCommitted {
                        placed: false,
                        outputs,
                        ..
                    } = &mut event.kind
                    {
                        for output in outputs {
                            output.amount += 1;
                        }
                    }
                }
            }
        };
        match record {
            EconomyLogRecord::Operation(operation) => change_events(&mut operation.events),
            EconomyLogRecord::Tick { events, .. } => change_events(events),
            _ => {}
        }
        states(record, &mut |state| {
            change_events(&mut state.pending_events)
        });
    }
    tampered
}
#[test]
fn coherent_terrain_account_yield_depletion_and_revision_tampering_is_rejected() {
    let (records, unit) = captured(false);
    validate_records(&records).expect("counterexamples must start from a certified real stream");
    for kind in 0..3 {
        let tampered = coherent_forgery(&records, unit, kind);
        let error = validate_records(&tampered)
            .expect_err("coherent terrain forgery must fail independent math");
        assert!(error.contains("terrain"), "wrong rejection: {error}");
    }
}
#[test]
fn same_seed_command_tape_and_real_allocator_inversion_preserve_physical_edits() {
    let (first, first_id) = captured(false);
    let (again, _) = captured(false);
    let (inverted, inverted_id) = captured(true);
    assert_ne!(first_id, inverted_id);
    assert_eq!(
        serde_json::to_value(&first).unwrap(),
        serde_json::to_value(&again).unwrap(),
        "same private seed and ordinary tape reproduce every capture"
    );
    validate_records(&first).unwrap();
    validate_records(&inverted).unwrap();
    let physical = |records: &[EconomyLogRecord]| {
        records.iter().filter_map(|record|if let EconomyLogRecord::Tick{state,..}=record{
        Some(serde_json::json!({"columns":state.raw_terrain.as_ref().unwrap().columns_state,"inventories":state.economy.inventories.iter().map(|inventory|{
            let actor=state.raw_units.iter().find(|unit|unit.unit_id==inventory.unit).unwrap();serde_json::json!({"slot":actor.owner_slot,"position":actor.pos,"items":inventory.items})
        }).collect::<Vec<_>>()}))
    }else{None}).map(|mut value|{value["inventories"].as_array_mut().unwrap().sort_by_key(|row|serde_json::to_string(row).unwrap());value}).collect::<Vec<_>>()
    };
    assert_eq!(physical(&first), physical(&inverted));
    save("real-allocator-inverted", &inverted);
}

#[test]
fn actual_append_unload_preserves_partial_work_and_carry_in_recorded_stream() {
    let mut fixture = Fixture::new(false);
    let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
        fixture.app.world_mut(),
    ))];
    fixture.work("spade", -2);
    fixture.tick(&mut records, 41);
    let before = turts_sim::audit_state(fixture.app.world_mut());
    let work = before
        .raw_terrain
        .as_ref()
        .unwrap()
        .work
        .iter()
        .find(|row| row.unit == fixture.unit)
        .unwrap()
        .clone();
    assert!(work.done > 0 && work.carry > 0);
    let depot = before
        .raw_units
        .iter()
        .find(|unit| unit.pos == WorldPos { x: 1.5, y: 3.5 })
        .unwrap()
        .unit_id;
    fixture.order(
        "order_unload",
        OrderTargetSim::Unit(depot),
        QueueMode::Append,
    );
    fixture.tick(&mut records, 3);
    let paused = turts_sim::audit_state(fixture.app.world_mut());
    assert_eq!(
        paused
            .raw_terrain
            .as_ref()
            .unwrap()
            .work
            .iter()
            .find(|row| row.unit == fixture.unit),
        Some(&work)
    );
    assert!(
        !paused
            .raw_terrain
            .as_ref()
            .unwrap()
            .cargo_carries
            .is_empty()
    );
    fixture.tick(&mut records, 35);
    save("append-unload-preserves-partial-work", &records);
    validate_records(&records).unwrap_or_else(|error| panic!("unload stream: {error}"));
    let final_state = final_state(&records);
    assert!(final_state.raw_terrain.as_ref().unwrap().paused.is_empty());
    let column = final_state
        .raw_terrain
        .as_ref()
        .unwrap()
        .columns_state
        .iter()
        .find(|row| row.cell == rect().min)
        .unwrap();
    assert_eq!((column.surface, column.natural_top), (-2, -2));
}

#[test]
fn coherent_omitted_and_double_fractional_work_credit_are_rejected() {
    let mut fixture = Fixture::new(false);
    let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
        fixture.app.world_mut(),
    ))];
    fixture.work("spade", -1);
    fixture.tick(&mut records, 10);
    validate_records(&records).unwrap();
    for doubled in [false, true] {
        let mut tampered = records.clone();
        for record in &mut tampered {
            states(record, &mut |state| {
                for work in &mut state.raw_terrain.as_mut().unwrap().work {
                    if doubled {
                        let total = (work.done * 20 + work.carry) * 2;
                        work.done = total / 20;
                        work.carry = total % 20;
                    } else {
                        work.done = 0;
                        work.carry = 0;
                    }
                }
            });
        }
        let error =
            validate_records(&tampered).expect_err("a coherent work-rate forgery must be rejected");
        assert!(error.contains("terrain"), "wrong refusal: {error}");
    }
}

#[test]
fn identical_explicit_replace_discards_uncommitted_fraction_without_repeating_yield() {
    let mut fixture = Fixture::new(false);
    let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
        fixture.app.world_mut(),
    ))];
    fixture.work("spade", -2);
    fixture.tick(&mut records, 41);
    fixture.work("spade", -2);
    fixture.tick(&mut records, 30);
    validate_records(&records).unwrap();
    let final_state = final_state(&records);
    let column = final_state
        .raw_terrain
        .as_ref()
        .unwrap()
        .columns_state
        .iter()
        .find(|row| row.cell == rect().min)
        .unwrap();
    assert_eq!(
        (column.surface, column.natural_top, column.revision),
        (-2, -2, 2)
    );
}

#[test]
fn ordinary_disable_enable_preserves_partial_terrain_work_and_fractional_rate() {
    let mut fixture = Fixture::new(false);
    let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
        fixture.app.world_mut(),
    ))];
    fixture.work("spade", -1);
    fixture.tick(&mut records, 10);
    let before = turts_sim::audit_state(fixture.app.world_mut())
        .raw_terrain
        .clone()
        .unwrap()
        .work
        .into_iter()
        .find(|work| work.unit == fixture.unit)
        .unwrap();
    assert!(before.done > 0 && before.carry > 0);
    fixture.order("order_pause", OrderTargetSim::None, QueueMode::Replace);
    fixture.tick(&mut records, 5);
    let paused = turts_sim::audit_state(fixture.app.world_mut());
    assert!(paused.disabled.contains(&fixture.unit));
    let work = paused
        .raw_terrain
        .as_ref()
        .unwrap()
        .work
        .iter()
        .find(|work| work.unit == fixture.unit)
        .unwrap();
    assert_eq!((work.done, work.carry), (before.done, before.carry));
    fixture.order("order_resume", OrderTargetSim::None, QueueMode::Replace);
    fixture.tick(&mut records, 20);
    save("ordinary-disabled-enabled-worker", &records);
    validate_records(&records).unwrap();
    let state = final_state(&records);
    assert!(!state.disabled.contains(&fixture.unit));
    let column = state
        .raw_terrain
        .as_ref()
        .unwrap()
        .columns_state
        .iter()
        .find(|column| column.cell == rect().min)
        .unwrap();
    assert_eq!((column.surface, column.revision), (-1, 1));
}

#[test]
fn disabled_explicit_unload_retains_both_fractional_clocks_and_saved_work() {
    let mut fixture = Fixture::new(false);
    let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
        fixture.app.world_mut(),
    ))];
    fixture.work("spade", -2);
    fixture.tick(&mut records, 41);
    let initial = turts_sim::audit_state(fixture.app.world_mut());
    let work = initial
        .raw_terrain
        .as_ref()
        .unwrap()
        .work
        .iter()
        .find(|row| row.unit == fixture.unit)
        .unwrap()
        .clone();
    let depot = initial
        .raw_units
        .iter()
        .find(|row| row.pos == WorldPos { x: 1.5, y: 3.5 })
        .unwrap()
        .unit_id;
    fixture.order(
        "order_unload",
        OrderTargetSim::Unit(depot),
        QueueMode::Append,
    );
    fixture.tick(&mut records, 1);
    let active = turts_sim::audit_state(fixture.app.world_mut());
    let carry = active.raw_terrain.as_ref().unwrap().cargo_carries.clone();
    assert!(
        carry
            .iter()
            .any(|(unit, carry)| *unit == fixture.unit && *carry > 0)
    );
    fixture.order("order_pause", OrderTargetSim::None, QueueMode::Replace);
    fixture.tick(&mut records, 5);
    let paused = turts_sim::audit_state(fixture.app.world_mut());
    assert!(paused.disabled.contains(&fixture.unit));
    assert_eq!(paused.raw_terrain.as_ref().unwrap().cargo_carries, carry);
    assert_eq!(
        paused
            .raw_terrain
            .as_ref()
            .unwrap()
            .work
            .iter()
            .find(|row| row.unit == fixture.unit),
        Some(&work)
    );
    assert_eq!(paused.raw_terrain.as_ref().unwrap().paused.len(), 1);
    fixture.order("order_resume", OrderTargetSim::None, QueueMode::Replace);
    fixture.tick(&mut records, 35);
    save("disabled-unload-both-clocks", &records);
    validate_records(&records).unwrap();
    assert!(
        final_state(&records)
            .raw_terrain
            .as_ref()
            .unwrap()
            .paused
            .is_empty()
    );
}

#[test]
fn renamed_balance_mod_uses_actual_two_cube_prisms_and_never_routes_yield_to_another_slot() {
    let package = "terrain_stockyard";
    let cid = |local: &str| ContentId::parse(&format!("{package}:{local}")).unwrap();
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/terrain_stockyard");
    let archive = PackageArchive::parse(&pack_dir(&path).unwrap()).unwrap();
    let catalog = archive.content().unwrap();
    let (file, mut map) = archive.maps().unwrap().remove(0);
    map.visibility = None;
    map.size = MapSize { x: 8.0, y: 8.0 };
    let actor = map
        .placements
        .iter()
        .find(|row| row.owner_slot == 0 && row.unit == cid("porter").to_string())
        .unwrap()
        .clone();
    map.placements = vec![Placement {
        pos: WorldPos { x: 1.5, y: 1.5 },
        ..actor
    }];
    let terrain = map.terrain.as_mut().unwrap();
    assert_eq!(
        (
            terrain.cell_width,
            terrain.elevation_step,
            terrain.length_scale
        ),
        (2000, 500, 1000)
    );
    terrain.columns = 4;
    terrain.rows = 4;
    terrain.initial_heights.clear();
    let TerrainGenerationDef::Version1 { bands } = &mut terrain.generation;
    bands.last_mut().unwrap().top = 0;
    let resolved = turts_mod_runtime::terrain::validate_terrain_map(
        &PackageId(package.into()),
        &file,
        &map,
        &catalog,
    )
    .unwrap();
    let mut app = turts_sim::headless_app(20);
    let staged = turts_sim::stage_package_with_terrain(
        app.world(),
        catalog,
        SourceDef { file, value: map },
        20,
        cid("field"),
        resolved,
        Some(turts_sim::terrain::PrivateTerrainSeed::new(17)),
    )
    .unwrap();
    turts_sim::install_package(app.world_mut(), staged);
    turts_sim::visibility::initialize_context(app.world_mut(), 91, &[0, 1]).unwrap();
    app.update();
    let unit = turts_sim::audit_state(app.world_mut()).raw_units[0].unit_id;
    app.world_mut().resource_mut::<AuditTrail>().enable();
    let mut fixture = Fixture { app, unit, seq: 0 };
    let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
        fixture.app.world_mut(),
    ))];
    let cell = TerrainCell { x: 1, y: 0 };
    for (seq, (tool, height, ticks)) in [
        ("scraper", -1, 220),
        ("leveler", 0, 90),
        ("scraper", -1, 220),
    ]
    .into_iter()
    .enumerate()
    {
        let state = turts_sim::audit_state(fixture.app.world_mut());
        let policy = state
            .catalog
            .as_ref()
            .unwrap()
            .order_definitions
            .iter()
            .find(|row| row.id == cid("order_work"))
            .unwrap();
        fixture
            .app
            .world_mut()
            .resource_mut::<CommandQueue>()
            .0
            .push_back(Command {
                slot: SlotId(0),
                seq: seq as u32 + 1,
                kind: CommandKind::Order(Box::new(turts_sim::OrderCommand {
                    order: policy.id.clone(),
                    behaviour: policy.behaviour,
                    target_kind: policy.target,
                    policy: Some(turts_sim::OrderPolicyAudit {
                        id: policy.id.clone(),
                        behaviour: policy.behaviour,
                        target: policy.target,
                        fire: policy.fire,
                        engage: policy.engage,
                        units: policy.units.clone(),
                        queue_depth: policy.queue_depth,
                        unit_capabilities: policy.unit_capabilities.clone(),
                    }),
                    units: vec![unit],
                    target: OrderTargetSim::TerrainWork {
                        tool: cid(tool),
                        cells: TerrainRect {
                            min: cell,
                            max: TerrainCell {
                                x: cell.x + 1,
                                y: cell.y + 1,
                            },
                        },
                        target_elevation: height,
                    },
                    queue: QueueMode::Replace,
                    group: 0,
                    allowed_units: policy.units.clone(),
                    queue_depth: policy.queue_depth,
                })),
            });
        fixture.tick(&mut records, ticks);
    }
    save("renamed-slot-balance-two-cube-prisms", &records);
    validate_records(&records).unwrap();
    let state = final_state(&records);
    let column = state
        .raw_terrain
        .as_ref()
        .unwrap()
        .columns_state
        .iter()
        .find(|column| column.cell == cell)
        .unwrap();
    assert_eq!(
        (column.surface, column.natural_top, column.revision),
        (-1, -1, 3)
    );
    assert_eq!(
        state
            .economy
            .balances
            .iter()
            .find(|row| row.slot == 0 && row.resource == cid("loam"))
            .unwrap()
            .on_hand,
        50
    );
    let mut redirected = records.clone();
    for record in &mut redirected {
        states(record, &mut |state| {
            let revision = state
                .raw_terrain
                .as_ref()
                .unwrap()
                .columns_state
                .iter()
                .find(|column| column.cell == cell)
                .unwrap()
                .revision;
            if revision > 0 {
                for row in &mut state.economy.balances {
                    if row.resource == cid("loam") {
                        if row.slot == 0 {
                            row.on_hand -= 2;
                        } else if row.slot == 1 {
                            row.on_hand += 2;
                        }
                    }
                }
            }
        });
        let redirect = |events: &mut Vec<turts_sim::EconomyEvent>| {
            for event in events {
                if let EconomyEventKind::TerrainStepCommitted {
                    placed: false,
                    outputs,
                    ..
                } = &mut event.kind
                {
                    for row in outputs {
                        row.source = turts_sim::economy::events::EventSource::Slot(1);
                    }
                }
            }
        };
        match record {
            EconomyLogRecord::Operation(operation) => redirect(&mut operation.events),
            EconomyLogRecord::Tick { events, .. } => redirect(events),
            _ => {}
        }
        states(record, &mut |state| redirect(&mut state.pending_events));
    }
    assert!(
        validate_records(&redirected)
            .unwrap_err()
            .contains("terrain step resource payload")
    );
}

/// What the sink of the host does with a log and what the validator thread reads back: each record leaves out
/// the columns that did not change (`TerrainElider`), goes through its text, and goes into a
/// `StreamValidator`. Returns the verdict and the text of the records after the first.
fn through_the_sink(records: &[EconomyLogRecord]) -> (Result<(), String>, String) {
    let EconomyLogRecord::Initial(initial) = &records[0] else {
        panic!("a log starts with Initial");
    };
    let mut elider = turts_audit::TerrainElider::new(initial);
    let mut validator = match turts_audit::StreamValidator::new(initial.clone()) {
        Ok(validator) => validator,
        Err(error) => return (Err(error), String::new()),
    };
    let mut text = String::new();
    for record in &records[1..] {
        let mut record = record.clone();
        elider.elide(&mut record);
        let line = serde_json::to_string(&record).unwrap();
        text.push_str(&line);
        text.push('\n');
        let record: EconomyLogRecord = serde_json::from_str(&line).unwrap();
        if let Err(error) = validator.push_owned(record) {
            return (Err(error), text);
        }
    }
    (validator.finish(), text)
}

/// Red when the stream does not run the terrain rules (the old stream refused a terrain log), when a record
/// that leaves its columns out is not given them back (the rules then see an empty map), or when the
/// list of changed columns does not carry a step (the next record would hold the old column).
#[test]
fn a_log_that_leaves_out_unchanged_columns_validates_and_is_much_smaller() {
    let (records, _) = captured(false);
    let whole: String = records
        .iter()
        .map(|record| serde_json::to_string(record).unwrap() + "\n")
        .collect();
    let (verdict, text) = through_the_sink(&records);
    verdict.unwrap_or_else(|error| panic!("the stream refused a valid log: {error}"));
    assert_eq!(text.matches("\"columns_state\"").count(), 0);
    assert!(
        text.matches("\"column_changes\"").count() >= 4,
        "the steps are not in the log as changed columns"
    );
    // The whole log has the columns in each state; the map of this test is small (64 columns).
    assert!(whole.matches("\"columns_state\"").count() > 100);
    assert!(
        text.len() * 2 < whole.len(),
        "the log is {} bytes, the whole one {}",
        text.len(),
        whole.len()
    );
}

/// The stream that reads a log with columns left out and the file audit of the whole log give one verdict on
/// the three coherent forgeries (red when a rule runs in one of them only, or when the columns are put back
/// wrong: a forged column would then pass).
#[test]
fn a_forged_log_gives_the_same_verdict_whole_and_through_the_sink() {
    let (records, unit) = captured(false);
    for kind in 0..3 {
        let tampered = coherent_forgery(&records, unit, kind);
        let whole = validate_records(&tampered).expect_err("the whole log must fail");
        let (streamed, _) = through_the_sink(&tampered);
        let streamed = streamed.expect_err("the stream must fail too");
        assert_eq!(whole, streamed, "kind {kind}");
    }
}

/// A list of changed columns names a place in the table. Red when a change that has no place is dropped (the
/// state would keep an old column) instead of leaving the state without columns.
#[test]
fn a_changed_column_that_has_no_place_in_the_table_is_refused() {
    let (records, _) = captured(false);
    let EconomyLogRecord::Initial(initial) = &records[0] else {
        panic!();
    };
    let mut elider = turts_audit::TerrainElider::new(initial);
    let mut validator = turts_audit::StreamValidator::new(initial.clone()).unwrap();
    let mut refused = false;
    for record in &records[1..] {
        let mut record = record.clone();
        elider.elide(&mut record);
        let mut text = serde_json::to_value(&record).unwrap();
        let changes = text["data"]["after"]["raw_terrain"].get_mut("column_changes");
        if record_is_operation(&record)
            && let Some(rows) = changes.and_then(|rows| rows.as_array_mut())
            && !rows.is_empty()
        {
            rows[0]["cell"]["x"] = serde_json::json!(1000);
            let forged: EconomyLogRecord = serde_json::from_value(text).unwrap();
            refused = validator.push_owned(forged).is_err();
            break;
        }
        let record: EconomyLogRecord = serde_json::from_value(text).unwrap();
        validator.push_owned(record).unwrap();
    }
    assert!(refused, "a column with no place was accepted");
}

fn record_is_operation(record: &EconomyLogRecord) -> bool {
    matches!(record, EconomyLogRecord::Operation(_))
}
