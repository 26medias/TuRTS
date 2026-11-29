//! A6 (crate part): the instruction budget, the memory budget, the operation cap and the query
//! budget. Each test is red when its budget is not enforced.

mod common;

use common::{MockHost, file, runtime, timer};
use turts_script::{Limits, Operation, ScriptErrorKind, ScriptRuntime};

fn ready(text: &str) -> ScriptRuntime {
    let mut runtime = runtime(text);
    runtime.init(&MockHost::new(10)).unwrap();
    runtime
}

#[test]
fn an_endless_loop_stops_inside_the_instruction_budget() {
    let mut runtime = ready(
        "pub fn init(game) { #{ n: 0 } }\npub fn on_events(state, game, events) {\n    loop { state.n += 1; }\n}\n",
    );
    let started = std::time::Instant::now();
    let error = runtime
        .on_events(&MockHost::new(10), &[timer("a")])
        .unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::Budget, "{error}");
    assert_eq!(error.file.as_deref(), Some("scripts/main.rn"));
    assert_eq!(error.line, Some(3), "{error}");
    assert!(
        started.elapsed().as_millis() < 50,
        "the stop took {:?}",
        started.elapsed()
    );
}

#[test]
fn the_budget_is_4000_plus_40_for_each_event() {
    assert_eq!(Limits::default().instructions(1), 4_040);
    assert_eq!(Limits::default().instructions(1_024), 44_960);
    // A script with a fixed cost of about 8,000 instructions: it needs more than 4,040.
    let text = "pub fn init(game) { #{} }\npub fn on_events(state, game, events) {\n    let i = 0;\n    while i < 1500 { i += 1; }\n    state\n}\n";
    let used = common::instructions_used(text, 1);
    assert!(
        (4_100..=44_000).contains(&used),
        "the script uses {used} instructions"
    );
    // With one event the budget is 4,040: the call stops on the budget.
    let mut one = ready(text);
    let error = one.on_events(&MockHost::new(1), &[timer("a")]).unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::Budget, "{error}");
    // With 1,024 events the budget is 44,960: the same call passes. The budget grows with the batch.
    let mut many = ready(text);
    let events: Vec<_> = (0..1_024).map(|_| timer("a")).collect();
    many.on_events(&MockHost::new(1), &events).unwrap();
}

#[test]
fn a_memory_bomb_stops_inside_the_memory_budget() {
    // The string doubles 22 times: 8 bytes become 32 MiB. About 120 instructions, so the
    // instruction budget does not stop it first.
    let mut runtime = ready(
        "pub fn init(game) { #{} }\npub fn on_events(state, game, events) {\n    let s = \"abcdefgh\";\n    let i = 0;\n    while i < 22 { s = s + s; i += 1; }\n    state\n}\n",
    );
    let error = runtime
        .on_events(&MockHost::new(1), &[timer("a")])
        .unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::Memory, "{error}");
}

#[test]
fn a_list_that_grows_without_end_stops_on_a_budget() {
    let mut runtime = ready(
        "pub fn init(game) { #{} }\npub fn on_events(state, game, events) {\n    let v = [];\n    loop { v.push(\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"); }\n}\n",
    );
    let error = runtime
        .on_events(&MockHost::new(1), &[timer("a")])
        .unwrap_err();
    assert!(
        matches!(
            error.kind,
            ScriptErrorKind::Budget | ScriptErrorKind::Memory
        ),
        "{error}"
    );
}

#[test]
fn a_stopped_call_leaves_no_trace_and_the_next_call_works() {
    let mut runtime = ready(
        "pub fn init(game) { #{ n: 0 } }\npub fn on_events(state, game, events) {\n    for e in events {\n        if e.id == \"bad\" { game.damage(1, 5); loop { } }\n        game.heal(2, 3);\n    }\n    state.n += 1;\n    state\n}\n",
    );
    assert!(
        runtime
            .on_events(&MockHost::new(1), &[timer("bad")])
            .is_err()
    );
    let output = runtime
        .on_events(&MockHost::new(1), &[timer("ok")])
        .unwrap();
    assert_eq!(
        output.operations,
        vec![Operation::Heal { unit: 2, amount: 3 }]
    );
}

#[test]
fn operations_past_256_are_refused_with_over_cap_and_this_is_not_a_fault() {
    let mut runtime = ready(
        "pub fn init(game) { #{} }\npub fn on_events(state, game, events) {\n    let i = 0;\n    while i < 300 { game.damage(i, 1); i += 1; }\n    state\n}\n",
    );
    let output = runtime.on_events(&MockHost::new(1), &[timer("a")]).unwrap();
    assert_eq!(output.operations.len(), 256);
    assert_eq!(
        output.operations[255],
        Operation::Damage {
            unit: 255,
            amount: 1
        }
    );
    assert_eq!(output.refused.len(), 44);
    assert_eq!(output.refused[0].index, 256);
    assert_eq!(output.refused[0].reason, "over_cap");
    assert_eq!(output.refused[43].index, 299);
    assert_eq!(runtime.faults(), 0);
}

