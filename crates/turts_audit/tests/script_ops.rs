//! Replay of the game operations of a script (design 11 and 14.10: A5 and A19, and the rule
//! "each balance change made in the GameOps set has an event", 14.5 and 14.11).
//! Each log comes from a live headless simulation. The operations go through the real systems.
use std::path::Path;

use bevy_app::App;
use turts_audit::{EconomyLogRecord, validate_records};
use turts_mod_api::*;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{
    AuditState, AuditTrail, Command, CommandKind, CommandQueue, OrderTargetSim, QueueMode, SlotId,
    Vec2,
    gameops::{AreaShape, GameOp, GameOpQueue, GameOpResults, UnitFilter},
};

const CREDITS: &str = "cedar:credits";

fn cid(text: &str) -> ContentId {
    ContentId::parse(text).unwrap()
}

struct Run {
    app: App,
    records: Vec<EconomyLogRecord>,
}

impl Run {
    fn new() -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/cedar");
        let archive = PackageArchive::parse(&pack_dir(&path).unwrap()).unwrap();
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
        catalog.units.get_mut(&cid("cedar:worker")).unwrap().health = Some(HealthDef { max: 100 });
        let mut map = archive.maps().unwrap().remove(0).1;
        map.nodes.clear();
        let mut app = turts_sim::headless_app(20);
        let staged = turts_sim::stage_package(
            app.world(),
            catalog,
            SourceDef {
                file: "script-ops/field.ron".into(),
                value: map,
            },
            20,
        )
        .unwrap();
        turts_sim::install_package(app.world_mut(), staged);
        {
            let mut slots = app.world_mut().resource_mut::<turts_sim::Slots>();
            slots.claim_at(SlotId(0), 100).unwrap();
            slots.claim_at(SlotId(1), 101).unwrap();
        }
        turts_sim::initialize_completed_world(app.world_mut());
        app.update();
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let records = vec![EconomyLogRecord::Initial(turts_sim::audit_state(
            app.world_mut(),
        ))];
        Self { app, records }
    }

    fn tick(&mut self) {
        self.app.update();
        let mut trail = self.app.world_mut().resource_mut::<AuditTrail>();
        self.records.extend(
            trail
                .drain_commands()
                .into_iter()
                .map(EconomyLogRecord::CommandBoundary),
        );
        self.records.extend(
            trail
                .drain_operations()
                .into_iter()
                .map(EconomyLogRecord::Operation),
        );
        self.records.extend(
            trail
                .drain_ticks()
                .into_iter()
                .map(EconomyLogRecord::from_tick),
        );
    }

    fn ops(&mut self, ops: Vec<GameOp>) -> Vec<Option<turts_sim::gameops::GameOpRefusal>> {
        self.app
            .world_mut()
            .resource_mut::<GameOpQueue>()
            .0
            .extend(ops);
        self.tick();
        self.app
            .world()
            .resource::<GameOpResults>()
            .0
            .iter()
            .map(|result| result.outcome.err())
            .collect()
    }

    fn move_order(&mut self, units: Vec<u32>, x: f32, y: f32) -> Box<turts_sim::OrderCommand> {
        let state = turts_sim::audit_state(self.app.world_mut());
        let policy = state
            .catalog
            .as_ref()
            .unwrap()
            .order_definitions
            .iter()
            .find(|row| row.id == cid("cedar:order_move"))
            .unwrap();
        Box::new(turts_sim::OrderCommand {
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
            units,
            target: OrderTargetSim::Point(Vec2::new(x, y)),
            queue: QueueMode::Replace,
            group: 0,
            allowed_units: policy.units.clone(),
            queue_depth: policy.queue_depth,
        })
    }
}

