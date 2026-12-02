//! Protocol 3 export policy against the booted Forge package.

use std::path::Path;

#[allow(dead_code)] // This fixture uses only part of the shared server projection.
#[path = "../src/export.rs"]
mod export;
#[allow(dead_code)] // This fixture uses only part of the shared server projection.
#[path = "../src/permissions.rs"]
mod permissions;

use turts_mod_runtime::archive::PackageArchive;
use turts_mod_runtime::pack::pack_dir;
use turts_net_protocol::messages as wire;
use turts_sim::economy::events::{CommittedTick, committed_tick, completed_world};
use turts_sim::economy::views_m3::{
    RawBeltAudit, RawBeltPieceAudit, RawBeltSlotAudit, RawExtractorAudit, RawExtractorStatusAudit,
    RawHealthAudit, RawInserterAudit, RawInserterStageAudit, RawResearchAudit, RawWeaponAudit,
    RawWeaponStatusAudit,
};
use turts_sim::{
    Command, CommandKind, CommandQueue, SlotId, UnitState, Vec2, headless_app,
    initialize_completed_world,
};

fn forge_app() -> bevy_app::App {
    let package_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/forge");
    let bytes = pack_dir(&package_dir).unwrap();
    let archive = PackageArchive::parse(&bytes).unwrap();
    let mut app = headless_app(20);
    turts_pack::load_package(app.world_mut(), &archive).unwrap();
    initialize_completed_world(app.world_mut());
    app
}

fn mixed_owner_view() -> turts_sim::WorldView {
    let app = forge_app();
    let mut view = completed_world(app.world()).clone();
    view.units.extend([
        UnitState {
            unit_id: 80,
            content_id: "forge:belt".into(),
            owner_slot: 1,
            facing: None,
            pos: Vec2::new(23.0, 8.0),
        },
        UnitState {
            unit_id: 90,
            content_id: "forge:arm_loader".into(),
            owner_slot: 1,
            facing: None,
            pos: Vec2::new(25.0, 8.0),
        },
    ]);
    view.m3.raw_belts.push(RawBeltAudit {
        first_piece: 80,
        definition: turts_mod_api::ContentId::parse("forge:belt").unwrap(),
        owner_slot: 1,
        slots_per_piece: 1,
        slots_per_second: 2,
        rate_carry: 0,
        raw_slots: vec![],
        pieces: vec![RawBeltPieceAudit {
            unit: 80,
            slots: vec![RawBeltSlotAudit {
                item_index: 1,
                item: None,
            }],
        }],
    });
    view.m3.raw_inserters.extend([
        RawInserterAudit {
            unit: 2,
            enabled: true,
            stage: RawInserterStageAudit::ToDestination,
            elapsed: 3,
            source: Some(1),
            destination: Some(3),
        },
        RawInserterAudit {
            unit: 90,
            enabled: true,
            stage: RawInserterStageAudit::Returning,
            elapsed: 2,
            source: Some(90),
            destination: None,
        },
    ]);
    view
}

fn test_batch(tick: u32) -> CommittedTick {
    CommittedTick {
        tick,
        ..Default::default()
    }
}

#[test]
fn snapshot_for_slot1_has_no_owner_only_records() {
    let view = mixed_owner_view();
    let slot1 = export::snapshot_for(&view, SlotId(1));
    assert_eq!(
        slot1
            .inserters
            .iter()
            .map(|row| row.unit)
            .collect::<Vec<_>>(),
        vec![wire::UnitId(90)]
    );
    let slot0 = export::snapshot_for(&view, SlotId(0));
    assert!(
        !slot0
            .inserters
            .iter()
            .any(|row| row.unit == wire::UnitId(90))
    );
    // The contents of a belt piece are not owner-only (belt decision 7): see
    // `each_slot_gets_the_belt_record_of_each_piece_in_its_view`.
    assert!(slot1.extractors.iter().all(|row| {
        view.units
            .iter()
            .any(|unit| unit.unit_id == row.unit.0 && unit.owner_slot == 1)
    }));
    assert!(slot1.weapons.iter().all(|row| {
        view.units
            .iter()
            .any(|unit| unit.unit_id == row.unit.0 && unit.owner_slot == 1)
    }));
    assert!(slot1.research.is_empty());
}

