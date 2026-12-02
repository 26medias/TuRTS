//! Acceptance tests of the game operations (design 11 and 14.10: A4, A5 in part, A7, A16, A18,
//! A19). Each test names the defect that makes it red. They drive the real systems: the
//! operations go in `GameOpQueue` and `SimSet::GameOps` applies them in a real tick.

use std::collections::BTreeMap;

use bevy_app::App;
use bevy_math::Vec2;
use turts_mod_api::{
    Behaviour, ContentId, HealthDef, Placement, ResourceDef, ResourceKind, SourceDef, TargetFilter,
    TargetKind, VisibilityDef, VisibilityGrid, VisionDef, VisionSharing, WeaponRangeMode, WorldPos,
};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};

use super::{
    AreaShape, GameOp, GameOpQueue, GameOpRefusal, GameOpResults, ObjectiveState, UnitFilter,
    events::{DestroyCause, GameEvent, TickGameEvents},
    notices::Notices,
    triggers::{GameAreas, GameTimers},
};
use crate::{
    Command, CommandKind, CommandQueue, CommandResults, OrderCommand, OrderTargetSim, QueueMode,
    SlotId, Tick, UnitId, apply_command,
    economy::{combat::Healths, ledger::EconomyLedger},
    headless_app, install_package,
    outcome::{MatchOutcomes, Outcome, OutcomeReason},
    stage_package,
};

fn cid(text: &str) -> ContentId {
    ContentId::parse(text).unwrap()
}

const CREDITS: &str = "cedar:credits";
const WORKER: &str = "cedar:worker";

struct Options {
    armed: bool,
    fog: bool,
    scripted: Option<Vec<Vec<ContentId>>>,
}

fn options() -> Options {
    Options {
        armed: false,
        fog: false,
        scripted: None,
    }
}

/// Units: 1 depot (slot 0, 8,8, no health), 2 and 3 workers (slot 0), 4 depot (slot 1), 5 and 6
/// workers (slot 1, 52,8 and 52,12). Workers have 100 health. `other` (slot 1, 24,8) is added
/// when `armed`: then unit 2 is a gunner with range 30 and `other` has 3 health.
fn scene(options: Options) -> App {
    let bytes =
        pack_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/cedar"))
            .unwrap();
    let archive = PackageArchive::parse(&bytes).unwrap();
    let mut catalog = archive.content().unwrap();
    catalog.resources.insert(
        cid(CREDITS),
        ResourceDef {
            id: "credits".into(),
            name: "Credits".into(),
            unit_name: "credit".into(),
            kind: ResourceKind::Balance,
        },
    );
    let mut other = catalog.units[&cid(WORKER)].clone();
    other.id = cid("cedar:other");
    other.vision = None;
    other.inventory = None;
    other.gatherer = None;
    other.health = Some(HealthDef {
        max: if options.fog { 100_000 } else { 3 },
    });
    catalog.units.insert(other.id.clone(), other);
    let worker = catalog.units.get_mut(&cid(WORKER)).unwrap();
    worker.health = Some(HealthDef { max: 100 });
    worker.vision = Some(VisionDef {
        radius: 4.0,
        survey: None,
    });
    if options.armed {
        worker.weapon = Some(turts_mod_api::ResolvedWeapon {
            damage_type: None,
            bonus: vec![],
            range: 30.0,
            range_mode: WeaponRangeMode::Centre,
            cooldown_ms: 100,
            damage: 1,
            ammo: None,
            targets: TargetFilter::new(turts_mod_api::SlotRelation::Enemy),
            when_short: vec![],
            convert: None,
            on_hit: Vec::new(),
        });
    }
    let (file, mut map) = archive.maps().unwrap().remove(0);
    map.nodes.truncate(1);
    if options.armed {
        map.nodes.clear();
        map.placements.push(Placement {
            unit: "cedar:other".into(),
            owner_slot: 1,
            pos: WorldPos { x: 24.0, y: 8.0 },
            contents: vec![],
            facing: None,
            start_order: None,
        });
    }
    let mut app = headless_app(20);
    let staged = stage_package(app.world(), catalog, SourceDef { file, value: map }, 20).unwrap();
    install_package(app.world_mut(), staged);
    let world = app.world_mut();
    {
        let mut slots = world.resource_mut::<crate::Slots>();
        slots.claim_at(SlotId(0), 100).unwrap();
        slots.claim_at(SlotId(1), 101).unwrap();
    }
    if options.fog {
        let state = crate::visibility::prepare(
            1,
            cid("cedar:clearing"),
            &VisibilityDef {
                cell_size: 1.0,
                sharing: VisionSharing::OwnSlot,
                memory_limit: Some(10),
                start_locations: Vec::new(),
            },
            VisibilityGrid {
                size: WorldPos { x: 64.0, y: 64.0 },
                cell_size: 1.0,
                columns: 64,
                rows: 64,
            },
            &[0, 1],
        )
        .unwrap();
        world.insert_resource(state);
        crate::visibility::initialize_context(world, 1, &[0, 1]).unwrap();
    }
    if let Some(groups) = options.scripted {
        crate::outcome::install_scripted_rule(world, groups);
        crate::initialize_completed_world(world);
    }
    app
}

fn push(app: &mut App, ops: Vec<GameOp>) {
    app.world_mut().resource_mut::<GameOpQueue>().0.extend(ops);
}

/// Queue `ops` and run one tick. It returns the refusal of each operation (`None` = accepted).
fn run_ops(app: &mut App, ops: Vec<GameOp>) -> Vec<Option<GameOpRefusal>> {
    push(app, ops);
    app.update();
    app.world()
        .resource::<GameOpResults>()
        .0
        .iter()
        .map(|result| result.outcome.err())
        .collect()
}

fn one(app: &mut App, op: GameOp) -> Option<GameOpRefusal> {
    run_ops(app, vec![op]).remove(0)
}

fn events(app: &App) -> Vec<GameEvent> {
    app.world().resource::<TickGameEvents>().events.clone()
}

fn exists(app: &App, unit: u32) -> bool {
    crate::unit_entity(app.world(), unit).is_some()
}

fn owner(app: &App, unit: u32) -> u8 {
    app.world()
        .get::<crate::Owner>(crate::unit_entity(app.world(), unit).unwrap())
        .unwrap()
        .0
        .0
}

fn health(app: &App, unit: u32) -> Option<u64> {
    app.world().resource::<Healths>().0.get(&unit).copied()
}

fn balance(app: &App, slot: u8) -> u64 {
    app.world()
        .resource::<EconomyLedger>()
        .balances
        .get(&(slot, cid(CREDITS)))
        .map_or(0, |account| account.on_hand)
}

fn move_order(units: Vec<u32>, x: f32, y: f32) -> OrderCommand {
    OrderCommand {
        order: cid("cedar:order_move"),
        behaviour: Behaviour::Move,
        target_kind: TargetKind::Point,
        policy: None,
        units,
        target: OrderTargetSim::Point(Vec2::new(x, y)),
        queue: QueueMode::Replace,
        group: 0,
        allowed_units: vec![],
        queue_depth: 16,
    }
}

fn circle(x: f32, y: f32, radius: f32) -> AreaShape {
    AreaShape::Circle { x, y, radius }
}

// ---- A4: spawn_unit, remove_unit, damage, heal, add_balance, change_owner ------------------

/// Red when: `spawn_unit` skips the unit registry (no unit), skips the owner check (a bad slot
/// is accepted), skips the free-place search (a unit lands on the depot), or writes no
/// `SpawnedThisTick` (no `unit_spawned` event).
#[test]
fn a4_spawn_unit_is_accepted_at_a_free_place_and_refused_with_its_reason() {
    let mut app = scene(options());
    // The point (8,8) is the depot (radius 2). The unit must land at a free point within 8 m.
    let accepted = one(
        &mut app,
        GameOp::SpawnUnit {
            unit_type: cid(WORKER),
            owner: 1,
            pos: [8.0, 8.0],
        },
    );
    assert_eq!(accepted, None);
    let spawned = app.world().resource::<GameOpResults>().0[0]
        .outcome
        .unwrap()
        .unit
        .expect("the spawned unit id");
    assert!(exists(&app, spawned));
    assert_eq!(owner(&app, spawned), 1);
    let at = app
        .world()
        .get::<crate::Position>(crate::unit_entity(app.world(), spawned).unwrap())
        .unwrap()
        .0;
    assert!(
        at.distance(Vec2::new(8.0, 8.0)) <= super::SPAWN_REACH,
        "{at:?}"
    );
    assert!(
        at.distance(Vec2::new(8.0, 8.0)) >= 2.5,
        "overlaps the depot: {at:?}"
    );
    assert!(
        events(&app).contains(&GameEvent::UnitSpawned {
            unit: spawned,
            unit_type: WORKER.into(),
            owner: 1
        }),
        "{:?}",
        events(&app)
    );
    assert!(
        app.world()
            .resource::<crate::CommittedTick>()
            .spawned
            .iter()
            .any(|state| state.unit_id == spawned),
        "CommittedTick.spawned lists the unit"
    );
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::SpawnUnit {
                unit_type: cid("cedar:nothing"),
                owner: 1,
                pos: [30.0, 30.0],
            },
            GameOp::SpawnUnit {
                unit_type: cid(WORKER),
                owner: crate::slots::SLOT_COUNT,
                pos: [30.0, 30.0],
            },
            GameOp::SpawnUnit {
                unit_type: cid(WORKER),
                owner: 1,
                pos: [-100.0, -100.0],
            },
            GameOp::SpawnUnit {
                unit_type: cid(WORKER),
                owner: 1,
                pos: [f32::NAN, 1.0],
            },
        ],
    );
    assert_eq!(
        refusals,
        vec![
            Some(GameOpRefusal::UnknownType),
            Some(GameOpRefusal::BadSlot),
            Some(GameOpRefusal::NoFreePlace),
            Some(GameOpRefusal::BadPosition),
        ]
    );
}

