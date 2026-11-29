//! Task `UI-HINT`: the hint engine (design 7.8). It is pure: it reads `Facts` (what the player has
//! done and what the replica shows) and the `HintDef` list of the interface, and it says which hint
//! line shows. It never reads a widget, a window or the clock; the caller gives the time.
//!
//! The client runs `Engine::update` once for each frame from the widget tree (the interface and
//! the replica are there), so the `Core` hooks below stay empty. This differs from design 7.8,
//! which has the core evaluate the hints: the core has no interface. An agent still reads the hint
//! state headless, because `Engine` and `Facts` are plain data.
//!
//! Rule of design 7.8, in each update: the first situation hint whose start holds and whose done
//! does not hold; else the first step that is not done and whose start holds; else the fallback
//! line when a step is not done; else no line. A step is done in the first update in which its done
//! condition holds, and stays done. A situation is not latched.

use super::{Core, Effect, InputEvent, Viewport, WorldView};
use std::collections::{BTreeMap, BTreeSet};
use turts_mod_api::{HintCondition, HintDef, HintKind, HintTarget, OwnUnitState};

/// The hint state of the core. Empty until `UI-HINT`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {}

/// An input of the hint engine. Empty until `UI-HINT`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Input {}

/// An effect of the hint engine (the hint to show). Empty until `UI-HINT`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Output {}

/// One own unit of the facts: its content id and where it is in its life. The state is `Pending`
/// (a construction order that the server holds or accepted, with no site yet), `Site` or
/// `Complete`; it is never `Any`.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnUnit {
    pub content: String,
    pub state: OwnUnitState,
}

/// An own job (a queued unit, a held construction order or a site).
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub production: String,
    /// Seconds since the job was put on hold; `None` when it is not on hold (erratum E21).
    pub held_secs: Option<f64>,
}

/// The world data of the hint conditions. The client builds it from the replica and the selection.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub match_started: bool,
    pub own_units: Vec<OwnUnit>,
    pub jobs: Vec<Job>,
    /// The content ids of the own units that have a rally.
    pub rallies: BTreeSet<String>,
    /// The orders that an own unit holds now (current or queued): the order id, and `Point` or
    /// `Unit` for its target.
    pub orders: Vec<(String, HintTarget)>,
    pub supply_short: BTreeSet<String>,
    /// The content ids of the selected own units.
    pub selected: BTreeSet<String>,
    /// API 0.2.27 (G14): the lobby choices of the own slot, as (option key, choice key) pairs.
    pub slot_options: Vec<(String, String)>,
}

/// The hint that shows. `id` is `None` for the fallback line.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub id: Option<String>,
    pub text: String,
}

/// The state that lasts from update to update: the steps that are done, and how long each hint has
/// been on the screen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Engine {
    done: BTreeSet<String>,
    shown_secs: BTreeMap<String, f64>,
    last_secs: Option<f64>,
    shown: Option<Shown>,
}

impl Engine {
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    pub fn is_done(&self, id: &str) -> bool {
        self.done.contains(id)
    }

    /// Run one update at `now_secs` and return the hint that shows.
    pub fn update(
        &mut self,
        defs: &[HintDef],
        fallback: Option<&str>,
        facts: &Facts,
        now_secs: f64,
    ) -> Option<&Shown> {
        let step = (now_secs - self.last_secs.unwrap_or(now_secs)).max(0.0);
        self.last_secs = Some(now_secs);
        if let Some(id) = self.shown.as_ref().and_then(|shown| shown.id.clone()) {
            *self.shown_secs.entry(id).or_default() += step;
        }
        // A step is done in the first update in which its done condition holds. Two passes let a
        // step that names an earlier step (`HintDone`) settle in the same update.
        for _ in 0..2 {
            for def in defs.iter().filter(|def| def.kind == HintKind::Step) {
                if !self.done.contains(&def.id) && self.holds(&def.done, defs, facts, None, 0) {
                    self.done.insert(def.id.clone());
                }
            }
        }
        let current = defs
            .iter()
            .filter(|def| def.kind == HintKind::Step && !self.done.contains(&def.id))
            .find(|def| self.holds(&def.starts, defs, facts, None, 0))
            .map(|def| def.id.as_str());
        let situation = defs.iter().find(|def| {
            def.kind == HintKind::Situation
                && self.holds(&def.starts, defs, facts, current, 0)
                && !self.holds(&def.done, defs, facts, current, 0)
        });
        let shown = situation
            .or_else(|| defs.iter().find(|def| Some(def.id.as_str()) == current))
            .map(|def| Shown {
                id: Some(def.id.clone()),
                text: def.text.clone(),
            })
            .or_else(|| {
                let step_left = defs
                    .iter()
                    .any(|def| def.kind == HintKind::Step && !self.done.contains(&def.id));
                fallback.filter(|_| step_left).map(|text| Shown {
                    id: None,
                    text: text.to_owned(),
                })
            });
        self.shown = shown;
        self.shown.as_ref()
    }

