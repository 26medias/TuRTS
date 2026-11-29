//! The `game` value that a script receives (design 5, 6, 7, 10). Its methods are the queries and
//! the operations. A query reads the host; an operation goes into the buffer of the call. The
//! script never holds the world: the host is reachable only while a call runs.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rune::runtime::{VmError, VmResult};
use rune::{Any, Module, Value};

use crate::data::{
    AreaShape, ObjectiveState, Operation, OrderTarget, Outcome, ints_of, parse_area, parse_filter,
    parse_shape, parse_target, point_of,
};
use crate::host::{GameHost, QueryError};
use crate::limits::{MAX_EXAMINED, MAX_OPERATIONS, MAX_QUERIES, MAX_ROWS, PAGE_ROWS};
use crate::rng::Rng;

/// An operation that the call could not keep (design 14.2). The host turns it into the event
/// `operation_refused` of the next batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// The place of the operation among the operations that the script tried in this call.
    pub index: i64,
    pub reason: &'static str,
}

/// What one call made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallOutput {
    pub operations: Vec<Operation>,
    pub refused: Vec<Refusal>,
}

/// The counters and buffers of the call that runs now.
pub(crate) struct CallState {
    pub operations: Vec<Operation>,
    pub refused: Vec<Refusal>,
    attempted: i64,
    queries: u32,
    examined: u32,
    rows: u32,
    pub rng: Rng,
}

impl CallState {
    fn new(seed: u64) -> Self {
        CallState {
            operations: Vec::new(),
            refused: Vec::new(),
            attempted: 0,
            queries: 0,
            examined: 0,
            rows: 0,
            rng: Rng::new(seed),
        }
    }
}

/// The part of a call that the host functions share.
pub(crate) struct Ctx {
    /// The host of the call that runs now. Set by `HostScope`, cleared when it drops.
    host: Cell<Option<*const (dyn GameHost + 'static)>>,
    pub state: RefCell<CallState>,
}

impl Ctx {
    pub fn new(seed: u64) -> Rc<Self> {
        Rc::new(Ctx {
            host: Cell::new(None),
            state: RefCell::new(CallState::new(seed)),
        })
    }

    /// Start a call: clear the buffers and the counters (the random source goes on).
    pub fn begin(&self) {
        let mut state = self.state.borrow_mut();
        state.operations.clear();
        state.refused.clear();
        state.attempted = 0;
        state.queries = 0;
        state.examined = 0;
        state.rows = 0;
    }

    /// Make the host reachable until the guard drops.
    pub fn enter<'h>(self: &'h Rc<Self>, host: &'h dyn GameHost) -> HostScope<'h> {
        let pointer: *const (dyn GameHost + 'h) = host;
        // SAFETY: only the lifetime changes. The pointer is read only while the guard lives
        // (`Ctx::host` returns it only to a call that runs inside `HostScope`), and the guard
        // clears it on drop, also when the call panics. `Ctx` is `!Send`, so no other thread
        // reads it. `host` outlives the guard because both have the lifetime `'h`.
        let pointer: *const (dyn GameHost + 'static) = unsafe { std::mem::transmute(pointer) };
        self.host.set(Some(pointer));
        HostScope { ctx: self }
    }

    fn with_host<R>(&self, f: impl FnOnce(&dyn GameHost) -> R) -> Option<R> {
        let pointer = self.host.get()?;
        // SAFETY: see `enter`. The pointer is set only inside a `HostScope`, which borrows the host.
        Some(f(unsafe { &*pointer }))
    }
}

/// Clears the host pointer when the call ends.
pub(crate) struct HostScope<'h> {
    ctx: &'h Ctx,
}

impl Drop for HostScope<'_> {
    fn drop(&mut self) {
        self.ctx.host.set(None);
    }
}

/// The `game` value of the script.
#[derive(Any, Clone)]
#[rune(item = ::game)]
pub struct Game {
    pub(crate) ctx: Rc<Ctx>,
}

fn fail<T>(method: &str, message: impl std::fmt::Display) -> VmResult<T> {
    VmResult::Err(VmError::panic(format!("game.{method}: {message}")))
}

/// Parse an argument, or end the call with a runtime error that names the method.
macro_rules! arg {
    ($method:literal, $name:literal, $parsed:expr) => {
        match $parsed {
            Ok(value) => value,
            Err(message) => return fail($method, format!("`{}`: {}", $name, message)),
        }
    };
}

type Answer = Result<Value, String>;

impl Game {
    // ---- queries -------------------------------------------------------------------------

    fn tick(&self) -> i64 {
        self.ctx.with_host(|host| host.tick()).unwrap_or(-1)
    }

