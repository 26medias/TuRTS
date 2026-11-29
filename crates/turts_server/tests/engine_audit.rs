//! The economy-log audit accepts the orders that the engine gives, a surrender, and a forfeit
//! of the host (docs/superpowers/specs/2026-11-29-audit-and-replay.md). Each log comes from a live
//! headless simulation of the package holdfast (the real systems, no hand-written state). Each test
//! names the defect that makes it red.

use std::collections::BTreeMap;
use std::path::Path;

use bevy_app::App;
use turts_audit::{EconomyLogRecord, validate_records};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_files};
use turts_sim::economy::transaction::AuditPhase;
use turts_sim::gameops::CommandOrigin;
use turts_sim::outcome::{Outcome, OutcomeReason};
use turts_sim::{
    AuditTrail, Command, CommandKind, OrderCommand, OrderPolicyAudit, OrderTargetSim, QueueMode,
    SlotId, audit_state, headless_app, node_view,
};

fn files(root: &Path, here: &Path, output: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(here).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(root, &path, output);
        } else {
            output.insert(
                path.strip_prefix(root).unwrap().to_str().unwrap().into(),
                std::fs::read(path).unwrap(),
            );
        }
    }
}

/// The package holdfast, with the text edits of one test: (file, from, to).
fn holdfast(edits: &[(&str, &str, &str)]) -> PackageArchive {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
    let mut source = BTreeMap::new();
    files(&root, &root, &mut source);
    for (file, from, to) in edits {
        let text = String::from_utf8(source[*file].clone()).unwrap();
        assert!(text.contains(from), "{file} lacks {from}");
        source.insert((*file).into(), text.replacen(from, to, 1).into_bytes());
    }
    PackageArchive::parse(&pack_files(&source).unwrap()).unwrap()
}

struct Run {
    app: App,
    records: Vec<EconomyLogRecord>,
    seq: u32,
}

impl Run {
    fn new(archive: &PackageArchive) -> Self {
        let mut app = headless_app(20);
        turts_pack::load_package(app.world_mut(), archive).unwrap();
        {
            let mut slots = app.world_mut().resource_mut::<turts_sim::Slots>();
            slots.claim_at(SlotId(0), 100).unwrap();
            slots.claim_at(SlotId(1), 101).unwrap();
        }
        turts_sim::visibility::initialize_context(app.world_mut(), 1, &[0, 1]).unwrap();
        turts_sim::initialize_completed_world(app.world_mut());
        // The log starts before the first tick, so a start order of the first tick is in it.
        app.world_mut().resource_mut::<AuditTrail>().enable();
        let records = vec![EconomyLogRecord::Initial(audit_state(app.world_mut()))];
        Self {
            app,
            records,
            seq: 0,
        }
    }

    fn drain(&mut self) {
        let mut trail = self.app.world_mut().resource_mut::<AuditTrail>();
        let commands = trail.drain_commands();
        let operations = trail.drain_operations();
        let ticks = trail.drain_ticks();
        self.records
            .extend(commands.into_iter().map(EconomyLogRecord::CommandBoundary));
        self.records
            .extend(operations.into_iter().map(EconomyLogRecord::Operation));
        self.records
            .extend(ticks.into_iter().map(EconomyLogRecord::from_tick));
    }