/// Red when: `remove_unit` leaves the unit, or the `unit_destroyed` event misses the type, the
/// owner or the cause (the unit is gone when the batch is built).
#[test]
fn a4_remove_unit_is_accepted_and_an_unknown_unit_is_refused() {
    let mut app = scene(options());
    assert_eq!(one(&mut app, GameOp::RemoveUnit { unit: 3 }), None);
    assert!(!exists(&app, 3));
    assert!(
        events(&app).contains(&GameEvent::UnitDestroyed {
            unit: 3,
            unit_type: WORKER.into(),
            owner: 0,
            cause: DestroyCause::Removed,
            killer_unit: None,
            killer_slot: None,
        }),
        "{:?}",
        events(&app)
    );
    assert_eq!(
        one(&mut app, GameOp::RemoveUnit { unit: 3 }),
        Some(GameOpRefusal::UnknownUnit)
    );
}

/// Red when: damage can kill with a killer, or does not destroy at 0 health, or applies more
/// than the health, or a unit with no health takes damage.
#[test]
fn a4_damage_hurts_then_destroys_with_no_killer_and_refuses_bad_input() {
    let mut app = scene(options());
    assert_eq!(
        one(
            &mut app,
            GameOp::Damage {
                unit: 2,
                amount: 40
            }
        ),
        None
    );
    assert_eq!(health(&app, 2), Some(60));
    // Damage past the health destroys: cause Killed, no killer.
    assert_eq!(
        one(
            &mut app,
            GameOp::Damage {
                unit: 2,
                amount: 500
            }
        ),
        None
    );
    assert!(!exists(&app, 2));
    assert!(
        events(&app).contains(&GameEvent::UnitDestroyed {
            unit: 2,
            unit_type: WORKER.into(),
            owner: 0,
            cause: DestroyCause::Killed,
            killer_unit: None,
            killer_slot: None,
        }),
        "{:?}",
        events(&app)
    );
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::Damage {
                unit: 99,
                amount: 1,
            },
            GameOp::Damage { unit: 3, amount: 0 },
            GameOp::Damage { unit: 1, amount: 1 },
        ],
    );
    assert_eq!(
        refusals,
        vec![
            Some(GameOpRefusal::UnknownUnit),
            Some(GameOpRefusal::AmountOutOfRange),
            Some(GameOpRefusal::NoHealth),
        ]
    );
}

/// Red when: heal goes past the maximum health of the type, or a unit with no health is healed.
#[test]
fn a4_heal_is_capped_at_the_maximum_and_refuses_bad_input() {
    let mut app = scene(options());
    assert_eq!(
        one(
            &mut app,
            GameOp::Damage {
                unit: 3,
                amount: 70
            }
        ),
        None
    );
    assert_eq!(
        one(
            &mut app,
            GameOp::Heal {
                unit: 3,
                amount: 20
            }
        ),
        None
    );
    assert_eq!(health(&app, 3), Some(50));
    assert_eq!(
        one(
            &mut app,
            GameOp::Heal {
                unit: 3,
                amount: 1000
            }
        ),
        None
    );
    assert_eq!(health(&app, 3), Some(100), "capped at the maximum");
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::Heal {
                unit: 99,
                amount: 1,
            },
            GameOp::Heal { unit: 1, amount: 1 },
            GameOp::Heal { unit: 3, amount: 0 },
        ],
    );
    assert_eq!(
        refusals,
        vec![
            Some(GameOpRefusal::UnknownUnit),
            Some(GameOpRefusal::NoHealth),
            Some(GameOpRefusal::AmountOutOfRange),
        ]
    );
}

/// Red when: a debit goes below zero, a credit does not reach the ledger, or a bad resource,
/// slot or overflow is accepted.
#[test]
fn a4_add_balance_credits_debits_never_below_zero_and_refuses_bad_input() {
    let mut app = scene(options());
    assert_eq!(
        one(
            &mut app,
            GameOp::AddBalance {
                slot: 0,
                resource: cid(CREDITS),
                amount: 30
            }
        ),
        None
    );
    assert_eq!(balance(&app, 0), 30);
    assert_eq!(
        one(
            &mut app,
            GameOp::AddBalance {
                slot: 0,
                resource: cid(CREDITS),
                amount: -50
            }
        ),
        None
    );
    assert_eq!(balance(&app, 0), 0, "never below zero");
    app.world_mut()
        .resource_mut::<EconomyLedger>()
        .balances
        .get_mut(&(1, cid(CREDITS)))
        .unwrap()
        .on_hand = u64::MAX - 1;
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::AddBalance {
                slot: 0,
                resource: cid("cedar:wood"),
                amount: 1,
            },
            GameOp::AddBalance {
                slot: 9,
                resource: cid(CREDITS),
                amount: 1,
            },
            GameOp::AddBalance {
                slot: 1,
                resource: cid(CREDITS),
                amount: 5,
            },
            GameOp::AddBalance {
                slot: 1,
                resource: cid(CREDITS),
                amount: 0,
            },
        ],
    );
    assert_eq!(
        refusals,
        vec![
            Some(GameOpRefusal::UnknownResource),
            Some(GameOpRefusal::BadSlot),
            Some(GameOpRefusal::Overflow),
            Some(GameOpRefusal::AmountOutOfRange),
        ]
    );
    assert_eq!(balance(&app, 1), u64::MAX - 1, "a refusal changes nothing");
}

/// Red when: the owner does not change, or a bad slot or an unknown unit is accepted.
#[test]
fn a4_change_owner_moves_the_unit_and_refuses_bad_input() {
    let mut app = scene(options());
    assert_eq!(
        one(
            &mut app,
            GameOp::ChangeOwner {
                units: vec![2, 3],
                slot: 1
            }
        ),
        None
    );
    assert_eq!((owner(&app, 2), owner(&app, 3)), (1, 1));
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::ChangeOwner {
                units: vec![99],
                slot: 1,
            },
            GameOp::ChangeOwner {
                units: vec![2],
                slot: 9,
            },
        ],
    );
    assert_eq!(
        refusals,
        vec![
            Some(GameOpRefusal::UnknownUnit),
            Some(GameOpRefusal::BadSlot)
        ]
    );
}

/// Red when: an area or filter form ignores its filter (owner, type, shape), ignores the
/// 1,024-row bound, or accepts a bad shape.
#[test]
fn a4_area_and_filter_forms_use_their_filter_and_refuse_bad_input() {
    let mut app = scene(options());
    // Slot 0 units are at (12,8) and (12,12); slot 1 units are far away.
    let filter = UnitFilter {
        owner: Some(0),
        unit_type: Some(cid(WORKER)),
        area: Some(circle(12.0, 10.0, 3.0)),
    };
    assert_eq!(
        one(
            &mut app,
            GameOp::DamageArea {
                filter: filter.clone(),
                amount: 10
            }
        ),
        None
    );
    assert_eq!((health(&app, 2), health(&app, 3)), (Some(90), Some(90)));
    assert_eq!((health(&app, 5), health(&app, 6)), (Some(100), Some(100)));
    assert_eq!(
        one(
            &mut app,
            GameOp::RemoveUnits {
                filter: UnitFilter {
                    owner: Some(1),
                    ..filter
                }
            }
        ),
        None,
        "a filter that matches nothing is accepted and touches nothing"
    );
    assert!(exists(&app, 5));
    assert_eq!(
        one(
            &mut app,
            GameOp::RemoveUnits {
                filter: UnitFilter {
                    owner: Some(1),
                    unit_type: Some(cid(WORKER)),
                    area: None
                }
            }
        ),
        None
    );
    assert!(!exists(&app, 5) && !exists(&app, 6) && exists(&app, 2));
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::DamageArea {
                filter: UnitFilter {
                    area: Some(circle(1.0, 1.0, 0.0)),
                    ..Default::default()
                },
                amount: 1,
            },
            GameOp::RemoveUnits {
                filter: UnitFilter {
                    unit_type: Some(cid("cedar:nothing")),
                    ..Default::default()
                },
            },
        ],
    );
    assert_eq!(
        refusals,
        vec![
            Some(GameOpRefusal::BadShape),
            Some(GameOpRefusal::UnknownType)
        ]
    );
}

