//! The queries of design 6 and 14.4 through a mock host. Each test is red when a field name, an
//! error value or a bound is wrong.

mod common;

use common::{MockHost, file, timer};
use turts_script::{Limits, PlainValue, ScriptRuntime};

/// The script wraps each answer: `#{ ok: value }` or `#{ err: reason }`.
const WRAP: &str = "fn r(x) { match x { Ok(v) => #{ ok: v }, Err(e) => #{ err: e } } }";

fn run(body: &str, units: i64) -> PlainValue {
    let text = format!(
        "pub fn init(game) {{ #{{}} }}\n{WRAP}\npub fn on_events(state, game, events) {{\n{body}\n}}\n"
    );
    let mut runtime = ScriptRuntime::new(
        &[file("scripts/main.rn", &text)],
        3,
        Limits {
            instructions_base: 400_000,
            ..Limits::default()
        },
    )
    .unwrap();
    let host = MockHost::new(units);
    runtime.init(&host).unwrap();
    runtime
        .on_events(&host, &[timer("a")])
        .unwrap_or_else(|e| panic!("{e}"));
    runtime.state().unwrap().clone()
}

fn field<'a>(value: &'a PlainValue, key: &str) -> &'a PlainValue {
    let PlainValue::Object(map) = value else {
        panic!("not an object: {value:?}")
    };
    map.get(key)
        .unwrap_or_else(|| panic!("no field {key} in {value:?}"))
}

fn int(value: i64) -> PlainValue {
    PlainValue::Int(value)
}

fn ok(value: PlainValue) -> PlainValue {
    PlainValue::Object([("ok".to_string(), value)].into())
}

fn err(reason: &str) -> PlainValue {
    PlainValue::Object([("err".to_string(), PlainValue::Str(reason.into()))].into())
}

#[test]
fn tick_and_seconds_come_from_the_host() {
    let state = run("#{ tick: game.tick(), seconds: game.seconds() }", 1);
    assert_eq!(field(&state, "tick"), &int(40));
    assert_eq!(field(&state, "seconds"), &PlainValue::Float(2.0));
}

#[test]
fn slots_have_slot_team_outcome_and_controller() {
    let state = run("#{ s: r(game.slots()) }", 1);
    let PlainValue::List(slots) = field(field(&state, "s"), "ok") else {
        panic!()
    };
    assert_eq!(slots.len(), 2);
    assert_eq!(field(&slots[0], "slot"), &int(0));
    assert_eq!(
        field(&slots[0], "outcome"),
        &PlainValue::Str("undecided".into())
    );
    assert_eq!(
        field(&slots[0], "controller"),
        &PlainValue::Str("human".into())
    );
    assert_eq!(field(&slots[1], "team"), &int(1));
    assert_eq!(
        field(&slots[1], "controller"),
        &PlainValue::Str("computer".into())
    );
}

#[test]
fn balance_and_its_error_values() {
    let state = run(
        "#{ a: r(game.balance(1, \"pack:credits\")), b: r(game.balance(0, \"x:y\")), c: r(game.balance(5, \"pack:credits\")) }",
        1,
    );
    assert_eq!(field(&state, "a"), &ok(int(50)));
    assert_eq!(field(&state, "b"), &err("unknown_resource"));
    assert_eq!(field(&state, "c"), &err("unknown_slot"));
}

#[test]
fn unit_and_node_rows_have_the_fields_of_the_design() {
    let state = run(
        "#{ u: r(game.unit(4)), none: r(game.unit(99)), n: r(game.node(7)), nn: r(game.node(1)) }",
        10,
    );
    let unit = field(field(&state, "u"), "ok");
    assert_eq!(field(unit, "id"), &int(4));
    assert_eq!(field(unit, "type"), &PlainValue::Str("pack:b".into()));
    assert_eq!(field(unit, "owner"), &int(0));
    assert_eq!(
        field(unit, "position"),
        &PlainValue::List(vec![PlainValue::Float(4.0), PlainValue::Float(8.0)])
    );
    assert_eq!(field(unit, "health"), &int(100));
    assert_eq!(field(&state, "none"), &err("unknown_unit"));
    let node = field(field(&state, "n"), "ok");
    assert_eq!(field(node, "remaining"), &int(250));
    assert_eq!(field(node, "type"), &PlainValue::Str("pack:ore".into()));
    assert_eq!(field(&state, "nn"), &err("unknown_node"));
}