/// Units of the cedar map: 1 depot, 2 and 3 workers (slot 0), 4 depot, 5 and 6 workers (slot 1).
fn scenario() -> Run {
    let mut run = Run::new();
    // Tick A: a player command and a script order with the same slot and sequence 0.
    let order = run.move_order(vec![2], 20.0, 20.0);
    run.app
        .world_mut()
        .resource_mut::<CommandQueue>()
        .0
        .push_back(Command {
            slot: SlotId(0),
            seq: 0,
            kind: CommandKind::Order(order),
        });
    let script_order = run.move_order(vec![3], 40.0, 40.0);
    let next = run
        .app
        .world()
        .resource::<turts_sim::IdAllocators>()
        .next_values()
        .0;
    let refusals = run.ops(vec![
        GameOp::Order {
            slot: 0,
            order: script_order,
        },
        GameOp::AddBalance {
            slot: 0,
            resource: cid(CREDITS),
            amount: 30,
        },
        GameOp::SpawnUnit {
            unit_type: cid("cedar:worker"),
            owner: 1,
            pos: [30.0, 30.0],
        },
        // A19: the removal of a unit that this tick spawned is refused.
        GameOp::RemoveUnit { unit: next },
        GameOp::Damage {
            unit: 6,
            amount: 40,
        },
        GameOp::Heal {
            unit: 6,
            amount: 10,
        },
        GameOp::ChangeOwner {
            units: vec![5],
            slot: 0,
        },
        GameOp::Damage {
            unit: 99,
            amount: 1,
        },
        GameOp::SetTimer {
            id: "t".into(),
            ticks: 5,
            repeat: false,
        },
        GameOp::RegisterArea {
            id: "a".into(),
            shape: AreaShape::Circle {
                x: 12.0,
                y: 10.0,
                radius: 3.0,
            },
        },
    ]);
    assert_eq!(refusals[0], None);
    assert!(
        matches!(
            refusals[3],
            Some(turts_sim::gameops::GameOpRefusal::SpawnedThisTick)
        ),
        "{refusals:?}"
    );
    assert!(refusals[7].is_some());
    // Tick B: a debit, a kill with no killer, a removal and an area form.
    let refusals = run.ops(vec![
        GameOp::AddBalance {
            slot: 0,
            resource: cid(CREDITS),
            amount: -10,
        },
        GameOp::Damage {
            unit: 6,
            amount: 1000,
        },
        GameOp::RemoveUnit { unit: next },
        GameOp::DamageArea {
            filter: UnitFilter {
                owner: Some(0),
                ..Default::default()
            },
            amount: 5,
        },
    ]);
    assert_eq!(refusals, vec![None, None, None, None]);
    for _ in 0..8 {
        run.tick();
    }
    run
}

/// A5 and A19. Red when: an operation changes the economy outside its events, or the rule
/// `validate_game_op` is missing or too weak (see the tampering tests below).
#[test]
fn a5_game_operations_keep_the_economy_audit_equal() {
    let run = scenario();
    let game_ops = run
        .records
        .iter()
        .filter(|record| {
            matches!(record, EconomyLogRecord::Operation(op)
                if op.phase == turts_sim::economy::transaction::AuditPhase::GameOps)
        })
        .count();
    assert!(
        game_ops >= 12,
        "the scenario made {game_ops} game operations"
    );
    let script_boundary = run.records.iter().any(|record| {
        matches!(record, EconomyLogRecord::CommandBoundary(command)
            if command.origin == turts_sim::gameops::CommandOrigin::Script)
    });
    assert!(script_boundary, "the audit records the origin Script");
    let kinds: std::collections::BTreeSet<&'static str> = run
        .records
        .iter()
        .filter_map(|record| match record {
            EconomyLogRecord::Operation(op) => Some(op),
            _ => None,
        })
        .flat_map(|op| op.events.iter())
        .filter_map(|event| match &event.kind {
            turts_sim::EconomyEventKind::ScriptCredited { .. } => Some("credited"),
            turts_sim::EconomyEventKind::ScriptDebited { .. } => Some("debited"),
            turts_sim::EconomyEventKind::ScriptSpawned { .. } => Some("spawned"),
            turts_sim::EconomyEventKind::ScriptRemoved { .. } => Some("removed"),
            turts_sim::EconomyEventKind::ScriptDamaged { .. } => Some("damaged"),
            turts_sim::EconomyEventKind::ScriptHealed { .. } => Some("healed"),
            turts_sim::EconomyEventKind::ScriptOwnerChanged { .. } => Some("owner"),
            _ => None,
        })
        .collect();
    assert_eq!(
        kinds.len(),
        7,
        "every Script event kind is in the log: {kinds:?}"
    );
    validate_records(&run.records).unwrap();
    // The log goes through its JSON line form, as a log file does.
    let text: Vec<String> = run
        .records
        .iter()
        .map(|record| serde_json::to_string(record).unwrap())
        .collect();
    let back = turts_audit::read_jsonl(std::io::Cursor::new(text.join("\n"))).unwrap();
    validate_records(&back).unwrap();
}