#[test]
fn delta_for_slot1_has_healths_and_removed_only() {
    let mut view = mixed_owner_view();
    view.m3.research = vec![
        RawResearchAudit {
            armour_ordinal: None,
            slot: 0,
            technology: turts_mod_api::ContentId::parse("forge:hardened_shells").unwrap(),
        },
        RawResearchAudit {
            armour_ordinal: None,
            slot: 1,
            technology: turts_mod_api::ContentId::parse("forge:hardened_shells").unwrap(),
        },
    ];
    let mut batch = test_batch(9);
    batch.removed = vec![2];
    batch.healths = vec![RawHealthAudit {
        unit: 2,
        current: 0,
        max: 0,
    }];
    batch.inserters = vec![RawInserterAudit {
        unit: 2,
        enabled: false,
        stage: RawInserterStageAudit::AtSource(None),
        elapsed: 0,
        source: None,
        destination: None,
    }];
    batch.extractors = vec![RawExtractorAudit {
        unit: 1,
        enabled: false,
        node: Some(1),
        rate_carry: 0,
        status: RawExtractorStatusAudit::Depleted,
    }];
    batch.weapons = vec![RawWeaponAudit {
        unit: 7,
        enabled: false,
        cooldown: 0,
        effective_damage: Ok(10),
        status: RawWeaponStatusAudit::Ready,
        last_target: None,
        ordered_target_fired: None,
    }];
    batch.belts = vec![RawBeltAudit {
        first_piece: 20,
        definition: turts_mod_api::ContentId::parse("forge:belt").unwrap(),
        owner_slot: 0,
        slots_per_piece: 2,
        slots_per_second: 4,
        rate_carry: 0,
        raw_slots: vec![],
        pieces: vec![RawBeltPieceAudit {
            unit: 20,
            slots: vec![RawBeltSlotAudit {
                item_index: 4,
                item: Some(turts_mod_api::ContentId::parse("forge:shell").unwrap()),
            }],
        }],
    }];
    batch.research = vec![RawResearchAudit {
        armour_ordinal: None,
        slot: 0,
        technology: turts_mod_api::ContentId::parse("forge:hardened_shells").unwrap(),
    }];
    let delta = export::delta_for(&batch, &view, SlotId(1));
    assert_eq!(
        delta.healths,
        vec![wire::HealthRecord {
            unit: wire::UnitId(2),
            current: 0,
            max: 0,
        }]
    );
    assert_eq!(delta.removed, vec![wire::UnitId(2)]);
    assert!(delta.belts.is_empty());
    assert!(delta.inserters.is_empty());
    assert!(delta.extractors.is_empty());
    assert!(delta.weapons.is_empty());
    assert!(delta.research.is_empty());
}

#[test]
fn late_join_snapshot_has_belts_hands_healths() {
    let view = mixed_owner_view();
    let snapshot = export::snapshot_for(&view, SlotId(0));
    assert_eq!(
        snapshot
            .units
            .iter()
            .find(|unit| unit.unit_id == wire::UnitId(2))
            .unwrap()
            .facing,
        Some(wire::Facing::PosX)
    );
    assert!(
        !snapshot.belts.is_empty(),
        "Forge's six belt pieces appear in the late-join snapshot"
    );
    assert!(
        !snapshot.inserters.is_empty(),
        "Forge inserter hands are present"
    );
    assert!(!snapshot.healths.is_empty(), "live Forge health is public");
}

#[test]
fn killed_unit_delta_has_final_health_zero_and_removed() {
    let view = mixed_owner_view();
    let mut batch = test_batch(10);
    batch.removed = vec![13];
    batch.healths = vec![RawHealthAudit {
        unit: 13,
        current: 0,
        max: 0,
    }];
    let delta = export::delta_for(&batch, &view, SlotId(0));
    assert_eq!(
        delta.healths,
        vec![wire::HealthRecord {
            unit: wire::UnitId(13),
            current: 0,
            max: 0,
        }]
    );
    assert_eq!(delta.removed, vec![wire::UnitId(13)]);
}