/// Red when: the 1,024-row bound of a filter form is not enforced.
#[test]
fn a4_a_filter_that_matches_too_many_units_is_refused_and_changes_nothing() {
    let mut app = scene(options());
    let kind = app
        .world()
        .resource::<crate::UnitTypes>()
        .find(WORKER)
        .unwrap();
    let positions: Vec<Vec2> = (0..1030)
        .map(|index| Vec2::new(30.0 + (index % 30) as f32 * 0.1, 30.0))
        .collect();
    let ids = crate::spawn_synthetic_units(app.world_mut(), kind, &positions).unwrap();
    assert_eq!(ids.len(), 1030);
    assert_eq!(
        one(
            &mut app,
            GameOp::RemoveUnits {
                filter: UnitFilter::default()
            }
        ),
        Some(GameOpRefusal::TooManyUnits)
    );
    assert!(exists(&app, ids[0]) && exists(&app, 1));
}

/// Red when: more than 256 operations of one batch are applied.
#[test]
fn a4_operations_past_the_cap_of_one_batch_are_refused_with_over_cap() {
    let mut app = scene(options());
    let ops = (0..super::MAX_OPS_PER_BATCH + 3)
        .map(|_| GameOp::AddBalance {
            slot: 0,
            resource: cid(CREDITS),
            amount: 1,
        })
        .collect();
    let refusals = run_ops(&mut app, ops);
    assert_eq!(
        refusals.iter().filter(|r| r.is_none()).count(),
        super::MAX_OPS_PER_BATCH
    );
    assert!(
        refusals[super::MAX_OPS_PER_BATCH..]
            .iter()
            .all(|r| *r == Some(GameOpRefusal::OverCap))
    );
    assert_eq!(balance(&app, 0), super::MAX_OPS_PER_BATCH as u64);
    let refused: Vec<_> = events(&app)
        .into_iter()
        .filter_map(|event| match event {
            GameEvent::OperationRefused { index, reason, .. } => Some((index, reason)),
            _ => None,
        })
        .collect();
    assert_eq!(refused.len(), 3);
    assert_eq!(
        refused[0],
        (super::MAX_OPS_PER_BATCH as u32, "over_cap".to_string())
    );
}

// ---- A4: timers, areas, notices -------------------------------------------------------------

/// Red when: a timer fires at the wrong tick, a repeating timer stops, a cancelled timer fires,
/// or the limit of 256 timers is not enforced.
#[test]
fn a4_timers_fire_on_their_tick_repeat_cancel_and_are_bounded() {
    let mut app = scene(options());
    assert_eq!(
        run_ops(
            &mut app,
            vec![
                GameOp::SetTimer {
                    id: "once".into(),
                    ticks: 3,
                    repeat: false
                },
                GameOp::SetTimer {
                    id: "every".into(),
                    ticks: 2,
                    repeat: true
                },
                GameOp::SetTimer {
                    id: "gone".into(),
                    ticks: 2,
                    repeat: false
                },
                GameOp::CancelTimer { id: "gone".into() },
                GameOp::CancelTimer { id: "never".into() },
                GameOp::SetTimer {
                    id: "zero".into(),
                    ticks: 0,
                    repeat: false
                },
            ]
        ),
        vec![
            None,
            None,
            None,
            None,
            Some(GameOpRefusal::UnknownTimer),
            Some(GameOpRefusal::AmountOutOfRange)
        ]
    );
    let start = app.world().resource::<Tick>().0;
    let mut fired: Vec<(u32, String)> = Vec::new();
    for _ in 0..6 {
        app.update();
        let tick = app.world().resource::<Tick>().0;
        for event in events(&app) {
            if let GameEvent::Timer { id } = event {
                fired.push((tick - start, id));
            }
        }
    }
    // The ops ran in tick `start`: "once" is due in start + 3, "every" in start + 2, + 4, + 6.
    assert_eq!(
        fired,
        vec![
            (2, "every".into()),
            (3, "once".into()),
            (4, "every".into()),
            (6, "every".into()),
        ],
        "a timer set in tick S for n ticks fires in tick S + n"
    );
    assert!(!app.world().resource::<GameTimers>().contains("once"));
    let flood = |range: std::ops::Range<usize>| -> Vec<GameOp> {
        range
            .map(|index| GameOp::SetTimer {
                id: format!("t{index}"),
                ticks: 100,
                repeat: false,
            })
            .collect()
    };
    // Two batches: one batch holds at most 256 operations.
    assert!(run_ops(&mut app, flood(0..200)).iter().all(Option::is_none));
    let refusals = run_ops(&mut app, flood(200..super::MAX_TIMERS + 1));
    assert_eq!(
        *refusals.last().unwrap(),
        Some(GameOpRefusal::TooManyTimers)
    );
    assert!(app.world().resource::<GameTimers>().len() <= super::MAX_TIMERS);
}

/// Red when: the engine does not test areas (no event), tests them against stale positions, or
/// the limit of 64 areas is not enforced.
#[test]
fn a4_areas_send_entered_and_left_and_are_bounded() {
    let mut app = scene(options());
    // The area holds the workers 2 and 3 at once.
    assert_eq!(
        run_ops(
            &mut app,
            vec![
                GameOp::RegisterArea {
                    id: "yard".into(),
                    shape: circle(12.0, 10.0, 3.0)
                },
                GameOp::RegisterArea {
                    id: "bad".into(),
                    shape: circle(1.0, 1.0, -1.0)
                },
                GameOp::RemoveArea { id: "never".into() },
            ]
        ),
        vec![
            None,
            Some(GameOpRefusal::BadShape),
            Some(GameOpRefusal::UnknownArea)
        ]
    );
    let entered: Vec<_> = events(&app)
        .into_iter()
        .filter_map(|event| match event {
            GameEvent::AreaEntered {
                area,
                unit,
                unit_type,
                owner,
            } => Some((area, unit, unit_type, owner)),
            _ => None,
        })
        .collect();
    assert_eq!(
        entered,
        vec![
            ("yard".to_string(), 2, WORKER.to_string(), 0),
            ("yard".to_string(), 3, WORKER.to_string(), 0)
        ],
        "ascending unit id"
    );
    // Unit 2 walks out: it leaves the area, with its type and owner.
    assert!(
        apply_command(
            app.world_mut(),
            &Command {
                slot: SlotId(0),
                seq: 1,
                kind: CommandKind::MoveTo {
                    unit_ids: vec![2],
                    target: Vec2::new(30.0, 8.0)
                },
            },
        )
        .outcome
        .is_ok()
    );
    let mut left = Vec::new();
    for _ in 0..200 {
        app.update();
        for event in events(&app) {
            if let GameEvent::AreaLeft {
                area, unit, owner, ..
            } = event
            {
                left.push((area, unit, owner));
            }
        }
    }
    assert_eq!(left, vec![("yard".to_string(), 2, 0)]);
    // The area ends with the unit 3 inside: removing the unit sends area_left.
    assert_eq!(one(&mut app, GameOp::RemoveUnit { unit: 3 }), None);
    assert!(
        events(&app)
            .iter()
            .any(|e| matches!(e, GameEvent::AreaLeft { unit: 3, .. }))
    );
    let flood: Vec<GameOp> = (0..super::MAX_AREAS + 1)
        .map(|index| GameOp::RegisterArea {
            id: format!("a{index}"),
            shape: circle(30.0, 30.0, 1.0),
        })
        .collect();
    let refusals = run_ops(&mut app, flood);
    assert_eq!(*refusals.last().unwrap(), Some(GameOpRefusal::TooManyAreas));
    assert!(app.world().resource::<GameAreas>().len() <= super::MAX_AREAS);
}

/// Red when: a message or objective reaches the wrong slot, a text of 201 characters is
/// accepted, the 9th objective is accepted, or a message never expires.
#[test]
fn a4_messages_and_objectives_are_state_per_slot_with_limits() {
    let mut app = scene(options());
    let long = "x".repeat(super::MAX_TEXT_CHARS + 1);
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::Message {
                slots: vec![0],
                text: "Wave 1".into(),
                seconds: 1,
            },
            GameOp::Message {
                slots: vec![0],
                text: long.clone(),
                seconds: 1,
            },
            GameOp::Message {
                slots: vec![9],
                text: "x".into(),
                seconds: 1,
            },
            GameOp::SetObjective {
                slots: vec![1],
                id: "hill".into(),
                text: "Hold the hill".into(),
                state: ObjectiveState::Active,
            },
            GameOp::SetObjective {
                slots: vec![1],
                id: "hill".into(),
                text: "Hold the hill".into(),
                state: ObjectiveState::Done,
            },
        ],
    );
    assert_eq!(
        refusals,
        vec![
            None,
            Some(GameOpRefusal::TextTooLong),
            Some(GameOpRefusal::BadSlot),
            None,
            None
        ]
    );
    let notices = app.world().resource::<Notices>().clone();
    assert_eq!(notices.slots[0].messages.len(), 1);
    assert!(
        notices.slots[1].messages.is_empty(),
        "slot 1 gets no message of slot 0"
    );
    assert!(notices.slots[0].objectives.is_empty());
    assert_eq!(
        notices.slots[1].objectives.len(),
        1,
        "the same id is one objective"
    );
    assert_eq!(notices.slots[1].objectives[0].state, ObjectiveState::Done);
    let objectives: Vec<GameOp> = (0..super::MAX_OBJECTIVES_PER_SLOT + 1)
        .map(|index| GameOp::SetObjective {
            slots: vec![0],
            id: format!("o{index}"),
            text: "t".into(),
            state: ObjectiveState::Active,
        })
        .collect();
    let refusals = run_ops(&mut app, objectives);
    assert_eq!(
        *refusals.last().unwrap(),
        Some(GameOpRefusal::TooManyObjectives)
    );
    assert_eq!(
        app.world().resource::<Notices>().slots[0].objectives.len(),
        super::MAX_OBJECTIVES_PER_SLOT
    );
    for _ in 0..25 {
        app.update();
    }
    assert!(
        app.world().resource::<Notices>().slots[0]
            .messages
            .is_empty(),
        "a message of 1 second is gone after 25 ticks at 20 Hz"
    );
}

