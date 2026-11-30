//! Tests of the script host with the real systems (design 11 and 14.10: A3, A4 through a script,
//! A6, A7, A8, A9, A15). Each test drives a real simulation app (`headless_app`) that holds a
//! package of `mods/template` with its own script; the events come from the simulation, the
//! operations go through `GameOps`. Each test names the defect that makes it red.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use bevy::app::App;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_script::{Limits, PlainValue};
use turts_sim::{
    Command, CommandKind, CommandQueue, SlotId, Tick,
    gameops::{SCRIPT_FAULT_MESSAGE, notices::Notices},
    outcome::{MatchOutcomes, Outcome, OutcomeReason},
};

use crate::orders::ServerCatalog;
use crate::script_host::{
    ScriptExecutionMode, ScriptHost, ScriptLog, ScriptSetup, ScriptStatus, ScriptTape,
};

const SCRIPTED_ALONE: &str = "(victory: Some(Scripted(defeat: [])))";

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// A scratch copy of `mods/template` with this script and this `match.ron`, packed and parsed.
/// The scratch folder is deleted, so no archive stays in `mods/`.
pub(crate) fn package(test: &str, script: &str, match_ron: &str) -> PackageArchive {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("turts_script_host_{}_{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/template"),
        &dir,
    );
    std::fs::write(dir.join("scripts/main.rn"), script).unwrap();
    std::fs::write(dir.join("match.ron"), match_ron).unwrap();
    let bytes = pack_dir(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    PackageArchive::parse(&bytes).unwrap()
}

pub(crate) struct Options {
    pub mode: ScriptExecutionMode,
    pub tape: Option<ScriptTape>,
    pub seed: u64,
    pub limits: Limits,
    /// Claim slot 0 for a human at the start.
    pub human: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            mode: ScriptExecutionMode::Live,
            tape: None,
            seed: 7,
            limits: Limits::default(),
            human: true,
        }
    }
}

pub(crate) fn app_for(archive: &PackageArchive, options: Options) -> App {
    let mut app = turts_sim::headless_app(20);
    turts_pack::load_package(app.world_mut(), archive).unwrap();
    app.insert_resource(ServerCatalog(archive.content().unwrap()));
    {
        let mut slots = app.world_mut().resource_mut::<turts_sim::Slots>();
        if options.human {
            slots.claim_at(SlotId(0), 100).unwrap();
        }
        // The host gives a computer slot the id `u64::MAX - slot`.
        slots.claim_at(SlotId(1), u64::MAX - 1).unwrap();
    }
    crate::script_host::install(
        &mut app,
        ScriptSetup {
            files: archive
                .scripts()
                .unwrap()
                .into_iter()
                .map(|(path, text)| turts_script::SourceFile { path, text })
                .collect(),
            seed: options.seed,
            limits: options.limits,
            mode: options.mode,
            tape: options.tape,
            log_path: None,
        },
    )
    .unwrap();
    turts_sim::initialize_completed_world(app.world_mut());
    app
}

pub(crate) fn scripted_app(test: &str, script: &str) -> App {
    app_for(&package(test, script, SCRIPTED_ALONE), Options::default())
}

fn tick(app: &App) -> u32 {
    app.world().resource::<Tick>().0
}

fn run(app: &mut App, ticks: u32) {
    for _ in 0..ticks {
        app.update();
    }
}

fn state(app: &App) -> PlainValue {
    app.world()
        .non_send::<ScriptHost>()
        .state()
        .expect("the script has a state after init")
        .clone()
}

type Object = BTreeMap<String, PlainValue>;

fn object(value: &PlainValue) -> &Object {
    match value {
        PlainValue::Object(map) => map,
        other => panic!("not an object: {other:?}"),
    }
}

fn list<'a>(value: &'a PlainValue, key: &str) -> &'a [PlainValue] {
    match object(value).get(key) {
        Some(PlainValue::List(items)) => items,
        other => panic!("`{key}` is not a list: {other:?}"),
    }
}

fn int(row: &Object, key: &str) -> i64 {
    match row.get(key) {
        Some(PlainValue::Int(value)) => *value,
        other => panic!("`{key}` is not an integer: {other:?} in {row:?}"),
    }
}

fn text(row: &Object, key: &str) -> String {
    match row.get(key) {
        Some(PlainValue::Str(value)) => value.clone(),
        other => panic!("`{key}` is not a text: {other:?} in {row:?}"),
    }
}

/// The events of this kind that the script wrote to `state.log`.
fn logged(app: &App, kind: &str) -> Vec<Object> {
    let state = state(app);
    list(&state, "log")
        .iter()
        .map(|event| object(event).clone())
        .filter(|event| text(event, "kind") == kind)
        .collect()
}

// ---- A3 ---------------------------------------------------------------------------------------