#[test]
fn live_toggle_publishes_queue_state_when_job_list_is_unchanged() {
    let mut app = forge_app();
    app.world_mut()
        .resource_mut::<CommandQueue>()
        .0
        .push_back(Command {
            slot: SlotId(0),
            seq: 1,
            kind: CommandKind::SetEnabled {
                unit_id: 4,
                enabled: false,
            },
        });
    app.update();
    let batch = committed_tick(app.world());
    assert!(
        batch.economy.queues.is_empty(),
        "the toggle itself does not change queued jobs"
    );
    assert!(
        batch
            .enabled
            .iter()
            .any(|row| row.unit == 4 && !row.enabled)
    );
    let view = completed_world(app.world());
    let delta = export::delta_for(batch, view, SlotId(0));
    assert_eq!(delta.economy.queues.len(), 1);
    assert_eq!(delta.economy.queues[0].producer, wire::UnitId(4));
    assert!(!delta.economy.queues[0].enabled);
    assert!(delta.economy.queues[0].jobs.is_empty());
}

#[test]
fn main_and_output_inventories_keep_distinct_ports() {
    let view = mixed_owner_view();
    let snapshot = export::snapshot_for(&view, SlotId(0));
    assert!(
        snapshot
            .economy
            .inventories
            .iter()
            .any(|row| { row.unit == wire::UnitId(4) && row.port == wire::InventoryPort::Main })
    );
    assert!(
        snapshot
            .economy
            .inventories
            .iter()
            .any(|row| { row.unit == wire::UnitId(4) && row.port == wire::InventoryPort::Output })
    );
}

#[test]
fn weapon_effective_damage_preserves_checked_error() {
    let mut view = mixed_owner_view();
    view.m3.raw_weapons = vec![RawWeaponAudit {
        unit: 7,
        enabled: true,
        cooldown: 0,
        effective_damage: Err(turts_sim::RejectReason::ArithmeticOverflow),
        status: RawWeaponStatusAudit::Ready,
        last_target: None,
        ordered_target_fired: None,
    }];
    let snapshot = export::snapshot_for(&view, SlotId(0));
    assert_eq!(
        snapshot.weapons[0].damage,
        Err(wire::CommandRejectReason::ArithmeticOverflow)
    );
}

#[test]
fn empty_state_produces_empty_m3_snapshot_and_delta() {
    let mut view = mixed_owner_view();
    view.m3.raw_belts.clear();
    view.m3.raw_inserters.clear();
    view.m3.raw_extractors.clear();
    view.m3.raw_weapons.clear();
    view.m3.raw_healths.clear();
    view.m3.research.clear();
    let snapshot = export::snapshot_for(&view, SlotId(0));
    assert!(snapshot.belts.is_empty());
    assert!(snapshot.inserters.is_empty());
    assert!(snapshot.extractors.is_empty());
    assert!(snapshot.weapons.is_empty());
    assert!(snapshot.healths.is_empty());
    assert!(snapshot.research.is_empty());
    let batch = test_batch(3);
    let delta = export::delta_for(&batch, &view, SlotId(0));
    assert!(delta.belts.is_empty());
    assert!(delta.inserters.is_empty());
    assert!(delta.extractors.is_empty());
    assert!(delta.weapons.is_empty());
    assert!(delta.healths.is_empty());
    assert!(delta.research.is_empty());
}

#[test]
fn output_inventory_delta_retains_owner_and_output_port() {
    let view = mixed_owner_view();
    let mut batch = test_batch(view.tick);
    batch.output_inventories = view.m3.raw_output_inventories.clone();
    let owner = export::delta_for(&batch, &view, SlotId(0));
    assert!(
        owner
            .economy
            .inventories
            .iter()
            .any(|row| { row.unit == wire::UnitId(4) && row.port == wire::InventoryPort::Output })
    );
    let opponent = export::delta_for(&batch, &view, SlotId(1));
    assert!(opponent.economy.inventories.is_empty());
}

/// A belt line of slot 0 with the pieces 81, 83 and 82, and one item on each piece. The units 81 and
/// 83 are in the view; the unit 82 is not (a piece with no unit record).
fn view_with_a_line_of_slot_0() -> (turts_sim::WorldView, RawBeltAudit) {
    let mut view = mixed_owner_view();
    for unit_id in [81, 83] {
        view.units.push(UnitState {
            unit_id,
            content_id: "forge:belt".into(),
            owner_slot: 0,
            facing: None,
            pos: Vec2::new(24.0 + unit_id as f32, 8.0),
        });
    }
    // A `WorldView` is sorted by unit id (`turts_sim::world::snapshot`); the export reads it by
    // binary search.
    view.units.sort_by_key(|unit| unit.unit_id);
    let piece = |unit| RawBeltPieceAudit {
        unit,
        slots: vec![RawBeltSlotAudit {
            item_index: 1,
            item: Some(turts_mod_api::ContentId::parse("forge:shell").unwrap()),
        }],
    };
    let line = RawBeltAudit {
        first_piece: 81,
        definition: turts_mod_api::ContentId::parse("forge:belt").unwrap(),
        owner_slot: 0,
        slots_per_piece: 1,
        slots_per_second: 2,
        rate_carry: 0,
        raw_slots: vec![],
        pieces: vec![piece(81), piece(83), piece(82)],
    };
    view.m3.raw_belts.push(line.clone());
    (view, line)
}