/// Apply `change` to the after state of the `index`-th game operation that has `events`, and
/// to every state of the log after it. The log stays continuous: only that one operation has
/// a change that its events do not explain.
fn tamper(
    records: &mut [EconomyLogRecord],
    pick: impl Fn(&turts_sim::OperationAudit) -> bool,
    change: impl Fn(&mut AuditState),
) {
    let index = records
        .iter()
        .position(|record| matches!(record, EconomyLogRecord::Operation(op) if pick(op)))
        .expect("the operation to tamper with exists");
    for (at, record) in records.iter_mut().enumerate().skip(index) {
        match record {
            EconomyLogRecord::Operation(op) => {
                if at > index {
                    change(&mut op.before);
                }
                change(&mut op.after);
            }
            EconomyLogRecord::CommandBoundary(command) => {
                change(&mut command.before);
                change(&mut command.after);
            }
            EconomyLogRecord::Tick { before, state, .. } => {
                change(before);
                change(state);
            }
            _ => {}
        }
    }
}

fn is_game_op_with(
    op: &turts_sim::OperationAudit,
    wanted: fn(&turts_sim::EconomyEventKind) -> bool,
) -> bool {
    op.phase == turts_sim::economy::transaction::AuditPhase::GameOps
        && op.events.iter().any(|event| wanted(&event.kind))
}

/// A5, red proof of the validator: "a credit with no event passes today". Red when the rule
/// "each balance change made in the GameOps set has an event" is missing.
#[test]
fn a5_a_balance_change_with_no_event_is_refused_by_the_validator() {
    let mut records = scenario().records;
    tamper(
        &mut records,
        |op| {
            is_game_op_with(op, |kind| {
                matches!(kind, turts_sim::EconomyEventKind::ScriptCredited { .. })
            })
        },
        |state| {
            state
                .economy
                .balances
                .iter_mut()
                .find(|row| row.slot == 0 && row.resource == cid(CREDITS))
                .unwrap()
                .on_hand += 5;
        },
    );
    let error = validate_records(&records).unwrap_err();
    assert!(error.contains("changes the balance of slot 0"), "{error}");
}

/// Red when the rule does not check health, or owner changes of the units.
#[test]
fn a5_a_health_change_and_an_owner_change_with_no_event_are_refused() {
    let mut records = scenario().records;
    tamper(
        &mut records,
        |op| {
            is_game_op_with(op, |kind| {
                matches!(kind, turts_sim::EconomyEventKind::ScriptHealed { .. })
            })
        },
        |state| {
            for row in state.raw_healths.iter_mut().filter(|row| row.unit == 6) {
                row.current += 1;
            }
        },
    );
    let error = validate_records(&records).unwrap_err();
    assert!(error.contains("health of unit 6"), "{error}");
    let mut records = scenario().records;
    tamper(
        &mut records,
        |op| {
            is_game_op_with(op, |kind| {
                matches!(kind, turts_sim::EconomyEventKind::ScriptHealed { .. })
            })
        },
        |state| {
            for row in state.raw_units.iter_mut().filter(|row| row.unit_id == 2) {
                row.owner_slot = 1;
            }
        },
    );
    let error = validate_records(&records).unwrap_err();
    assert!(error.contains("changed its owner with no event"), "{error}");
}

/// Red when a unit can appear in a game operation with no `ScriptSpawned` event.
#[test]
fn a5_a_missing_script_event_is_refused() {
    let mut records = scenario().records;
    // Drop the ScriptCredited event of the first credit from its operation and from every later
    // pending list: the balance change is then unexplained.
    let mut dropped = false;
    for record in &mut records {
        match record {
            EconomyLogRecord::Operation(op) => {
                if is_game_op_with(op, |kind| {
                    matches!(kind, turts_sim::EconomyEventKind::ScriptCredited { .. })
                }) && !dropped
                {
                    let at = op
                        .events
                        .iter()
                        .position(|event| {
                            matches!(
                                event.kind,
                                turts_sim::EconomyEventKind::ScriptCredited { .. }
                            )
                        })
                        .unwrap();
                    let ordinal = op.events[at].ordinal;
                    op.events.remove(at);
                    op.after
                        .pending_events
                        .retain(|event| event.ordinal != ordinal);
                    dropped = true;
                }
            }
            EconomyLogRecord::Tick { events, .. } if dropped => {
                events.retain(|event| {
                    !matches!(
                        event.kind,
                        turts_sim::EconomyEventKind::ScriptCredited { .. }
                    )
                });
            }
            _ => {}
        }
    }
    assert!(dropped);
    assert!(validate_records(&records).is_err());
}