/// A3. Each event of design section 5 reaches the script through the real systems (the
/// simulation builds the batch, the host converts it, Rune runs the call) with the right fields.
/// Red when: an event is missing from the batch, a field carries the wrong value (for example
/// `killer_slot` is the owner of the dead unit), or the host drops an event.
#[test]
fn a3_each_event_reaches_the_script_through_the_real_systems_with_its_fields() {
    let script = r#"
pub fn init(game) {
    // The worker of slot 0 stands at (12, 20): the area holds it, then it dies and leaves.
    game.register_area("post", #{ circle: [12.0, 20.0, 1.0] });
    game.set_timer("t5", 5, false);
    game.spawn_unit("template:worker", 0, [30.0, 8.0]);
    game.spawn_unit("nope:ghost", 0, [1.0, 1.0]);
    // A fighter of slot 1 kills the worker of slot 0.
    game.spawn_unit("template:fighter", 1, [12.0, 19.0]);
    #{ log: [] }
}
pub fn on_events(state, game, events) {
    for e in events {
        state.log.push(e);
        if e.kind == "timer" && e.id == "t5" {
            game.set_outcome(1, "defeat", "test_done");
        }
    }
    state
}
"#;
    let mut app = scripted_app("a3", script);
    // A production job of slot 0: the HQ trains a worker.
    app.world_mut()
        .resource_mut::<CommandQueue>()
        .0
        .push_back(Command {
            slot: SlotId(0),
            seq: 1,
            kind: CommandKind::Produce {
                producer_id: 1,
                recipe_id: turts_mod_api::ContentId::parse("template:train_worker").unwrap(),
            },
        });
    run(&mut app, 3);
    // Events that the simulation of this tiny scene never makes by itself: a building that is
    // complete, a finished research. The builder is the same one that
    // the real systems use.
    app.world_mut()
        .resource_mut::<turts_sim::economy::construction::ConstructionState>()
        .completed
        .push(2);
    turts_sim::record_committed_event(
        app.world_mut(),
        1,
        turts_sim::EconomyEventKind::ResearchCompleted {
            station: 4,
            job: 1,
            slot: 1,
            technology: turts_mod_api::ContentId::parse("template:tech").unwrap(),
        },
    )
    .unwrap();
    run(&mut app, 420);

    let started = logged(&app, "match_started");
    assert_eq!(started.len(), 1, "one match_started");
    assert_eq!(int(&started[0], "tick"), 1);

    let spawned = logged(&app, "unit_spawned");
    let fighter = spawned
        .iter()
        .find(|row| text(row, "type") == "template:fighter")
        .expect("the fighter spawn reaches the script");
    assert_eq!(int(fighter, "owner"), 1);
    assert!(
        spawned
            .iter()
            .any(|row| text(row, "type") == "template:worker" && int(row, "owner") == 0),
        "the spawn of a worker for slot 0 reaches the script"
    );

    // The fighter kills the worker at (12, 20): the killer is the slot of the weapon unit.
    let destroyed = logged(&app, "unit_destroyed");
    let kill = destroyed
        .iter()
        .find(|row| text(row, "type") == "template:worker" && int(row, "owner") == 0)
        .unwrap_or_else(|| panic!("a unit_destroyed for the worker: {destroyed:?}"));
    assert_eq!(text(kill, "cause"), "killed");
    assert_eq!(
        int(kill, "killer_slot"),
        1,
        "killer_slot is the slot of the weapon unit"
    );
    assert_eq!(int(kill, "killer_unit"), int(fighter, "unit"));

    let produced = logged(&app, "production_completed");
    assert_eq!(produced.len(), 1, "{produced:?}");
    assert_eq!(text(&produced[0], "recipe"), "template:train_worker");
    assert_eq!(int(&produced[0], "owner"), 0);
    assert_eq!(int(&produced[0], "producer"), 1);

    let completed = logged(&app, "construction_completed");
    assert_eq!(completed.len(), 1);
    assert_eq!(int(&completed[0], "unit"), 2);
    let research = logged(&app, "research_completed");
    assert_eq!(text(&research[0], "research"), "template:tech");
    assert_eq!(int(&research[0], "owner"), 1);

    let timers = logged(&app, "timer");
    assert_eq!(text(&timers[0], "id"), "t5");
    let outcome = logged(&app, "outcome_changed");
    assert_eq!(int(&outcome[0], "slot"), 1);
    assert_eq!(text(&outcome[0], "outcome"), "defeat");
    assert_eq!(text(&outcome[0], "reason"), "test_done");

    let entered = logged(&app, "area_entered");
    assert!(
        entered
            .iter()
            .any(|row| text(row, "area") == "post" && text(row, "type") == "template:worker"),
        "{entered:?}"
    );
    let left = logged(&app, "area_left");
    assert!(
        left.iter()
            .any(|row| text(row, "area") == "post" && int(row, "owner") == 0),
        "the worker leaves the area when it dies: {left:?}"
    );

    // The unknown type comes back as `operation_refused`, with the index that the script counted
    // (the fourth call of `init`: index 3) and the reason of the simulation.
    let refused = logged(&app, "operation_refused");
    let row = refused
        .iter()
        .find(|row| text(row, "reason") == "unknown_type")
        .unwrap_or_else(|| panic!("an operation_refused for the unknown type: {refused:?}"));
    assert_eq!(int(row, "index"), 3);
    assert_eq!(int(row, "tick"), 1);
}

// ---- A4 through a script -------------------------------------------------------------------------

/// A4 through a script: spawn_unit, add_balance, order, set_outcome and end_match each have one
/// accepted case and refused cases with their reasons. The refusals of the host (an order for an
/// unknown unit, a reason key that is not valid) and the refusals of the simulation come back as
/// operation_refused with the index that the script counted, although the host drops two
/// operations before the simulation sees them.
/// Red when: an operation skips its validation, a refusal does not come back, or the index of a
/// refusal is the place in the simulation batch and not the place in the script.
#[test]
fn a4_the_operations_work_through_a_script_with_their_refusals_and_the_script_index() {
    let script = r#"
pub fn init(game) {
    game.set_timer("go", 3, false);
    game.set_timer("late", 8, false);
    #{ log: [] }
}
pub fn on_events(state, game, events) {
    for e in events {
        state.log.push(e);
        if e.kind == "timer" && e.id == "go" {
            let worker = game.units(#{ owner: 0, type: "template:worker" }, 0).unwrap()[0].id;
            game.spawn_unit("template:fighter", 0, [20.0, 12.0]);              // 0 accepted
            game.spawn_unit("template:fighter", 5, [20.0, 12.0]);              // 1 bad_slot (simulation)
            game.add_balance(0, "template:credits", 25);                       // 2 accepted
            game.add_balance(0, "template:nothing", 5);                        // 3 unknown_resource (simulation)
            game.order([worker], "template:order_move", [40.0, 24.0]);         // 4 accepted
            game.order([9999], "template:order_move", [1.0, 1.0]);             // 5 unknown_unit (host)
            game.set_outcome(1, "defeat", "bad key!");                         // 6 bad_reason_key (host)
            game.set_outcome(1, "defeat", "tested");                           // 7 accepted
            game.set_outcome(1, "defeat", "again");                            // 8 outcome_final (simulation)
        }
        if e.kind == "timer" && e.id == "late" {
            game.end_match_reason(0, "all_done");
        }
    }
    state
}
"#;
    let mut app = scripted_app("a4", script);
    let before = turts_sim::completed_world(app.world()).units.len();
    run(&mut app, 6);
    let refused = logged(&app, "operation_refused");
    let reasons: BTreeMap<i64, String> = refused
        .iter()
        .map(|row| (int(row, "index"), text(row, "reason")))
        .collect();
    assert_eq!(
        reasons,
        BTreeMap::from([
            (1, "bad_slot".to_owned()),
            (3, "unknown_resource".to_owned()),
            (5, "unknown_unit".to_owned()),
            (6, "bad_reason_key".to_owned()),
            (8, "outcome_final".to_owned()),
        ]),
        "{refused:?}"
    );
    // The accepted operations took effect.
    let world = turts_sim::completed_world(app.world());
    assert_eq!(world.units.len(), before + 1, "one fighter was spawned");
    let credits = world
        .economy
        .balances
        .iter()
        .find(|row| row.slot == 0 && row.resource.to_string() == "template:credits")
        .unwrap()
        .on_hand;
    assert_eq!(credits, 150 + 25, "the credit was added once");
    let worker = world
        .units
        .iter()
        .find(|unit| unit.owner_slot == 0 && unit.content_id == "template:worker")
        .unwrap();
    assert!(
        worker.pos.x > 12.2,
        "the order made the worker move: {:?}",
        worker.pos
    );
    let outcomes = app.world().resource::<MatchOutcomes>();
    let own = outcomes.slots[1].expect("the outcome of slot 1 is set");
    assert_eq!(own.outcome, Outcome::Defeat);
    assert_eq!(
        own.reason,
        OutcomeReason::Scripted(turts_mod_api::ReasonKey::new("tested").unwrap())
    );
    assert!(
        outcomes.end_tick.is_none(),
        "slot 0 is undecided: the match goes on"
    );
    // end_match_reason: the team of slot 0 wins with the key of the script, the match ends.
    run(&mut app, 6);
    let outcomes = app.world().resource::<MatchOutcomes>();
    let winner = outcomes.slots[0].expect("slot 0 has its outcome");
    assert_eq!(winner.outcome, Outcome::Victory);
    assert_eq!(
        winner.reason,
        OutcomeReason::Scripted(turts_mod_api::ReasonKey::new("all_done").unwrap())
    );
    assert!(outcomes.end_tick.is_some());
}

// ---- A6, A7, A20 ----------------------------------------------------------------------------------

const TWO_BOOMS: &str = r#"
pub fn init(game) {
    game.set_timer("loop", 10, false);
    game.set_timer("bomb", 20, false);
    #{ n: 0 }
}
pub fn on_events(state, game, events) {
    for e in events {
        if e.kind == "timer" && e.id == "loop" {
            state.n += 1;
            game.spawn_unit("template:fighter", 0, [20.0, 12.0]);
            loop {}
        }
        if e.kind == "timer" && e.id == "bomb" {
            game.spawn_unit("template:fighter", 0, [22.0, 12.0]);
            let s = "xxxxxxxx";
            loop { s = s + s; }
        }
    }
    state
}
"#;

const QUIET: &str = r#"
pub fn init(game) {
    game.set_timer("loop", 10, false);
    game.set_timer("bomb", 20, false);
    #{ n: 0 }
}
pub fn on_events(state, game, events) { state }
"#;

/// A6. An endless loop and a memory bomb stop inside their budgets in a real tick: the tick
/// stays under 250 ms (a loose wall-clock bound: a hosted runner with debug assertions took 51 ms; an
/// endless loop with no budget never returns), and the simulation state after the two faults equals the state of a run
/// whose script does nothing. The operations that the failed calls made (a spawn each) are
/// dropped.
/// Red when: a budget is not enforced (the loop never returns, the test hangs or the tick is
/// long), or the operations of a failed call reach the simulation (the unit counts differ).
#[test]
fn a6_a_loop_and_a_memory_bomb_stop_in_a_real_tick_and_leave_the_simulation_as_it_was() {
    let mut bomb = scripted_app("a6_bomb", TWO_BOOMS);
    let mut quiet = scripted_app("a6_quiet", QUIET);
    let mut slowest = std::time::Duration::ZERO;
    for _ in 0..40 {
        let start = Instant::now();
        bomb.update();
        slowest = slowest.max(start.elapsed());
        quiet.update();
    }
    assert!(
        slowest < std::time::Duration::from_millis(250),
        "the slowest tick took {slowest:?}"
    );
    let status = bomb.world().resource::<ScriptStatus>();
    assert_eq!(status.faults, 2, "{status:?}");
    assert!(!status.disabled);
    assert_eq!(status.errors[0].kind, "budget", "{:?}", status.errors);
    assert_eq!(status.errors[1].kind, "memory", "{:?}", status.errors);
    for error in &status.errors {
        assert_eq!(error.file.as_deref(), Some("scripts/main.rn"));
        assert!(error.line.is_some_and(|line| line > 0), "{error:?}");
    }
    assert!(status.errors[0].tick > 10 && status.errors[1].tick > 20);
    assert_eq!(
        turts_sim::audit_state(bomb.world_mut()),
        turts_sim::audit_state(quiet.world_mut()),
        "the simulation state is the same as with no script call"
    );
}

/// A7 and A20. Three faults switch the script off, send the message to every slot, and end a
/// Scripted match with no built-in defeat as a Draw with the reason ScriptFault. A call that
/// faults leaves the state as it was: state.n += 1 before the loop is not kept.
/// Red when: the match does not end (a faulted match with no way to end), a slot gets no message,
/// the fault count is not kept, or a fault keeps the change that the call made to its state.
#[test]
fn a7_three_faults_switch_the_script_off_and_end_the_match_as_a_draw() {
    let script = r#"
pub fn init(game) {
    game.set_timer("a", 2, false);
    game.set_timer("b", 4, false);
    game.set_timer("c", 6, false);
    #{ n: 0 }
}
pub fn on_events(state, game, events) {
    for e in events {
        if e.kind == "timer" {
            state.n += 1;
            loop {}
        }
    }
    state
}
"#;
    let mut app = scripted_app("a7", script);
    run(&mut app, 12);
    let status = app.world().resource::<ScriptStatus>().clone();
    assert_eq!(status.faults, 3, "{status:?}");
    assert!(status.disabled);
    let outcomes = app.world().resource::<MatchOutcomes>();
    assert!(outcomes.end_tick.is_some(), "the match ended: {outcomes:?}");
    for slot in 0..2 {
        let result = outcomes.slots[slot].expect("each participant is decided");
        assert_eq!(result.outcome, Outcome::Draw);
        assert_eq!(result.reason, OutcomeReason::ScriptFault);
    }
    let notices = app.world().resource::<Notices>();
    for slot in 0..2 {
        assert!(
            notices.slots[slot]
                .messages
                .iter()
                .any(|message| message.text == SCRIPT_FAULT_MESSAGE),
            "slot {slot} gets the message"
        );
    }
    // A20: the state is the state after init; no fault kept n += 1.
    let state = app
        .world()
        .non_send::<ScriptHost>()
        .state()
        .unwrap()
        .clone();
    assert_eq!(int(object(&state), "n"), 0);
    // The errors name the file, the line and the tick.
    assert_eq!(status.errors.len(), 3);
    assert!(status.errors.iter().all(|error| error.line.is_some()));
}

// ---- A8, A9 ---------------------------------------------------------------------------------------

/// A8 (in a process). A script that uses random takes its numbers from the seed of the match and
/// from nothing else: the same seed gives the same state twice, and another seed changes it.
/// Red when: a hidden input (a clock, a map order, an address) reaches random, or the seed is
/// not used.
#[test]
fn a8_the_same_seed_gives_the_same_state_and_another_seed_changes_it() {
    let script = r#"
pub fn init(game) {
    game.set_timer("roll", 4, true);
    #{ rolls: [] }
}
pub fn on_events(state, game, events) {
    for e in events {
        if e.kind == "timer" { state.rolls.push(game.random(1000000)); }
    }
    state
}
"#;
    let run_with = |seed: u64| {
        let archive = package("a8", script, SCRIPTED_ALONE);
        let mut app = app_for(
            &archive,
            Options {
                seed,
                ..Options::default()
            },
        );
        run(&mut app, 60);
        state(&app)
    };
    let first = run_with(11);
    assert!(list(&first, "rolls").len() >= 10);
    assert_eq!(first, run_with(11), "the same seed, the same numbers");
    assert_ne!(first, run_with(12), "another seed changes the numbers");
}

/// A script that reads slots(): slot 0 gets a bonus only when a human holds it at tick 30. The
/// join time of the human is an input of the script, so a replay must have it (design A8).
const JOIN_READER: &str = r#"
pub fn init(game) {
    game.set_timer("check", 30, false);
    game.set_timer("spawn", 12, false);
    #{ log: [] }
}
pub fn on_events(state, game, events) {
    for e in events {
        if e.kind == "timer" && e.id == "spawn" {
            game.spawn_unit("template:worker", 1, [30.0, 8.0]);
        }
        if e.kind == "timer" && e.id == "check" {
            let slots = game.slots().unwrap();
            if slots[0].controller == "human" {
                game.add_balance(0, "template:credits", 100);
            }
        }
    }
    state
}
"#;

type Run = (Vec<turts_sim::AuditState>, ScriptStatus);

fn play(script: &str, options: Options, join_at: u32, ticks: u32) -> (App, Run) {
    let archive = package("a9", script, SCRIPTED_ALONE);
    let mut app = app_for(
        &archive,
        Options {
            human: false,
            ..options
        },
    );
    let mut states = Vec::new();
    for _ in 0..ticks {
        // The claim of the human is a recorded input: it happens at the same tick in a replay.
        if tick(&app) + 1 == join_at {
            app.world_mut()
                .resource_mut::<turts_sim::Slots>()
                .claim_at(SlotId(0), 100)
                .unwrap();
        }
        app.update();
        states.push(turts_sim::audit_state(app.world_mut()));
    }
    let status = app.world().resource::<ScriptStatus>().clone();
    (app, (states, status))
}

fn credits_of_slot_0(state: &turts_sim::AuditState) -> u64 {
    state
        .economy
        .balances
        .iter()
        .find(|row| row.slot == 0 && row.resource.to_string() == "template:credits")
        .map(|row| row.on_hand)
        .unwrap()
}

/// A9. A scripted match replays. RecordedOperations runs no script and gives the same state in
/// each tick; RegenerateAndCompare runs the script again and finds no difference; a changed
/// script, or another join time of the human, gives a difference.
/// Red when: the operations are not in the log (the tape is empty and the recorded run has no
/// credit), the replay has no join time (the other join time passes), or the comparison cannot
/// fail (the changed script passes).
#[test]
fn a9_a_scripted_match_replays_and_a_change_makes_it_differ() {
    let (live_app, (live, live_status)) = play(JOIN_READER, Options::default(), 10, 60);
    assert!(
        live_status.calls >= 3,
        "init and the calls for the events: {live_status:?}"
    );
    assert_eq!(
        credits_of_slot_0(&live[59]),
        250,
        "the human held the slot at tick 30"
    );
    let tape = ScriptTape::from_records(&live_app.world().resource::<ScriptLog>().records).unwrap();

    let options = |mode| Options {
        mode,
        tape: Some(tape.clone()),
        ..Options::default()
    };
    let (_, (recorded, status)) = play(
        JOIN_READER,
        options(ScriptExecutionMode::RecordedOperations),
        10,
        60,
    );
    assert_eq!(status.calls, 0, "no script runs in the recorded mode");
    assert_eq!(
        recorded, live,
        "the recorded operations give the same state in each tick"
    );

    let (_, (regenerated, status)) = play(
        JOIN_READER,
        options(ScriptExecutionMode::RegenerateAndCompare),
        10,
        60,
    );
    assert_eq!(status.replay_error, None);
    assert_eq!(regenerated, live);

    // Another join time: at tick 30 the slot is empty, the script makes no bonus, and the
    // comparison with the log finds it.
    let (_, (_, status)) = play(
        JOIN_READER,
        options(ScriptExecutionMode::RegenerateAndCompare),
        40,
        60,
    );
    assert!(
        status
            .replay_error
            .as_deref()
            .is_some_and(|error| error.contains("tick 3")),
        "{status:?}"
    );
    // A changed script (bonus 99).
    let changed = JOIN_READER.replace("100", "99");
    let (_, (_, status)) = play(
        &changed,
        options(ScriptExecutionMode::RegenerateAndCompare),
        10,
        60,
    );
    assert!(status.replay_error.is_some(), "{status:?}");
}

// ---- A11 ------------------------------------------------------------------------------------------

/// The script of the measurement: a bounty for each kill, and a count of the units of the owner
/// of the killer for every 20th kill (a query with a filter on the world of 1,000 units).
const BUSY: &str = r#"
pub fn init(game) {
    #{ kills: 0 }
}
pub fn on_events(state, game, events) {
    for e in events {
        if e.kind == "unit_destroyed" && e.killer_slot >= 0 {
            game.add_balance(e.killer_slot, "template:credits", 5);
            state.kills += 1;
            if state.kills % 20 == 0 {
                let n = game.count_units(e.killer_slot, "template:worker", "");
            }
        }
    }
    state
}
"#;

fn batch(count: usize, tick: u32) -> turts_sim::gameops::events::TickGameEvents {
    use turts_sim::gameops::events::{DestroyCause, GameEvent};
    let events = (0..count)
        .map(|i| match i % 4 {
            0 | 1 => GameEvent::UnitDestroyed {
                unit: 100 + i as u32,
                unit_type: "template:worker".into(),
                owner: 0,
                cause: DestroyCause::Killed,
                killer_unit: Some(5),
                killer_slot: Some(1),
            },
            2 => GameEvent::UnitSpawned {
                unit: 100 + i as u32,
                unit_type: "template:worker".into(),
                owner: 1,
            },
            _ => GameEvent::ProductionCompleted {
                producer: 4,
                recipe: "template:train_worker".into(),
                output_unit: 100 + i as u32,
                owner: 1,
            },
        })
        .collect();
    turts_sim::gameops::events::TickGameEvents { tick, events }
}

/// An app whose world holds at least 1,000 units (spawned by game operations).
fn crowded_app() -> App {
    use turts_sim::gameops::{GameOp, GameOpQueue};
    let mut app = scripted_app("a11", BUSY);
    // The fixture is the engine and not a script: it needs more than the limits of a script allow.
    app.insert_resource(turts_sim::gameops::ScriptSpawnLimits {
        per_tick: 1_000,
        living: 100_000,
    });
    for round in 0..5 {
        let ops = (0..200)
            .map(|k| {
                let i = round * 200 + k;
                GameOp::SpawnUnit {
                    unit_type: turts_mod_api::ContentId::parse("template:worker").unwrap(),
                    owner: (i % 2) as u8,
                    pos: [1.0 + 1.1 * (i % 41) as f32, 1.0 + 1.1 * (i / 41) as f32],
                }
            })
            .collect::<Vec<_>>();
        app.world_mut().resource_mut::<GameOpQueue>().0.extend(ops);
        app.update();
    }
    app.update();
    app
}

fn percentile(sorted: &[u128], per_cent: usize) -> u128 {
    sorted[(sorted.len() * per_cent).div_ceil(100).max(1) - 1]
}

/// A11. The cost of one call of on_events at 1,000 units with 16 and with 1,024 events: the whole
/// step of the host (the events as objects, the queries on the world, the conversion of the
/// operations), and the tick with the 256 operations applied. The numbers are printed; the limit of
/// the design (p99 of the 1,024-event step under 10 ms) is asserted in a release build.
/// Red when: the host is slower than the limit (a copy of the world for each query, an index that
/// is built for each event), or the batch does not reach the script.
#[test]
fn a11_the_cost_of_a_call_at_1000_units() {
    let mut app = crowded_app();
    let units = turts_sim::completed_world(app.world()).units.len();
    assert!(units >= 1_000, "{units} units");
    let mut report = Vec::new();
    let mut counter = 10_000u32;
    for (events, runs) in [(16usize, 2_000usize), (1_024, 300)] {
        let mut micros = Vec::with_capacity(runs);
        for _ in 0..runs {
            counter += 1;
            app.world_mut().insert_resource(batch(events, counter));
            app.world_mut()
                .non_send_mut::<ScriptHost>()
                .reset_step_guard();
            app.world_mut()
                .resource_mut::<turts_sim::gameops::GameOpQueue>()
                .0
                .clear();
            let start = Instant::now();
            crate::script_host::script_step(app.world_mut());
            micros.push(start.elapsed().as_micros());
            // The batch reached the script: it made bounties (at most 256 operations).
            let made = app
                .world()
                .resource::<turts_sim::gameops::GameOpQueue>()
                .0
                .len();
            assert_eq!(made, (events / 2).min(256), "{events} events");
        }
        micros.sort_unstable();
        report.push((
            events,
            percentile(&micros, 50),
            percentile(&micros, 99),
            *micros.last().unwrap(),
        ));
        println!(
            "A11 step: {events} events at {units} units: p50 {} us, p99 {} us, max {} us ({runs} runs)",
            percentile(&micros, 50),
            percentile(&micros, 99),
            micros.last().unwrap()
        );
    }
    // The whole tick with 256 operations applied (the validation and the audit in the simulation)
    // and with none, for the same world.
    for (label, with_ops) in [("no operation", false), ("256 operations", true)] {
        let mut micros = Vec::new();
        for _ in 0..100 {
            if with_ops {
                let ops = (0..256)
                    .map(|_| turts_sim::gameops::GameOp::AddBalance {
                        slot: 0,
                        resource: turts_mod_api::ContentId::parse("template:credits").unwrap(),
                        amount: 1,
                    })
                    .collect::<Vec<_>>();
                app.world_mut()
                    .resource_mut::<turts_sim::gameops::GameOpQueue>()
                    .0
                    .extend(ops);
            }
            let start = Instant::now();
            app.update();
            micros.push(start.elapsed().as_micros());
        }
        micros.sort_unstable();
        println!(
            "A11 tick with {label} at {units} units: p50 {} us, p99 {} us, max {} us",
            percentile(&micros, 50),
            percentile(&micros, 99),
            micros.last().unwrap()
        );
    }
    #[cfg(not(debug_assertions))]
    assert!(
        report[1].2 < 10_000,
        "the p99 of the 1,024-event step is {} us; the limit is 10,000 us",
        report[1].2
    );
}

// ---- A13: the rules of mods/outpost ---------------------------------------------------------------

fn outpost_app() -> App {
    let bytes =
        pack_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/outpost")).unwrap();
    let archive = PackageArchive::parse(&bytes).unwrap();
    app_for(&archive, Options::default())
}

fn spawn(app: &mut App, unit_type: &str, owner: u8, x: f32, y: f32) {
    app.world_mut()
        .resource_mut::<turts_sim::gameops::GameOpQueue>()
        .0
        .push(turts_sim::gameops::GameOp::SpawnUnit {
            unit_type: turts_mod_api::ContentId::parse(unit_type).unwrap(),
            owner,
            pos: [x, y],
        });
}

fn notice_texts(app: &App, slot: usize) -> (Vec<String>, Vec<(String, String)>) {
    let notices = app.world().resource::<Notices>();
    (
        notices.slots[slot]
            .messages
            .iter()
            .map(|message| message.text.clone())
            .collect(),
        notices.slots[slot]
            .objectives
            .iter()
            .map(|objective| (objective.text.clone(), format!("{:?}", objective.state)))
            .collect(),
    )
}

/// A13. The hill: a team that has a unit in the circle in the middle of the map, with no enemy
/// unit in it, for 180 seconds in a row wins by end_match with the reason hill_held. The objective
/// line shows the hold time.
/// Red when: the script does not count the seconds, ends the match early or late, or gives
/// another reason key.
#[test]
fn a13_a_team_that_holds_the_hill_for_180_seconds_wins_with_the_reason_hill_held() {
    let mut app = outpost_app();
    spawn(&mut app, "outpost:worker", 0, 28.0, 18.0);
    run(&mut app, 600);
    // After 30 seconds the line shows the time, for each slot, from its own side.
    let (_, own) = notice_texts(&app, 0);
    assert_eq!(own[0].0, "You hold the hill: 29 / 180 s", "{own:?}");
    let (_, other) = notice_texts(&app, 1);
    assert_eq!(
        other[0].0, "The enemy holds the hill: 29 / 180 s",
        "{other:?}"
    );
    assert!(app.world().resource::<MatchOutcomes>().end_tick.is_none());
    // 600 ticks run; the count has 29 of 180 seconds. The match ends at about tick 3,600.
    run(&mut app, 3_000);
    assert!(app.world().resource::<MatchOutcomes>().end_tick.is_none());
    run(&mut app, 200);
    let outcomes = app.world().resource::<MatchOutcomes>();
    let end = outcomes.end_tick.expect("the match ended");
    assert!((3_600..=3_740).contains(&end), "ended at tick {end}");
    let key = OutcomeReason::Scripted(turts_mod_api::ReasonKey::new("hill_held").unwrap());
    assert_eq!(outcomes.slots[0].unwrap().outcome, Outcome::Victory);
    assert_eq!(outcomes.slots[0].unwrap().reason, key);
    assert_eq!(outcomes.slots[1].unwrap().outcome, Outcome::Defeat);
    assert_eq!(outcomes.slots[1].unwrap().reason, key);
    // The final lines are in the notices (the final snapshot carries them).
    let (_, own) = notice_texts(&app, 0);
    assert_eq!(
        own[0],
        (
            "You held the hill for 180 seconds".to_owned(),
            "Done".to_owned()
        )
    );
    let (_, other) = notice_texts(&app, 1);
    assert_eq!(other[0].1, "Failed");
}

/// A13. A hill with units of both teams is contested: the count does not run, and no team wins.
/// A unit that leaves (it dies) ends its count. Red when units of two teams in the circle both
/// count, or when the count of a team goes on after it lost its last unit in the circle.
#[test]
fn a13_a_contested_hill_is_not_held_and_the_count_starts_again_after_a_loss() {
    let mut app = outpost_app();
    spawn(&mut app, "outpost:worker", 0, 28.0, 18.0);
    spawn(&mut app, "outpost:worker", 1, 29.0, 19.0);
    run(&mut app, 1_500);
    let (_, own) = notice_texts(&app, 0);
    assert_eq!(own[0].0, "The hill is contested", "{own:?}");
    assert!(app.world().resource::<MatchOutcomes>().end_tick.is_none());
    // The enemy worker is removed: slot 0 holds the hill again, from 0 seconds.
    let enemy = turts_sim::completed_world(app.world())
        .units
        .iter()
        .find(|unit| {
            unit.owner_slot == 1 && unit.content_id == "outpost:worker" && unit.pos.x < 30.0
        })
        .unwrap()
        .unit_id;
    app.world_mut()
        .resource_mut::<turts_sim::gameops::GameOpQueue>()
        .0
        .push(turts_sim::gameops::GameOp::RemoveUnit { unit: enemy });
    run(&mut app, 100);
    let (_, own) = notice_texts(&app, 0);
    assert!(own[0].0.starts_with("You hold the hill: "), "{own:?}");
    assert!(
        !own[0].0.contains("hold the hill: 6") && !own[0].0.contains("hold the hill: 7"),
        "the count restarted: {own:?}"
    );
}

/// A13. A kill bounty (5 credits for a worker), the match start message, and the wave message
/// after 75 seconds. The two key buildings stay the built-in defeat: a team that loses its beacon
/// is defeated and the match ends by that rule, not by the script.
/// Red when: the bounty is paid twice or to the wrong slot, a message is missing, or the built-in
/// defeat list is not applied to a Scripted rule.
#[test]
fn a13_bounty_messages_and_the_key_buildings() {
    let mut app = outpost_app();
    // A lancer of slot 0 kills a worker of slot 1 far from the hill.
    spawn(&mut app, "outpost:lancer", 0, 10.0, 6.0);
    spawn(&mut app, "outpost:worker", 1, 11.0, 6.0);
    run(&mut app, 3);
    let (messages, _) = notice_texts(&app, 0);
    assert_eq!(
        messages,
        ["Hold the hill in the middle for 180 seconds to win."]
    );
    run(&mut app, 300);
    let credits = |slot: u8| {
        turts_sim::completed_world(app.world())
            .economy
            .balances
            .iter()
            .find(|row| row.slot == slot && row.resource.to_string() == "outpost:credits")
            .unwrap()
            .on_hand
    };
    assert_eq!(credits(0), 150 + 5, "the bounty for one worker, once");
    assert_eq!(credits(1), 150);
    // The wave message at 75 seconds.
    run(&mut app, 1_200);
    let (messages, _) = notice_texts(&app, 1);
    assert!(
        messages
            .iter()
            .any(|text| text.starts_with("Wave 1: hold the hill")),
        "{messages:?}"
    );
    // The beacon of slot 1 goes: the built-in rule ends the match, slot 0 wins.
    let beacon = turts_sim::completed_world(app.world())
        .units
        .iter()
        .find(|unit| unit.owner_slot == 1 && unit.content_id == "outpost:beacon")
        .unwrap()
        .unit_id;
    app.world_mut()
        .resource_mut::<turts_sim::gameops::GameOpQueue>()
        .0
        .push(turts_sim::gameops::GameOp::RemoveUnit { unit: beacon });
    run(&mut app, 5);
    let outcomes = app.world().resource::<MatchOutcomes>();
    assert!(outcomes.end_tick.is_some());
    assert_eq!(outcomes.slots[1].unwrap().outcome, Outcome::Defeat);
    assert_eq!(
        outcomes.slots[1].unwrap().reason,
        OutcomeReason::KeyUnitsLost
    );
    assert_eq!(outcomes.slots[0].unwrap().outcome, Outcome::Victory);
}

// ---- queries and init -----------------------------------------------------------------------------

/// The queries of the real host answer with the error texts of the mock host of turts_script, for
/// the same causes: unknown_slot, unknown_resource, unknown_unit, unknown_node, and over_budget
/// after 64 queries (plus unknown_area, which the mock has no cause for).
/// Red when the host uses another text (a script that matches on a text then fails in a match).
#[test]
fn the_queries_answer_with_the_error_texts_of_the_mock_host() {
    let script = r#"
pub fn init(game) {
    let errors = [];
    let answers = [
        game.balance(9, "template:credits"),
        game.balance(0, "template:nothing"),
        game.unit(9999),
        game.node(9999),
        game.units(#{ area: "nowhere" }, 0),
    ];
    for a in answers {
        match a {
            Err(text) => errors.push(text),
            Ok(_) => errors.push("ok"),
        }
    }
    let over = 0;
    let i = 0;
    while i < 70 {
        match game.unit(3) {
            Err(text) => { if text == "over_budget" { over += 1; } }
            Ok(_) => {}
        }
        i += 1;
    }
    #{ errors: errors, over: over }
}
pub fn on_events(state, game, events) { state }
"#;
    // The loop of 70 queries needs more than the 4,000 instructions of a call with no event.
    let archive = package("queries", script, SCRIPTED_ALONE);
    let mut app = app_for(
        &archive,
        Options {
            limits: Limits {
                instructions_base: 40_000,
                ..Limits::default()
            },
            ..Options::default()
        },
    );
    // init runs in the first step; run one tick.
    run(&mut app, 1);
    let status = app.world().resource::<ScriptStatus>().clone();
    assert_eq!(status.faults, 0, "{status:?}");
    let state = state(&app);
    let errors: Vec<String> = list(&state, "errors")
        .iter()
        .map(|value| match value {
            PlainValue::Str(text) => text.clone(),
            PlainValue::Int(number) => format!("int {number}"),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        errors,
        [
            "unknown_slot",
            "unknown_resource",
            "unknown_unit",
            "unknown_node",
            "unknown_area",
        ]
        .map(String::from),
        "{state:?}"
    );
    // 5 queries before the loop, then 70 in the loop: the budget is 64, so 59 of the 70 are
    // answered and 11 are over budget.
    assert_eq!(int(object(&state), "over"), 70 - 59);
}

/// A fault of init leaves the runtime with no state; init is called again in the next tick, and
/// the third fault switches the script off and ends a Scripted match as a Draw (design 8, 14.13 A-15).
/// Red when a failed init stops the script for good with no fault count, or the match has no end.
#[test]
fn a_fault_of_init_is_tried_again_and_three_of_them_end_the_match() {
    let script = r#"
pub fn init(game) { loop {} }
pub fn on_events(state, game, events) { state }
"#;
    let mut app = scripted_app("init_fault", script);
    run(&mut app, 6);
    let status = app.world().resource::<ScriptStatus>().clone();
    assert_eq!(status.faults, 3, "{status:?}");
    assert!(status.disabled);
    assert_eq!(status.errors[0].tick, 1);
    assert_eq!(
        status.errors[1].tick, 2,
        "init is called again in the next tick"
    );
    assert!(
        app.world().resource::<MatchOutcomes>().end_tick.is_some(),
        "the Scripted match ended"
    );
}

/// L2. A script that is off costs nothing: the host reads no event, counts no fault, and writes
/// nothing more to the error log. Red when `ingest` runs before the check of `disabled`: the
/// events that wait pass the limit, and the fault count goes above 3 ("script fault 18 of 3").
#[test]
fn l2_a_script_that_is_off_counts_no_more_faults() {
    let script = "pub fn init(game) { game.set_timer(\"t\", 1, true); 0 }
pub fn on_events(state, game, events) { state }
";
    let mut app = scripted_app("l2", script);
    run(&mut app, 3);
    app.world_mut()
        .non_send_mut::<ScriptHost>()
        .force_off_with_pending(crate::script_host::MAX_PENDING_EVENTS);
    let before = app.world().resource::<ScriptStatus>().clone();
    run(&mut app, 10);
    let after = app.world().resource::<ScriptStatus>().clone();
    assert_eq!(after.faults, before.faults, "{after:?}");
    assert_eq!(after.errors, before.errors);
    assert_eq!(after.calls, before.calls);
}

/// B. A script that faults with a long message (a `panic` with 256 KiB of text) and a state with a
/// bad node under long keys: the error that goes to the stats file is cut to a fixed size, so the
/// file that the server rewrites each second stays small. Red when the message is copied whole
/// (the stats file is over 256 KiB), or when the cut text lost the start of the message.
#[test]
fn b_the_text_of_a_script_error_is_cut_to_a_fixed_size_in_the_status_and_the_stats() {
    let script = r#"
pub fn init(game) { #{} }
pub fn on_events(state, game, events) {
    let text = "x";
    let i = 0;
    while i < 18 { text = text + text; i += 1; }
    std::panic!("start-of-message {}", text);
}
"#;
    let mut app = scripted_app("b_long_error", script);
    run(&mut app, 4);
    let status = app.world().resource::<ScriptStatus>().clone();
    assert!(status.faults >= 1, "{status:?}");
    for error in &status.errors {
        assert!(
            error.message.len() <= turts_script::MAX_ERROR_MESSAGE_BYTES,
            "{} bytes",
            error.message.len()
        );
        assert!(error.message.contains("start-of-message"), "{error:?}");
        assert!(error.message.contains("bytes cut"), "{error:?}");
    }
    let stats = serde_json::to_string(&status).unwrap();
    assert!(
        stats.len() < 16 * 1024,
        "the stats text is {} bytes",
        stats.len()
    );
}