// ---- A4, A16, A18: orders ----------------------------------------------------------------

/// Red when: `order` skips the owner check (a slot orders a unit of another slot) or does not
/// reach the order path (the unit gets no move target).
#[test]
fn a4_order_is_accepted_for_the_owner_and_refused_for_another_slot() {
    let mut app = scene(options());
    assert_eq!(
        one(
            &mut app,
            GameOp::Order {
                slot: 0,
                order: Box::new(move_order(vec![2], 30.0, 30.0))
            }
        ),
        None
    );
    let result = &app.world().resource::<GameOpResults>().0[0];
    assert_eq!(result.orders.len(), 1);
    assert_eq!(result.orders[0].units.accepted, vec![2]);
    assert!(
        app.world()
            .get::<crate::MoveTarget>(crate::unit_entity(app.world(), 2).unwrap())
            .is_some()
            || app
                .world()
                .get::<crate::UnitOrders>(crate::unit_entity(app.world(), 2).unwrap())
                .is_some_and(|orders| orders.current.is_some()),
        "unit 2 has an order"
    );
    // Unit 5 belongs to slot 1: an order of slot 0 on it is refused with the normal reason.
    let refusal = one(
        &mut app,
        GameOp::Order {
            slot: 0,
            order: Box::new(move_order(vec![5], 30.0, 30.0)),
        },
    );
    assert!(
        matches!(
            refusal,
            Some(GameOpRefusal::Command(crate::RejectReason::NotOwner))
        ),
        "{refusal:?}"
    );
    assert_eq!(
        one(
            &mut app,
            GameOp::Order {
                slot: 9,
                order: Box::new(move_order(vec![5], 1.0, 1.0))
            }
        ),
        Some(GameOpRefusal::BadSlot)
    );
}

/// Red when: `order_units` ignores the filter, or sends one command for all owners (a unit gets
/// the order of a slot that is not its owner).
#[test]
fn a4_order_units_sends_one_command_for_each_owner_of_the_matching_units() {
    let mut app = scene(options());
    let op = GameOp::OrderUnits {
        filter: UnitFilter {
            unit_type: Some(cid(WORKER)),
            ..Default::default()
        },
        order: Box::new(move_order(vec![], 30.0, 30.0)),
    };
    assert_eq!(one(&mut app, op), None);
    let result = &app.world().resource::<GameOpResults>().0[0];
    assert_eq!(result.orders.len(), 2, "one command for each owner slot");
    assert_eq!(result.orders[0].slot, SlotId(0));
    assert_eq!(result.orders[0].units.accepted, vec![2, 3]);
    assert_eq!(result.orders[1].slot, SlotId(1));
    assert_eq!(result.orders[1].units.accepted, vec![5, 6]);
    assert_eq!(
        one(
            &mut app,
            GameOp::OrderUnits {
                filter: UnitFilter {
                    unit_type: Some(cid("cedar:nothing")),
                    ..Default::default()
                },
                order: Box::new(move_order(vec![], 1.0, 1.0)),
            }
        ),
        Some(GameOpRefusal::UnknownType)
    );
}

/// A16. Red when: a script order puts its result in `CommandResults` (the origin is missing):
/// the result of a script command with slot 0 and sequence 0 would merge with the result of
/// the player command with slot 0 and sequence 0.
#[test]
fn a16_a_script_order_never_appears_in_the_results_of_a_player_command() {
    let mut app = scene(options());
    // A player command with slot 0, seq 0 (a legal first sequence) and a script order for slot 0
    // with index 0, in one tick.
    app.world_mut()
        .resource_mut::<CommandQueue>()
        .0
        .push_back(Command {
            slot: SlotId(0),
            seq: 0,
            kind: CommandKind::Order(Box::new(move_order(vec![2], 20.0, 20.0))),
        });
    push(
        &mut app,
        vec![GameOp::Order {
            slot: 0,
            order: Box::new(move_order(vec![3], 40.0, 40.0)),
        }],
    );
    app.update();
    let player = &app.world().resource::<CommandResults>().0;
    assert_eq!(player.len(), 1, "only the player command: {player:?}");
    assert_eq!(
        player[0].units.accepted,
        vec![2],
        "the player result names its own unit only"
    );
    // The grouping of `outbound.rs`: all results with the same slot and sequence.
    let group = player
        .iter()
        .filter(|result| result.slot == SlotId(0) && result.seq == 0)
        .count();
    assert_eq!(group, 1);
    let script = &app.world().resource::<GameOpResults>().0[0];
    assert_eq!(script.orders.len(), 1);
    assert_eq!(script.orders[0].units.accepted, vec![3]);
}

fn attack_order(unit: u32, target: u32) -> OrderCommand {
    OrderCommand {
        order: cid("cedar:attack"),
        behaviour: Behaviour::Attack,
        target_kind: TargetKind::Unit,
        policy: None,
        units: vec![unit],
        target: OrderTargetSim::Unit(target),
        queue: QueueMode::Replace,
        group: 0,
        allowed_units: vec![],
        queue_depth: 16,
    }
}

/// A18. Red when: a script order ignores the fog of the owner: the order on the hidden unit
/// `other` (24,8) is accepted for slot 0, whose gunner at (8,8) sees 4 m.
#[test]
fn a18_a_script_order_on_a_target_hidden_from_the_owner_is_refused_with_the_fog_reason() {
    let mut app = scene(Options {
        armed: true,
        fog: true,
        ..options()
    });
    let other = app
        .world_mut()
        .query::<&UnitId>()
        .iter(app.world())
        .map(|id| id.0)
        .max()
        .unwrap();
    let refusal = one(
        &mut app,
        GameOp::Order {
            slot: 0,
            order: Box::new(attack_order(2, other)),
        },
    );
    assert_eq!(
        refusal,
        Some(GameOpRefusal::Command(crate::RejectReason::TargetInvalid)),
        "the same reason as the order of a player on a hidden unit"
    );
    // The same order of the player gets the same refusal.
    let player = apply_command(
        app.world_mut(),
        &Command {
            slot: SlotId(0),
            seq: 1,
            kind: CommandKind::Order(Box::new(attack_order(2, other))),
        },
    );
    assert_eq!(player.outcome, Err(crate::RejectReason::TargetInvalid));
    // Move the enemy next to the gunner: now the target is visible and the order is accepted.
    assert_eq!(
        one(
            &mut app,
            GameOp::Order {
                slot: 1,
                order: Box::new(move_order(vec![other], 10.0, 8.0))
            }
        ),
        None
    );
    for _ in 0..200 {
        app.update();
    }
    assert_eq!(
        one(
            &mut app,
            GameOp::Order {
                slot: 0,
                order: Box::new(attack_order(2, other))
            }
        ),
        None,
        "visible now"
    );
}

// ---- A19: spawn and remove of one unit in one tick -----------------------------------------

/// A19. Red when: the removal of a unit that the same tick spawned is accepted (the audit rule
/// of one tick breaks: `RemovedThisTick` and `SpawnedThisTick` overlap).
#[test]
fn a19_a_spawn_and_a_removal_of_the_same_unit_in_one_tick_refuse_the_removal() {
    let mut app = scene(options());
    let next = app
        .world()
        .resource::<crate::IdAllocators>()
        .next_values()
        .0;
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::SpawnUnit {
                unit_type: cid(WORKER),
                owner: 0,
                pos: [30.0, 30.0],
            },
            GameOp::RemoveUnit { unit: next },
            GameOp::Damage {
                unit: next,
                amount: 1000,
            },
        ],
    );
    assert_eq!(
        refusals,
        vec![
            None,
            Some(GameOpRefusal::SpawnedThisTick),
            Some(GameOpRefusal::SpawnedThisTick)
        ]
    );
    assert!(exists(&app, next), "the unit stays");
    assert_eq!(health(&app, next), Some(100), "a refusal changes nothing");
    // The next tick it can be removed.
    assert_eq!(one(&mut app, GameOp::RemoveUnit { unit: next }), None);
    assert!(!exists(&app, next));
}

// ---- Outcome: A7, the end rule ---------------------------------------------------------------

fn outcomes(app: &App) -> MatchOutcomes {
    app.world().resource::<MatchOutcomes>().clone()
}

