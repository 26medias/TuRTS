//! A3 and A4 (crate part): every event reaches the script with the fields of the design tables;
//! every operation that a script makes is the plain value of the design; the Rune object form of an
//! operation reads back to the same operation. Each test is red when a field name, a type or a
//! conversion is wrong.

mod common;

use common::{MockHost, file};
use turts_script::{
    AreaRef, AreaShape, Event, Limits, ObjectiveState, Operation, OrderTarget, Outcome, PlainValue,
    ScriptErrorKind, ScriptRuntime, UnitFilter,
};

fn plain(text: &str) -> PlainValue {
    // A short form for the expected state: a RON-like reader is more than the test needs, so the
    // tests build the expected values with these helpers.
    PlainValue::Str(text.to_string())
}

fn obj(fields: Vec<(&str, PlainValue)>) -> PlainValue {
    PlainValue::Object(
        fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

fn int(value: i64) -> PlainValue {
    PlainValue::Int(value)
}

/// One of each event. The script copies the events into its state.
fn all_events() -> Vec<(Event, PlainValue)> {
    vec![
        (
            Event::MatchStarted { tick: 3 },
            obj(vec![("kind", plain("match_started")), ("tick", int(3))]),
        ),
        (
            Event::UnitSpawned {
                unit: 5,
                r#type: "p:u".into(),
                owner: 1,
            },
            obj(vec![
                ("kind", plain("unit_spawned")),
                ("unit", int(5)),
                ("type", plain("p:u")),
                ("owner", int(1)),
            ]),
        ),
        (
            Event::UnitDestroyed {
                unit: 6,
                r#type: "p:u".into(),
                owner: 0,
                cause: "killed".into(),
                killer_unit: -1,
                killer_slot: -1,
            },
            obj(vec![
                ("kind", plain("unit_destroyed")),
                ("unit", int(6)),
                ("type", plain("p:u")),
                ("owner", int(0)),
                ("cause", plain("killed")),
                ("killer_unit", int(-1)),
                ("killer_slot", int(-1)),
            ]),
        ),
        (
            Event::ProductionCompleted {
                producer: 7,
                recipe: "p:r".into(),
                output_unit: 8,
                owner: 1,
            },
            obj(vec![
                ("kind", plain("production_completed")),
                ("producer", int(7)),
                ("recipe", plain("p:r")),
                ("output_unit", int(8)),
                ("owner", int(1)),
            ]),
        ),
        (
            Event::ConstructionCompleted {
                unit: 9,
                r#type: "p:b".into(),
                owner: 1,
            },
            obj(vec![
                ("kind", plain("construction_completed")),
                ("unit", int(9)),
                ("type", plain("p:b")),
                ("owner", int(1)),
            ]),
        ),
        (
            Event::ResearchCompleted {
                research: "p:t".into(),
                owner: 0,
            },
            obj(vec![
                ("kind", plain("research_completed")),
                ("research", plain("p:t")),
                ("owner", int(0)),
            ]),
        ),
        (
            Event::NodeDepleted {
                node: 4,
                r#type: "p:ore".into(),
            },
            obj(vec![
                ("kind", plain("node_depleted")),
                ("node", int(4)),
                ("type", plain("p:ore")),
            ]),
        ),
        (
            Event::OutcomeChanged {
                slot: 1,
                outcome: Outcome::Defeat,
                reason: "key_units_lost".into(),
            },
            obj(vec![
                ("kind", plain("outcome_changed")),
                ("slot", int(1)),
                ("outcome", plain("defeat")),
                ("reason", plain("key_units_lost")),
            ]),
        ),
        (
            Event::Timer { id: "wave".into() },
            obj(vec![("kind", plain("timer")), ("id", plain("wave"))]),
        ),
        (
            Event::AreaEntered {
                area: "hill".into(),
                unit: 2,
                r#type: "p:u".into(),
                owner: 0,
            },
            obj(vec![
                ("kind", plain("area_entered")),
                ("area", plain("hill")),
                ("unit", int(2)),
                ("type", plain("p:u")),
                ("owner", int(0)),
            ]),
        ),
        (
            Event::AreaLeft {
                area: "hill".into(),
                unit: 2,
                r#type: "p:u".into(),
                owner: 0,
            },
            obj(vec![
                ("kind", plain("area_left")),
                ("area", plain("hill")),
                ("unit", int(2)),
                ("type", plain("p:u")),
                ("owner", int(0)),
            ]),
        ),
        (
            Event::OperationRefused {
                index: 2,
                tick: 41,
                reason: "unknown_unit".into(),
            },
            obj(vec![
                ("kind", plain("operation_refused")),
                ("index", int(2)),
                ("tick", int(41)),
                ("reason", plain("unknown_unit")),
            ]),
        ),
    ]
}

#[test]
fn each_event_reaches_the_script_with_its_fields() {
    let text = "pub fn init(game) { #{ seen: [] } }
pub fn on_events(state, game, events) {
    for e in events { state.seen.push(e); }
    state
}
";
    let mut runtime =
        ScriptRuntime::new(&[file("scripts/main.rn", text)], 1, Limits::default()).unwrap();
    let host = MockHost::new(1);
    runtime.init(&host).unwrap();
    let (events, expected): (Vec<_>, Vec<_>) = all_events().into_iter().unzip();
    runtime.on_events(&host, &events).unwrap();
    assert_eq!(
        runtime.state().unwrap(),
        &obj(vec![("seen", PlainValue::List(expected))])
    );
}

#[test]
fn the_kind_text_and_the_category_of_each_event_are_stable() {
    let kinds: Vec<_> = all_events()
        .iter()
        .map(|(e, _)| (e.category(), e.kind()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (0, "match_started"),
            (1, "unit_spawned"),
            (2, "unit_destroyed"),
            (3, "production_completed"),
            (4, "construction_completed"),
            (5, "research_completed"),
            (6, "node_depleted"),
            (7, "outcome_changed"),
            (8, "timer"),
            (9, "area_entered"),
            (10, "area_left"),
            (11, "operation_refused"),
        ]
    );
}

fn every_operation() -> Vec<Operation> {
    let filter = UnitFilter {
        owner: 1,
        r#type: "p:raider".into(),
        area: Some(AreaRef::Shape(AreaShape::Circle {
            x: 1.0,
            y: 2.0,
            radius: 3.0,
        })),
    };
    vec![
        Operation::SpawnUnit {
            r#type: "p:raider".into(),
            owner: 1,
            pos: [120.0, 48.5],
        },
        Operation::RemoveUnit { unit: 4 },
        Operation::Damage {
            unit: 4,
            amount: 10,
        },
        Operation::Heal { unit: 4, amount: 5 },
        Operation::AddBalance {
            slot: 0,
            resource: "p:credits".into(),
            amount: -7,
        },
        Operation::SetOutcome {
            slot: 1,
            outcome: Outcome::Victory,
            reason: "held_the_hill".into(),
        },
        Operation::Order {
            units: vec![1, 2, 3],
            order: "p:move".into(),
            target: OrderTarget::Point([5.0, 6.0]),
        },
        Operation::Order {
            units: vec![1],
            order: "p:attack".into(),
            target: OrderTarget::Unit(9),
        },
        Operation::Order {
            units: vec![],
            order: "p:stop".into(),
            target: OrderTarget::None,
        },
        Operation::Message {
            slots: vec![0, 1],
            text: "Wave 1".into(),
            seconds: 5,
        },
        Operation::SetObjective {
            slots: vec![0],
            id: "hill".into(),
            text: "Hold it".into(),
            state: ObjectiveState::Active,
        },
        Operation::SetTimer {
            id: "wave".into(),
            ticks: 2400,
            repeat: true,
        },
        Operation::CancelTimer { id: "wave".into() },
        Operation::RegisterArea {
            id: "hill".into(),
            shape: AreaShape::Circle {
                x: 64.0,
                y: 48.0,
                radius: 6.0,
            },
        },
        Operation::RegisterArea {
            id: "gate".into(),
            shape: AreaShape::Rect {
                min_x: 1.0,
                min_y: 2.0,
                max_x: 3.0,
                max_y: 4.0,
            },
        },
        Operation::RemoveArea { id: "hill".into() },
        Operation::ChangeOwner {
            units: vec![3, 4],
            slot: 0,
        },
        Operation::DamageArea {
            area: AreaRef::Id("hill".into()),
            amount: 20,
        },
        Operation::RemoveUnits {
            filter: filter.clone(),
        },
        Operation::OrderUnits {
            filter,
            order: "p:move".into(),
            target: OrderTarget::Point([1.5, 2.5]),
        },
        Operation::EndMatch {
            winning_team: 1,
            reason: String::new(),
        },
        Operation::EndMatch {
            winning_team: 1,
            reason: "hill_held".into(),
        },
        Operation::EndMatchDraw,
    ]
}

#[test]
fn every_operation_reads_back_from_its_rune_object_form() {
    let operations = every_operation();
    // The list covers every name that the design 7 and 14.5 tables give: 19 names.
    let mut names: Vec<_> = operations.iter().map(Operation::name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 19, "{names:?}");
    for operation in &operations {
        let value = operation.to_value().unwrap();
        let back = Operation::from_value(&value).unwrap_or_else(|e| panic!("{operation:?}: {e}"));
        assert_eq!(&back, operation);
    }
}

#[test]
fn a_script_makes_each_operation_with_the_plain_value_of_the_design() {
    let text = "pub fn init(game) {
    game.spawn_unit(\"p:raider\", 1, [120.0, 48.5]);
    game.remove_unit(4);
    game.damage(4, 10);
    game.heal(4, 5);
    game.add_balance(0, \"p:credits\", -7);
    game.set_outcome(1, \"victory\", \"held_the_hill\");
    game.order([1, 2, 3], \"p:move\", [5.0, 6.0]);
    game.order([1], \"p:attack\", 9);
    game.order([], \"p:stop\", -1);
    game.message([0, 1], \"Wave 1\", 5);
    game.set_objective([0], \"hill\", \"Hold it\", \"active\");
    game.set_timer(\"wave\", 2400, true);
    game.cancel_timer(\"wave\");
    game.register_area(\"hill\", #{ circle: [64.0, 48.0, 6.0] });
    game.register_area(\"gate\", #{ rect: [1.0, 2.0, 3.0, 4.0] });
    game.remove_area(\"hill\");
    game.change_owner([3, 4], 0);
    game.damage_area(\"hill\", 20);
    game.remove_units(#{ owner: 1, type: \"p:raider\", area: #{ circle: [1, 2, 3] } });
    game.order_units(#{ owner: 1, type: \"p:raider\", area: #{ circle: [1, 2, 3] } }, \"p:move\", [1.5, 2.5]);
    game.end_match(1);
    game.end_match_reason(1, \"hill_held\");
    game.end_match_draw();
    #{}
}
pub fn on_events(state, game, events) { state }
";
    let mut runtime = ScriptRuntime::new(
        &[file("scripts/main.rn", text)],
        1,
        Limits {
            instructions_base: 20_000,
            ..Limits::default()
        },
    )
    .unwrap();
    let output = runtime.init(&MockHost::new(1)).unwrap();
    let mut expected = every_operation();
    // The script writes the cases in the order of the table above, except the second and third order.
    let order_stop = expected.remove(8);
    expected.insert(8, order_stop);
    assert_eq!(output.operations, expected);
    assert!(output.refused.is_empty());
}

#[test]
fn a_bad_argument_is_a_runtime_error_that_names_the_method_and_the_line() {
    let cases = [
        ("game.set_outcome(0, \"draw\", \"x\");", "set_outcome"),
        ("game.set_outcome(0, \"win\", \"x\");", "set_outcome"),
        ("game.spawn_unit(\"p:u\", 0, [1.0]);", "spawn_unit"),
        (
            "game.register_area(\"a\", #{ circle: [1.0, 2.0, 0.0] });",
            "register_area",
        ),
        (
            "game.register_area(\"a\", #{ square: [1.0] });",
            "register_area",
        ),
        (
            "game.register_area(\"a\", #{ rect: [5.0, 5.0, 1.0, 1.0] });",
            "register_area",
        ),
        ("game.order([1], \"p:m\", \"far\");", "order"),
        ("game.order([1], \"p:m\", -5);", "order"),
        ("game.remove_units(#{ colour: 1 });", "remove_units"),
        (
            "game.set_objective([0], \"a\", \"t\", \"half\");",
            "set_objective",
        ),
        (
            "let s = \"abcdefgh\"; let i = 0; while i < 8 { s = s + s; i += 1; } game.message([0], s, 1);",
            "message",
        ),
    ];
    for (call, method) in cases {
        let text = format!(
            "pub fn init(game) {{ #{{}} }}\npub fn on_events(state, game, events) {{\n    {call}\n    state\n}}\n"
        );
        let mut runtime =
            ScriptRuntime::new(&[file("scripts/main.rn", &text)], 1, Limits::default()).unwrap();
        let host = MockHost::new(1);
        runtime.init(&host).unwrap();
        let error = runtime.on_events(&host, &[common::timer("a")]).unwrap_err();
        assert_eq!(error.kind, ScriptErrorKind::Runtime, "{call}: {error}");
        assert!(
            error.message.contains(&format!("game.{method}")),
            "{call}: {error}"
        );
        assert_eq!(error.line, Some(3), "{call}: {error}");
    }
}
