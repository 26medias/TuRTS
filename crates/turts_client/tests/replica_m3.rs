use std::{collections::BTreeMap, path::PathBuf, sync::OnceLock};

use bevy::platform::time::Instant;
use turts_client::{
    content::ClientContent,
    replica::{DeltaOutcome, Replica, ReplicaContext, SnapshotOutcome},
};
use turts_mod_api::{ContentId, Cost, CostSource};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_net_protocol::{
    BalanceState, BeltPieceRecord, EconomyChanges, EconomyState, ExtractorRecord, ExtractorStatus,
    Facing, HealthRecord, InserterRecord, InserterStage, InventoryPort, InventoryState, JobId,
    JobStage, JobState, NodeId, NodeState, Pos, QueueState, ResearchRecord, SlotId, Snapshot,
    UnitDelta, UnitId, UnitSnapshot, WeaponRecord, WeaponStatus, WorldDelta,
};

fn content() -> &'static ClientContent {
    static CONTENT: OnceLock<ClientContent> = OnceLock::new();
    CONTENT.get_or_init(|| {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/forge");
        let archive =
            PackageArchive::parse(&pack_dir(&base).expect("pack forge")).expect("parse forge");
        ClientContent::from_archives(&[archive]).expect("resolve forge")
    })
}
fn unit(id: u32, content_id: &str, owner: u8) -> UnitSnapshot {
    UnitSnapshot {
        unit_id: UnitId(id),
        content_id: content_id.into(),
        owner_slot: SlotId(owner),
        facing: Some(Facing::PosX),
        pos: Pos {
            x: id as f32,
            y: 0.0,
        },
        site: false,
    }
}
fn snapshot(tick: u32, units: Vec<UnitSnapshot>) -> Snapshot {
    Snapshot {
        tick,
        units,
        nodes: vec![],
        economy: EconomyState {
            balances: vec![],
            inventories: vec![],
            orders: vec![],
            queues: vec![],
        },
        belts: vec![],
        inserters: vec![],
        extractors: vec![],
        weapons: vec![],
        healths: vec![],
        research: vec![],
        unit_orders: Vec::new(),
        ..Default::default()
    }
}
fn delta(tick: u32, base_tick: u32) -> WorldDelta {
    WorldDelta {
        tick,
        base_tick,
        spawned: vec![],
        removed: vec![],
        positions: vec![],
        nodes: vec![],
        economy: EconomyChanges {
            balances: vec![],
            inventories: vec![],
            orders: vec![],
            queues: vec![],
        },
        belts: vec![],
        inserters: vec![],
        extractors: vec![],
        weapons: vec![],
        healths: vec![],
        research: vec![],
        unit_orders: Vec::new(),
        ..Default::default()
    }
}
fn replica_with_content(acquired: ClientContent, slot: u8) -> Replica {
    let mut result = Replica::new(20);
    result.set_context(ReplicaContext::new(acquired, slot));
    result
}