fn pieces(records: &[wire::BeltPieceRecord]) -> Vec<u32> {
    let mut ids: Vec<u32> = records.iter().map(|row| row.piece.0).collect();
    ids.sort_unstable();
    ids
}

/// Belt decision 7 (2026-12-02): a player sees the items on a belt piece where the player sees the
/// piece. With no fog each slot gets the record of each piece that has a unit record, also a piece
/// of the other slot. Red on the rule "owner only": slot 1 then gets no record of 81 and 83, and
/// slot 0 no record of 80.
#[test]
fn each_slot_gets_the_belt_record_of_each_piece_in_its_view() {
    let (view, line) = view_with_a_line_of_slot_0();
    let mut batch = test_batch(view.tick);
    batch.belts.push(line);
    for slot in [SlotId(0), SlotId(1)] {
        let snapshot = export::snapshot_for(&view, slot);
        let ids = pieces(&snapshot.belts);
        for piece in [80, 81, 83] {
            assert!(ids.contains(&piece), "slot {} piece {piece}", slot.0);
        }
        assert!(!ids.contains(&82), "a piece with no unit record");
        assert!(
            snapshot
                .belts
                .iter()
                .all(|row| snapshot.units.iter().any(|unit| unit.unit_id == row.piece)),
            "a belt record never names a unit that the snapshot does not hold"
        );
        assert_eq!(
            pieces(&export::delta_for(&batch, &view, slot).belts),
            [81, 83],
            "the delta of slot {}",
            slot.0
        );
    }
}

/// The belt record follows the unit record under a visibility policy: slot 1 sees its own units and
/// the unit 81 of slot 0, and does not see the unit 83 of slot 0. Both export paths (the projected
/// view and the permitted geometry) use the rule of the unit record. Red when the belt record has
/// its own rule: with "owner only" slot 1 gets no record of 81; with "all pieces" it gets 83.
#[test]
fn a_slot_gets_the_belt_record_of_a_foreign_piece_only_when_it_sees_the_piece() {
    use permissions::{ObservationArea, ObservationPermissions};
    struct SeesUnit81;
    impl ObservationPermissions for SeesUnit81 {
        fn unit_visible(&self, viewer: u8, id: u32, owner: u8) -> bool {
            viewer == owner || id == 81
        }
        fn node_visible(&self, _: u8, _: u32) -> bool {
            true
        }
        fn area_observed(&self, _: u8, _: ObservationArea) -> bool {
            false
        }
    }
    let (view, line) = view_with_a_line_of_slot_0();
    let slot = SlotId(1);
    let (projected, history) = export::snapshot_for_with_permissions(&view, slot, &SeesUnit81);
    let permitted = export::PermittedBaseline::capture(&view, slot, &SeesUnit81).state;
    for (path, snapshot) in [("projected view", &projected), ("geometry", &permitted)] {
        let units: Vec<u32> = snapshot.units.iter().map(|unit| unit.unit_id.0).collect();
        assert!(units.contains(&81) && !units.contains(&83), "{path}");
        assert_eq!(pieces(&snapshot.belts), [80, 81], "{path}");
    }
    // The owner still gets all its pieces, and not the piece 80 of slot 1 that it does not see.
    let owner = export::snapshot_for_with_permissions(&view, SlotId(0), &SeesUnit81).0;
    let owner_pieces = pieces(&owner.belts);
    assert!(owner_pieces.contains(&81) && owner_pieces.contains(&83));
    assert!(!owner_pieces.contains(&80));

    // A change of the line: the item of the hidden piece 83 goes away, the piece 81 does not change.
    // Slot 1 gets no belt record: a second copy of the record of 81 would show hidden activity.
    let mut next = view.clone();
    next.tick += 1;
    let mut changed = line.clone();
    changed.pieces[1].slots[0].item = None;
    *next.m3.raw_belts.last_mut().unwrap() = changed.clone();
    let mut batch = test_batch(next.tick);
    batch.belts.push(changed.clone());
    let (delta, history) =
        export::delta_for_with_permissions(&batch, &next, slot, &SeesUnit81, &history)
            .expect("the visible units did not change");
    assert!(delta.belts.is_empty(), "{:?}", delta.belts);

    // A change of the piece 81: slot 1 gets its record, and no record of 83.
    let mut last = next.clone();
    last.tick += 1;
    changed.pieces[0].slots[0].item = None;
    *last.m3.raw_belts.last_mut().unwrap() = changed.clone();
    let mut batch = test_batch(last.tick);
    batch.belts.push(changed);
    let (delta, _) = export::delta_for_with_permissions(&batch, &last, slot, &SeesUnit81, &history)
        .expect("the visible units did not change");
    assert_eq!(pieces(&delta.belts), [81]);
    assert_eq!(delta.belts[0].slots, [None]);
}