    fn seconds(&self) -> f64 {
        self.ctx.with_host(|host| host.seconds()).unwrap_or(-1.0)
    }

    /// `random(n)`: a number in `0..n` from the seeded generator.
    fn random(&self, n: i64) -> i64 {
        self.ctx.state.borrow_mut().rng.below(n)
    }

    /// Count a query. `Err` when the call has used its 64 queries.
    fn begin_query(&self) -> Result<(), QueryError> {
        let mut state = self.ctx.state.borrow_mut();
        if state.queries >= MAX_QUERIES {
            return Err(QueryError::OverBudget);
        }
        state.queries += 1;
        Ok(())
    }

    fn answer(&self, result: Result<Value, QueryError>) -> Answer {
        result.map_err(|error| error.reason().to_string())
    }

    fn slots(&self) -> VmResult<Answer> {
        let result = self.begin_query().and_then(|()| {
            let slots = self
                .ctx
                .with_host(|host| host.slots())
                .ok_or(QueryError::Unknown("no_host"))?;
            let mut rows = Vec::with_capacity(slots.len());
            for slot in &slots {
                rows.push(slot.to_value().map_err(|_| QueryError::OverBudget)?);
            }
            rune::to_value(rows).map_err(|_| QueryError::OverBudget)
        });
        VmResult::Ok(self.answer(result))
    }

    fn balance(&self, slot: i64, resource: String) -> VmResult<Result<i64, String>> {
        let result = self.begin_query().and_then(|()| {
            self.ctx
                .with_host(|host| host.balance(slot, &resource))
                .unwrap_or(Err(QueryError::Unknown("no_host")))
        });
        VmResult::Ok(result.map_err(|error| error.reason().to_string()))
    }

    /// `count_units(owner, type, area)`: `-1`, `""` and `""` mean any. The area is a
    /// registered id or a shape.
    fn count_units(
        &self,
        owner: i64,
        unit_type: String,
        area: Value,
    ) -> VmResult<Result<i64, String>> {
        let mut filter = crate::data::UnitFilter {
            owner,
            r#type: unit_type,
            ..Default::default()
        };
        let is_any = area.borrow_string_ref().is_ok_and(|text| text.is_empty());
        if !is_any {
            filter.area = Some(arg!("count_units", "area", parse_area(&area)));
        }
        let result = self.begin_query().and_then(|()| {
            let allowance = {
                let state = self.ctx.state.borrow();
                MAX_EXAMINED.saturating_sub(state.examined)
            };
            let answer = self
                .ctx
                .with_host(|host| host.count_units(&filter, allowance))
                .unwrap_or(Err(QueryError::Unknown("no_host")))?;
            let mut state = self.ctx.state.borrow_mut();
            state.examined = state.examined.saturating_add(answer.examined);
            Ok(answer.count)
        });
        VmResult::Ok(result.map_err(|error| error.reason().to_string()))
    }

    /// `units(filter, page)`: one page (0-based) of at most 64 rows.
    fn units(&self, filter: Value, page: i64) -> VmResult<Answer> {
        let filter = arg!("units", "filter", parse_filter(&filter));
        if page < 0 {
            return fail("units", "`page`: the page number is 0 or more");
        }
        let result = self.begin_query().and_then(|()| {
            let (max_rows, allowance) = {
                let state = self.ctx.state.borrow();
                (
                    PAGE_ROWS.min(MAX_ROWS.saturating_sub(state.rows) as usize),
                    MAX_EXAMINED.saturating_sub(state.examined),
                )
            };
            if max_rows == 0 {
                return Err(QueryError::OverBudget);
            }
            let mut found = self
                .ctx
                .with_host(|host| host.units(&filter, page as u32, max_rows, allowance))
                .unwrap_or(Err(QueryError::Unknown("no_host")))?;
            found.rows.truncate(max_rows);
            {
                let mut state = self.ctx.state.borrow_mut();
                state.examined = state.examined.saturating_add(found.examined);
                state.rows += found.rows.len() as u32;
            }
            let mut rows = Vec::with_capacity(found.rows.len());
            for row in &found.rows {
                rows.push(row.to_value().map_err(|_| QueryError::OverBudget)?);
            }
            rune::to_value(rows).map_err(|_| QueryError::OverBudget)
        });
        VmResult::Ok(self.answer(result))
    }

    fn unit(&self, id: i64) -> VmResult<Answer> {
        let result = self.begin_query().and_then(|()| {
            let info = self
                .ctx
                .with_host(|host| host.unit(id))
                .unwrap_or(Err(QueryError::Unknown("no_host")))?;
            info.to_value().map_err(|_| QueryError::OverBudget)
        });
        VmResult::Ok(self.answer(result))
    }