fn replica(slot: u8) -> Replica {
    replica_with_content(content().clone(), slot)
}
fn forge_machine_job(id: u64) -> JobState {
    JobState {
        id: JobId(id),
        recipe: "forge:make_shells".into(),
        stage: JobStage::Running,
        duration_ticks: 40,
        charged: vec![Cost {
            resource: "forge:ore".into(),
            amount: 2,
            source: CostSource::ProducerInventory,
        }],
        reserved: vec![],
    }
}
fn forge_machine_snapshot(jobs: Vec<JobState>) -> Snapshot {
    let mut initial = snapshot(10, vec![unit(1, "forge:press", 0)]);
    initial.economy.inventories.push(InventoryState {
        unit: UnitId(1),
        port: InventoryPort::Main,
        items: vec![BalanceState {
            resource: "forge:ore".into(),
            on_hand: 0,
            reserved: 0,
        }],
    });
    initial.economy.queues.push(QueueState {
        producer: UnitId(1),
        enabled: true,
        jobs,
    });
    initial
}
fn forge_research_job(id: u64) -> JobState {
    JobState {
        id: JobId(id),
        recipe: "forge:hardened_shells".into(),
        stage: JobStage::Running,
        duration_ticks: 200,
        charged: vec![Cost {
            resource: "forge:shell".into(),
            amount: 10,
            source: CostSource::ProducerInventory,
        }],
        reserved: vec![],
    }
}
fn forge_research_snapshot(jobs: Vec<JobState>) -> Snapshot {
    let mut initial = snapshot(10, vec![unit(7, "forge:lab", 0)]);
    initial.economy.inventories.push(InventoryState {
        unit: UnitId(7),
        port: InventoryPort::Main,
        items: vec![BalanceState {
            resource: "forge:shell".into(),
            on_hand: 0,
            reserved: 0,
        }],
    });
    initial.economy.queues.push(QueueState {
        producer: UnitId(7),
        enabled: true,
        jobs,
    });
    initial
}
fn replica_that_accepts(valid: &Snapshot) -> Replica {
    let mut result = replica(0);
    assert_eq!(
        result.apply_snapshot(valid, Instant::now()),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    result
}
fn assert_snapshot_invalid_after_valid_baseline(valid: &Snapshot, invalid: &Snapshot, case: &str) {
    let _accepted_baseline = replica_that_accepts(valid);
    let mut candidate = replica(0);
    assert_eq!(
        candidate.apply_snapshot(invalid, Instant::now()),
        SnapshotOutcome::Invalid,
        "{case}"
    );
    assert_eq!(candidate.last_applied_tick, None, "{case}");
}
fn inv(unit: u32, port: InventoryPort, resource: &str, amount: u64) -> InventoryState {
    InventoryState {
        unit: UnitId(unit),
        port,
        items: vec![BalanceState {
            resource: resource.into(),
            on_hand: amount,
            reserved: 0,
        }],
    }
}

#[test]
fn repeated_machine_recipe_inputs_validate_aggregated_charges() {
    let now = Instant::now();
    let mut acquired = content().clone();
    let recipe_id = ContentId::parse("forge:make_shells").unwrap();
    let recipe = acquired.catalog.recipes.get_mut(&recipe_id).unwrap();
    recipe.inputs.push(recipe.inputs[0].clone());

    let mut initial = snapshot(10, vec![unit(1, "forge:press", 0)]);
    initial.economy.inventories.push(InventoryState {
        unit: UnitId(1),
        port: InventoryPort::Main,
        items: vec![BalanceState {
            resource: "forge:ore".into(),
            on_hand: 0,
            reserved: 0,
        }],
    });
    initial.economy.queues.push(QueueState {
        producer: UnitId(1),
        enabled: true,
        jobs: vec![JobState {
            id: JobId(1),
            recipe: "forge:make_shells".into(),
            stage: JobStage::Running,
            duration_ticks: 40,
            charged: vec![Cost {
                resource: "forge:ore".into(),
                amount: 4,
                source: CostSource::ProducerInventory,
            }],
            reserved: vec![],
        }],
    });
    let mut replica = replica_with_content(acquired, 0);

    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    assert_eq!(replica.last_applied_tick, Some(10));
}

#[test]
fn empty_forge_research_station_queue_is_valid_in_snapshot() {
    let now = Instant::now();
    let mut initial = snapshot(10, vec![unit(7, "forge:lab", 0)]);
    initial.economy.queues.push(QueueState {
        producer: UnitId(7),
        enabled: true,
        jobs: vec![],
    });
    let mut replica = replica(0);

    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    assert_eq!(replica.last_applied_tick, Some(10));
    assert_eq!(replica.economy.queues, initial.economy.queues);
}

#[test]
fn empty_forge_machine_queue_is_valid_in_snapshot() {
    let now = Instant::now();
    let mut initial = snapshot(10, vec![unit(1, "forge:press", 0)]);
    initial.economy.queues.push(QueueState {
        producer: UnitId(1),
        enabled: true,
        jobs: vec![],
    });
    let mut replica = replica(0);

    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    assert_eq!(replica.last_applied_tick, Some(10));
    assert_eq!(replica.economy.queues, initial.economy.queues);
}

#[test]
fn active_forge_machine_recipe_cycle_queue_is_valid_in_snapshot() {
    let now = Instant::now();
    let mut initial = snapshot(10, vec![unit(1, "forge:press", 0)]);
    initial.economy.inventories.push(InventoryState {
        unit: UnitId(1),
        port: InventoryPort::Main,
        items: vec![BalanceState {
            resource: "forge:ore".into(),
            on_hand: 2,
            reserved: 0,
        }],
    });
    initial.economy.queues.push(QueueState {
        producer: UnitId(1),
        enabled: true,
        jobs: vec![JobState {
            id: JobId(1),
            recipe: "forge:make_shells".into(),
            stage: JobStage::Running,
            duration_ticks: 40,
            charged: vec![Cost {
                resource: "forge:ore".into(),
                amount: 2,
                source: CostSource::ProducerInventory,
            }],
            reserved: vec![],
        }],
    });
    let mut replica = replica(0);

    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    assert_eq!(replica.last_applied_tick, Some(10));
    assert_eq!(replica.economy.queues, initial.economy.queues);
}

#[test]
fn active_forge_research_job_queue_is_valid_in_snapshot() {
    let now = Instant::now();
    let mut initial = snapshot(10, vec![unit(7, "forge:lab", 0)]);
    initial.economy.inventories.push(InventoryState {
        unit: UnitId(7),
        port: InventoryPort::Main,
        items: vec![BalanceState {
            resource: "forge:shell".into(),
            on_hand: 0,
            reserved: 0,
        }],
    });
    initial.economy.queues.push(QueueState {
        producer: UnitId(7),
        enabled: true,
        jobs: vec![JobState {
            id: JobId(1),
            recipe: "forge:hardened_shells".into(),
            stage: JobStage::Running,
            duration_ticks: 200,
            charged: vec![Cost {
                resource: "forge:shell".into(),
                amount: 10,
                source: CostSource::ProducerInventory,
            }],
            reserved: vec![],
        }],
    });
    let mut replica = replica(0);

    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    assert_eq!(replica.last_applied_tick, Some(10));
    assert_eq!(replica.economy.queues, initial.economy.queues);

    let mut progress = delta(11, 10);
    let mut advanced_queue = initial.economy.queues[0].clone();
    // Protocol 5: the progress of a job is its own record, not a field of `JobState`.
    progress.records.jobs.push(turts_net_protocol::JobProgress {
        producer: advanced_queue.producer,
        job: advanced_queue.jobs[0].id,
        progress: turts_net_protocol::RateRecord {
            done: 4,
            total: advanced_queue.jobs[0].duration_ticks,
            per_tick: 1,
            at_tick: 11,
            state: turts_net_protocol::RecordState::Running,
            charged: vec![],
            held: false,
            held_since_tick: 0,
        },
    });
    progress.economy.queues.push(advanced_queue.clone());
    assert_eq!(replica.apply_delta(&progress, now), DeltaOutcome::Applied);
    assert_eq!(replica.last_applied_tick, Some(11));
    assert_eq!(
        replica.job_elapsed_ticks(advanced_queue.producer.0, advanced_queue.jobs[0].id.0),
        4
    );
    assert_eq!(replica.economy.queues, vec![advanced_queue.clone()]);

    let queues_before_invalid_progress = replica.economy.queues.clone();
    let mut invalid_progress = delta(12, 11);
    advanced_queue.jobs[0].recipe = "forge:make_shells".into();
    invalid_progress.economy.queues.push(advanced_queue);
    assert_eq!(
        replica.apply_delta(&invalid_progress, now),
        DeltaOutcome::ResyncRequested
    );
    assert_eq!(replica.last_applied_tick, Some(11));
    assert_eq!(replica.economy.queues, queues_before_invalid_progress);
}

#[test]
fn queued_forge_research_reservation_is_valid_in_snapshot() {
    let now = Instant::now();
    let mut initial = snapshot(10, vec![unit(7, "forge:lab", 0)]);
    initial.economy.inventories.push(InventoryState {
        unit: UnitId(7),
        port: InventoryPort::Main,
        items: vec![BalanceState {
            resource: "forge:shell".into(),
            on_hand: 10,
            reserved: 10,
        }],
    });
    initial.economy.queues.push(QueueState {
        producer: UnitId(7),
        enabled: true,
        jobs: vec![JobState {
            id: JobId(2),
            recipe: "forge:hardened_shells".into(),
            stage: JobStage::Queued,
            duration_ticks: 200,
            charged: vec![],
            reserved: vec![Cost {
                resource: "forge:shell".into(),
                amount: 10,
                source: CostSource::ProducerInventory,
            }],
        }],
    });
    let mut replica = replica(0);

    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    assert_eq!(replica.last_applied_tick, Some(10));
    assert_eq!(replica.economy.queues, initial.economy.queues);
}

#[test]
fn producer_inventory_cost_requires_main_inventory_port() {
    let now = Instant::now();
    let mut baseline = forge_machine_snapshot(vec![forge_machine_job(1)]);
    baseline.economy.inventories.push(InventoryState {
        unit: UnitId(1),
        port: InventoryPort::Output,
        items: vec![BalanceState {
            resource: "forge:shell".into(),
            on_hand: 0,
            reserved: 0,
        }],
    });
    let mut output_only = baseline.clone();
    output_only
        .economy
        .inventories
        .retain(|inventory| inventory.port == InventoryPort::Output);

    let mut accepted = replica(0);
    assert_eq!(
        accepted.apply_snapshot(&baseline, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    let mut candidate = replica(0);
    assert_eq!(
        candidate.apply_snapshot(&output_only, now),
        SnapshotOutcome::Invalid
    );
    assert_eq!(candidate.last_applied_tick, None);
}

#[test]
fn forge_queue_rejects_jobs_outside_capability_and_malformed_costs() {
    let machine_baseline = forge_machine_snapshot(vec![forge_machine_job(1)]);
    let mut unsupported_machine_job = machine_baseline.clone();
    unsupported_machine_job.economy.queues[0].jobs[0].recipe = "forge:hardened_shells".into();
    assert_snapshot_invalid_after_valid_baseline(
        &machine_baseline,
        &unsupported_machine_job,
        "unsupported machine job",
    );

    let mut unknown_machine_job = machine_baseline.clone();
    unknown_machine_job.economy.queues[0].jobs[0].recipe = "forge:unknown_recipe".into();
    assert_snapshot_invalid_after_valid_baseline(
        &machine_baseline,
        &unknown_machine_job,
        "unknown machine job",
    );

    let over_capacity_machine_queue =
        forge_machine_snapshot(vec![forge_machine_job(1), forge_machine_job(2)]);
    assert_snapshot_invalid_after_valid_baseline(
        &machine_baseline,
        &over_capacity_machine_queue,
        "machine queue capacity",
    );

    let mut overcharged_machine_job = machine_baseline.clone();
    overcharged_machine_job.economy.queues[0].jobs[0].charged[0].amount = 3;
    assert_snapshot_invalid_after_valid_baseline(
        &machine_baseline,
        &overcharged_machine_job,
        "machine cost bound",
    );

    let research_baseline = forge_research_snapshot(vec![forge_research_job(3)]);
    let mut unsupported_research_job = research_baseline.clone();
    unsupported_research_job.economy.queues[0].jobs[0].recipe = "forge:make_shells".into();
    assert_snapshot_invalid_after_valid_baseline(
        &research_baseline,
        &unsupported_research_job,
        "unsupported research job",
    );

    let mut unknown_research_job = research_baseline.clone();
    unknown_research_job.economy.queues[0].jobs[0].recipe = "forge:unknown_technology".into();
    assert_snapshot_invalid_after_valid_baseline(
        &research_baseline,
        &unknown_research_job,
        "unknown research job",
    );

    let over_capacity_research_queue =
        forge_research_snapshot(vec![forge_research_job(3), forge_research_job(4)]);
    assert_snapshot_invalid_after_valid_baseline(
        &research_baseline,
        &over_capacity_research_queue,
        "research queue capacity",
    );

    let mut overcharged_research_job = research_baseline.clone();
    overcharged_research_job.economy.queues[0].jobs[0].charged[0].amount = 11;
    assert_snapshot_invalid_after_valid_baseline(
        &research_baseline,
        &overcharged_research_job,
        "research cost bound",
    );
}

#[test]
fn replica_merges_new_records_through_one_helper() {
    let now = Instant::now();
    let mut initial = snapshot(
        10,
        vec![
            unit(1, "forge:press", 0),
            unit(2, "forge:belt", 0),
            unit(3, "forge:arm_loader", 0),
            unit(4, "forge:drill", 0),
            unit(5, "forge:turret", 0),
            unit(6, "forge:drone", 1),
            unit(7, "forge:lab", 0),
        ],
    );
    initial.nodes = vec![NodeState {
        id: NodeId(4),
        content_id: "forge:ore_vein".into(),
        pos: Pos { x: 0.0, y: 0.0 },
        remaining: 10,
    }];
    initial.economy.inventories = vec![
        inv(1, InventoryPort::Main, "forge:ore", 2),
        inv(1, InventoryPort::Output, "forge:shell", 1),
    ];
    initial.belts = vec![BeltPieceRecord {
        piece: UnitId(2),
        slots: vec![Some("forge:ore".into()), None, None, None],
    }];
    initial.inserters = vec![InserterRecord {
        unit: UnitId(3),
        enabled: true,
        stage: InserterStage::Returning,
        elapsed: 3,
        source: None,
        destination: None,
    }];
    initial.extractors = vec![ExtractorRecord {
        unit: UnitId(4),
        enabled: true,
        node: Some(NodeId(4)),
        status: ExtractorStatus::Extracting,
    }];
    initial.weapons = vec![WeaponRecord {
        unit: UnitId(5),
        enabled: true,
        ready_tick: 2,
        damage: Ok(10),
        status: WeaponStatus::Ready,
        last_target: Some(UnitId(6)),
    }];
    initial.healths = vec![HealthRecord {
        unit: UnitId(6),
        current: 100,
        max: 100,
    }];
    initial.research = vec![ResearchRecord {
        armour_order: Vec::new(),
        slot: SlotId(0),
        completed: vec!["forge:hardened_shells".into()],
    }];
    let mut replica = replica(0);
    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    assert_eq!(
        replica.economy.inventories.len(),
        2,
        "Main and Output share a unit id"
    );
    let mut update = delta(11, 10);
    update.economy.inventories = vec![inv(1, InventoryPort::Output, "forge:shell", 2)];
    update.belts = vec![BeltPieceRecord {
        piece: UnitId(2),
        slots: vec![None, Some("forge:shell".into()), None, None],
    }];
    update.weapons = vec![WeaponRecord {
        unit: UnitId(5),
        enabled: false,
        ready_tick: 2,
        damage: Err(turts_net_protocol::CommandRejectReason::MissingCapability),
        status: WeaponStatus::NoTarget,
        last_target: None,
    }];
    assert_eq!(replica.apply_delta(&update, now), DeltaOutcome::Applied);
    assert_eq!(replica.economy.inventories.len(), 2);
    assert_eq!(
        replica
            .economy
            .inventories
            .iter()
            .find(|i| i.port == InventoryPort::Main)
            .unwrap()
            .items[0]
            .on_hand,
        2
    );
    assert_eq!(
        replica
            .economy
            .inventories
            .iter()
            .find(|i| i.port == InventoryPort::Output)
            .unwrap()
            .items[0]
            .on_hand,
        2
    );
    assert_eq!(replica.belts[0].slots[1], Some("forge:shell".into()));
    assert_eq!(
        replica.weapons[0].damage,
        Err(turts_net_protocol::CommandRejectReason::MissingCapability)
    );
}

#[test]
fn removed_unit_clears_all_records() {
    let now = Instant::now();
    let mut initial = snapshot(
        10,
        vec![
            unit(1, "forge:belt", 0),
            unit(2, "forge:drone", 1),
            unit(3, "forge:press", 0),
            unit(4, "forge:arm_loader", 0),
            unit(5, "forge:drill", 0),
            unit(6, "forge:turret", 0),
            unit(7, "forge:lab", 0),
        ],
    );
    initial.belts.push(BeltPieceRecord {
        piece: UnitId(1),
        slots: vec![None; 4],
    });
    initial.inserters.push(InserterRecord {
        unit: UnitId(4),
        enabled: true,
        stage: InserterStage::Returning,
        elapsed: 1,
        source: None,
        destination: None,
    });
    initial.extractors.push(ExtractorRecord {
        unit: UnitId(5),
        enabled: true,
        node: None,
        status: ExtractorStatus::Depleted,
    });
    initial.weapons.push(WeaponRecord {
        unit: UnitId(6),
        enabled: true,
        ready_tick: 0,
        damage: Ok(10),
        status: WeaponStatus::Ready,
        last_target: None,
    });
    initial.healths.push(HealthRecord {
        unit: UnitId(2),
        current: 100,
        max: 100,
    });
    initial.economy.inventories = vec![
        inv(3, InventoryPort::Main, "forge:ore", 1),
        inv(3, InventoryPort::Output, "forge:shell", 1),
    ];
    initial.research.push(ResearchRecord {
        armour_order: Vec::new(),
        slot: SlotId(0),
        completed: vec!["forge:hardened_shells".into()],
    });
    let mut replica = replica(0);
    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    let mut removal = delta(11, 10);
    removal.removed = vec![
        UnitId(1),
        UnitId(2),
        UnitId(3),
        UnitId(4),
        UnitId(5),
        UnitId(6),
        UnitId(7),
    ];
    removal.healths = vec![HealthRecord {
        unit: UnitId(2),
        current: 0,
        max: 0,
    }];
    assert_eq!(replica.apply_delta(&removal, now), DeltaOutcome::Applied);
    assert!(!replica.units.contains_key(&2));
    assert!(replica.healths.iter().all(|record| record.unit.0 != 2));
    assert_eq!(replica.health_trace[&2].last().unwrap().current, 0);
    assert!(replica.units.is_empty());
    assert!(replica.economy.inventories.is_empty());
    assert!(
        replica.belts.is_empty()
            && replica.inserters.is_empty()
            && replica.extractors.is_empty()
            && replica.weapons.is_empty()
            && replica.healths.is_empty()
    );
    assert_eq!(replica.research.len(), 1);
}

#[test]
fn health_trace_includes_killing_hit() {
    let now = Instant::now();
    let mut initial = snapshot(4, vec![unit(9, "forge:drone", 1)]);
    initial.healths = vec![HealthRecord {
        unit: UnitId(9),
        current: 100,
        max: 100,
    }];
    let mut replica = replica(0);
    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    let mut hit = delta(5, 4);
    hit.healths = vec![HealthRecord {
        unit: UnitId(9),
        current: 80,
        max: 80,
    }];
    assert_eq!(replica.apply_delta(&hit, now), DeltaOutcome::Applied);
    let mut killing = delta(6, 5);
    killing.positions = vec![UnitDelta {
        unit_id: UnitId(9),
        pos: Pos { x: 99.0, y: 5.0 },
    }];
    killing.healths = vec![HealthRecord {
        unit: UnitId(9),
        current: 0,
        max: 0,
    }];
    killing.removed = vec![UnitId(9)];
    assert_eq!(replica.apply_delta(&killing, now), DeltaOutcome::Applied);
    assert_eq!(
        replica.health_trace[&9]
            .iter()
            .map(|entry| (entry.tick, entry.current))
            .collect::<Vec<_>>(),
        vec![(4, 100), (5, 80), (6, 0)]
    );
    assert!(!replica.units.contains_key(&9));
    assert!(replica.healths.iter().all(|record| record.unit.0 != 9));
}

/// Row DBG1: the health trace keeps the newest `HEALTH_TRACE_WINDOW` entries of each unit, so it
/// does not grow in a long fight; a unit with few changes keeps all of them.
#[test]
fn health_trace_keeps_the_newest_64_entries_for_each_unit() {
    use turts_client::replica::HEALTH_TRACE_WINDOW;
    assert_eq!(
        HEALTH_TRACE_WINDOW, 64,
        "design D 9: the last 64 entries for each unit"
    );
    let now = Instant::now();
    let mut initial = snapshot(
        4,
        vec![unit(9, "forge:drone", 1), unit(10, "forge:drone", 1)],
    );
    initial.healths = vec![
        HealthRecord {
            unit: UnitId(9),
            current: 100,
            max: 100,
        },
        HealthRecord {
            unit: UnitId(10),
            current: 100,
            max: 100,
        },
    ];
    let mut replica = replica(0);
    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    // Unit 9 changes in each of 300 ticks (each value differs from the one before). Unit 10
    // changes two times.
    for index in 0..300u32 {
        let mut hit = delta(5 + index, 4 + index);
        hit.healths = vec![HealthRecord {
            unit: UnitId(9),
            current: 1 + u64::from(index % 90),
            max: 1 + u64::from(index % 90),
        }];
        if index == 100 || index == 200 {
            hit.healths.push(HealthRecord {
                unit: UnitId(10),
                current: 90 - u64::from(index / 100),
                max: 90 - u64::from(index / 100),
            });
        }
        assert_eq!(replica.apply_delta(&hit, now), DeltaOutcome::Applied);
    }
    let busy = &replica.health_trace[&9];
    assert_eq!(
        busy.len(),
        HEALTH_TRACE_WINDOW,
        "trace entries of the busy unit"
    );
    assert_eq!(busy.last().unwrap().tick, 304, "the newest entry stays");
    assert_eq!(
        busy.first().unwrap().tick,
        304 - 63,
        "the oldest kept entry is 63 ticks older"
    );
    assert!(busy.windows(2).all(|pair| pair[0].tick + 1 == pair[1].tick));
    assert_eq!(
        replica.health_trace[&10].len(),
        3,
        "a quiet unit keeps all its entries"
    );
    // The killing hit stays the last entry: the alert OwnUnitDestroyed reads it (feedback.rs).
    let mut killing = delta(305, 304);
    killing.healths = vec![HealthRecord {
        unit: UnitId(9),
        current: 0,
        max: 0,
    }];
    killing.removed = vec![UnitId(9)];
    assert_eq!(replica.apply_delta(&killing, now), DeltaOutcome::Applied);
    let trace = &replica.health_trace[&9];
    assert_eq!(trace.len(), HEALTH_TRACE_WINDOW);
    assert_eq!(
        trace.last().unwrap().current,
        0,
        "the killing hit is the last entry"
    );
}

#[test]
fn late_join_replica_matches_server_view() {
    let now = Instant::now();
    let mut view = snapshot(
        22,
        vec![
            unit(1, "forge:belt", 0),
            unit(2, "forge:arm_loader", 0),
            unit(3, "forge:drill", 0),
            unit(4, "forge:turret", 0),
            unit(5, "forge:drone", 1),
            unit(6, "forge:lab", 0),
        ],
    );
    view.belts = vec![BeltPieceRecord {
        piece: UnitId(1),
        slots: vec![None, Some("forge:ore".into()), None, None],
    }];
    view.inserters = vec![InserterRecord {
        unit: UnitId(2),
        enabled: true,
        stage: InserterStage::AtSource(None),
        elapsed: 0,
        source: Some(UnitId(1)),
        destination: None,
    }];
    view.extractors = vec![ExtractorRecord {
        unit: UnitId(3),
        enabled: false,
        node: None,
        status: ExtractorStatus::Full,
    }];
    view.weapons = vec![WeaponRecord {
        unit: UnitId(4),
        enabled: true,
        ready_tick: 3,
        damage: Err(turts_net_protocol::CommandRejectReason::ArithmeticOverflow),
        status: WeaponStatus::Cooling,
        last_target: Some(UnitId(5)),
    }];
    view.healths = vec![HealthRecord {
        unit: UnitId(5),
        current: 0,
        max: 0,
    }];
    view.research = vec![ResearchRecord {
        armour_order: Vec::new(),
        slot: SlotId(0),
        completed: vec!["forge:hardened_shells".into()],
    }];
    view.economy.inventories = vec![inv(3, InventoryPort::Main, "forge:ore", 2)];
    let mut joined = replica(0);
    assert_eq!(
        joined.apply_snapshot(&view, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    assert_eq!(joined.last_applied_tick, Some(view.tick));
    assert_eq!(joined.units[&1].facing, Some(Facing::PosX));
    assert_eq!(joined.belts, view.belts);
    assert_eq!(joined.inserters, view.inserters);
    assert_eq!(joined.extractors, view.extractors);
    assert_eq!(joined.weapons, view.weapons);
    assert_eq!(joined.healths, view.healths);
    assert_eq!(joined.research, view.research);
    assert_eq!(joined.economy, view.economy);
    assert_eq!(
        joined.health_trace,
        BTreeMap::from([(
            5,
            vec![turts_client::replica::HealthTraceEntry {
                tick: 22,
                current: 0
            }]
        )])
    );
}

#[test]
fn invalid_candidates_do_not_change_records_or_health_history() {
    let now = Instant::now();
    let mut initial = snapshot(1, vec![unit(1, "forge:drone", 1), unit(2, "forge:belt", 0)]);
    initial.healths = vec![HealthRecord {
        unit: UnitId(1),
        current: 100,
        max: 100,
    }];
    let mut replica = replica(0);
    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    let before_trace = replica.health_trace.clone();
    let before_belts = replica.belts.clone();
    let mut invalid = delta(2, 1);
    invalid.healths = vec![HealthRecord {
        unit: UnitId(1),
        current: 50,
        max: 50,
    }];
    invalid.belts = vec![
        BeltPieceRecord {
            piece: UnitId(2),
            slots: vec![Some("forge:ore".into()), None, None, None],
        },
        BeltPieceRecord {
            piece: UnitId(2),
            slots: vec![None; 4],
        },
    ];
    assert_eq!(
        replica.apply_delta(&invalid, now),
        DeltaOutcome::ResyncRequested
    );
    assert_eq!(replica.health_trace, before_trace);
    assert_eq!(replica.belts, before_belts);
    assert_eq!(replica.last_applied_tick, Some(1));
}

#[test]
fn stale_replayed_delta_does_not_duplicate_health_trace() {
    let now = Instant::now();
    let mut initial = snapshot(1, vec![unit(1, "forge:drone", 1)]);
    initial.healths = vec![HealthRecord {
        unit: UnitId(1),
        current: 100,
        max: 100,
    }];
    let mut replica = replica(0);
    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    let mut update = delta(2, 1);
    update.healths = vec![HealthRecord {
        unit: UnitId(1),
        current: 90,
        max: 90,
    }];
    assert_eq!(replica.apply_delta(&update, now), DeltaOutcome::Applied);
    assert_eq!(replica.apply_delta(&update, now), DeltaOutcome::Discarded);
    assert_eq!(replica.health_trace[&1].len(), 2);
}

#[test]
fn capability_and_content_validation_fail_closed_while_health_and_belt_items_are_public() {
    let now = Instant::now();
    let mut initial = snapshot(
        1,
        vec![
            unit(1, "forge:belt", 0),
            unit(2, "forge:belt", 1),
            unit(3, "forge:drone", 1),
        ],
    );
    initial.healths = vec![HealthRecord {
        unit: UnitId(3),
        current: 100,
        max: 100,
    }];
    let mut base = replica(0);
    assert_eq!(
        base.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    assert_eq!(base.healths, initial.healths, "foreign health is public");

    // Belt decision 7 (2026-12-02): the items on a belt piece of another slot show where the piece
    // shows. Red when the replica accepts only the belt records of its own slot.
    let foreign = BeltPieceRecord {
        piece: UnitId(2),
        slots: vec![Some("forge:ore".into()), None, None, None],
    };
    let mut seen = delta(2, 1);
    seen.belts = vec![foreign.clone()];
    assert_eq!(base.apply_delta(&seen, now), DeltaOutcome::Applied);
    assert_eq!(base.belts, [foreign]);

    for invalid_record in [
        // A unit that is not a belt, and a unit that the state does not hold.
        BeltPieceRecord {
            piece: UnitId(3),
            slots: vec![None; 4],
        },
        BeltPieceRecord {
            piece: UnitId(99),
            slots: vec![None; 4],
        },
        BeltPieceRecord {
            piece: UnitId(1),
            slots: vec![Some("forge:missing".into()), None, None, None],
        },
    ] {
        let mut replica = replica(0);
        assert_eq!(
            replica.apply_snapshot(&initial, now),
            SnapshotOutcome::Applied { replayed: 0 }
        );
        let before = replica.clone();
        let mut invalid = delta(2, 1);
        invalid.belts = vec![invalid_record];
        assert_eq!(
            replica.apply_delta(&invalid, now),
            DeltaOutcome::ResyncRequested
        );
        assert_eq!(replica.last_applied_tick, before.last_applied_tick);
        assert_eq!(replica.belts, before.belts);
        assert_eq!(replica.health_trace, before.health_trace);
    }
}

#[test]
fn equal_health_and_resync_snapshots_do_not_duplicate_or_lose_trace() {
    let now = Instant::now();
    let mut initial = snapshot(10, vec![unit(9, "forge:drone", 1)]);
    initial.healths = vec![HealthRecord {
        unit: UnitId(9),
        current: 100,
        max: 100,
    }];
    let mut replica = replica(0);
    assert_eq!(
        replica.apply_snapshot(&initial, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );

    let mut equal = delta(11, 10);
    equal.healths = vec![HealthRecord {
        unit: UnitId(9),
        current: 100,
        max: 100,
    }];
    assert_eq!(replica.apply_delta(&equal, now), DeltaOutcome::Applied);
    assert_eq!(replica.health_trace[&9].len(), 1);

    let mut missing = delta(13, 12);
    missing.healths = vec![HealthRecord {
        unit: UnitId(9),
        current: 80,
        max: 80,
    }];
    assert_eq!(
        replica.apply_delta(&missing, now),
        DeltaOutcome::ResyncRequested
    );
    let mut resync = snapshot(12, vec![unit(9, "forge:drone", 1)]);
    resync.healths = vec![HealthRecord {
        unit: UnitId(9),
        current: 90,
        max: 90,
    }];
    assert_eq!(
        replica.apply_snapshot(&resync, now),
        SnapshotOutcome::Applied { replayed: 1 }
    );
    assert_eq!(
        replica.health_trace[&9]
            .iter()
            .map(|entry| (entry.tick, entry.current))
            .collect::<Vec<_>>(),
        vec![(10, 100), (12, 90), (13, 80)]
    );
    assert_eq!(replica.healths, missing.healths);
}

#[test]
fn debug_state_reports_actual_records_and_typed_health_trace() {
    use bevy::prelude::World;
    use turts_client::{
        ClientOpts,
        debug::{debug_json, report_json},
        ingest::{CommandResults, IngestCounters, ReplicaState},
        join::{JoinState, Phase},
        options::ClientOptions,
    };

    let now = Instant::now();
    let mut view = snapshot(7, vec![unit(4, "forge:drone", 1)]);
    view.healths = vec![HealthRecord {
        unit: UnitId(4),
        current: 70,
        max: 70,
    }];
    let mut replica = replica(0);
    assert_eq!(
        replica.apply_snapshot(&view, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    let mut world = World::new();
    world.insert_resource(ReplicaState {
        replica: Some(replica),
        ..Default::default()
    });
    world.insert_resource(IngestCounters::default());
    world.insert_resource(CommandResults::default());
    world.insert_resource(JoinState::default());
    world.insert_resource(Phase::Joined { slot: 0 });
    world.insert_resource(ClientOpts(ClientOptions::default()));
    let debug: serde_json::Value = serde_json::from_str(&debug_json(&world)).unwrap();
    assert_eq!(debug["replicated_world"]["healths"][0]["current"], 70);
    assert_eq!(debug["replicated_world"]["health_trace"][0]["unit_id"], 4);
    assert_eq!(
        debug["replicated_world"]["health_trace"][0]["entries"][0],
        serde_json::json!({"tick": 7, "current": 70})
    );
    let report = report_json(&world);
    assert_eq!(
        report["health_trace"][0]["entries"][0],
        serde_json::json!({"tick": 7, "current": 70})
    );
    assert_eq!(report["replicated_world"]["healths"][0]["current"], 70);
}

#[test]
fn snapshot_accepts_main_and_output_inventory_for_one_unit() {
    let now = Instant::now();
    let mut view = snapshot(10, vec![unit(1, "forge:press", 0)]);
    view.economy.inventories = vec![
        inv(1, InventoryPort::Main, "forge:ore", 1),
        inv(1, InventoryPort::Output, "forge:shell", 1),
    ];
    let mut replica = replica(0);
    assert_eq!(
        replica.apply_snapshot(&view, now),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    assert_eq!(replica.economy.inventories, view.economy.inventories);
}