/// Red when: `set_outcome` works with no `Scripted` rule, gives an outcome to an empty seat,
/// changes a final outcome, or accepts a reason key that is not a key.
#[test]
fn a4_set_outcome_is_accepted_once_and_refused_with_its_reason() {
    let mut plain = scene(options());
    assert_eq!(
        one(
            &mut plain,
            GameOp::SetOutcome {
                slot: 0,
                outcome: Outcome::Victory,
                reason: "won".into()
            }
        ),
        Some(GameOpRefusal::NotScripted),
        "no Scripted rule: a script cannot decide an outcome"
    );
    let mut app = scene(Options {
        scripted: Some(vec![]),
        ..options()
    });
    assert_eq!(
        one(
            &mut app,
            GameOp::SetOutcome {
                slot: 0,
                outcome: Outcome::Victory,
                reason: "hill_held".into()
            }
        ),
        None
    );
    let state = outcomes(&app);
    let row = state.slots[0].unwrap();
    assert_eq!(row.outcome, Outcome::Victory);
    assert!(matches!(row.reason, OutcomeReason::Scripted(key) if key.as_str() == "hill_held"));
    assert!(
        state.end_tick.is_none(),
        "slot 1 has no outcome: the match goes on"
    );
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::SetOutcome {
                slot: 0,
                outcome: Outcome::Defeat,
                reason: "again".into(),
            },
            GameOp::SetOutcome {
                slot: 1,
                outcome: Outcome::Defeat,
                reason: "Bad Key".into(),
            },
            GameOp::SetOutcome {
                slot: 9,
                outcome: Outcome::Defeat,
                reason: "x".into(),
            },
        ],
    );
    assert_eq!(
        refusals,
        vec![
            Some(GameOpRefusal::OutcomeFinal),
            Some(GameOpRefusal::BadReasonKey),
            Some(GameOpRefusal::BadSlot),
        ]
    );
    // The event reaches the batch of the tick that changed it.
    assert_eq!(
        one(
            &mut app,
            GameOp::SetOutcome {
                slot: 1,
                outcome: Outcome::Defeat,
                reason: "lost".into()
            }
        ),
        None
    );
    assert!(events(&app).iter().any(|event| matches!(
        event,
        GameEvent::OutcomeChanged {
            slot: 1,
            outcome: Outcome::Defeat,
            ..
        }
    )));
    // Every participant has an outcome: the match is over, and the sets of the tick stop.
    assert!(outcomes(&app).end_tick.is_some());
}

/// Red when: an operation of the same batch is applied after the match ended.
#[test]
fn an_operation_after_the_end_of_the_match_in_the_same_batch_is_refused() {
    let mut app = scene(Options {
        scripted: Some(vec![]),
        ..options()
    });
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::EndMatchDraw,
            GameOp::Damage { unit: 2, amount: 1 },
            GameOp::EndMatchDraw,
        ],
    );
    assert_eq!(
        refusals,
        vec![
            None,
            Some(GameOpRefusal::MatchOver),
            Some(GameOpRefusal::MatchOver)
        ]
    );
    assert_eq!(health(&app, 2), Some(100));
}

/// Red when: `end_match` gives Victory to a slot of another team, leaves an undecided slot with
/// no outcome, or does not end the match.
#[test]
fn a4_end_match_gives_the_team_victory_and_the_others_defeat() {
    let mut app = scene(Options {
        scripted: Some(vec![]),
        ..options()
    });
    assert_eq!(
        one(
            &mut app,
            GameOp::EndMatch {
                team: 7,
                reason: None
            }
        ),
        Some(GameOpRefusal::UnknownTeam)
    );
    assert_eq!(
        one(
            &mut app,
            GameOp::EndMatch {
                team: 1,
                reason: None
            }
        ),
        None
    );
    let state = outcomes(&app);
    assert_eq!(state.slots[1].unwrap().outcome, Outcome::Victory);
    assert_eq!(state.slots[0].unwrap().outcome, Outcome::Defeat);
    assert!(state.end_tick.is_some());
}

#[test]
fn a4_end_match_draw_gives_every_undecided_participant_a_draw() {
    let mut app = scene(Options {
        scripted: Some(vec![]),
        ..options()
    });
    assert_eq!(
        one(
            &mut app,
            GameOp::SetOutcome {
                slot: 0,
                outcome: Outcome::Victory,
                reason: "early".into()
            }
        ),
        None
    );
    assert_eq!(one(&mut app, GameOp::EndMatchDraw), None);
    let state = outcomes(&app);
    assert_eq!(
        state.slots[0].unwrap().outcome,
        Outcome::Victory,
        "a final outcome stays"
    );
    assert_eq!(state.slots[1].unwrap().outcome, Outcome::Draw);
    assert!(state.end_tick.is_some());
}

/// A7. Red when: a faulted `Scripted` match has an undecided slot or does not end, or the
/// message is missing.
#[test]
fn a7_a_fault_ends_a_scripted_match_as_a_draw_for_every_undecided_slot() {
    let mut app = scene(Options {
        scripted: Some(vec![]),
        ..options()
    });
    for _ in 0..30 {
        app.update();
    }
    assert!(
        outcomes(&app).end_tick.is_none(),
        "an empty defeat list has no built-in end, so a one-team or a two-team match goes on"
    );
    let decided = super::script_fault(app.world_mut());
    assert_eq!(decided, 2);
    let state = outcomes(&app);
    for slot in 0..2 {
        let row = state.slots[slot].unwrap();
        assert_eq!(row.outcome, Outcome::Draw);
        assert_eq!(row.reason, OutcomeReason::ScriptFault);
    }
    assert!(
        state.end_tick.is_some(),
        "a match never continues with no way to end"
    );
    let notices = app.world().resource::<Notices>();
    for slot in 0..2 {
        assert_eq!(
            notices.slots[slot].messages[0].text,
            super::SCRIPT_FAULT_MESSAGE
        );
    }
}

/// Red when: a fault ends a match that has a built-in defeat list (it can end by itself), or the
/// operation form `ScriptFault` differs from the direct call.
#[test]
fn a7_a_fault_does_not_end_a_match_with_a_built_in_defeat_list() {
    let mut app = scene(Options {
        scripted: Some(vec![vec![cid("cedar:depot")]]),
        ..options()
    });
    assert_eq!(one(&mut app, GameOp::ScriptFault), None);
    assert_eq!(
        app.world().resource::<GameOpResults>().0[0]
            .outcome
            .unwrap()
            .affected,
        0
    );
    assert!(outcomes(&app).end_tick.is_none());
    // The built-in rule still works: the depots are key units, and slot 1 loses its depot.
    assert_eq!(one(&mut app, GameOp::RemoveUnit { unit: 4 }), None);
    app.update();
    let state = outcomes(&app);
    assert_eq!(state.slots[1].unwrap().outcome, Outcome::Defeat);
    assert_eq!(state.slots[0].unwrap().outcome, Outcome::Victory);
    assert!(state.end_tick.is_some());
    // The queued form on an empty list: Draw.
    let mut alone = scene(Options {
        scripted: Some(vec![]),
        ..options()
    });
    assert_eq!(one(&mut alone, GameOp::ScriptFault), None);
    assert!(outcomes(&alone).end_tick.is_some());
}

/// Red when: the end rule counts an empty seat as a participant (the match could never end),
/// or ends a match that has no participant.
#[test]
fn the_end_rule_counts_only_claimed_slots_and_never_ends_a_match_with_none() {
    let mut app = scene(Options {
        scripted: Some(vec![]),
        ..options()
    });
    // Only slot 0 is claimed: one outcome ends the match.
    *app.world_mut().resource_mut::<crate::Slots>() = crate::Slots::new(crate::slots::SLOT_COUNT);
    assert_eq!(one(&mut app, GameOp::EndMatchDraw), None);
    assert!(
        outcomes(&app).end_tick.is_none(),
        "no participant: nothing to decide"
    );
    app.world_mut()
        .resource_mut::<crate::Slots>()
        .claim_at(SlotId(0), 7)
        .unwrap();
    assert_eq!(
        one(
            &mut app,
            GameOp::SetOutcome {
                slot: 1,
                outcome: Outcome::Defeat,
                reason: "seat".into()
            }
        ),
        Some(GameOpRefusal::NotParticipant)
    );
    assert_eq!(
        one(
            &mut app,
            GameOp::SetOutcome {
                slot: 0,
                outcome: Outcome::Victory,
                reason: "solo".into()
            }
        ),
        None
    );
    assert!(
        outcomes(&app).end_tick.is_some(),
        "the empty seat 1 needs no outcome"
    );
}

// ---- Events ---------------------------------------------------------------------------------

/// Red when: `unit_destroyed` misses `killer_unit` or `killer_slot` (design 14.3), or the
/// killer slot is not the owner of the weapon unit.
#[test]
fn unit_destroyed_carries_the_killer_unit_and_the_killer_slot_captured_before_removal() {
    let mut app = scene(Options {
        armed: true,
        ..options()
    });
    let other = app
        .world_mut()
        .query::<&UnitId>()
        .iter(app.world())
        .map(|id| id.0)
        .max()
        .unwrap();
    let mut destroyed = None;
    for _ in 0..40 {
        app.update();
        if let Some(event) = events(&app)
            .into_iter()
            .find(|event| matches!(event, GameEvent::UnitDestroyed { unit, .. } if *unit == other))
        {
            destroyed = Some(event);
            break;
        }
    }
    let Some(GameEvent::UnitDestroyed {
        unit_type,
        owner,
        cause,
        killer_unit,
        killer_slot,
        ..
    }) = destroyed
    else {
        panic!("the gunner did not kill the target");
    };
    assert_eq!(unit_type, "cedar:other");
    assert_eq!(owner, 1);
    assert_eq!(cause, DestroyCause::Killed);
    assert!(matches!(killer_unit, Some(2 | 3)), "{killer_unit:?}");
    assert_eq!(killer_slot, Some(0), "the owner of the weapon unit");
}

