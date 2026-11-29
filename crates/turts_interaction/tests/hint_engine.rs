//! The hint engine (design 7.8, API 0.2.4 row H14): the selection rule, the latch of a step, and
//! the conditions. Each test is red when its rule is missing from `Engine::update`.

use turts_interaction::hints::{Engine, Facts, Job, OwnUnit};
use turts_mod_api::{HintCondition as C, HintDef, HintKind, HintTarget, OwnUnitState};

fn step(id: &str, starts: C, done: C) -> HintDef {
    HintDef {
        id: id.into(),
        kind: HintKind::Step,
        text: format!("text of {id}"),
        starts,
        done,
    }
}

fn situation(id: &str, starts: C, done: C) -> HintDef {
    HintDef {
        kind: HintKind::Situation,
        ..step(id, starts, done)
    }
}

fn has(content: &str, state: OwnUnitState) -> C {
    C::OwnUnits {
        units: vec![content.into()],
        state,
        at_least: 1,
    }
}

fn unit(content: &str, state: OwnUnitState) -> OwnUnit {
    OwnUnit {
        content: content.into(),
        state,
    }
}

fn shown(
    engine: &mut Engine,
    defs: &[HintDef],
    fallback: Option<&str>,
    facts: &Facts,
    now: f64,
) -> Option<String> {
    engine.update(defs, fallback, facts, now).map(|shown| {
        shown
            .id
            .clone()
            .unwrap_or_else(|| format!("fallback:{}", shown.text))
    })
}

fn started() -> Facts {
    Facts {
        match_started: true,
        ..Default::default()
    }
}

/// A step shows from its start until the player did the thing, and then it never comes back.
#[test]
fn a_step_shows_until_its_done_condition_holds_and_stays_done() {
    let defs = [step(
        "build",
        C::MatchStarted,
        has("g:barracks", OwnUnitState::Any),
    )];
    let mut engine = Engine::default();
    assert_eq!(
        shown(&mut engine, &defs, None, &Facts::default(), 0.0),
        None,
        "the match has not started"
    );
    let mut facts = started();
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 1.0).as_deref(),
        Some("build")
    );
    facts.own_units.push(unit("g:barracks", OwnUnitState::Site));
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 2.0),
        None,
        "done: the line goes away"
    );
    // The site is destroyed: the step stays done.
    facts.own_units.clear();
    assert_eq!(shown(&mut engine, &defs, None, &facts, 3.0), None);
    assert!(engine.is_done("build"));
}

/// The steps go in order: a later step starts when an earlier one is done, in the same update. A
/// step whose done condition already holds does not show.
#[test]
fn steps_follow_each_other_and_a_step_that_is_already_done_never_shows() {
    let defs = [
        step(
            "a",
            C::MatchStarted,
            has("g:worker", OwnUnitState::Complete),
        ),
        step(
            "b",
            C::HintDone("a".into()),
            has("g:barracks", OwnUnitState::Any),
        ),
        step(
            "c",
            C::HintDone("b".into()),
            has("g:castle", OwnUnitState::Complete),
        ),
    ];
    let mut engine = Engine::default();
    let mut facts = started();
    // The castle exists from the start: step c is done at once.
    facts
        .own_units
        .push(unit("g:castle", OwnUnitState::Complete));
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 0.0).as_deref(),
        Some("a")
    );
    facts
        .own_units
        .push(unit("g:worker", OwnUnitState::Complete));
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 1.0).as_deref(),
        Some("b")
    );
    facts
        .own_units
        .push(unit("g:barracks", OwnUnitState::Pending));
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 2.0),
        None,
        "c was done from the start"
    );
    assert!(engine.is_done("c"));
}

/// A situation hint shows before a step while its start holds and its done does not.
#[test]
fn a_situation_shows_over_a_step_and_goes_away_when_its_done_holds() {
    let defs = [
        step("a", C::MatchStarted, has("g:barracks", OwnUnitState::Any)),
        situation(
            "low_power",
            C::SupplyShort("g:power".into()),
            C::Not(Box::new(C::SupplyShort("g:power".into()))),
        ),
    ];
    let mut engine = Engine::default();
    let mut facts = started();
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 0.0).as_deref(),
        Some("a")
    );
    facts.supply_short.insert("g:power".into());
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 1.0).as_deref(),
        Some("low_power")
    );
    facts.supply_short.clear();
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 2.0).as_deref(),
        Some("a")
    );
}