#[test]
fn snapshot_omits_belt_pieces_without_unit_record() {
    let mut view = mixed_owner_view();
    view.units.retain(|unit| unit.unit_id != 80);
    let snapshot = export::snapshot_for(&view, SlotId(1));
    assert!(
        snapshot
            .belts
            .iter()
            .all(|row| row.piece != wire::UnitId(80))
    );
}

// Independent foundation review: completion order must survive snapshot and delta export,
// while another slot's armour technologies remain private.
#[test]
fn armour_completion_order_is_private_and_preserved_in_snapshot_and_delta() {
    let mut view = mixed_owner_view();
    let row = |slot, name: &str, ordinal| RawResearchAudit {
        slot,
        technology: turts_mod_api::ContentId::parse(name).unwrap(),
        armour_ordinal: ordinal,
    };
    view.m3.research = vec![
        row(0, "forge:a_type_row", Some(2)),
        row(0, "forge:m_unrelated", None),
        row(0, "forge:z_flat_first", Some(0)),
        row(1, "forge:enemy_secret", Some(1)),
    ];
    let mut batch = test_batch(9);
    batch.research = view.m3.research.clone();
    for records in [
        export::snapshot_for(&view, SlotId(0)).research,
        export::delta_for(&batch, &view, SlotId(0)).research,
    ] {
        assert_eq!(
            records.len(),
            1,
            "research must contain only the recipient slot"
        );
        assert_eq!(records[0].slot, wire::SlotId(0));
        assert_eq!(
            records[0].armour_order,
            ["forge:z_flat_first", "forge:a_type_row"],
            "armour completion order must survive export without leaking enemy upgrades"
        );
        assert_eq!(records[0].completed.len(), 3);
        assert!(!records[0].completed.iter().any(|id| id.contains("enemy")));
    }
    let enemy = export::snapshot_for(&view, SlotId(1));
    assert_eq!(enemy.research.len(), 1);
    assert_eq!(enemy.research[0].armour_order, ["forge:enemy_secret"]);
}