/// Red when: `production_completed` carries no recipe, or `unit_spawned` is missing for the
/// produced unit.
#[test]
fn production_completed_carries_the_recipe_and_the_output_unit() {
    let mut app = scene(options());
    app.world_mut()
        .resource_mut::<CommandQueue>()
        .0
        .push_back(Command {
            slot: SlotId(0),
            seq: 1,
            kind: CommandKind::Produce {
                producer_id: 1,
                recipe_id: cid("cedar:hire"),
            },
        });
    let mut found = None;
    for _ in 0..200 {
        app.update();
        if let Some(event) = events(&app)
            .into_iter()
            .find(|event| matches!(event, GameEvent::ProductionCompleted { .. }))
        {
            found = Some((event, events(&app)));
            break;
        }
    }
    let (event, batch) = found.expect("the job completes");
    let GameEvent::ProductionCompleted {
        producer,
        recipe,
        output_unit,
        owner,
    } = event
    else {
        unreachable!()
    };
    assert_eq!((producer, recipe.as_str(), owner), (1, "cedar:hire", 0));
    assert!(batch.contains(&GameEvent::UnitSpawned {
        unit: output_unit,
        unit_type: WORKER.into(),
        owner: 0
    }));
}

/// Red when: the batch is not in the category order of the design table, or an event of one
/// category is not in ascending unit id order.
#[test]
fn the_batch_is_in_category_order_then_ascending_unit_id() {
    let mut app = scene(options());
    push(
        &mut app,
        vec![
            GameOp::RegisterArea {
                id: "all".into(),
                shape: AreaShape::Rect {
                    min_x: 0.0,
                    min_y: 0.0,
                    max_x: 64.0,
                    max_y: 64.0,
                },
            },
            GameOp::SetTimer {
                id: "t".into(),
                ticks: 1,
                repeat: false,
            },
            GameOp::SpawnUnit {
                unit_type: cid(WORKER),
                owner: 0,
                pos: [30.0, 30.0],
            },
            GameOp::SpawnUnit {
                unit_type: cid(WORKER),
                owner: 0,
                pos: [34.0, 30.0],
            },
            GameOp::RemoveUnit { unit: 6 },
            GameOp::RemoveUnit { unit: 3 },
            GameOp::Damage {
                unit: 99,
                amount: 1,
            },
        ],
    );
    app.update();
    let batch = events(&app);
    let kinds: Vec<&str> = batch.iter().map(GameEvent::kind).collect();
    let rank = |kind: &str| {
        [
            "match_started",
            "unit_spawned",
            "unit_destroyed",
            "production_completed",
            "construction_completed",
            "research_completed",
            "node_depleted",
            "outcome_changed",
            "timer",
            "area_entered",
            "area_left",
            "operation_refused",
        ]
        .iter()
        .position(|name| *name == kind)
        .unwrap()
    };
    assert!(
        kinds.windows(2).all(|pair| rank(pair[0]) <= rank(pair[1])),
        "{kinds:?}"
    );
    assert_eq!(kinds[0], "match_started");
    let destroyed: Vec<u32> = batch
        .iter()
        .filter_map(|event| match event {
            GameEvent::UnitDestroyed { unit, .. } => Some(*unit),
            _ => None,
        })
        .collect();
    assert_eq!(
        destroyed,
        vec![3, 6],
        "ascending unit id, not the order of the operations"
    );
    let spawned: Vec<u32> = batch
        .iter()
        .filter_map(|event| match event {
            GameEvent::UnitSpawned { unit, .. } => Some(*unit),
            _ => None,
        })
        .collect();
    assert!(
        spawned.windows(2).all(|pair| pair[0] < pair[1]) && spawned.len() == 2,
        "{spawned:?}"
    );
    assert_eq!(batch.last().unwrap().kind(), "operation_refused");
}

/// Red when: `node_depleted`, `construction_completed` or `research_completed` are not mapped.
#[test]
fn node_construction_and_research_events_reach_the_batch() {
    let mut app = scene(options());
    app.update();
    // A node that goes to 0 in this tick.
    app.world_mut().resource_mut::<crate::SurfaceNodes>().0[0].remaining = 0;
    app.world_mut()
        .resource_mut::<crate::economy::construction::ConstructionState>()
        .completed
        .push(2);
    crate::record_committed_event(
        app.world_mut(),
        1,
        crate::EconomyEventKind::ResearchCompleted {
            station: 4,
            job: 1,
            slot: 1,
            technology: cid("cedar:tech"),
        },
    )
    .unwrap();
    app.update();
    let batch = events(&app);
    assert!(
        batch.iter().any(|event| matches!(
            event,
            GameEvent::NodeDepleted { node_type, .. } if node_type == "cedar:grove"
        )),
        "{batch:?}"
    );
    assert!(batch.contains(&GameEvent::ConstructionCompleted {
        unit: 2,
        unit_type: WORKER.into(),
        owner: 0
    }));
    assert!(batch.contains(&GameEvent::ResearchCompleted {
        research: "cedar:tech".into(),
        owner: 1
    }));
    let _ = BTreeMap::<u8, u8>::new();
}

/// Red when: a tick with no queued operation changes anything that a match can see: the batch
/// of a plain run has no `operation_refused` and the queue stays empty.
#[test]
fn with_no_operation_queued_the_step_does_nothing() {
    let mut app = scene(options());
    for _ in 0..5 {
        app.update();
    }
    assert!(app.world().resource::<GameOpResults>().0.is_empty());
    assert!(app.world().resource::<GameOpQueue>().0.is_empty());
    assert!(
        events(&app)
            .iter()
            .all(|event| event.kind() != "operation_refused")
    );
    assert!(
        app.world()
            .resource::<crate::economy::transaction::AuditTrail>()
            .operations
            .is_empty()
    );
}

/// Privacy (design 14.8): the serial of a message counts the messages of its own slot only. With
/// one counter for all slots, slot 1 saw the serials 1 and 5 after three private messages went to
/// slot 0, and so learned how many messages slot 0 got. Red with one shared counter.
#[test]
fn the_serial_of_a_message_counts_the_messages_of_its_own_slot() {
    let mut app = scene(options());
    let msg = |slot: u8, text: &str| GameOp::Message {
        slots: vec![slot],
        text: text.into(),
        seconds: 60,
    };
    run_ops(&mut app, vec![msg(1, "first for 1")]);
    run_ops(
        &mut app,
        vec![msg(0, "secret a"), msg(0, "secret b"), msg(0, "secret c")],
    );
    run_ops(&mut app, vec![msg(1, "second for 1")]);
    let notices = app.world().resource::<super::notices::Notices>();
    let serials = |slot: usize| -> Vec<u64> {
        notices.slots[slot]
            .messages
            .iter()
            .map(|m| m.serial)
            .collect()
    };
    assert_eq!(serials(1), vec![1, 2], "slot 1 sees consecutive serials");
    assert_eq!(serials(0), vec![1, 2, 3], "slot 0 counts its own messages");
}

fn open_scene() -> App {
    scene(Options {
        scripted: Some(vec![]),
        ..options()
    })
}

/// M3 (design 14.11): under `Scripted(defeat: [])` a forfeit gives the match to the last team
/// that stands. Red when the early return of `run_outcome_check` skips the forfeit: the other slot
/// stays undecided for ever. Both reasons of a forfeit, both slots.
#[test]
fn m3_a_forfeit_under_an_open_scripted_rule_ends_the_match_for_the_last_team() {
    for reason in [OutcomeReason::Surrendered, OutcomeReason::Disconnected] {
        for given_up in [0u8, 1] {
            let mut app = open_scene();
            app.update();
            assert!(crate::outcome::forfeit(app.world_mut(), given_up, reason));
            app.update();
            let state = outcomes(&app);
            let other = state.slots[usize::from(1 - given_up)].expect("the other slot is decided");
            assert_eq!(
                (other.outcome, other.reason),
                (Outcome::Victory, OutcomeReason::OpponentsDefeated),
                "{reason:?} by slot {given_up}"
            );
            assert_eq!(state.end_tick, Some(other.tick), "the match ends");
            assert!(
                events(&app).iter().any(|event| matches!(
                    event,
                    GameEvent::OutcomeChanged { slot, outcome: Outcome::Victory, .. }
                        if *slot == 1 - given_up
                )),
                "the script gets outcome_changed for the winner"
            );
        }
    }
}

/// Red when the rule ends a match with one team, or a match in which no slot forfeited (a script
/// that sets a Defeat itself keeps the decision), or when two teams still stand.
#[test]
fn m3_the_forfeit_rule_leaves_a_one_team_match_and_a_script_defeat_alone() {
    let mut one_team = open_scene();
    one_team
        .world_mut()
        .resource_mut::<crate::MatchConfig>()
        .teams = vec![0; 8];
    one_team.update();
    assert!(crate::outcome::forfeit(
        one_team.world_mut(),
        1,
        OutcomeReason::Surrendered
    ));
    one_team.update();
    let state = outcomes(&one_team);
    assert!(
        state.slots[0].is_none() && state.end_tick.is_none(),
        "{state:?}"
    );

    let mut scripted_defeat = open_scene();
    let refusal = one(
        &mut scripted_defeat,
        GameOp::SetOutcome {
            slot: 1,
            outcome: Outcome::Defeat,
            reason: "lost".into(),
        },
    );
    assert_eq!(refusal, None);
    scripted_defeat.update();
    let state = outcomes(&scripted_defeat);
    assert!(
        state.slots[0].is_none() && state.end_tick.is_none(),
        "{state:?}"
    );
}