    fn node(&self, id: i64) -> VmResult<Answer> {
        let result = self.begin_query().and_then(|()| {
            let info = self
                .ctx
                .with_host(|host| host.node(id))
                .unwrap_or(Err(QueryError::Unknown("no_host")))?;
            info.to_value().map_err(|_| QueryError::OverBudget)
        });
        VmResult::Ok(self.answer(result))
    }

    // ---- operations ----------------------------------------------------------------------

    /// Keep an operation, or refuse it with `over_cap` when the call already has 256.
    fn push(&self, operation: Operation) {
        let mut state = self.ctx.state.borrow_mut();
        let index = state.attempted;
        state.attempted += 1;
        if state.operations.len() >= MAX_OPERATIONS {
            if state.refused.len() < MAX_OPERATIONS {
                state.refused.push(Refusal {
                    index,
                    reason: "over_cap",
                });
            }
        } else {
            state.operations.push(operation);
        }
    }

    fn spawn_unit(&self, unit_type: String, owner: i64, pos: Value) -> VmResult<()> {
        let unit_type = arg!("spawn_unit", "type", bounded(unit_type));
        let pos = arg!("spawn_unit", "pos", point_of(&pos));
        self.push(Operation::SpawnUnit {
            r#type: unit_type,
            owner,
            pos,
        });
        VmResult::Ok(())
    }

    fn remove_unit(&self, unit: i64) {
        self.push(Operation::RemoveUnit { unit });
    }

    fn damage(&self, unit: i64, amount: i64) {
        self.push(Operation::Damage { unit, amount });
    }

    fn heal(&self, unit: i64, amount: i64) {
        self.push(Operation::Heal { unit, amount });
    }

    fn add_balance(&self, slot: i64, resource: String, amount: i64) -> VmResult<()> {
        let resource = arg!("add_balance", "resource", bounded(resource));
        self.push(Operation::AddBalance {
            slot,
            resource,
            amount,
        });
        VmResult::Ok(())
    }

    fn set_outcome(&self, slot: i64, outcome: String, reason: String) -> VmResult<()> {
        let outcome = match Outcome::parse(&outcome) {
            Some(o @ (Outcome::Victory | Outcome::Defeat)) => o,
            _ => return fail("set_outcome", "`outcome` is \"victory\" or \"defeat\""),
        };
        let reason = arg!("set_outcome", "reason", bounded(reason));
        self.push(Operation::SetOutcome {
            slot,
            outcome,
            reason,
        });
        VmResult::Ok(())
    }

    fn order(&self, units: Value, order: String, target: Value) -> VmResult<()> {
        let units = arg!("order", "units", ints_of(&units));
        let order = arg!("order", "order", bounded(order));
        let target = arg!("order", "target", parse_target(&target));
        self.push(Operation::Order {
            units,
            order,
            target,
        });
        VmResult::Ok(())
    }

    fn message(&self, slots: Value, text: String, seconds: i64) -> VmResult<()> {
        let slots = arg!("message", "slots", ints_of(&slots));
        let text = arg!("message", "text", bounded(text));
        self.push(Operation::Message {
            slots,
            text,
            seconds,
        });
        VmResult::Ok(())
    }

    fn set_objective(&self, slots: Value, id: String, text: String, state: String) -> VmResult<()> {
        let slots = arg!("set_objective", "slots", ints_of(&slots));
        let id = arg!("set_objective", "id", bounded(id));
        let text = arg!("set_objective", "text", bounded(text));
        let Some(state) = ObjectiveState::parse(&state) else {
            return fail(
                "set_objective",
                "`state` is \"active\", \"done\" or \"failed\"",
            );
        };
        self.push(Operation::SetObjective {
            slots,
            id,
            text,
            state,
        });
        VmResult::Ok(())
    }

    fn set_timer(&self, id: String, ticks: i64, repeat: bool) -> VmResult<()> {
        let id = arg!("set_timer", "id", bounded(id));
        self.push(Operation::SetTimer { id, ticks, repeat });
        VmResult::Ok(())
    }

    fn cancel_timer(&self, id: String) -> VmResult<()> {
        let id = arg!("cancel_timer", "id", bounded(id));
        self.push(Operation::CancelTimer { id });
        VmResult::Ok(())
    }

    fn register_area(&self, id: String, shape: Value) -> VmResult<()> {
        let id = arg!("register_area", "id", bounded(id));
        let shape: AreaShape = arg!("register_area", "shape", parse_shape(&shape));
        self.push(Operation::RegisterArea { id, shape });
        VmResult::Ok(())
    }

    fn remove_area(&self, id: String) -> VmResult<()> {
        let id = arg!("remove_area", "id", bounded(id));
        self.push(Operation::RemoveArea { id });
        VmResult::Ok(())
    }