#[test]
fn borrowed_permitted_capture_matches_the_previous_projection_for_every_reference_family() {
    use permissions::{ObservationArea, ObservationPermissions};
    use turts_sim::economy::{views::*, views_m3::*};
    struct Policy(u32);
    impl ObservationPermissions for Policy {
        fn unit_visible(&self, _: u8, id: u32, _: u8) -> bool {
            self.0 & (1 << (id % 3)) != 0
        }
        fn node_visible(&self, _: u8, id: u32) -> bool {
            self.0 & (1 << (id % 3)) != 0
        }
        fn area_observed(&self, _: u8, _: ObservationArea) -> bool {
            false
        }
    }
    let mut view = mixed_owner_view();
    // Synthetic reference fixtures exercise every censorship path. Real public
    // package captures and ordinary work are checked by the SV7 preflight.
    view.m3.raw_healths = view
        .units
        .iter()
        .map(|unit| RawHealthAudit {
            unit: unit.unit_id,
            current: 80,
            max: 80,
        })
        .collect();
    view.m3.raw_inserters[0].source = Some(80);
    view.m3.raw_inserters[0].destination = Some(90);
    view.m3.raw_inserters[1].source = Some(1);
    view.m3.raw_weapons.push(RawWeaponAudit {
        unit: 1,
        enabled: true,
        cooldown: 2,
        effective_damage: Ok(10),
        status: RawWeaponStatusAudit::Cooling,
        last_target: Some(90),
        ordered_target_fired: Some(80),
    });
    view.economy.orders.push(OrderView {
        unit: 1,
        owner_slot: 0,
        node: Some(turts_sim::NodeId(1)),
        receiver: Some(80),
        stage: turts_sim::GatherStage::MovingToNode,
    });
    view.unit_orders.push(UnitOrderView {
        unit_id: 1,
        owner_slot: 0,
        activity: UnitOrderActivityView::Attacking,
        current: Some(UnitOrderSummaryView {
            order: "fixture:attack".into(),
            target: UnitOrderTargetView::Unit(90),
        }),
        queued: vec![
            UnitOrderSummaryView {
                order: "fixture:attack".into(),
                target: UnitOrderTargetView::Unit(80),
            },
            UnitOrderSummaryView {
                order: "fixture:gather".into(),
                target: UnitOrderTargetView::Node(turts_sim::NodeId(1)),
            },
        ],
        last_failure: None,
        rally: None,
    });
    view.economy
        .repairs
        .push(turts_sim::economy::repair::RepairRow {
            repairer: 2,
            target: 80,
            owner_slot: 0,
            state: turts_sim::economy::repair::RepairStatus::Working,
        });
    for slot in [SlotId(0), SlotId(1)] {
        for mask in 0..8 {
            let policy = Policy(mask);
            let expected = export::snapshot_for_with_permissions(&view, slot, &policy).0;
            let actual = export::PermittedBaseline::capture(&view, slot, &policy).state;
            assert_eq!(actual, expected, "slot{} visibility mask{mask}", slot.0);
            assert_eq!(
                postcard::to_allocvec(&actual).unwrap(),
                postcard::to_allocvec(&expected).unwrap()
            );
        }
        assert_eq!(
            export::PermittedBaseline::capture(&view, slot, &permissions::AllVisible).state,
            export::snapshot_for(&view, slot)
        );
    }
}

#[test]
fn recycled_live_names_preserve_snapshot_and_removed_endpoint_patch_bytes() {
    let old_view = mixed_owner_view();
    let slot = SlotId(0);
    let mut next_view = old_view.clone();
    next_view.tick = old_view.tick + 1;
    next_view
        .units
        .iter_mut()
        .find(|u| u.unit_id == 1)
        .unwrap()
        .pos
        .x += 1.;
    next_view.units.retain(|u| u.unit_id != 90);
    let old = export::PermittedBaseline::capture(&old_view, slot, &permissions::AllVisible);
    let expected = export::PermittedBaseline::capture(&next_view, slot, &permissions::AllVisible);
    let mut recycled = old.clone();
    let original_name = recycled
        .state
        .units
        .iter()
        .find(|u| u.unit_id.0 == 1)
        .unwrap()
        .content_id
        .as_ptr();
    let next = recycled.capture_reusing_metadata(&next_view, slot, &permissions::AllVisible);
    assert_eq!(next.state, expected.state);
    assert_eq!(
        next.state
            .units
            .iter()
            .find(|u| u.unit_id.0 == 1)
            .unwrap()
            .content_id
            .as_ptr(),
        original_name
    );
    assert!(
        !recycled
            .state
            .units
            .iter()
            .find(|u| u.unit_id.0 == 90)
            .unwrap()
            .content_id
            .is_empty(),
        "removed endpoint keeps its truthful old name"
    );
    let context = turts_mod_api::KnowledgeBasis {
        match_id: 1,
        map: turts_mod_api::ContentId::parse("forge:fixture").unwrap(),
        tick: next_view.tick,
        phase: turts_mod_api::ObservationPhase::Completed,
    };
    let batch = CommittedTick {
        tick: next_view.tick,
        removed: vec![90],
        effects: vec![
            turts_sim::economy::events::EffectRow::Fired {
                unit: 1,
                target: 90,
                weapon: 0,
                reduced: false,
            },
            turts_sim::economy::events::EffectRow::Destroyed { unit: 90 },
        ],
        ..Default::default()
    };
    let before = old.all_visible_patch(&expected, &batch, slot, &context);
    let after = recycled.all_visible_patch(&next, &batch, slot, &context);
    assert_eq!(
        postcard::to_allocvec(&after).unwrap(),
        postcard::to_allocvec(&before).unwrap()
    );
}