#[test]
fn the_65th_query_is_an_error_value_and_not_a_fault() {
    let mut runtime = ready(
        "pub fn init(game) { #{} }\npub fn on_events(state, game, events) {\n    let ok = 0;\n    let over = 0;\n    let i = 0;\n    while i < 70 {\n        match game.balance(0, \"pack:credits\") { Ok(_) => ok += 1, Err(\"over_budget\") => over += 1, Err(_) => {} }\n        i += 1;\n    }\n    #{ ok: ok, over: over }\n}\n",
    );
    runtime.on_events(&MockHost::new(1), &[timer("a")]).unwrap();
    let state = format!("{:?}", runtime.state().unwrap());
    assert!(
        state.contains("\"ok\": Int(64)") && state.contains("\"over\": Int(6)"),
        "{state}"
    );
    assert_eq!(runtime.faults(), 0);
}

#[test]
fn the_query_budget_starts_again_for_each_call() {
    let mut runtime = ready(
        "pub fn init(game) { #{} }\npub fn on_events(state, game, events) {\n    let i = 0;\n    while i < 64 { game.tick(); game.balance(0, \"pack:credits\").unwrap(); i += 1; }\n    state\n}\n",
    );
    for _ in 0..3 {
        runtime.on_events(&MockHost::new(1), &[timer("a")]).unwrap();
    }
}

#[test]
fn rows_and_candidates_are_bounded() {
    // 1,000 units. A page of units reads 64 rows; 16 pages are 1,024 rows, the 17th is over.
    let mut runtime = ScriptRuntime::new(
        &[file(
            "scripts/main.rn",
            "pub fn init(game) { #{} }\npub fn on_events(state, game, events) {\n    let rows = 0;\n    let over = 0;\n    let p = 0;\n    while p < 20 {\n        match game.units(#{}, p) { Ok(r) => rows += r.len(), Err(_) => over += 1 }\n        p += 1;\n    }\n    #{ rows: rows, over: over }\n}\n",
        )],
        1,
        Limits { instructions_base: 100_000, ..Limits::default() },
    )
    .unwrap();
    let host = MockHost::new(1_000);
    runtime.init(&host).unwrap();
    runtime.on_events(&host, &[timer("a")]).unwrap();
    let state = format!("{:?}", runtime.state().unwrap());
    // The candidate allowance (4,096) ends the pages before the row allowance (1,024): each page
    // scans the units from the start, and the page p looks at about (p + 1) * 64 candidates.
    assert!(state.contains("\"rows\""), "{state}");
    assert!(
        state.contains("\"over\": Int(") && !state.contains("\"over\": Int(0)"),
        "{state}"
    );
}

/// A script error whose text holds the word budget is a runtime error, not a stop of the budget:
/// the host tells a modder "look for a loop" only for a real stop. Red when the kind is chosen from
/// the words of the text of the script (the unwrap of an Err("over_budget") counts as a budget stop).
#[test]
fn an_unwrap_of_an_over_budget_answer_is_a_runtime_error() {
    let mut runtime = ready(
        "pub fn init(game) { #{} }\npub fn on_events(state, game, events) {\n    let r = game.balance(0, \"pack:credits\");\n    let i = 0;\n    while i < 70 { r = game.balance(0, \"pack:credits\"); i += 1; }\n    r.unwrap();\n    state\n}\n",
    );
    let error = runtime
        .on_events(&MockHost::new(1), &[timer("a")])
        .unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::Runtime, "{error}");
    assert!(error.message.contains("over_budget"), "{error}");
}

/// L3. A stop with no instruction that has a place still names the file and the function (and the
/// line of its `fn`). Red when the file or the line is null: a bare `loop { }` in `init`, a bare
/// `loop { }` in `on_events`, and an endless recursion all gave `null:null`.
#[test]
fn a_stop_in_a_bare_loop_or_a_recursion_names_the_file_and_the_function() {
    let cases = [
        (
            "pub fn init(game) { loop { } }\npub fn on_events(state, game, events) { state }\n",
            "init",
            1,
        ),
        (
            "pub fn init(game) { 0 }\n\npub fn on_events(state, game, events) { loop { } }\n",
            "on_events",
            3,
        ),
        (
            "fn r(n) { r(n + 1) + 1 }\npub fn init(game) { 0 }\npub fn on_events(state, game, events) { r(0) }\n",
            "r",
            1,
        ),
    ];
    for (text, function, line) in cases {
        let mut runtime = runtime(text);
        let host = MockHost::new(1);
        let error = if text.contains("pub fn init(game) { loop") {
            runtime.init(&host).unwrap_err()
        } else {
            runtime.init(&host).unwrap();
            runtime.on_events(&host, &[timer("a")]).unwrap_err()
        };
        assert_eq!(error.kind, ScriptErrorKind::Budget, "{function}: {error}");
        assert_eq!(
            error.file.as_deref(),
            Some("scripts/main.rn"),
            "{function}: {error}"
        );
        assert_eq!(error.line, Some(line), "{function}: {error}");
        assert!(
            error.message.contains(&format!("`{function}`")),
            "{function}: {error}"
        );
    }
}