    fn tick(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.app.update();
            self.drain();
        }
    }

    /// One order of slot 0, in the commands of the next tick.
    fn order(&mut self, id: &str, units: Vec<u32>, target: OrderTargetSim) {
        self.seq += 1;
        let state = audit_state(self.app.world_mut());
        let definition = state
            .catalog
            .as_ref()
            .unwrap()
            .order_definitions
            .iter()
            .find(|order| order.id.to_string() == id)
            .unwrap()
            .clone();
        let command = Command {
            slot: SlotId(0),
            seq: self.seq,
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
                units,
                target,
                queue: QueueMode::Replace,
                group: 0,
                allowed_units: definition.units.clone(),
                queue_depth: definition.queue_depth,
            })),
        };
        // The command waits in the queue and is drained inside the next tick, as in a match.
        self.app
            .world_mut()
            .resource_mut::<turts_sim::CommandQueue>()
            .0
            .push_back(command);
        self.tick(1);
    }

    fn base(&mut self, slot: u8) -> u32 {
        audit_state(self.app.world_mut())
            .units
            .iter()
            .find(|unit| unit.owner_slot == slot && unit.content_id == "holdfast:base")
            .unwrap()
            .unit_id
    }

    fn workers(&mut self, slot: u8) -> Vec<u32> {
        let mut ids: Vec<u32> = audit_state(self.app.world_mut())
            .units
            .iter()
            .filter(|unit| unit.owner_slot == slot && unit.content_id == "holdfast:worker")
            .map(|unit| unit.unit_id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// Train one villager at the castle of slot 0 and run until it exists. Its id.
    fn train_worker(&mut self) -> u32 {
        let before = self.workers(0);
        let base = self.base(0);
        self.order(
            "holdfast:order_produce",
            vec![base],
            OrderTargetSim::Content(
                turts_mod_api::ContentId::parse("holdfast:train_worker").unwrap(),
            ),
        );
        for _ in 0..400 {
            self.tick(1);
            if let Some(new) = self.workers(0).into_iter().find(|id| !before.contains(id)) {
                return new;
            }
        }
        panic!("a villager did not finish in 400 ticks");
    }

    fn engine_commands(&self) -> Vec<&turts_sim::CommandAudit> {
        self.records
            .iter()
            .filter_map(|record| match record {
                EconomyLogRecord::CommandBoundary(command)
                    if command.origin == CommandOrigin::Engine =>
                {
                    Some(command)
                }
                _ => None,
            })
            .collect()
    }

    fn audit(&self) -> Result<(), String> {
        validate_records(&self.records)
    }
}

const SPAWN_ORDER: &str =
    "spawn_order: Some((order: \"holdfast:order_gather\", target: NearestNode))";

fn gather_command_for(run: &Run, unit: u32) -> Option<&turts_sim::CommandAudit> {
    run.engine_commands().into_iter().find(|command| {
        matches!(&command.input.kind, CommandKind::Order(order)
            if order.behaviour == turts_mod_api::Behaviour::Gather && order.units == vec![unit])
    })
}

/// The ten placed villagers get the spawn order of their type on the first tick, and a trained
/// villager gets it when it appears. The log of the match must validate, and it must hold the
/// engine commands. Red when an engine order is not an audited command (the log is discontinuous
/// from the first tick), or when the audit asks for a player witness of an engine command.
#[test]
fn a_spawn_order_and_the_start_orders_of_placed_villagers_validate() {
    let archive = holdfast(&[(
        "units/worker.ron",
        "flat: 0)))",
        &format!("flat: 0)), {SPAWN_ORDER})"),
    )]);
    let mut run = Run::new(&archive);
    run.tick(3);
    let trained = run.train_worker();
    run.tick(2);
    let accepted = run
        .engine_commands()
        .into_iter()
        .filter(|command| command.result.outcome.is_ok())
        .count();
    assert_eq!(accepted, 11, "ten placed villagers and the trained one");
    assert!(
        gather_command_for(&run, trained).is_some(),
        "the trained villager has its order"
    );
    run.audit().unwrap();
}

/// A rally on a resource node: the villager that leaves the castle gets the gather order of the
/// node. Red when the audit refuses the node form of the rally order (the rally target is not a
/// point), or when the follow order runs inside the operation that made the unit.
#[test]
fn a_rally_on_a_resource_node_and_its_follow_order_validate() {
    let mut run = Run::new(&holdfast(&[]));
    run.tick(2);
    let base = run.base(0);
    let node = (0..32)
        .map(turts_sim::NodeId)
        .find(|id| node_view(run.app.world(), *id).is_ok())
        .unwrap();
    run.order(
        "holdfast:order_rally_node",
        vec![base],
        OrderTargetSim::Node(node),
    );
    let trained = run.train_worker();
    run.tick(2);
    let command = gather_command_for(&run, trained).expect("the engine ordered the villager");
    assert!(command.result.outcome.is_ok());
    run.audit().unwrap();
}

fn surrender(run: &mut Run) {
    run.order("holdfast:order_surrender", Vec::new(), OrderTargetSim::None);
}

/// A surrender: the command validates, and so does the victory rule that ends the match in the
/// same tick. Red when the audit has no rule for the Surrender order (the policy pair is invalid),
/// or when the result of the victory rule is a change that no record explains.
#[test]
fn a_surrender_and_the_end_of_the_match_validate() {
    let mut run = Run::new(&holdfast(&[]));
    run.tick(3);
    surrender(&mut run);
    run.tick(2);
    run.audit().unwrap();
    let state = audit_state(run.app.world_mut());
    let outcomes = state.economy.match_outcomes.unwrap();
    assert_eq!(
        outcomes.slots[0].unwrap().reason,
        OutcomeReason::Surrendered
    );
    assert_eq!(outcomes.slots[1].unwrap().outcome, Outcome::Victory);
    assert!(outcomes.end_tick.is_some());
    assert!(run.records.iter().any(|record| matches!(record,
        EconomyLogRecord::Operation(op) if op.phase == AuditPhase::Outcome)));
}

fn forfeit_slot_one(world: &mut bevy::prelude::World, mut done: bevy::prelude::Local<bool>) {
    if !*done && world.resource::<turts_sim::Tick>().0 >= 5 {
        *done = turts_sim::outcome::forfeit(world, 1, OutcomeReason::Disconnected);
        assert!(*done, "the forfeit is accepted");
    }
}

/// A forfeit of the host (a human who did not come back) is a write of the host, outside any
/// command. Red when it is not an audited operation: the next record is discontinuous from it.
#[test]
fn a_disconnect_forfeit_validates() {
    let mut run = Run::new(&holdfast(&[]));
    run.tick(3);
    // The host forfeits in the first stage of the tick (`disconnect::watch_connections`).
    run.app.add_systems(
        bevy_app::FixedPreUpdate,
        bevy::ecs::schedule::IntoScheduleConfigs::before(
            bevy::ecs::schedule::IntoScheduleConfigs::after(
                forfeit_slot_one,
                turts_sim::SimSet::Construction,
            ),
            turts_sim::SimSet::Commands,
        ),
    );
    run.tick(3);
    run.audit().unwrap();
    let outcomes = audit_state(run.app.world_mut())
        .economy
        .match_outcomes
        .unwrap();
    assert_eq!(
        outcomes.slots[1].unwrap().reason,
        OutcomeReason::Disconnected
    );
    assert_eq!(outcomes.slots[0].unwrap().outcome, Outcome::Victory);
}

/// The new rules can fail. Each edit of a valid log below breaks one rule, and the audit must
/// refuse each one. Red when a rule accepts everything.
#[test]
fn a_changed_outcome_log_is_refused() {
    let mut run = Run::new(&holdfast(&[]));
    run.tick(3);
    surrender(&mut run);
    run.tick(2);
    run.audit().unwrap();
    let outcome_operation = |records: &[EconomyLogRecord]| {
        records
            .iter()
            .position(|record| {
                matches!(record,
                EconomyLogRecord::Operation(op) if op.phase == AuditPhase::Outcome)
            })
            .unwrap()
    };

    // 1. The victory result carries another tick than its operation.
    let mut records = run.records.clone();
    let index = outcome_operation(&records);
    let EconomyLogRecord::Operation(op) = &mut records[index] else {
        unreachable!()
    };
    if let Some(Some(result)) = op
        .after
        .economy
        .match_outcomes
        .as_mut()
        .unwrap()
        .slots
        .get_mut(1)
    {
        result.tick += 1;
    }
    assert!(
        validate_records(&records).is_err(),
        "a result with a wrong tick"
    );

    // 2. The surrender result is removed after the fact.
    let mut records = run.records.clone();
    let index = outcome_operation(&records);
    let EconomyLogRecord::Operation(op) = &mut records[index] else {
        unreachable!()
    };
    op.after.economy.match_outcomes.as_mut().unwrap().slots[0] = None;
    assert!(
        validate_records(&records).is_err(),
        "a result that was removed"
    );

    // 3. The record of the change is missing: the next record is discontinuous.
    let mut records = run.records.clone();
    let index = outcome_operation(&records);
    records.remove(index);
    assert!(
        validate_records(&records).is_err(),
        "an outcome change with no record"
    );

    // 4. A surrender that the log says was accepted for a slot that has a result already.
    let mut records = run.records.clone();
    for record in &mut records {
        if let EconomyLogRecord::CommandBoundary(command) = record
            && let CommandKind::Order(order) = &mut command.input.kind
            && order.behaviour == turts_mod_api::Behaviour::Surrender
        {
            order.units = vec![1];
        }
    }
    assert!(
        validate_records(&records).is_err(),
        "a surrender with a unit"
    );
}

fn spawn(run: &mut Run, unit: &str, owner: u8, pos: [f32; 2]) {
    run.app
        .world_mut()
        .resource_mut::<turts_sim::gameops::GameOpQueue>()
        .0
        .push(turts_sim::gameops::GameOp::SpawnUnit {
            unit_type: turts_mod_api::ContentId::parse(unit).unwrap(),
            owner,
            pos,
        });
}

/// M1. Two soldiers of two slots stand idle 6 m apart (units that a script spawned have no order).
/// Each one has an acquire capability, so the engine makes it engage the other: an operation of the
/// phase PostMovementOrders that writes the acquired target and the move target. The audit knew
/// only an Attack point pause there, and refused every such match ("post-movement order operation
/// 82 is not an Attack point pause"). Red when the audit has no rule for the acquisition; the
/// log must hold at least one such operation, so the test cannot pass with no acquisition.
#[test]
fn the_acquisition_of_idle_units_validates() {
    let mut run = Run::new(&holdfast(&[]));
    run.tick(2);
    spawn(&mut run, "holdfast:soldier", 0, [30.0, 30.0]);
    spawn(&mut run, "holdfast:soldier", 1, [36.0, 30.0]);
    run.tick(60);
    let acquisitions = run
        .records
        .iter()
        .filter(|record| match record {
            EconomyLogRecord::Operation(op) if op.phase == AuditPhase::PostMovementOrders => {
                let acquired = |state: &turts_sim::AuditState| {
                    state
                        .unit_orders
                        .iter()
                        .any(|row| row.orders.acquired.is_some())
                };
                !acquired(&op.before) && acquired(&op.after)
            }
            _ => false,
        })
        .count();
    assert!(acquisitions >= 1, "the soldiers did not acquire each other");
    run.audit().unwrap();
}

/// M1. An edited log must still be refused: the acquired target of the first acquisition is changed to
/// a unit that does not exist. Red when the rule accepts any change of the acquired target.
#[test]
fn an_acquired_target_that_does_not_exist_is_refused() {
    let mut run = Run::new(&holdfast(&[]));
    run.tick(2);
    spawn(&mut run, "holdfast:soldier", 0, [30.0, 30.0]);
    spawn(&mut run, "holdfast:soldier", 1, [36.0, 30.0]);
    run.tick(60);
    run.audit().unwrap();
    let mut edited = false;
    for record in &mut run.records {
        let EconomyLogRecord::Operation(op) = record else {
            continue;
        };
        if op.phase != AuditPhase::PostMovementOrders || edited {
            continue;
        }
        for row in &mut op.after.unit_orders {
            if let Some(acquired) = &mut row.orders.acquired
                && !edited
            {
                acquired.target = 9999;
                edited = true;
            }
        }
    }
    assert!(edited, "no acquisition to edit");
    let error = run.audit().unwrap_err();
    assert!(error.contains("absent unit 9999"), "{error}");
}
