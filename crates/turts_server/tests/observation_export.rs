//! Human wire projections share the bot observation permission boundary.
#[allow(dead_code)] // This fixture uses only part of the shared server projection.
#[path = "../src/export.rs"]
mod export;
#[allow(dead_code)] // This fixture uses projection permissions without the bot host.
#[path = "../src/permissions.rs"]
mod permissions;

use permissions::{ObservationArea, ObservationPermissions};
use turts_mod_api::{ContentId, WorldPos};
use turts_sim::economy::{
    events::EffectRow,
    views::{
        NodeView, OrderView, UnitOrderActivityView, UnitOrderSummaryView, UnitOrderTargetView,
        UnitOrderView,
    },
    views_m3::{RawHealthAudit, RawWeaponAudit, RawWeaponStatusAudit},
};
use turts_sim::{CommittedTick, SlotId, WorldView, world::UnitState};

struct Restricted;
impl ObservationPermissions for Restricted {
    fn unit_visible(&self, _: u8, id: u32, _: u8) -> bool {
        id != 99
    }
    fn node_visible(&self, _: u8, id: u32) -> bool {
        id != 99
    }
    fn area_observed(&self, _: u8, _: ObservationArea) -> bool {
        false
    }
}
fn id(text: &str) -> ContentId {
    ContentId::parse(text).unwrap()
}
fn unit(unit_id: u32, owner_slot: u8) -> UnitState {
    UnitState {
        unit_id,
        owner_slot,
        content_id: "test:unit".into(),
        facing: None,
        pos: Default::default(),
    }
}
fn view(hidden: bool) -> WorldView {
    let mut v = WorldView {
        tick: 10,
        units: vec![unit(1, 0), unit(2, 1)],
        ..Default::default()
    };
    if hidden {
        v.units.push(unit(99, 1));
    }
    for n in [1, 99] {
        if n == 1 || hidden {
            v.nodes.push(NodeView {
                id: turts_sim::NodeId(n),
                content_id: id("test:node"),
                pos: WorldPos { x: 4.0, y: 4.0 },
                remaining: 500,
            });
        }
    }
    v.m3.raw_healths = v
        .units
        .iter()
        .map(|u| RawHealthAudit {
            unit: u.unit_id,
            current: 90,
            max: 90,
        })
        .collect();
    v.m3.raw_weapons.push(RawWeaponAudit {
        unit: 1,
        enabled: true,
        cooldown: 0,
        effective_damage: Ok(5),
        status: RawWeaponStatusAudit::Ready,
        last_target: Some(99),
        ordered_target_fired: None,
    });
    v.economy.orders.push(OrderView {
        unit: 1,
        owner_slot: 0,
        node: Some(turts_sim::NodeId(99)),
        receiver: None,
        stage: turts_sim::economy::gather::GatherStage::Gathering,
    });
    v.unit_orders.push(UnitOrderView {
        unit_id: 1,
        owner_slot: 0,
        rally: None,
        activity: UnitOrderActivityView::Attacking,
        current: Some(UnitOrderSummaryView {
            order: "test:attack".into(),
            target: UnitOrderTargetView::Unit(99),
        }),
        queued: vec![UnitOrderSummaryView {
            order: "test:gather".into(),
            target: UnitOrderTargetView::Node(turts_sim::NodeId(99)),
        }],
        last_failure: None,
    });
    v.economy
        .repairs
        .push(turts_sim::economy::repair::RepairRow {
            repairer: 1,
            target: 99,
            owner_slot: 0,
            state: turts_sim::economy::repair::RepairStatus::Working,
        });
    v
}
fn bytes<T: serde::Serialize>(value: &T) -> Vec<u8> {
    postcard::to_vec::<_, 16384>(value)
        .unwrap()
        .as_slice()
        .to_vec()
}