/// The fallback line shows when a step is not done and no hint starts; it ends with the last step.
#[test]
fn the_fallback_line_shows_only_while_a_step_is_not_done() {
    let defs = [step(
        "late",
        C::HintDone("never".into()),
        has("g:tower", OwnUnitState::Any),
    )];
    let mut engine = Engine::default();
    let mut facts = started();
    assert_eq!(
        shown(&mut engine, &defs, Some("Keep going."), &facts, 0.0).as_deref(),
        Some("fallback:Keep going.")
    );
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 1.0),
        None,
        "no fallback text, no line"
    );
    facts
        .own_units
        .push(unit("g:tower", OwnUnitState::Complete));
    assert_eq!(
        shown(&mut engine, &defs, Some("Keep going."), &facts, 2.0),
        None
    );
}

/// `HintShownFor`, `StepCurrent`, `Selected`, `OwnJob`, `JobOnHold`, `OrderAccepted` and `OwnRally`.
#[test]
fn the_other_conditions_read_their_facts() {
    let mut engine = Engine::default();
    let defs = [
        step(
            "a",
            C::MatchStarted,
            C::OwnRally {
                unit: "g:castle".into(),
            },
        ),
        situation(
            "select_castle",
            C::All(vec![
                C::StepCurrent("a".into()),
                C::Not(Box::new(C::Selected {
                    units: vec!["g:castle".into()],
                })),
            ]),
            C::Selected {
                units: vec!["g:castle".into()],
            },
        ),
        situation(
            "hold",
            C::JobOnHold { secs: 10.0 },
            C::Not(Box::new(C::JobOnHold { secs: 10.0 })),
        ),
        situation(
            "long",
            C::HintShownFor {
                id: "a".into(),
                secs: 5.0,
            },
            C::OrderAccepted {
                order: "g:gather".into(),
                target: HintTarget::Unit,
            },
        ),
    ];
    let mut facts = started();
    // StepCurrent(a) holds and the castle is not selected: the situation shows over the step.
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 0.0).as_deref(),
        Some("select_castle")
    );
    facts.selected.insert("g:castle".into());
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 1.0).as_deref(),
        Some("a")
    );
    // Step a stays on the screen 6 s: HintShownFor(a, 5) starts the situation "long".
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 7.0).as_deref(),
        Some("long")
    );
    // A gather order with a point target does not end it; one with a unit target does.
    facts.orders.push(("g:gather".into(), HintTarget::Point));
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 8.0).as_deref(),
        Some("long")
    );
    facts.orders.push(("g:gather".into(), HintTarget::Unit));
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 9.0).as_deref(),
        Some("a")
    );
    // A job on hold for 12 s.
    facts.jobs.push(Job {
        production: "g:train".into(),
        held_secs: Some(12.0),
    });
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 10.0).as_deref(),
        Some("hold")
    );
    // The rally ends step a.
    facts.jobs.clear();
    facts.rallies.insert("g:castle".into());
    assert_eq!(shown(&mut engine, &defs, None, &facts, 11.0), None);
}

/// API 0.2.27 (G14): a hint for one faction. Red when `SlotOption` is ignored (the hint of the
/// other faction would show) or when it reads the wrong key.
#[test]
fn a_hint_for_one_lobby_choice_shows_only_to_that_choice() {
    let defs = [
        situation(
            "machines_only",
            C::SlotOption {
                option: "faction".into(),
                is: "machines".into(),
            },
            C::Not(Box::new(C::MatchStarted)),
        ),
        situation(
            "humans_only",
            C::SlotOption {
                option: "faction".into(),
                is: "humans".into(),
            },
            C::Not(Box::new(C::MatchStarted)),
        ),
    ];
    let mut facts = started();
    facts.slot_options = vec![("faction".into(), "machines".into())];
    let mut engine = Engine::default();
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 0.0).as_deref(),
        Some("machines_only")
    );
    facts.slot_options = vec![("faction".into(), "humans".into())];
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 1.0).as_deref(),
        Some("humans_only")
    );
    facts.slot_options = vec![];
    assert_eq!(
        shown(&mut engine, &defs, None, &facts, 2.0),
        None,
        "no choice, no hint"
    );
}