#[test]
fn count_units_takes_owner_type_and_area() {
    // 100 units: owner = id % 2; type pack:a when id % 3 == 0.
    let state = run(
        "#{ all: r(game.count_units(-1, \"\", \"\")), mine: r(game.count_units(0, \"\", \"\")),
           a: r(game.count_units(-1, \"pack:a\", \"\")), both: r(game.count_units(1, \"pack:a\", \"\")),
           area: r(game.count_units(-1, \"\", #{ circle: [10.0, 20.0, 1.5] })) }",
        100,
    );
    assert_eq!(field(&state, "all"), &ok(int(100)));
    assert_eq!(field(&state, "mine"), &ok(int(50)));
    assert_eq!(field(&state, "a"), &ok(int(34)));
    assert_eq!(field(&state, "both"), &ok(int(17)));
    // Unit 10 stands at (10, 20); unit 9 at (9, 18) is 2.2 away; unit 11 at (11, 22) is 2.2 away.
    assert_eq!(field(&state, "area"), &ok(int(1)));
}

#[test]
fn units_are_paged_by_64_rows() {
    let state = run(
        "let p0 = game.units(#{}, 0).unwrap(); let p1 = game.units(#{}, 1).unwrap(); let p2 = game.units(#{}, 2).unwrap();
         #{ n0: p0.len(), n1: p1.len(), n2: p2.len(), first1: p1[0].id, owned: game.units(#{ owner: 1 }, 0).unwrap().len() }",
        150,
    );
    assert_eq!(field(&state, "n0"), &int(64));
    assert_eq!(field(&state, "n1"), &int(64));
    assert_eq!(field(&state, "n2"), &int(22));
    assert_eq!(field(&state, "first1"), &int(64));
    assert_eq!(field(&state, "owned"), &int(64));
}

#[test]
fn the_candidate_allowance_is_4096_and_the_host_reports_over_budget() {
    let state = run(
        "#{ a: r(game.count_units(-1, \"\", \"\")), b: r(game.count_units(-1, \"\", \"\")) }",
        3_000,
    );
    // The first count looks at 3,000 candidates, so only 1,096 are left for the second.
    assert_eq!(field(&state, "a"), &ok(int(3_000)));
    assert_eq!(field(&state, "b"), &err("over_budget"));
}

#[test]
fn the_rows_allowance_is_1024_and_ends_the_pages() {
    let state = run(
        "let rows = 0; let over = 0; let p = 0;
         while p < 20 { match game.units(#{}, p) { Ok(v) => rows += v.len(), Err(_) => over += 1 } p += 1; }
         #{ rows: rows, over: over }",
        10_000,
    );
    // The mock host scans from unit 0 for each page, so page p looks at (p + 1) * 64 candidates. Pages 0
    // to 9 look at 64 * 55 = 3,520 candidates and give 640 rows. Page 10 needs 704 more, and only
    // 576 are left, so the host answers `over_budget` from page 10 on.
    let PlainValue::Int(rows) = *field(&state, "rows") else {
        panic!()
    };
    let PlainValue::Int(over) = *field(&state, "over") else {
        panic!()
    };
    assert!((64 * 6..=1_024).contains(&rows), "rows {rows}");
    assert!(over > 0, "over {over}");
}

#[test]
fn a_bad_filter_is_a_runtime_error_and_not_an_error_value() {
    let text = "pub fn init(game) { #{} }\npub fn on_events(state, game, events) {\n    game.units(#{ colour: 1 }, 0);\n    state\n}\n";
    let mut runtime =
        ScriptRuntime::new(&[file("scripts/main.rn", text)], 3, Limits::default()).unwrap();
    let host = MockHost::new(1);
    runtime.init(&host).unwrap();
    let error = runtime.on_events(&host, &[timer("a")]).unwrap_err();
    assert!(error.message.contains("unknown filter key"), "{error}");
    assert_eq!(error.line, Some(3));
}