fn spawn_at(index: usize) -> GameOp {
    // A grid with 4 m between the points: no search for a free place is needed.
    GameOp::SpawnUnit {
        unit_type: cid(WORKER),
        owner: 1,
        pos: [
            20.0 + 4.0 * (index % 8) as f32,
            20.0 + 4.0 * (index / 8) as f32,
        ],
    }
}

/// H2 (design 14.14): the engine accepts at most 16 `spawn_unit` operations for each tick; the
/// others are refused with `too_many_spawns_this_tick`, and the next tick accepts again. Red when
/// the per-tick count is missing (20 are accepted) or is never reset (the next tick has none).
#[test]
fn h2_at_most_16_spawns_are_accepted_for_each_tick() {
    let mut app = scene(options());
    let refusals = run_ops(&mut app, (0..20).map(spawn_at).collect());
    let accepted = refusals.iter().filter(|r| r.is_none()).count();
    assert_eq!(
        accepted,
        super::MAX_SPAWNS_PER_TICK as usize,
        "{refusals:?}"
    );
    assert!(
        refusals[16..]
            .iter()
            .all(|r| *r == Some(GameOpRefusal::TooManySpawnsThisTick)),
        "{refusals:?}"
    );
    // The refusal reaches the script as the event `operation_refused` with this reason.
    assert_eq!(
        GameOpRefusal::TooManySpawnsThisTick.as_str(),
        "too_many_spawns_this_tick"
    );
    let next = run_ops(&mut app, (16..20).map(spawn_at).collect());
    assert!(next.iter().all(Option::is_none), "{next:?}");
}

/// H2: at most MAX_SCRIPT_UNITS living units that a script spawned. The test lowers the limit to 5
/// as `server.ron` can. A unit that is removed makes room. Red when the living count is missing
/// (the sixth spawn is accepted) or when a dead unit still counts (the spawn after the removal is
/// refused).
#[test]
fn h2_the_living_units_of_a_script_have_a_limit_and_a_removed_unit_makes_room() {
    let mut app = scene(options());
    app.world_mut()
        .insert_resource(super::ScriptSpawnLimits::lowered(None, Some(5)));
    let mut spawned = Vec::new();
    for round in 0..2 {
        let refusals = run_ops(&mut app, (round * 3..round * 3 + 3).map(spawn_at).collect());
        for result in &app.world().resource::<GameOpResults>().0 {
            spawned.extend(result.outcome.ok().and_then(|applied| applied.unit));
        }
        if round == 0 {
            assert!(refusals.iter().all(Option::is_none), "{refusals:?}");
        } else {
            assert_eq!(
                refusals,
                vec![None, None, Some(GameOpRefusal::TooManyScriptUnits)],
                "5 living units: the sixth is refused"
            );
        }
    }
    assert_eq!(spawned.len(), 5);
    assert_eq!(one(&mut app, GameOp::RemoveUnit { unit: spawned[0] }), None);
    assert_eq!(
        one(&mut app, spawn_at(7)),
        None,
        "a removed unit makes room"
    );
    assert_eq!(
        one(&mut app, spawn_at(8)),
        Some(GameOpRefusal::TooManyScriptUnits),
        "the room is used"
    );
}

/// H2: the limits of `server.ron` can only lower the limits of the engine.
#[test]
fn h2_the_limits_of_the_host_can_only_be_lowered() {
    let top = super::ScriptSpawnLimits::default();
    assert_eq!((top.per_tick, top.living), (16, 600));
    assert_eq!(super::ScriptSpawnLimits::lowered(None, None), top);
    assert_eq!(
        super::ScriptSpawnLimits::lowered(None, Some(1_000)),
        top,
        "the old limit of 1,000 is above the limit now"
    );
    assert_eq!(
        super::ScriptSpawnLimits::lowered(Some(99), Some(5_000)),
        top
    );
    let low = super::ScriptSpawnLimits::lowered(Some(2), Some(10));
    assert_eq!((low.per_tick, low.living), (2, 10));
}

/// M4. The host forfeits the only slot of team 1 (a player who did not come back), and a script
/// in the same tick calls `end_match(1)`. Every slot of the team has a result, so the call is
/// refused with `OutcomeFinal`, as `set_outcome` is for the same slot. It used to give Defeat to
/// every other undecided slot, and the match ended with no winner ([Defeat/Scripted,
/// Defeat/Disconnected]). Red when `end_match` decides the other slots anyway: the refusal is
/// missing and slot 0 is Defeated by the script instead of winning by the forfeit rule.
#[test]
fn m4_end_match_for_a_team_that_has_no_undecided_slot_is_refused_and_the_other_team_wins() {
    let mut app = open_scene();
    app.update();
    assert!(crate::outcome::forfeit(
        app.world_mut(),
        1,
        OutcomeReason::Disconnected
    ));
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::SetOutcome {
                slot: 1,
                outcome: Outcome::Victory,
                reason: "won".into(),
            },
            GameOp::EndMatch {
                team: 1,
                reason: None,
            },
        ],
    );
    assert_eq!(
        refusals,
        vec![
            Some(GameOpRefusal::OutcomeFinal),
            Some(GameOpRefusal::OutcomeFinal)
        ],
        "set_outcome and end_match give the same refusal"
    );
    let state = outcomes(&app);
    let winner = state.slots[0].expect("the forfeit rule decides slot 0");
    assert_eq!(
        (winner.outcome, winner.reason),
        (Outcome::Victory, OutcomeReason::OpponentsDefeated)
    );
    assert_eq!(state.slots[1].unwrap().reason, OutcomeReason::Disconnected);
    assert!(state.end_tick.is_some());
}

/// A team with one decided slot and one undecided slot is still ended by `end_match`: the
/// decided slot keeps its result and the undecided one gets the Victory. Red when the refusal
/// is too wide (it refuses a team that has any decided slot).
#[test]
fn m4_end_match_for_a_team_with_one_undecided_slot_still_decides_it() {
    let mut app = open_scene();
    // Both slots are one team. Slot 1 is decided, slot 0 is not.
    app.world_mut().resource_mut::<crate::MatchConfig>().teams = vec![1; 8];
    let refusals = run_ops(
        &mut app,
        vec![
            GameOp::SetOutcome {
                slot: 1,
                outcome: Outcome::Defeat,
                reason: "lost".into(),
            },
            GameOp::EndMatch {
                team: 1,
                reason: None,
            },
        ],
    );
    assert_eq!(refusals, vec![None, None]);
    let state = outcomes(&app);
    assert_eq!(state.slots[1].unwrap().outcome, Outcome::Defeat);
    assert_eq!(state.slots[0].unwrap().outcome, Outcome::Victory);
    assert!(state.end_tick.is_some());
}

// ---- API 0.2.36: the stalemate draw --------------------------------------------------------------

fn stalemate_app(idle: u32, warn: u32) -> App {
    let mut app = scene(Options {
        scripted: Some(vec![]),
        ..options()
    });
    let rule = crate::outcome::Stalemate::new(
        idle,
        warn,
        turts_mod_api::ReasonKey::new("no_fight").unwrap(),
        Some("Draw in {secs} ticks".into()),
    );
    app.world_mut().insert_resource(rule);
    crate::initialize_completed_world(app.world_mut());
    app
}

fn run_to(app: &mut App, tick: u32) {
    while app.world().resource::<Tick>().0 < tick {
        app.update();
    }
}

fn stalemate(app: &App) -> crate::outcome::Stalemate {
    app.world().resource::<crate::outcome::Stalemate>().clone()
}