    fn change_owner(&self, units: Value, slot: i64) -> VmResult<()> {
        let units = arg!("change_owner", "units", ints_of(&units));
        self.push(Operation::ChangeOwner { units, slot });
        VmResult::Ok(())
    }

    fn damage_area(&self, area: Value, amount: i64) -> VmResult<()> {
        let area = arg!("damage_area", "area", parse_area(&area));
        self.push(Operation::DamageArea { area, amount });
        VmResult::Ok(())
    }

    fn remove_units(&self, filter: Value) -> VmResult<()> {
        let filter = arg!("remove_units", "filter", parse_filter(&filter));
        self.push(Operation::RemoveUnits { filter });
        VmResult::Ok(())
    }

    fn order_units(&self, filter: Value, order: String, target: Value) -> VmResult<()> {
        let filter = arg!("order_units", "filter", parse_filter(&filter));
        let order = arg!("order_units", "order", bounded(order));
        let target: OrderTarget = arg!("order_units", "target", parse_target(&target));
        self.push(Operation::OrderUnits {
            filter,
            order,
            target,
        });
        VmResult::Ok(())
    }

    fn end_match(&self, winning_team: i64) {
        self.push(Operation::EndMatch {
            winning_team,
            reason: String::new(),
        });
    }

    /// `end_match_reason(team, key)`: as `end_match`, with the reason key of the result screen.
    fn end_match_reason(&self, winning_team: i64, reason: String) -> VmResult<()> {
        let reason = arg!("end_match_reason", "reason", bounded(reason));
        self.push(Operation::EndMatch {
            winning_team,
            reason,
        });
        VmResult::Ok(())
    }

    fn end_match_draw(&self) {
        self.push(Operation::EndMatchDraw);
    }
}

/// A text that a host function keeps: bounded (design 14.2).
fn bounded(text: String) -> Result<String, String> {
    if text.len() > crate::limits::MAX_TEXT_BYTES {
        return Err(format!(
            "a text is {} bytes; the limit is {}",
            text.len(),
            crate::limits::MAX_TEXT_BYTES
        ));
    }
    Ok(text)
}

/// The names of the methods of `game`, for the error of a method that does not exist.
pub(crate) const METHODS: &[&str] = &[
    "tick",
    "seconds",
    "random",
    "slots",
    "balance",
    "count_units",
    "units",
    "unit",
    "node",
    "spawn_unit",
    "remove_unit",
    "damage",
    "heal",
    "add_balance",
    "set_outcome",
    "order",
    "message",
    "set_objective",
    "set_timer",
    "cancel_timer",
    "register_area",
    "remove_area",
    "change_owner",
    "damage_area",
    "remove_units",
    "order_units",
    "end_match",
    "end_match_reason",
    "end_match_draw",
];

/// The Rune module that holds the `Game` type and its methods.
pub(crate) fn module() -> Result<Module, rune::ContextError> {
    let mut m = Module::new();
    m.ty::<Game>()?;
    m.associated_function("tick", Game::tick)?;
    m.associated_function("seconds", Game::seconds)?;
    m.associated_function("random", Game::random)?;
    m.associated_function("slots", Game::slots)?;
    m.associated_function("balance", Game::balance)?;
    m.associated_function("count_units", Game::count_units)?;
    m.associated_function("units", Game::units)?;
    m.associated_function("unit", Game::unit)?;
    m.associated_function("node", Game::node)?;
    m.associated_function("spawn_unit", Game::spawn_unit)?;
    m.associated_function("remove_unit", Game::remove_unit)?;
    m.associated_function("damage", Game::damage)?;
    m.associated_function("heal", Game::heal)?;
    m.associated_function("add_balance", Game::add_balance)?;
    m.associated_function("set_outcome", Game::set_outcome)?;
    m.associated_function("order", Game::order)?;
    m.associated_function("message", Game::message)?;
    m.associated_function("set_objective", Game::set_objective)?;
    m.associated_function("set_timer", Game::set_timer)?;
    m.associated_function("cancel_timer", Game::cancel_timer)?;
    m.associated_function("register_area", Game::register_area)?;
    m.associated_function("remove_area", Game::remove_area)?;
    m.associated_function("change_owner", Game::change_owner)?;
    m.associated_function("damage_area", Game::damage_area)?;
    m.associated_function("remove_units", Game::remove_units)?;
    m.associated_function("order_units", Game::order_units)?;
    m.associated_function("end_match", Game::end_match)?;
    m.associated_function("end_match_reason", Game::end_match_reason)?;
    m.associated_function("end_match_draw", Game::end_match_draw)?;
    Ok(m)
}
