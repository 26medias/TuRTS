//! Protocol 14: the replica keeps the status effects and the owner changes that the server sends.
//!
//! Red when the replica ignores an owner change (a converted unit would stay with its old owner) or a
//! status list (a stunned unit would show no effect), or when a removed unit keeps its effects.
#[path = "support/repair_catalog.rs"]
mod fixture;

use bevy::platform::time::Instant;
use turts_client::{
    content::ClientContent,
    replica::{DeltaOutcome, Replica, ReplicaContext, SnapshotOutcome},
};
use turts_net_protocol::{
    OwnerChange, Pos, SlotId, Snapshot, SnapshotRecords, StatusKind, StatusRecord, UnitId,
    UnitSnapshot, WorldDelta,
};

fn snapshot(tick: u32) -> Snapshot {
    Snapshot {
        tick,
        units: [(1, "engineer", 0), (3, "engineer", 1)]
            .into_iter()
            .map(|(id, name, slot)| UnitSnapshot {
                unit_id: UnitId(id),
                content_id: format!("skirmish:{name}"),
                owner_slot: SlotId(slot),
                facing: None,
                pos: Pos {
                    x: id as f32 * 4.0,
                    y: 4.0,
                },
                site: false,
            })
            .collect(),
        records: SnapshotRecords {
            statuses: vec![StatusRecord {
                unit: UnitId(3),
                effect: StatusKind::Stun,
                until_tick: 40,
            }],
            ..Default::default()
        },
        ..Default::default()
    }
}

fn replica() -> Replica {
    let mut replica = Replica::new(20);
    replica.set_context(ReplicaContext::new(
        ClientContent {
            catalog: fixture::catalog(),
            ..Default::default()
        },
        0,
    ));
    assert_eq!(
        replica.apply_snapshot(&snapshot(10), Instant::now()),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    replica
}

fn delta(tick: u32) -> WorldDelta {
    WorldDelta {
        tick,
        base_tick: tick - 1,
        ..Default::default()
    }
}

#[test]
fn the_snapshot_holds_the_effects_and_a_delta_replaces_them_only_when_it_carries_a_list() {
    let mut replica = replica();
    assert_eq!(replica.statuses.len(), 1);
    // No list: no change.
    assert_eq!(
        replica.apply_delta(&delta(11), Instant::now()),
        DeltaOutcome::Applied
    );
    assert_eq!(replica.statuses.len(), 1);
    // A list replaces the old one.
    let mut next = delta(12);
    next.records.statuses = Some(vec![StatusRecord {
        unit: UnitId(1),
        effect: StatusKind::Slow { percent: 50 },
        until_tick: 60,
    }]);
    assert_eq!(
        replica.apply_delta(&next, Instant::now()),
        DeltaOutcome::Applied
    );
    assert_eq!(replica.statuses.len(), 1);
    assert_eq!(replica.statuses[0].unit, UnitId(1));
    // An empty list clears every effect.
    let mut clear = delta(13);
    clear.records.statuses = Some(vec![]);
    assert_eq!(
        replica.apply_delta(&clear, Instant::now()),
        DeltaOutcome::Applied
    );
    assert!(replica.statuses.is_empty());
}

#[test]
fn an_owner_change_sets_the_owner_and_a_removed_unit_takes_its_effects() {
    let mut replica = replica();
    let mut change = delta(11);
    change.records.owner_changes = vec![OwnerChange {
        unit: UnitId(3),
        owner: SlotId(0),
    }];
    assert_eq!(
        replica.apply_delta(&change, Instant::now()),
        DeltaOutcome::Applied
    );
    assert_eq!(
        replica.units[&3].owner_slot, 0,
        "the unit changed its owner"
    );
    assert_eq!(replica.units[&1].owner_slot, 0);
    let mut gone = delta(12);
    gone.removed = vec![UnitId(3)];
    assert_eq!(
        replica.apply_delta(&gone, Instant::now()),
        DeltaOutcome::Applied
    );
    assert!(
        replica.statuses.is_empty(),
        "the effects of a removed unit are gone"
    );
}
