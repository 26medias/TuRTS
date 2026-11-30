//! The economy-log audit accepts the orders that the engine gives, a surrender, and a forfeit
//! of the host (docs/superpowers/specs/2026-11-29-audit-and-replay.md). Each log comes from a live
//! headless simulation of the package holdfast (the real systems, no hand-written state). Each test
//! names the defect that makes it red. The last part runs the real server binary with a script, two
//! bots and `--economy-log`, and audits the log (one test for each family of script operations).

mod support;

use std::collections::BTreeMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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
    package("holdfast", edits)
}

fn package(name: &str, edits: &[(&str, &str, &str)]) -> PackageArchive {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../mods")
        .join(name);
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
        self.order_in_group(id, units, target, 0);
    }

    /// An order of slot 0 for a group of units (a group order goes through the movement
    /// scheduler of the pending orders).
    fn order_in_group(&mut self, id: &str, units: Vec<u32>, target: OrderTargetSim, group: u32) {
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
                group,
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

/// Release v1 merge (API 0.2.25 `auto_join` with the rate refresh of 0.2.29). In `showcase_economy`
/// the Barracks is short of power (6 provided, 8 asked in one network) and works at 1/4. The audit
/// must keep that rate through the clock of each tick, with an order in the log. Red when the
/// refresh of the rates reads only the slot totals (the Barracks goes back to the full rate in the
/// model and the log is discontinuous at tick 1).
#[test]
fn a_power_limited_producer_and_an_order_validate() {
    let mut run = Run::new(&package("showcase_economy", &[]));
    run.tick(3);
    let hq = audit_state(run.app.world_mut())
        .units
        .iter()
        .find(|unit| unit.owner_slot == 0 && unit.content_id == "showcase_economy:hq")
        .unwrap()
        .unit_id;
    run.order(
        "showcase_economy:order_produce",
        vec![hq],
        OrderTargetSim::Content(
            turts_mod_api::ContentId::parse("showcase_economy:train_worker").unwrap(),
        ),
    );
    run.tick(40);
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

/// Item 6 of the audit gaps (utility networks). The audit derives the networks of tick T + 1 from
/// the state at the end of tick T. That state would hold a stale position only for a port unit that
/// moves in the last movement of tick T. This cannot happen: the packer refuses a port unit type
/// that has `movement` (`crates/turts_mod_runtime/src/utilities.rs:220`), and the audit refuses a
/// move of a unit type with no speed (`validate_movement_transition`: the limit is zero). Red when
/// the packer accepts a mobile port.
#[test]
fn a_port_unit_type_that_can_move_is_refused_by_the_packer() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_economy");
    let mut source = BTreeMap::new();
    files(&root, &root, &mut source);
    let line = "(unit: \"showcase_economy:generator\", offset: (x: 0.0, y: 0.0)),";
    let text = String::from_utf8(source["utilities/power_line.ron"].clone()).unwrap();
    assert!(text.contains(line));
    source.insert(
        "utilities/power_line.ron".into(),
        text.replacen(
            line,
            &format!(
                "{line}\n        (unit: \"showcase_economy:worker\", offset: (x: 0.0, y: 0.0)),"
            ),
            1,
        )
        .into_bytes(),
    );
    // The check of the port types is a check of the content of the archive (`PackageArchive::content`),
    // which the packer and the server both run.
    let bytes = pack_files(&source).expect("the files pack");
    let archive = PackageArchive::parse(&bytes).expect("the archive parses");
    let Err(error) = archive.content() else {
        panic!("the packer accepted a port unit type that can move");
    };
    assert!(
        error
            .to_string()
            .contains("a port needs a unit type that cannot move"),
        "{error}"
    );
}

/// The other half of item 6: a log in which a port unit (the Generator of `showcase_economy`) moves
/// by one world unit in one tick is refused. Red when the audit does not bound the move of a unit
/// type with no speed.
#[test]
fn a_port_unit_that_moves_in_the_log_is_refused() {
    let mut run = Run::new(&package("showcase_economy", &[]));
    run.tick(12);
    run.audit().unwrap();
    let generator = audit_state(run.app.world_mut())
        .units
        .iter()
        .find(|unit| unit.content_id == "showcase_economy:generator")
        .map(|unit| unit.unit_id);
    // The shipped map has no Generator: the Barracks is a port with no movement too.
    let port = generator.unwrap_or_else(|| {
        audit_state(run.app.world_mut())
            .units
            .iter()
            .find(|unit| unit.content_id == "showcase_economy:barracks")
            .unwrap()
            .unit_id
    });
    let first_tick = run
        .records
        .iter()
        .position(|record| matches!(record, EconomyLogRecord::Tick { tick: 6, .. }))
        .unwrap();
    let mut records = run.records.clone();
    for (index, record) in records.iter_mut().enumerate().skip(first_tick) {
        // The Tick record of tick 6 keeps its `before` (it is the end of tick 5): the port moves
        // inside tick 6 and stays there.
        let states = match record {
            EconomyLogRecord::Tick { state, .. } if index == first_tick => vec![state],
            _ => states_mut(record),
        };
        for state in states {
            for unit in &mut state.raw_units {
                if unit.unit_id == port {
                    unit.pos.x += 1.0;
                }
            }
            for unit in &mut state.units {
                if unit.unit_id == port {
                    unit.pos.x += 1.0;
                }
            }
            for unit in &mut state.economy.units {
                if unit.unit_id == port {
                    unit.pos.x += 1.0;
                }
            }
        }
    }
    let error = validate_records(&records).expect_err("the port moved");
    assert!(error.contains("moved"), "{error}");
}

fn states_mut(record: &mut EconomyLogRecord) -> Vec<&mut turts_sim::AuditState> {
    match record {
        EconomyLogRecord::Initial(state) => vec![state],
        EconomyLogRecord::Operation(operation) => vec![&mut operation.before, &mut operation.after],
        EconomyLogRecord::Tick { before, state, .. } => vec![before, state],
        EconomyLogRecord::Admission { before, after, .. } => vec![before, after],
        EconomyLogRecord::CommandBoundary(command) => vec![&mut command.before, &mut command.after],
        EconomyLogRecord::Actor(_) | EconomyLogRecord::Claim { .. } => Vec::new(),
    }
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
    let outcomes = state.economy.match_outcomes.clone().unwrap();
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
    run_disconnect_forfeit(&holdfast(&[]));
}

/// The same forfeit, with a villager of Holdfast at work (a copy of the map where one villager has a
/// `start_order`; the shipped map has none). The forfeit runs before the movement of its tick, and the
/// match does not end at once, so the villager still moves in that tick. Red when the forfeit uses up
/// the movement of the tick in the audit (found 2026-11-29: "operation before snapshot is discontinuous
/// from the prior modeled state"; the phase `Forfeit` repaired it).
#[test]
fn a_disconnect_forfeit_with_working_villagers_validates() {
    run_disconnect_forfeit(&holdfast(&[(
        "maps/field.ron",
        "(unit: \"holdfast:worker\", owner_slot: 0, pos: (x: 23.0, y: 44.0), contents: [])",
        "(unit: \"holdfast:worker\", owner_slot: 0, pos: (x: 23.0, y: 44.0), contents: [], start_order: Some((order: \"holdfast:order_gather\", target: NearestNode)))",
    )]));
}

fn run_disconnect_forfeit(archive: &PackageArchive) {
    let mut run = Run::new(archive);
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
        .clone()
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

/// The combat showcase, run in process, validates. Open problem of the audit lane: it failed at tick 1 with
/// "movement dispatch target ... spread slot". Traced: the cause is not the in-process boot (the server with
/// no bot fails the same way); the start order of an air unit (a group of air units spreads among the air
/// bodies only, API 0.2.26) was checked against the ground bodies. Red when the audit spreads an air group
/// among the ground bodies (`replay.rs` `spread_obstacles`).
#[test]
fn the_combat_showcase_validates_in_process_as_on_the_server() {
    let mut run = Run::new(&package("showcase_combat", &[]));
    run.tick(300);
    run.audit().unwrap();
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

fn units_of(run: &mut Run, slot: u8, content: &str) -> Vec<u32> {
    let mut ids: Vec<u32> = audit_state(run.app.world_mut())
        .units
        .iter()
        .filter(|unit| unit.owner_slot == slot && unit.content_id == content)
        .map(|unit| unit.unit_id)
        .collect();
    ids.sort_unstable();
    ids
}

fn last_failure_of(run: &mut Run, unit: u32) -> Option<turts_sim::OrderFailure> {
    audit_state(run.app.world_mut())
        .unit_orders
        .iter()
        .find(|row| row.unit_id == unit)
        .and_then(|row| row.orders.last_failure.clone())
}

/// G1. A unit whose attack target vanished has the failure `TargetGone` on it. A new accepted
/// attack order replaces the old order, so the failure of the old one goes (as it does for Move,
/// Hold and Gather). The engine kept it: `orders/apply.rs` copied the old orders for an Attack.
/// A script that kills units makes this common (the audit of such a match failed with
/// "accepted order operation ... produced unexpected UnitOrders"). The target dies 10 m away,
/// before the attacker has fired (a unit that fired at its target has no failure). Red on the old engine: the
/// assertion on the failure, and the audit of the order.
#[test]
fn a_new_attack_order_drops_the_failure_of_the_old_one() {
    let mut run = Run::new(&holdfast(&[]));
    run.tick(2);
    spawn(&mut run, "holdfast:soldier", 0, [30.0, 30.0]);
    spawn(&mut run, "holdfast:soldier", 1, [40.0, 30.0]);
    spawn(&mut run, "holdfast:soldier", 1, [30.0, 40.0]);
    run.tick(1);
    // The newest soldiers are the three that were spawned (ids grow).
    let attacker = *units_of(&mut run, 0, "holdfast:soldier").last().unwrap();
    let targets = units_of(&mut run, 1, "holdfast:soldier");
    let targets = targets[targets.len() - 2..].to_vec();
    run.order(
        "holdfast:order_attack",
        vec![attacker],
        OrderTargetSim::Unit(targets[0]),
    );
    run.app
        .world_mut()
        .resource_mut::<turts_sim::gameops::GameOpQueue>()
        .0
        .push(turts_sim::gameops::GameOp::Damage {
            unit: targets[0],
            amount: 1_000,
        });
    run.tick(3);
    let dbg = audit_state(run.app.world_mut())
        .unit_orders
        .iter()
        .filter(|row| row.unit_id == attacker)
        .map(|row| format!("{:?}", row.orders))
        .collect::<Vec<_>>();
    let failure = last_failure_of(&mut run, attacker)
        .unwrap_or_else(|| panic!("the vanished target made a failure: {dbg:?} {targets:?}"));
    assert_eq!(failure.reason, turts_sim::RejectReason::TargetGone);
    run.order(
        "holdfast:order_attack",
        vec![attacker],
        OrderTargetSim::Unit(targets[1]),
    );
    assert_eq!(
        last_failure_of(&mut run, attacker),
        None,
        "the new order replaced the old one and its failure"
    );
    run.tick(2);
    run.audit().unwrap();
}

/// G2. Units move in a group (the movement scheduler is running) and a script ends the match in the
/// game-operation stage (the package outpost has a `Scripted` rule). The sets of `FixedUpdate` do
/// not run in a finished match, so the movement stage of that tick never runs. The audit still
/// waited for it, and refused the log: "movement transition changed nonmovement state:
/// /movement_dispatch/...". Red when the audit expects the movement of the tick in which a game
/// operation ended the match.
#[test]
fn a_script_that_ends_the_match_while_a_group_moves_validates() {
    let mut run = Run::new(&package("outpost", &[]));
    run.tick(2);
    for y in [16.0, 18.0, 20.0, 22.0] {
        spawn(&mut run, "outpost:lancer", 0, [20.0, y]);
    }
    run.tick(2);
    let lancers = units_of(&mut run, 0, "outpost:lancer");
    run.order_in_group(
        "outpost:order_move",
        lancers.clone(),
        OrderTargetSim::Point(bevy::math::Vec2::new(32.0, 18.0)),
        1,
    );
    run.tick(10);
    let state = audit_state(run.app.world_mut());
    let moving = state
        .raw_units
        .iter()
        .filter(|unit| lancers.contains(&unit.unit_id) && unit.move_target.is_some())
        .count();
    assert!(moving >= 2, "the group is still moving: {moving}");
    assert!(
        state.movement_dispatch.tick.is_some(),
        "the movement scheduler runs (a test with no scheduler state cannot fail)"
    );
    run.app
        .world_mut()
        .resource_mut::<turts_sim::gameops::GameOpQueue>()
        .0
        .push(turts_sim::gameops::GameOp::EndMatchDraw);
    run.tick(2);
    run.audit().unwrap();
    assert!(
        audit_state(run.app.world_mut())
            .economy
            .match_outcomes
            .clone()
            .unwrap()
            .end_tick
            .is_some()
    );
}

// ---- scripted matches on the real server ----

struct ScriptedMatch {
    server: support::ServerProc,
    stats: serde_json::Value,
    log: PathBuf,
}

/// The package outpost with the script `script` (`None`: the script of the package), bots that
/// start with the match (no human joins), and with `open` a match rule that only the script ends.
fn outpost_package(script: Option<&str>, open: bool, into: &Path) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/outpost");
    let mut source = BTreeMap::new();
    files(&root, &root, &mut source);
    let bots = String::from_utf8(source["bots/opponent.ron"].clone()).unwrap();
    assert!(bots.contains("start_when: HumanPresent"));
    source.insert(
        "bots/opponent.ron".into(),
        bots.replace("start_when: HumanPresent", "start_when: MatchRunning")
            .into_bytes(),
    );
    if let Some(script) = script {
        source.insert("scripts/main.rn".into(), script.as_bytes().to_vec());
    }
    if open {
        source.insert(
            "match.ron".into(),
            b"(\n    victory: Some(Scripted(defeat: [])),\n)\n".to_vec(),
        );
    }
    let tar = into.join("outpost.tar");
    std::fs::write(&tar, pack_files(&source).unwrap()).unwrap();
    tar
}

/// Run the match with no wall-clock pacing until the match ends or `ticks` pass, and wait for
/// the server to stop. A script fault or a server error fails here.
fn run_scripted_match(name: &str, script: Option<&str>, open: bool, ticks: u32) -> ScriptedMatch {
    let dir = support::test_dir(&format!("engine_audit_{name}"));
    let tar = outpost_package(script, open, &dir);
    let log = dir.join("economy.jsonl");
    let mut server = support::spawn_server(
        &tar,
        &[
            "--bot",
            "0,outpost:opponent,1",
            "--bot",
            "1,outpost:opponent,2",
            "--economy-log",
            log.to_str().unwrap(),
            "--run-ticks",
            &ticks.to_string(),
            "--max-speed",
            "--exit-at-match-end",
        ],
    );
    let started = Instant::now();
    loop {
        if let Some(status) = server.child.try_wait().unwrap() {
            assert!(status.success(), "the server failed: {}", server.log());
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(300),
            "the server did not stop: {}",
            server.log()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let stats: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&server.stats).unwrap()).unwrap();
    assert_eq!(stats["script"]["faults"], 0, "{}", stats["script"]);
    assert_eq!(stats["script"]["errors"], serde_json::json!([]));
    ScriptedMatch { server, stats, log }
}

impl ScriptedMatch {
    /// The economy log of the whole match goes through the reader and the validator.
    fn audit(&self) {
        let records = turts_audit::read_jsonl_file(&self.log)
            .unwrap_or_else(|error| panic!("the audit refused the match: {error}"));
        validate_records(&records)
            .unwrap_or_else(|error| panic!("the audit refused the match: {error}"));
        assert!(records.len() > 100);
    }

    /// How many lines of the log hold `needle`. A test uses it to prove that the log holds the
    /// thing that it audits (a test on a log with no such record cannot fail).
    fn lines_with(&self, needle: &str) -> usize {
        std::io::BufReader::new(std::fs::File::open(&self.log).unwrap())
            .lines()
            .filter(|line| line.as_ref().unwrap().contains(needle))
            .count()
    }

    fn end_tick(&self) -> Option<u64> {
        self.stats["match_end_tick"].as_u64()
    }

    fn finish(self) {
        let _ = std::fs::remove_file(&self.log);
        drop(self.server);
    }
}

/// S1. `spawn_unit` (also an unknown type), `remove_unit`, `damage` (a kill too), `heal`,
/// `change_owner`, `damage_area`, `remove_units` and `add_balance` (credit and debit), with the
/// two bots that fight the spawned units. Red when one operation has no audit rule, or leaves a
/// state that the rule of the next record does not explain (the first run of this script on the
/// old engine: the stale failure of G1).
#[test]
fn a_script_with_unit_and_balance_operations_validates() {
    let m = run_scripted_match(
        "units",
        Some(include_str!("audit_scripts/units.rn")),
        true,
        600,
    );
    assert_eq!(
        m.end_tick(),
        Some(182),
        "the script ends the match at tick 182"
    );
    for needle in [
        "\"ScriptSpawned\"",
        "\"ScriptDamaged\"",
        "\"ScriptHealed\"",
        "\"ScriptRemoved\"",
        "\"ScriptOwnerChanged\"",
        "\"ScriptCredited\"",
        "\"ScriptDebited\"",
    ] {
        assert!(m.lines_with(needle) > 0, "the log has no {needle}");
    }
    m.audit();
    m.finish();
}

/// S2. `order` and `order_units` with move (one unit, a group), attack, stop, a gather order that
/// a script cannot give (refused: the target of a node), and an unknown order. Red when the audit
/// has no rule for a command with the origin Script, or for the movement that these commands start
/// (G2: the match ends while the group moves).
#[test]
fn a_script_with_orders_validates() {
    let m = run_scripted_match(
        "orders",
        Some(include_str!("audit_scripts/orders.rn")),
        true,
        600,
    );
    assert_eq!(m.end_tick(), Some(222));
    assert!(m.lines_with("\"origin\":\"Script\"") >= 7);
    assert!(
        m.lines_with("\"TargetInvalid\"") >= 1,
        "the gather order is refused"
    );
    m.audit();
    m.finish();
}

/// S3. `set_outcome` for each slot: the first result is a Victory, the second one ends the match.
/// Red when the audit refuses the outcome operation of a script (or the end of the match).
#[test]
fn a_script_that_sets_the_outcomes_validates() {
    let m = run_scripted_match(
        "set_outcome",
        Some(include_str!("audit_scripts/set_outcome.rn")),
        true,
        600,
    );
    assert_eq!(m.end_tick(), Some(62));
    assert_eq!(m.stats["match_outcomes"][0]["outcome"], "Victory");
    assert_eq!(m.stats["match_outcomes"][1]["outcome"], "Defeat");
    m.audit();
    m.finish();
}

/// S4. `end_match_reason` for a team, in the same tick as an order of a group (the group moves
/// when the match ends). Red like G2.
#[test]
fn a_script_that_ends_the_match_for_a_team_validates() {
    let m = run_scripted_match(
        "end_match",
        Some(include_str!("audit_scripts/end_match.rn")),
        true,
        600,
    );
    assert_eq!(m.end_tick(), Some(82));
    assert_eq!(m.stats["match_outcomes"][1]["outcome"], "Victory");
    m.audit();
    m.finish();
}

/// S5. `message`, `set_objective` (active, done, failed), timers (once, repeating, cancelled),
/// areas (a circle and a rectangle, enter, leave, remove) and an order that moves a unit through
/// an area. Messages and objectives are not part of the audited state, so the test proves
/// only that they do not break the audit. Red when a timer, an area event or a notice changes
/// audited state that no record explains.
#[test]
fn a_script_with_notices_timers_and_areas_validates() {
    let m = run_scripted_match(
        "misc",
        Some(include_str!("audit_scripts/misc.rn")),
        true,
        600,
    );
    assert_eq!(m.end_tick(), Some(202));
    m.audit();
    m.finish();
}

/// S6. The package outpost as it ships (its script, its match rule, two bots) to the real end of
/// the match: 4,664 ticks, a Victory by `OpponentsDefeated`. The log is about 5 GB, so the test
/// is ignored by default (run it with `--ignored`; it needs 6 GB of disk and about a minute).
#[test]
#[ignore = "5 GB economy log; run with --ignored"]
fn the_shipped_outpost_with_two_bots_validates_to_its_end() {
    let m = run_scripted_match("shipped", None, false, 12_000);
    let end = m.end_tick().expect("the match ended by its own rule");
    assert!(end > 1000, "the match lasted {end} ticks");
    m.audit();
    m.finish();
}