    fn holds(
        &self,
        condition: &HintCondition,
        defs: &[HintDef],
        facts: &Facts,
        current: Option<&str>,
        depth: u8,
    ) -> bool {
        // A chain of `HintDone` through situations is short in a real list; the guard stops a loop.
        if depth > 8 {
            return false;
        }
        let again =
            |condition: &HintCondition| self.holds(condition, defs, facts, current, depth + 1);
        match condition {
            HintCondition::MatchStarted => facts.match_started,
            HintCondition::OwnUnits {
                units,
                state,
                at_least,
            } => {
                facts
                    .own_units
                    .iter()
                    .filter(|unit| {
                        units.contains(&unit.content)
                            && (*state == OwnUnitState::Any || unit.state == *state)
                    })
                    .count()
                    >= usize::from(*at_least)
            }
            HintCondition::OwnJob { production } => {
                facts.jobs.iter().any(|job| job.production == *production)
            }
            HintCondition::OwnRally { unit } => facts.rallies.contains(unit),
            HintCondition::OrderAccepted { order, target } => {
                facts.orders.iter().any(|(held, held_target)| {
                    held == order && (*target == HintTarget::Any || held_target == target)
                })
            }
            HintCondition::SupplyShort(resource) => facts.supply_short.contains(resource),
            HintCondition::JobOnHold { secs } => facts
                .jobs
                .iter()
                .any(|job| job.held_secs.is_some_and(|held| held >= f64::from(*secs))),
            HintCondition::HintDone(id) => {
                self.done.contains(id)
                    || defs
                        .iter()
                        .find(|def| def.id == *id && def.kind == HintKind::Situation)
                        .is_some_and(|def| again(&def.done))
            }
            HintCondition::HintShownFor { id, secs } => self
                .shown_secs
                .get(id)
                .is_some_and(|shown| *shown >= f64::from(*secs)),
            HintCondition::Selected { units } => {
                units.iter().any(|content| facts.selected.contains(content))
            }
            HintCondition::StepCurrent(id) => current == Some(id.as_str()),
            HintCondition::SlotOption { option, is } => facts
                .slot_options
                .iter()
                .any(|(key, choice)| key == option && choice == is),
            HintCondition::All(list) => list.iter().all(again),
            HintCondition::Any(list) => list.iter().any(again),
            HintCondition::Not(inner) => !again(inner),
        }
    }
}

impl Core {
    /// Read-only observation seam for the hint state.
    pub fn hint_state(&self) -> &State {
        &self.hints
    }
}

/// The handler of `InputEvent::Hint`. Stub: no effect, no state change.
pub fn on_input(
    _core: &mut Core,
    _input: &Input,
    _world: &dyn WorldView,
    _view: &Viewport,
    _now_ms: u64,
    _effects: &mut Vec<Effect>,
) {
}

/// The hint hook of `Core::step`. Stub: no effect, no state change.
pub fn update(
    _core: &mut Core,
    _events: &[InputEvent],
    _world: &dyn WorldView,
    _view: &Viewport,
    _now_ms: u64,
    _effects: &mut Vec<Effect>,
) {
}
