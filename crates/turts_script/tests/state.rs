//! A20 and the state check (design 14.2): a fault restores the state; a state that is not
//! plain data is a fault. Each test is red when the restore or the check is missing.

mod common;

use common::{MockHost, runtime, timer};
use turts_script::{PlainValue, ScriptErrorKind};

const COUNTER: &str = "pub fn init(game) { #{ n: 0, log: [] } }
pub fn on_events(state, game, events) {
    for e in events {
        if e.id == \"add\" { state.n += 1; state.log.push(e.id); }
        if e.id == \"add_then_loop\" { state.n += 1; state.log.push(\"lost\"); loop { } }
    }
    state
}
";

fn n(runtime: &turts_script::ScriptRuntime) -> i64 {
    let PlainValue::Object(map) = runtime.state().unwrap() else {
        panic!("not an object")
    };
    let PlainValue::Int(n) = map["n"] else {
        panic!("no n")
    };
    n
}

/// A20: a script that adds 1 and then loops has the same state after three faults.
#[test]
fn a_fault_restores_the_state_three_times() {
    let mut runtime = runtime(COUNTER);
    let host = MockHost::new(1);
    runtime.init(&host).unwrap();
    runtime.on_events(&host, &[timer("add")]).unwrap();
    assert_eq!(n(&runtime), 1);
    let before = runtime.state().cloned();
    for fault in 1..=3 {
        let error = runtime
            .on_events(&host, &[timer("add_then_loop")])
            .unwrap_err();
        assert_eq!(error.kind, ScriptErrorKind::Budget, "{error}");
        assert_eq!(runtime.state().cloned(), before, "after fault {fault}");
        assert_eq!(n(&runtime), 1);
        assert_eq!(runtime.faults(), fault);
    }
}

#[test]
fn three_faults_disable_the_script() {
    let mut runtime = runtime(COUNTER);
    let host = MockHost::new(1);
    runtime.init(&host).unwrap();
    for _ in 0..3 {
        assert!(!runtime.is_disabled());
        runtime
            .on_events(&host, &[timer("add_then_loop")])
            .unwrap_err();
    }
    assert!(runtime.is_disabled());
    let error = runtime.on_events(&host, &[timer("add")]).unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::Disabled);
    assert_eq!(n(&runtime), 0);
}

#[test]
fn a_fault_restores_the_random_source() {
    let text = "pub fn init(game) { #{ r: 0 } }
pub fn on_events(state, game, events) {
    let a = game.random(1000000);
    for e in events { if e.id == \"bad\" { loop { } } }
    state.r = a;
    state
}
";
    let host = MockHost::new(1);
    let mut faulty = runtime(text);
    faulty.init(&host).unwrap();
    faulty.on_events(&host, &[timer("bad")]).unwrap_err();
    faulty.on_events(&host, &[timer("ok")]).unwrap();
    let mut clean = runtime(text);
    clean.init(&host).unwrap();
    clean.on_events(&host, &[timer("ok")]).unwrap();
    assert_eq!(faulty.state(), clean.state());
}

fn init_state(body: &str) -> Result<PlainValue, turts_script::ScriptError> {
    let text = format!(
        "pub fn init(game) {{ {body} }}\npub fn on_events(state, game, events) {{ state }}\n"
    );
    let mut runtime = turts_script::ScriptRuntime::new(
        &[common::file("scripts/main.rn", &text)],
        1,
        turts_script::Limits {
            instructions_base: 2_000_000,
            ..Default::default()
        },
    )
    .unwrap();
    runtime.init(&MockHost::new(1))?;
    Ok(runtime.state().unwrap().clone())
}

#[test]
fn a_state_with_every_plain_type_is_kept() {
    let state =
        init_state("#{ i: 1, f: 2.5, b: true, s: \"x\", v: [1, [2]], o: #{ k: 3 } }").unwrap();
    let PlainValue::Object(map) = state else {
        panic!()
    };
    assert_eq!(map["i"], PlainValue::Int(1));
    assert_eq!(map["f"], PlainValue::Float(2.5));
    assert_eq!(map["b"], PlainValue::Bool(true));
    assert_eq!(map["s"], PlainValue::Str("x".into()));
    assert_eq!(
        map["v"],
        PlainValue::List(vec![
            PlainValue::Int(1),
            PlainValue::List(vec![PlainValue::Int(2)])
        ])
    );
}

#[test]
fn a_state_that_holds_the_game_value_is_a_fault() {
    let error = init_state("#{ g: game }").unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::State, "{error}");
    assert!(error.message.contains("state.g"), "{error}");
}

#[test]
fn a_state_with_unit_or_option_or_tuple_is_a_fault() {
    for body in ["()", "#{ a: Some(1) }", "#{ a: (1, 2) }", "#{ a: 'c' }"] {
        let error = init_state(body).unwrap_err();
        assert_eq!(error.kind, ScriptErrorKind::State, "{body}: {error}");
    }
}

#[test]
fn the_depth_limit_is_64_levels() {
    // state is level 0. 64 nested lists are level 64 and pass; 65 fail.
    let nest = |levels: usize| {
        format!("let v = [1]; let i = 0; while i < {levels} {{ v = [v]; i += 1; }} v")
    };
    init_state(&nest(63)).unwrap();
    let error = init_state(&nest(64)).unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::State, "{error}");
    assert!(error.message.contains("deeper than 64"), "{error}");
}

#[test]
fn the_node_limit_is_100000() {
    let fill = |count: usize| {
        format!("let v = []; let i = 0; while i < {count} {{ v.push(i); i += 1; }} v")
    };
    init_state(&fill(99_990)).unwrap();
    let error = init_state(&fill(100_001)).unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::State, "{error}");
    assert!(error.message.contains("100000"), "{error}");
}

#[test]
fn the_byte_limit_is_1_mib() {
    let big = "let s = \"0123456789abcdef\"; let i = 0; while i < 16 { s = s + s; i += 1; } ";
    // 16 bytes doubled 16 times is 1 MiB of text: over the limit with the node overhead.
    let error = init_state(&format!("{big} #{{ s: s }}")).unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::State, "{error}");
    assert!(error.message.contains("bytes"), "{error}");
    let half = "let s = \"0123456789abcdef\"; let i = 0; while i < 14 { s = s + s; i += 1; } ";
    init_state(&format!("{half} #{{ s: s }}")).unwrap();
}

#[test]
fn a_shared_list_cannot_pass_the_node_limit_by_repeating_itself() {
    // 20 levels of a list that holds the lower level twice: 2^20 nodes if it is counted by walk.
    let body = "let v = [1]; let i = 0; while i < 20 { v = [v, v]; i += 1; } v";
    let error = init_state(body).unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::State, "{error}");
}

/// 2^17 - 1 nodes by sharing are 1,048,568 bytes: under the byte limit, so only the count of
/// nodes stops them (the test above also stops at the byte limit).
#[test]
fn a_shared_list_of_131071_nodes_is_stopped_by_the_node_count() {
    let body = "let v = []; let i = 0; while i < 16 { v = [v, v]; i += 1; } v";
    let error = init_state(body).unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::State, "{error}");
    assert!(error.message.contains("nodes"), "{error}");
}