#[test]
fn restricted_snapshot_hides_geometry_and_every_target_reference() {
    let (s, _) = export::snapshot_for_with_permissions(&view(true), SlotId(0), &Restricted);
    assert_eq!(
        s.units.iter().map(|u| u.unit_id.0).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(s.nodes.iter().map(|n| n.id.0).collect::<Vec<_>>(), vec![1]);
    assert_eq!(s.healths.len(), 2);
    assert_eq!(s.weapons[0].last_target, None);
    assert_eq!(s.economy.orders[0].node, None);
    assert_eq!(s.unit_orders[0].current, None);
    assert!(s.unit_orders[0].queued.is_empty());
    assert!(s.records.repairs.is_empty());
    let (absent, _) = export::snapshot_for_with_permissions(&view(false), SlotId(0), &Restricted);
    assert_eq!(
        bytes(&s),
        bytes(&absent),
        "hidden presence cannot affect the transmitted snapshot"
    );
}

/// Protocol 16: an observer learns the maximum health of an enemy unit that it sees (research of the
/// enemy included), and nothing of a unit that it does not see. Red when `max` is not copied from the
/// sim row to the wire record (the max is 0), or when the hidden unit gets a record (a leak of hidden research).
#[test]
fn an_enemy_maximum_health_reaches_an_observer_that_sees_the_unit_and_no_other() {
    let set = |v: &mut WorldView, unit: u32, max: u64| {
        v.m3.raw_healths
            .iter_mut()
            .find(|row| row.unit == unit)
            .unwrap()
            .max = max;
    };
    let mut seen = view(true);
    set(&mut seen, 2, 150); // the enemy has researched +50 % of 100
    set(&mut seen, 99, 300); // the hidden enemy has more
    let (s, _) = export::snapshot_for_with_permissions(&seen, SlotId(0), &Restricted);
    let enemy = s.healths.iter().find(|row| row.unit.0 == 2).unwrap();
    assert_eq!((enemy.current, enemy.max), (90, 150));
    assert!(s.healths.iter().all(|row| row.unit.0 != 99));
    // The hidden research cannot change one byte of the snapshot.
    set(&mut seen, 99, 1);
    let (other, _) = export::snapshot_for_with_permissions(&seen, SlotId(0), &Restricted);
    assert_eq!(bytes(&s), bytes(&other));
    // A delta: the change of the maximum of the unit in sight goes out, the hidden one does not.
    let before = view(true);
    let (_, history) = export::snapshot_for_with_permissions(&before, SlotId(0), &Restricted);
    let mut after = seen.clone();
    after.tick = 11;
    let batch = CommittedTick {
        tick: 11,
        healths: vec![
            RawHealthAudit {
                unit: 2,
                current: 90,
                max: 150,
            },
            RawHealthAudit {
                unit: 99,
                current: 90,
                max: 300,
            },
        ],
        ..Default::default()
    };
    let (delta, _) =
        export::delta_for_with_permissions(&batch, &after, SlotId(0), &Restricted, &history)
            .unwrap();
    assert_eq!(
        delta.healths,
        vec![turts_net_protocol::HealthRecord {
            unit: turts_net_protocol::UnitId(2),
            current: 90,
            max: 150
        }]
    );
}

#[test]
fn own_units_remain_visible_even_when_the_policy_rejects_their_identifier() {
    let mut v = view(true);
    v.units[2].owner_slot = 0;
    let (s, _) = export::snapshot_for_with_permissions(&v, SlotId(0), &Restricted);
    assert!(s.units.iter().any(|u| u.unit_id.0 == 99));
    assert!(s.healths.iter().any(|u| u.unit.0 == 99));
    assert_eq!(
        s.weapons[0].last_target,
        Some(turts_net_protocol::UnitId(99))
    );
}

#[test]
fn restricted_delta_does_not_publish_hidden_changes_death_or_effect_metadata() {
    let before = view(true);
    let (_, history) = export::snapshot_for_with_permissions(&before, SlotId(0), &Restricted);
    let mut after = view(false);
    after.tick = 11;
    let batch = CommittedTick {
        tick: 11,
        removed: vec![99],
        positions: vec![(99, Default::default())],
        healths: vec![RawHealthAudit {
            unit: 99,
            current: 0,
            max: 0,
        }],
        effects: vec![
            EffectRow::Destroyed { unit: 99 },
            EffectRow::Fired {
                unit: 2,
                target: 99,
                weapon: 0,
                reduced: false,
            },
        ],
        ..Default::default()
    };
    let (s, _) =
        export::delta_for_with_permissions(&batch, &after, SlotId(0), &Restricted, &history)
            .unwrap();
    let clean = CommittedTick {
        tick: 11,
        ..Default::default()
    };
    let (absent, _) =
        export::delta_for_with_permissions(&clean, &after, SlotId(0), &Restricted, &history)
            .unwrap();
    assert_eq!(bytes(&s), bytes(&absent));
    assert!(s.removed.is_empty());
    assert!(s.records.effects.is_empty());
    assert!(s.positions.is_empty());
    assert!(s.healths.is_empty());
}

#[test]
fn known_permitted_removal_is_an_event_but_visibility_loss_requires_a_snapshot() {
    let before = view(true);
    let (_, history) = export::snapshot_for_with_permissions(&before, SlotId(0), &Restricted);
    let mut after = before.clone();
    after.tick = 11;
    after.units.retain(|u| u.unit_id != 2);
    after.m3.raw_healths.retain(|u| u.unit != 2);
    let batch = CommittedTick {
        tick: 11,
        removed: vec![2, 77],
        effects: vec![
            EffectRow::Destroyed { unit: 2 },
            EffectRow::Destroyed { unit: 77 },
        ],
        ..Default::default()
    };
    let (delta, _) =
        export::delta_for_with_permissions(&batch, &after, SlotId(0), &Restricted, &history)
            .unwrap();
    assert_eq!(delta.removed, vec![turts_net_protocol::UnitId(2)]);
    assert_eq!(
        delta.records.effects,
        vec![turts_net_protocol::Effect::Destroyed {
            unit: turts_net_protocol::UnitId(2)
        }]
    );
    let no_death = CommittedTick {
        tick: 11,
        ..Default::default()
    };
    assert!(
        export::delta_for_with_permissions(&no_death, &after, SlotId(0), &Restricted, &history)
            .is_err()
    );
}

#[test]
fn censored_reference_changes_do_not_leak_through_duplicate_rows_or_clear_counts() {
    let before = view(true);
    let (_, history) = export::snapshot_for_with_permissions(&before, SlotId(0), &Restricted);
    let mut after = before.clone();
    after.tick = 11;
    let batch = CommittedTick {
        tick: 11,
        weapons: after.m3.raw_weapons.clone(),
        unit_orders: after.unit_orders.clone(),
        repairs: after.economy.repairs.clone(),
        repairs_cleared: vec![1],
        economy: turts_sim::economy::views::EconomyChangesView {
            orders: after.economy.orders.clone(),
            ..Default::default()
        },
        ..Default::default()
    };
    let (hidden, _) =
        export::delta_for_with_permissions(&batch, &after, SlotId(0), &Restricted, &history)
            .unwrap();
    let empty = CommittedTick {
        tick: 11,
        ..Default::default()
    };
    let (absent, _) =
        export::delta_for_with_permissions(&empty, &after, SlotId(0), &Restricted, &history)
            .unwrap();
    assert_eq!(
        bytes(&hidden),
        bytes(&absent),
        "censored candidate changes cannot disclose their count or presence"
    );
}

/// Protocol 14: the status effects of a unit that the policy hides must not reach the wire, and must
/// not change the transmitted bytes. Red when the effects skip the permission filter.
#[test]
fn status_effects_follow_the_permission_boundary() {
    use turts_sim::economy::status::{StatusRow, StatusView};
    let statuses = |hidden: bool| {
        let mut rows = vec![StatusRow {
            unit: 2,
            effect: turts_mod_api::StatusEffect::Stun,
            until: 30,
        }];
        if hidden {
            rows.push(StatusRow {
                unit: 99,
                effect: turts_mod_api::StatusEffect::Slow { percent: 50 },
                until: 40,
            });
        }
        std::sync::Arc::new(StatusView {
            rows,
            changed: true,
        })
    };
    let mut with = view(true);
    with.statuses = Some(statuses(true));
    let mut without = view(false);
    without.statuses = Some(statuses(false));
    let (shown, _) = export::snapshot_for_with_permissions(&with, SlotId(0), &Restricted);
    let (absent, _) = export::snapshot_for_with_permissions(&without, SlotId(0), &Restricted);
    assert_eq!(
        shown.records.statuses,
        vec![turts_net_protocol::StatusRecord {
            unit: turts_net_protocol::UnitId(2),
            effect: turts_net_protocol::StatusKind::Stun,
            until_tick: 30,
        }]
    );
    assert_eq!(
        bytes(&shown),
        bytes(&absent),
        "a hidden effect cannot change the snapshot"
    );
}

/// Protocol 14: an owner change goes to the viewer for a unit that it may see, and an effect list
/// replaces the old list only in the tick in which an effect started or ended.
#[test]
fn a_delta_carries_the_owner_change_and_the_status_list_only_when_they_change() {
    use turts_sim::economy::status::{StatusRow, StatusView};
    let mut before = view(false);
    before.units[1].owner_slot = 1;
    let (_, history) = export::snapshot_for_with_permissions(&before, SlotId(0), &Restricted);
    let mut after = before.clone();
    after.tick = 11;
    after.units[1].owner_slot = 0;
    after.statuses = Some(std::sync::Arc::new(StatusView {
        rows: vec![StatusRow {
            unit: 2,
            effect: turts_mod_api::StatusEffect::DisableWeapon,
            until: 50,
        }],
        changed: true,
    }));
    let batch = CommittedTick {
        tick: 11,
        owner_changes: vec![(2, 0)],
        ..Default::default()
    };
    let (delta, _) =
        export::delta_for_with_permissions(&batch, &after, SlotId(0), &Restricted, &history)
            .expect("no membership change");
    assert_eq!(
        delta.records.owner_changes,
        vec![turts_net_protocol::OwnerChange {
            unit: turts_net_protocol::UnitId(2),
            owner: turts_net_protocol::SlotId(0),
        }]
    );
    assert_eq!(delta.records.statuses.as_ref().map(Vec::len), Some(1));
    // The next tick has the same effect and no change: `None`, not a repeat.
    let mut quiet = after.clone();
    quiet.tick = 12;
    quiet.statuses = Some(std::sync::Arc::new(StatusView {
        rows: after.statuses.as_ref().unwrap().rows.clone(),
        changed: false,
    }));
    let (delta, _) = export::delta_for_with_permissions(
        &CommittedTick {
            tick: 12,
            ..Default::default()
        },
        &quiet,
        SlotId(0),
        &Restricted,
        &history,
    )
    .unwrap_or_else(|_| panic!("a delta"));
    assert!(delta.records.statuses.is_none());
    assert!(delta.records.owner_changes.is_empty());
}