fn warning_lines(app: &App, slot: usize) -> Vec<String> {
    app.world()
        .get_resource::<Notices>()
        .map(|notices| {
            notices.slots[slot]
                .messages
                .iter()
                .map(|message| message.text.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Two sides that never fight: each slot gets a Draw with the reason of the package at the tick that
/// is the limit (not one tick before), and the match ends at that tick. The script gets the
/// `OutcomeChanged` event of each slot. Red when the rule is missing (no draw), when the limit is
/// off by one (the draw comes at 99 or at 101), or when the reason is not the package's.
#[test]
fn a_match_with_no_damage_ends_as_a_draw_at_the_limit_tick() {
    let mut app = stalemate_app(100, 0);
    run_to(&mut app, 99);
    assert_eq!(outcomes(&app).end_tick, None, "one tick before the limit");
    app.update();
    let state = outcomes(&app);
    assert_eq!(state.end_tick, Some(100));
    let key = OutcomeReason::Scripted(turts_mod_api::ReasonKey::new("no_fight").unwrap());
    for slot in 0..2 {
        let result = state.slots[slot].expect("each slot has a result");
        assert_eq!(
            (result.outcome, result.reason, result.tick),
            (Outcome::Draw, key, 100)
        );
    }
    let changed = events(&app)
        .into_iter()
        .filter(|event| {
            matches!(
                event,
                GameEvent::OutcomeChanged {
                    outcome: Outcome::Draw,
                    ..
                }
            )
        })
        .count();
    assert_eq!(changed, 2, "{:?}", events(&app));
}

/// A package with no `stalemate_draw` never draws, however long the match stands, and a match that is
/// over does not fire again. Red when the rule is on with no resource, or when the draw is written twice.
#[test]
fn without_the_rule_nothing_draws_and_a_finished_match_does_not_fire() {
    let mut app = scene(Options {
        scripted: Some(vec![]),
        ..options()
    });
    run_to(&mut app, 3000);
    assert_eq!(outcomes(&app).end_tick, None);
    let mut app = stalemate_app(10, 0);
    run_to(&mut app, 10);
    let done = outcomes(&app);
    assert_eq!(done.end_tick, Some(10));
    let clock = stalemate(&app);
    run_to(&mut app, 10);
    assert_eq!(outcomes(&app), done);
    assert_eq!(
        stalemate(&app),
        clock,
        "the clock of a finished match stays"
    );
}

/// One damage event one tick before the limit starts the count again, from that tick. Red when the
/// damage does not reset the clock (the draw still comes at 100), or when it resets from the wrong tick.
#[test]
fn damage_one_tick_before_the_limit_starts_the_count_again() {
    let mut app = stalemate_app(100, 0);
    run_to(&mut app, 98);
    // The operation of the next tick (99) is applied in tick 99.
    assert_eq!(one(&mut app, GameOp::Damage { unit: 2, amount: 1 }), None);
    assert_eq!(app.world().resource::<Tick>().0, 99);
    assert_eq!(stalemate(&app).last_damage_tick, 99);
    run_to(&mut app, 100);
    assert_eq!(
        outcomes(&app).end_tick,
        None,
        "the old limit passes with no draw"
    );
    run_to(&mut app, 198);
    assert_eq!(outcomes(&app).end_tick, None);
    app.update();
    assert_eq!(outcomes(&app).end_tick, Some(199), "99 + 100");
}

/// A heal does not start the count again, and damage on a neutral unit does not count (the check of the
/// owner). Red when a heal counts as an event, or when a neutral target counts.
#[test]
fn a_heal_does_not_reset_the_clock_and_a_neutral_target_does_not_count() {
    let mut app = stalemate_app(100, 0);
    run_to(&mut app, 9);
    assert_eq!(
        one(
            &mut app,
            GameOp::Damage {
                unit: 2,
                amount: 10
            }
        ),
        None
    );
    assert_eq!(stalemate(&app).last_damage_tick, 10);
    run_to(&mut app, 49);
    assert_eq!(
        one(
            &mut app,
            GameOp::Heal {
                unit: 2,
                amount: 10
            }
        ),
        None
    );
    assert_eq!(stalemate(&app).last_damage_tick, 10, "a heal is no damage");
    run_to(&mut app, 109);
    assert_eq!(outcomes(&app).end_tick, None);
    app.update();
    assert_eq!(outcomes(&app).end_tick, Some(110), "10 + 100");
    // The owner check: a hit on a unit of a neutral owner is not damage, on a slot unit it is.
    let mut world = headless_app(20);
    let world = world.world_mut();
    let slot_unit = world.spawn((UnitId(1), crate::Owner(SlotId(0)))).id();
    world.spawn((
        UnitId(2),
        crate::Owner(SlotId(turts_mod_api::NEUTRAL_OWNER)),
    ));
    let fired = |target| crate::economy::events::EconomyEvent {
        tick: 1,
        ordinal: 0,
        owner_slot: 1,
        kind: crate::economy::events::EconomyEventKind::Fired {
            weapon: 9,
            target,
            item: None,
            ammo: 0,
            damage: 5,
            applied: 5,
            reduced: false,
            armour: None,
        },
    };
    world.insert_resource(crate::economy::events::PendingEconomyEvents(vec![fired(2)]));
    assert!(!crate::outcome::damage_this_tick(world), "a neutral target");
    world.insert_resource(crate::economy::events::PendingEconomyEvents(vec![
        fired(2),
        fired(1),
    ]));
    assert!(crate::outcome::damage_this_tick(world), "a slot target");
    let _ = slot_unit;
}

/// The warning shows from `idle - warn` ticks with no damage, on the notices of each slot, with the
/// seconds in the text. It goes away at the next damage and comes again after another `idle - warn`
/// ticks. Red when it never comes, when it stays after damage, or when the text keeps `{secs}`.
#[test]
fn the_warning_comes_before_the_draw_and_goes_with_the_next_damage() {
    let mut app = stalemate_app(100, 20);
    run_to(&mut app, 79);
    assert!(warning_lines(&app, 0).is_empty() && !stalemate(&app).warned);
    app.update();
    assert!(stalemate(&app).warned, "on at tick 80 (100 - 20)");
    for slot in 0..2 {
        assert_eq!(
            warning_lines(&app, slot),
            vec!["Draw in 1 ticks".to_string()]
        );
    }
    // What the wire writer reads (`export_notices`): the view of the tick holds the message of each slot.
    let view = crate::economy::views::world_view(app.world_mut());
    let notices = view.notices.expect("the view carries the notices");
    assert_eq!(notices.slots[1].messages[0].text, "Draw in 1 ticks");
    assert_eq!(notices.changed_at[1], 80);
    run_to(&mut app, 89);
    assert_eq!(one(&mut app, GameOp::Damage { unit: 5, amount: 1 }), None);
    assert!(!stalemate(&app).warned, "off at the damage");
    assert!(warning_lines(&app, 0).is_empty() && warning_lines(&app, 1).is_empty());
    assert_eq!(
        app.world().resource::<Notices>().changed_at[0],
        90,
        "the wire sends the change"
    );
    // The view of tick 90 still carries the (now empty) notices, so the delta clears the line of the client.
    let view = crate::economy::views::world_view(app.world_mut());
    let notices = view
        .notices
        .expect("the view of the change tick carries the notices");
    assert!(notices.slots[0].messages.is_empty() && notices.changed_at[0] == 90);
    run_to(&mut app, 169);
    assert!(warning_lines(&app, 0).is_empty());
    app.update();
    assert!(stalemate(&app).warned, "90 + 80");
    run_to(&mut app, 190);
    assert_eq!(outcomes(&app).end_tick, Some(190));
    assert!(
        !stalemate(&app).warned && warning_lines(&app, 0).is_empty(),
        "no warning stays after the draw"
    );
}

/// T-79, rule 2: the warning counts down. Each second the line of each slot gets the seconds that
/// are left, and each slot has one line only. A hit takes the line away in the middle of the count.
/// Red when the number stays at its first value (the text is written one time), when the lines pile
/// up, or when the line stays after damage.
#[test]
fn the_warning_counts_down_each_second_and_goes_with_the_next_damage() {
    let hz = u32::from(
        scene(options())
            .world()
            .resource::<crate::MatchConfig>()
            .tick_hz,
    );
    let mut app = stalemate_app(10 * hz, 3 * hz);
    run_to(&mut app, 7 * hz - 1);
    assert!(warning_lines(&app, 0).is_empty());
    for (second, left) in [(7, 3), (8, 2), (9, 1)] {
        run_to(&mut app, second * hz);
        for slot in 0..2 {
            assert_eq!(
                warning_lines(&app, slot),
                vec![format!("Draw in {left} ticks")],
                "at second {second}"
            );
        }
        assert_eq!(
            app.world().resource::<Notices>().changed_at[1],
            second * hz,
            "the wire sends the new number"
        );
        // The number stays for the whole second.
        run_to(&mut app, second * hz + hz - 1);
        assert_eq!(
            warning_lines(&app, 0),
            vec![format!("Draw in {left} ticks")]
        );
        assert!(outcomes(&app).end_tick.is_none());
    }
    app.update();
    assert_eq!(outcomes(&app).end_tick, Some(10 * hz));
    assert!(warning_lines(&app, 0).is_empty() && warning_lines(&app, 1).is_empty());

    // A hit in the middle of the count takes the line away.
    let mut app = stalemate_app(10 * hz, 3 * hz);
    run_to(&mut app, 8 * hz + 1);
    assert_eq!(warning_lines(&app, 0), vec!["Draw in 2 ticks".to_string()]);
    assert_eq!(one(&mut app, GameOp::Damage { unit: 5, amount: 1 }), None);
    assert!(warning_lines(&app, 0).is_empty() && warning_lines(&app, 1).is_empty());
    run_to(&mut app, 9 * hz + 2);
    assert!(warning_lines(&app, 0).is_empty(), "no number comes back");
}

/// A result that another rule gives in the same tick wins over the draw: the script ends the match
/// for team 0 in the tick in which the draw is due. Red when the draw is written over it.
#[test]
fn a_result_of_another_rule_in_the_tick_of_the_limit_wins_over_the_draw() {
    let mut app = stalemate_app(50, 0);
    run_to(&mut app, 49);
    assert_eq!(
        one(
            &mut app,
            GameOp::EndMatch {
                team: 0,
                reason: Some("won".into())
            }
        ),
        None
    );
    let state = outcomes(&app);
    assert_eq!(state.end_tick, Some(50));
    assert_eq!(state.slots[0].unwrap().outcome, Outcome::Victory);
    assert_eq!(state.slots[1].unwrap().outcome, Outcome::Defeat);
}
