//! A unit whose plain walk ended in a block: the audit must model the end of its order.
//!
//! The order phase of the server looks at the walk of a unit before it looks at the sight or at the
//! behaviour of its order (`turts_sim/src/orders/run.rs`, `plain_blocked`). A plain walk that ended as
//! `Blocked`, with no failure recorded yet, ends the current order with the failure `Blocked`. The pursuit of
//! an Attack order on a unit is such a plain walk. The audit looked at the order first: it expected a new
//! pursuit, and the stream stopped on a computer-against-computer match of `mods/hvm` (build 2df40acd,
//! Machines against Machines, bot seeds 1101 and 5101, tick 11809: "automatic Orders operation 459564 changed
//! state beyond the independently modeled Attack Unit transition").
//!
//! Each test puts the state of that record (an Attack order on a unit, a blocked plain walk, no move target)
//! in a live simulation, and replays the ticks that follow. No test builds a result by hand.
use std::path::Path;

use turts_audit::{EconomyLogRecord, validate_records};
use turts_mod_api::{
    Behaviour, ContentId, MapDef, MapSize, ObservationPhase, Placement, SourceDef, VisibilityDef,
    VisionDef, VisionSharing, WorldPos,
};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::movement::{MovementActivity, PlainMoveProgress};
use turts_sim::{
    AuditTrail, Command, CommandKind, OrderCommand, OrderFailure, OrderPolicyAudit, OrderTargetSim,
    QueueMode, RejectReason, SlotId, UnitOrders, Vec2,
};

const ACTOR: (f32, f32) = (6.0, 16.0);
const ENEMY: (f32, f32) = (24.0, 16.0);
/// The sight radius of the attacker in the scene with fog: it sees the enemy from `ACTOR`, not from `FAR`.
const VISION: f32 = 20.0;
const FAR: (f32, f32) = (2.0, 2.0);

fn id(local: &str) -> ContentId {
    ContentId::parse(&format!("skirmish:{local}")).unwrap()
}

/// What the scene changes when it plants the blocked walk.
#[derive(Clone, Copy, PartialEq)]
enum Scene {
    /// The slot sees the enemy, and the walk has no recorded failure (the case of the `mods/hvm` match).
    Seen,
    /// The map has fog and the attacker is out of sight of the enemy when its walk is found blocked.
    LostSight,
    /// The failure of the blocked walk is recorded already, so the walk does not end the order.
    FailureRecorded,
}

/// The records of three ticks after the state "Attack order on a unit, blocked plain walk", and the orders of
/// the attacker after the first of them.
fn replay(scene: Scene) -> (Vec<EconomyLogRecord>, UnitOrders) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/skirmish");
    let archive = PackageArchive::parse(&pack_dir(&path).unwrap()).unwrap();
    let mut catalog = archive.content().unwrap();
    catalog.units.get_mut(&id("swordsman")).unwrap().vision = Some(VisionDef {
        radius: VISION,
        survey: None,
    });
    let placement = |unit: &str, slot, (x, y): (f32, f32)| Placement {
        unit: unit.into(),
        owner_slot: slot,
        pos: WorldPos { x, y },
        contents: vec![],
        facing: None,
        start_order: None,
    };
    let map = MapDef {
        terrain: None,
        visibility: (scene == Scene::LostSight).then_some(VisibilityDef {
            cell_size: 2.0,
            sharing: VisionSharing::OwnSlot,
            memory_limit: None,
            start_locations: Vec::new(),
        }),
        environment: None,
        id: "field".into(),
        size: MapSize { x: 48.0, y: 32.0 },
        placements: vec![
            placement("skirmish:swordsman", 0, ACTOR),
            placement("skirmish:base", 1, ENEMY),
        ],
        nodes: vec![],
        slot_economy: vec![],
        belts: vec![],
        ground: None,
    };
    let mut app = turts_sim::headless_app(20);
    let staged = turts_sim::stage_package(
        app.world(),
        catalog,
        SourceDef {
            file: "fixture.ron".into(),
            value: map,
        },
        20,
    )
    .unwrap();
    turts_sim::install_package(app.world_mut(), staged);
    turts_sim::visibility::initialize_context(app.world_mut(), 7, &[0, 1]).unwrap();
    turts_sim::initialize_completed_world(app.world_mut());
    app.update();
    let state = turts_sim::audit_state(app.world_mut());
    let unit_at = |(x, y): (f32, f32)| {
        state
            .raw_units
            .iter()
            .find(|unit| unit.pos == WorldPos { x, y })
            .unwrap()
            .unit_id
    };
    let (actor, enemy) = (unit_at(ACTOR), unit_at(ENEMY));
    let definition = state
        .catalog
        .as_ref()
        .unwrap()
        .order_definitions
        .iter()
        .find(|definition| definition.id == id("order_attack"))
        .unwrap();
    let command = Command {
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
            units: vec![actor],
            target: OrderTargetSim::Unit(enemy),
            queue: QueueMode::Replace,
            group: 0,
            allowed_units: definition.units.clone(),
            queue_depth: definition.queue_depth,
        })),
    };
    turts_sim::apply_command(app.world_mut(), &command)
        .outcome
        .unwrap();
    // One tick: the order phase starts the pursuit. It is a plain walk: a move target and no progress row.
    app.update();
    let walking = turts_sim::audit_state(app.world_mut());
    assert!(
        walking
            .raw_units
            .iter()
            .any(|unit| unit.unit_id == actor && unit.move_target.is_some()),
        "the attacker walks before the block"
    );
    assert!(
        walking.movement_progress.is_empty() && walking.plain_movement_progress.is_empty(),
        "the pursuit has no progress row before the block"
    );
    // The walk of the record of the hvm match: `Blocked`, no pool, no claim, and no move target on the unit.
    let entity = turts_sim::unit_entity(app.world_mut(), actor).unwrap();
    let mut attacker = app.world_mut().entity_mut(entity);
    attacker.remove::<turts_sim::MoveTarget>();
    attacker.insert(PlainMoveProgress {
        arrival_yield: false,
        original_point: Vec2::new(ENEMY.0 - 4.0, ENEMY.1),
        slot: Vec2::new(ACTOR.0 + 2.0, ACTOR.1),
        pool_slots: Vec::new(),
        gather_goal: None,
        activity: MovementActivity::Blocked,
        stalled_ticks: 0,
        best_distance: 12.0,
        claim_count: 0,
        failure_recorded: scene == Scene::FailureRecorded,
    });
    if scene == Scene::LostSight {
        attacker.insert(turts_sim::Position(Vec2::new(FAR.0, FAR.1)));
    }
    app.world_mut().resource_mut::<AuditTrail>().enable();
    let mut records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
        app.world_mut(),
    ))];
    let mut orders_after_first_tick = None;
    for tick in 0..3 {
        app.update();
        if tick == 0 {
            assert_eq!(
                turts_sim::visibility::unit_permitted(
                    app.world(),
                    0,
                    enemy,
                    ObservationPhase::Start
                ),
                scene != Scene::LostSight,
                "the sight of slot 0 on the enemy at the start of the tick"
            );
            orders_after_first_tick = app.world().entity(entity).get::<UnitOrders>().cloned();
        }
        let mut trail = app.world_mut().resource_mut::<AuditTrail>();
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
    (records, orders_after_first_tick.unwrap())
}

/// The server rule: the order ended with the failure `Blocked`.
fn ended_as_blocked(orders: &UnitOrders) {
    assert_eq!(orders.current, None, "the server ends the order");
    assert!(
        matches!(
            &orders.last_failure,
            Some(OrderFailure {
                reason: RejectReason::Blocked,
                ..
            })
        ),
        "the server records the failure Blocked: {:?}",
        orders.last_failure
    );
}

/// The case of the hvm match. Red on a build whose audit models the pursuit of an Attack order before the
/// blocked walk: "changed state beyond the independently modeled Attack Unit transition".
#[test]
fn an_attack_on_a_unit_ends_as_blocked_and_the_audit_agrees() {
    let (records, orders) = replay(Scene::Seen);
    ended_as_blocked(&orders);
    validate_records(&records).expect("the audit accepts the end of the Attack order");
}

/// The server looks at the walk before it looks at the sight: an attacker that lost sight of its target in the
/// tick of the block gets the failure `Blocked`, not the silent end of an order on a hidden unit. Red on a
/// build whose audit models the lost sight first: "differs from the order end for a target that the slot does
/// not see".
#[test]
fn a_blocked_attacker_that_lost_sight_ends_as_blocked_and_the_audit_agrees() {
    let (records, orders) = replay(Scene::LostSight);
    ended_as_blocked(&orders);
    validate_records(&records).expect("the audit accepts the end of the Attack order");
}

/// A block whose failure is recorded already does not end the order: the server starts the pursuit again, and
/// the audit must still model the pursuit. This keeps the audit from reading each blocked walk as an end.
#[test]
fn a_recorded_block_does_not_end_an_attack_on_a_unit() {
    let (records, orders) = replay(Scene::FailureRecorded);
    assert!(
        orders
            .current
            .as_ref()
            .is_some_and(|order| order.behaviour == Behaviour::Attack),
        "the server keeps the Attack order: {orders:?}"
    );
    validate_records(&records).expect("the audit accepts the pursuit");
}
