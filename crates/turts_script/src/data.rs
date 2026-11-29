//! Plain data that crosses the script boundary (design 5, 6, 7, 14.3 to 14.5).
//!
//! Each type has one conversion to a Rune value, and the operations have the way back. The field
//! names are the names of the design tables. A missing id or slot is `-1`; no unit value `()`
//! crosses the boundary (design 14.2). Content ids are strings (`pack:local`). A position is
//! `[x, y]`.

use rune::alloc::borrow::TryToOwned;
use rune::runtime::{Object, RuntimeError, Value};

use crate::limits::{MAX_LIST, MAX_TEXT_BYTES};

/// The outcome of a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Undecided,
    Victory,
    Defeat,
    Draw,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Undecided => "undecided",
            Outcome::Victory => "victory",
            Outcome::Defeat => "defeat",
            Outcome::Draw => "draw",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "undecided" => Outcome::Undecided,
            "victory" => Outcome::Victory,
            "defeat" => Outcome::Defeat,
            "draw" => Outcome::Draw,
            _ => return None,
        })
    }
}

/// The state of an objective line (design 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectiveState {
    Active,
    Done,
    Failed,
}

impl ObjectiveState {
    pub fn as_str(self) -> &'static str {
        match self {
            ObjectiveState::Active => "active",
            ObjectiveState::Done => "done",
            ObjectiveState::Failed => "failed",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "active" => ObjectiveState::Active,
            "done" => ObjectiveState::Done,
            "failed" => ObjectiveState::Failed,
            _ => return None,
        })
    }
}

/// Who plays a slot (design 14.4, `slots()`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Controller {
    Human,
    Computer,
    Empty,
}

impl Controller {
    pub fn as_str(self) -> &'static str {
        match self {
            Controller::Human => "human",
            Controller::Computer => "computer",
            Controller::Empty => "empty",
        }
    }
}

/// An area that the engine tests in Rust (design 6). Circle: centre and radius. Rect: the corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AreaShape {
    Circle {
        x: f64,
        y: f64,
        radius: f64,
    },
    Rect {
        min_x: f64,
        min_y: f64,
        max_x: f64,
        max_y: f64,
    },
}

/// An area in a filter or an operation: a registered id, or a shape.
#[derive(Clone, Debug, PartialEq)]
pub enum AreaRef {
    Id(String),
    Shape(AreaShape),
}

/// Which units a query or an operation means (design 6, 14.5). `-1` and `""` mean "any".
#[derive(Clone, Debug, PartialEq)]
pub struct UnitFilter {
    pub owner: i64,
    pub r#type: String,
    pub area: Option<AreaRef>,
}

impl Default for UnitFilter {
    fn default() -> Self {
        UnitFilter {
            owner: -1,
            r#type: String::new(),
            area: None,
        }
    }
}

/// The target of an order: nothing, a point, or a unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OrderTarget {
    None,
    Point([f64; 2]),
    Unit(i64),
}

/// An event for `on_events` (design 5, 14.3). All fields are plain.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    MatchStarted {
        tick: i64,
    },
    UnitSpawned {
        unit: i64,
        r#type: String,
        owner: i64,
    },
    UnitDestroyed {
        unit: i64,
        r#type: String,
        owner: i64,
        cause: String,
        killer_unit: i64,
        killer_slot: i64,
    },
    ProductionCompleted {
        producer: i64,
        recipe: String,
        output_unit: i64,
        owner: i64,
    },
    ConstructionCompleted {
        unit: i64,
        r#type: String,
        owner: i64,
    },
    ResearchCompleted {
        research: String,
        owner: i64,
    },
    NodeDepleted {
        node: i64,
        r#type: String,
    },
    OutcomeChanged {
        slot: i64,
        outcome: Outcome,
        reason: String,
    },
    Timer {
        id: String,
    },
    AreaEntered {
        area: String,
        unit: i64,
        r#type: String,
        owner: i64,
    },
    AreaLeft {
        area: String,
        unit: i64,
        r#type: String,
        owner: i64,
    },
    OperationRefused {
        index: i64,
        tick: i64,
        reason: String,
    },
}

impl Event {
    /// The `kind` text that the script sees.
    pub fn kind(&self) -> &'static str {
        match self {
            Event::MatchStarted { .. } => "match_started",
            Event::UnitSpawned { .. } => "unit_spawned",
            Event::UnitDestroyed { .. } => "unit_destroyed",
            Event::ProductionCompleted { .. } => "production_completed",
            Event::ConstructionCompleted { .. } => "construction_completed",
            Event::ResearchCompleted { .. } => "research_completed",
            Event::NodeDepleted { .. } => "node_depleted",
            Event::OutcomeChanged { .. } => "outcome_changed",
            Event::Timer { .. } => "timer",
            Event::AreaEntered { .. } => "area_entered",
            Event::AreaLeft { .. } => "area_left",
            Event::OperationRefused { .. } => "operation_refused",
        }
    }

    /// The place of the kind in the table of design 5: the batch is ordered by this number, then
    /// by ascending unit id (design 14.3). The order has no game meaning.
    pub fn category(&self) -> u8 {
        match self {
            Event::MatchStarted { .. } => 0,
            Event::UnitSpawned { .. } => 1,
            Event::UnitDestroyed { .. } => 2,
            Event::ProductionCompleted { .. } => 3,
            Event::ConstructionCompleted { .. } => 4,
            Event::ResearchCompleted { .. } => 5,
            Event::NodeDepleted { .. } => 6,
            Event::OutcomeChanged { .. } => 7,
            Event::Timer { .. } => 8,
            Event::AreaEntered { .. } => 9,
            Event::AreaLeft { .. } => 10,
            Event::OperationRefused { .. } => 11,
        }
    }

    /// The event as a Rune object: `#{ kind: "...", field: ... }`.
    pub fn to_value(&self) -> Result<Value, RuntimeError> {
        let mut o = Builder::new(self.kind())?;
        match self {
            Event::MatchStarted { tick } => o.int("tick", *tick)?,
            Event::UnitSpawned {
                unit,
                r#type,
                owner,
            } => o
                .int("unit", *unit)?
                .text("type", r#type)?
                .int("owner", *owner)?,
            Event::UnitDestroyed {
                unit,
                r#type,
                owner,
                cause,
                killer_unit,
                killer_slot,
            } => o
                .int("unit", *unit)?
                .text("type", r#type)?
                .int("owner", *owner)?
                .text("cause", cause)?
                .int("killer_unit", *killer_unit)?
                .int("killer_slot", *killer_slot)?,
            Event::ProductionCompleted {
                producer,
                recipe,
                output_unit,
                owner,
            } => o
                .int("producer", *producer)?
                .text("recipe", recipe)?
                .int("output_unit", *output_unit)?
                .int("owner", *owner)?,
            Event::ConstructionCompleted {
                unit,
                r#type,
                owner,
            } => o
                .int("unit", *unit)?
                .text("type", r#type)?
                .int("owner", *owner)?,
            Event::ResearchCompleted { research, owner } => {
                o.text("research", research)?.int("owner", *owner)?
            }
            Event::NodeDepleted { node, r#type } => o.int("node", *node)?.text("type", r#type)?,
            Event::OutcomeChanged {
                slot,
                outcome,
                reason,
            } => o
                .int("slot", *slot)?
                .text("outcome", outcome.as_str())?
                .text("reason", reason)?,
            Event::Timer { id } => o.text("id", id)?,
            Event::AreaEntered {
                area,
                unit,
                r#type,
                owner,
            }
            | Event::AreaLeft {
                area,
                unit,
                r#type,
                owner,
            } => o
                .text("area", area)?
                .int("unit", *unit)?
                .text("type", r#type)?
                .int("owner", *owner)?,
            Event::OperationRefused {
                index,
                tick,
                reason,
            } => o
                .int("index", *index)?
                .int("tick", *tick)?
                .text("reason", reason)?,
        };
        o.finish()
    }
}

/// One slot (design 14.4, `slots()`).
#[derive(Clone, Debug, PartialEq)]
pub struct SlotInfo {
    pub slot: i64,
    pub team: i64,
    pub outcome: Outcome,
    pub controller: Controller,
    /// API 0.2.27 (G1): the lobby choices of the slot, as (option key, choice key) pairs in the order
    /// of `match.ron`. Empty when the package declares no option.
    pub options: Vec<(String, String)>,
}

impl SlotInfo {
    pub fn to_value(&self) -> Result<Value, RuntimeError> {
        let mut o = Builder::empty()?;
        o.int("slot", self.slot)?
            .int("team", self.team)?
            .text("outcome", self.outcome.as_str())?
            .text("controller", self.controller.as_str())?;
        let mut options = Builder::empty()?;
        for (key, choice) in &self.options {
            options.text(key, choice)?;
        }
        o.put("options", options.finish()?)?;
        o.finish()
    }
}

/// One unit (design 6, `unit(id)` and the rows of `units`).
#[derive(Clone, Debug, PartialEq)]
pub struct UnitInfo {
    pub id: i64,
    pub r#type: String,
    pub owner: i64,
    pub position: [f64; 2],
    pub health: i64,
}

impl UnitInfo {
    pub fn to_value(&self) -> Result<Value, RuntimeError> {
        let mut o = Builder::empty()?;
        o.int("id", self.id)?
            .text("type", &self.r#type)?
            .int("owner", self.owner)?
            .point("position", self.position)?
            .int("health", self.health)?;
        o.finish()
    }
}

/// One resource node (design 6, `node(id)`).
#[derive(Clone, Debug, PartialEq)]
pub struct NodeInfo {
    pub id: i64,
    pub r#type: String,
    pub position: [f64; 2],
    pub remaining: i64,
}

impl NodeInfo {
    pub fn to_value(&self) -> Result<Value, RuntimeError> {
        let mut o = Builder::empty()?;
        o.int("id", self.id)?
            .text("type", &self.r#type)?
            .point("position", self.position)?
            .int("remaining", self.remaining)?;
        o.finish()
    }
}

/// A game operation (design 7, 14.5). The server step turns these into the simulation types.
#[derive(Clone, Debug, PartialEq)]
pub enum Operation {
    SpawnUnit {
        r#type: String,
        owner: i64,
        pos: [f64; 2],
    },
    RemoveUnit {
        unit: i64,
    },
    Damage {
        unit: i64,
        amount: i64,
    },
    Heal {
        unit: i64,
        amount: i64,
    },
    AddBalance {
        slot: i64,
        resource: String,
        amount: i64,
    },
    SetOutcome {
        slot: i64,
        outcome: Outcome,
        reason: String,
    },
    Order {
        units: Vec<i64>,
        order: String,
        target: OrderTarget,
    },
    Message {
        slots: Vec<i64>,
        text: String,
        seconds: i64,
    },
    SetObjective {
        slots: Vec<i64>,
        id: String,
        text: String,
        state: ObjectiveState,
    },
    SetTimer {
        id: String,
        ticks: i64,
        repeat: bool,
    },
    CancelTimer {
        id: String,
    },
    RegisterArea {
        id: String,
        shape: AreaShape,
    },
    RemoveArea {
        id: String,
    },
    ChangeOwner {
        units: Vec<i64>,
        slot: i64,
    },
    DamageArea {
        area: AreaRef,
        amount: i64,
    },
    RemoveUnits {
        filter: UnitFilter,
    },
    OrderUnits {
        filter: UnitFilter,
        order: String,
        target: OrderTarget,
    },
    EndMatch {
        winning_team: i64,
        /// The reason key of the outcomes. Empty: the default key `end_match`.
        reason: String,
    },
    EndMatchDraw,
}

impl Operation {
    /// The name of the host function of the script, and the `kind` of the Rune object form.
    pub fn name(&self) -> &'static str {
        match self {
            Operation::SpawnUnit { .. } => "spawn_unit",
            Operation::RemoveUnit { .. } => "remove_unit",
            Operation::Damage { .. } => "damage",
            Operation::Heal { .. } => "heal",
            Operation::AddBalance { .. } => "add_balance",
            Operation::SetOutcome { .. } => "set_outcome",
            Operation::Order { .. } => "order",
            Operation::Message { .. } => "message",
            Operation::SetObjective { .. } => "set_objective",
            Operation::SetTimer { .. } => "set_timer",
            Operation::CancelTimer { .. } => "cancel_timer",
            Operation::RegisterArea { .. } => "register_area",
            Operation::RemoveArea { .. } => "remove_area",
            Operation::ChangeOwner { .. } => "change_owner",
            Operation::DamageArea { .. } => "damage_area",
            Operation::RemoveUnits { .. } => "remove_units",
            Operation::OrderUnits { .. } => "order_units",
            Operation::EndMatch { .. } => "end_match",
            Operation::EndMatchDraw => "end_match_draw",
        }
    }

    /// The operation as a Rune object, `#{ kind: "spawn_unit", type: ..., owner: ..., pos: [x, y] }`.
    pub fn to_value(&self) -> Result<Value, RuntimeError> {
        let mut o = Builder::new(self.name())?;
        match self {
            Operation::SpawnUnit { r#type, owner, pos } => o
                .text("type", r#type)?
                .int("owner", *owner)?
                .point("pos", *pos)?,
            Operation::RemoveUnit { unit } => o.int("unit", *unit)?,
            Operation::Damage { unit, amount } | Operation::Heal { unit, amount } => {
                o.int("unit", *unit)?.int("amount", *amount)?
            }
            Operation::AddBalance {
                slot,
                resource,
                amount,
            } => o
                .int("slot", *slot)?
                .text("resource", resource)?
                .int("amount", *amount)?,
            Operation::SetOutcome {
                slot,
                outcome,
                reason,
            } => o
                .int("slot", *slot)?
                .text("outcome", outcome.as_str())?
                .text("reason", reason)?,
            Operation::Order {
                units,
                order,
                target,
            } => o
                .ints("units", units)?
                .text("order", order)?
                .target("target", *target)?,
            Operation::Message {
                slots,
                text,
                seconds,
            } => o
                .ints("slots", slots)?
                .text("text", text)?
                .int("seconds", *seconds)?,
            Operation::SetObjective {
                slots,
                id,
                text,
                state,
            } => o
                .ints("slots", slots)?
                .text("id", id)?
                .text("text", text)?
                .text("state", state.as_str())?,
            Operation::SetTimer { id, ticks, repeat } => o
                .text("id", id)?
                .int("ticks", *ticks)?
                .boolean("repeat", *repeat)?,
            Operation::CancelTimer { id } | Operation::RemoveArea { id } => o.text("id", id)?,
            Operation::RegisterArea { id, shape } => o.text("id", id)?.shape("shape", *shape)?,
            Operation::ChangeOwner { units, slot } => o.ints("units", units)?.int("slot", *slot)?,
            Operation::DamageArea { area, amount } => {
                o.area("area", area)?.int("amount", *amount)?
            }
            Operation::RemoveUnits { filter } => o.filter("filter", filter)?,
            Operation::OrderUnits {
                filter,
                order,
                target,
            } => o
                .filter("filter", filter)?
                .text("order", order)?
                .target("target", *target)?,
            Operation::EndMatch {
                winning_team,
                reason,
            } => o
                .int("winning_team", *winning_team)?
                .text("reason", reason)?,
            Operation::EndMatchDraw => &mut o,
        };
        o.finish()
    }

    /// The way back from the object form. The error text names the field.
    pub fn from_value(value: &Value) -> Result<Self, String> {
        let object = read_object(value)?;
        let kind = get_text(&object, "kind")?;
        Ok(match kind.as_str() {
            "spawn_unit" => Operation::SpawnUnit {
                r#type: get_text(&object, "type")?,
                owner: get_int(&object, "owner")?,
                pos: get_point(&object, "pos")?,
            },
            "remove_unit" => Operation::RemoveUnit {
                unit: get_int(&object, "unit")?,
            },
            "damage" => Operation::Damage {
                unit: get_int(&object, "unit")?,
                amount: get_int(&object, "amount")?,
            },
            "heal" => Operation::Heal {
                unit: get_int(&object, "unit")?,
                amount: get_int(&object, "amount")?,
            },
            "add_balance" => Operation::AddBalance {
                slot: get_int(&object, "slot")?,
                resource: get_text(&object, "resource")?,
                amount: get_int(&object, "amount")?,
            },
            "set_outcome" => Operation::SetOutcome {
                slot: get_int(&object, "slot")?,
                outcome: parse_outcome(&get_text(&object, "outcome")?)?,
                reason: get_text(&object, "reason")?,
            },
            "order" => Operation::Order {
                units: get_ints(&object, "units")?,
                order: get_text(&object, "order")?,
                target: parse_target(field(&object, "target")?)?,
            },
            "message" => Operation::Message {
                slots: get_ints(&object, "slots")?,
                text: get_text(&object, "text")?,
                seconds: get_int(&object, "seconds")?,
            },
            "set_objective" => Operation::SetObjective {
                slots: get_ints(&object, "slots")?,
                id: get_text(&object, "id")?,
                text: get_text(&object, "text")?,
                state: parse_objective_state(&get_text(&object, "state")?)?,
            },
            "set_timer" => Operation::SetTimer {
                id: get_text(&object, "id")?,
                ticks: get_int(&object, "ticks")?,
                repeat: get_bool(&object, "repeat")?,
            },
            "cancel_timer" => Operation::CancelTimer {
                id: get_text(&object, "id")?,
            },
            "register_area" => Operation::RegisterArea {
                id: get_text(&object, "id")?,
                shape: parse_shape(field(&object, "shape")?)?,
            },
            "remove_area" => Operation::RemoveArea {
                id: get_text(&object, "id")?,
            },
            "change_owner" => Operation::ChangeOwner {
                units: get_ints(&object, "units")?,
                slot: get_int(&object, "slot")?,
            },
            "damage_area" => Operation::DamageArea {
                area: parse_area(field(&object, "area")?)?,
                amount: get_int(&object, "amount")?,
            },
            "remove_units" => Operation::RemoveUnits {
                filter: parse_filter(field(&object, "filter")?)?,
            },
            "order_units" => Operation::OrderUnits {
                filter: parse_filter(field(&object, "filter")?)?,
                order: get_text(&object, "order")?,
                target: parse_target(field(&object, "target")?)?,
            },
            "end_match" => Operation::EndMatch {
                winning_team: get_int(&object, "winning_team")?,
                reason: if object.get("reason").is_some() {
                    get_text(&object, "reason")?
                } else {
                    String::new()
                },
            },
            "end_match_draw" => Operation::EndMatchDraw,
            other => return Err(format!("unknown operation kind `{other}`")),
        })
    }
}

// ---- building Rune objects ------------------------------------------------------------------

/// A Rune object under construction.
pub(crate) struct Builder {
    object: Object,
}

impl Builder {
    fn empty() -> Result<Self, RuntimeError> {
        Ok(Builder {
            object: Object::new(),
        })
    }

    fn new(kind: &str) -> Result<Self, RuntimeError> {
        let mut builder = Self::empty()?;
        builder.text("kind", kind)?;
        Ok(builder)
    }

    fn put(&mut self, key: &str, value: Value) -> Result<&mut Self, RuntimeError> {
        self.object.insert(key.try_to_owned()?, value)?;
        Ok(self)
    }

    fn int(&mut self, key: &str, value: i64) -> Result<&mut Self, RuntimeError> {
        self.put(key, rune::to_value(value)?)
    }

    fn boolean(&mut self, key: &str, value: bool) -> Result<&mut Self, RuntimeError> {
        self.put(key, rune::to_value(value)?)
    }

    fn text(&mut self, key: &str, value: &str) -> Result<&mut Self, RuntimeError> {
        self.put(key, rune::to_value(value.to_string())?)
    }

    fn ints(&mut self, key: &str, values: &[i64]) -> Result<&mut Self, RuntimeError> {
        self.put(key, rune::to_value(values.to_vec())?)
    }

    fn point(&mut self, key: &str, value: [f64; 2]) -> Result<&mut Self, RuntimeError> {
        self.put(key, rune::to_value(value.to_vec())?)
    }

    fn shape(&mut self, key: &str, shape: AreaShape) -> Result<&mut Self, RuntimeError> {
        self.put(key, shape_value(shape)?)
    }

    fn area(&mut self, key: &str, area: &AreaRef) -> Result<&mut Self, RuntimeError> {
        self.put(key, area_value(area)?)
    }

    fn target(&mut self, key: &str, target: OrderTarget) -> Result<&mut Self, RuntimeError> {
        let value = match target {
            OrderTarget::None => rune::to_value(-1i64)?,
            OrderTarget::Unit(id) => rune::to_value(id)?,
            OrderTarget::Point(point) => rune::to_value(point.to_vec())?,
        };
        self.put(key, value)
    }

    fn filter(&mut self, key: &str, filter: &UnitFilter) -> Result<&mut Self, RuntimeError> {
        let mut inner = Builder::empty()?;
        inner
            .int("owner", filter.owner)?
            .text("type", &filter.r#type)?;
        if let Some(area) = &filter.area {
            inner.area("area", area)?;
        }
        self.put(key, inner.finish()?)
    }

    pub(crate) fn finish(&mut self) -> Result<Value, RuntimeError> {
        Ok(Value::new(std::mem::take(&mut self.object))?)
    }
}

fn shape_value(shape: AreaShape) -> Result<Value, RuntimeError> {
    let mut o = Builder::empty()?;
    match shape {
        AreaShape::Circle { x, y, radius } => {
            o.put("circle", rune::to_value(vec![x, y, radius])?)?;
        }
        AreaShape::Rect {
            min_x,
            min_y,
            max_x,
            max_y,
        } => {
            o.put("rect", rune::to_value(vec![min_x, min_y, max_x, max_y])?)?;
        }
    }
    o.finish()
}

fn area_value(area: &AreaRef) -> Result<Value, RuntimeError> {
    match area {
        AreaRef::Id(id) => rune::to_value(id.clone()),
        AreaRef::Shape(shape) => shape_value(*shape),
    }
}

// ---- reading Rune values --------------------------------------------------------------------

type Read<'a> = rune::runtime::BorrowRef<'a, Object>;

fn read_object(value: &Value) -> Result<Read<'_>, String> {
    value
        .borrow_ref::<Object>()
        .map_err(|_| format!("expected an object, found {}", type_name(value)))
}

fn type_name(value: &Value) -> String {
    format!("{}", value.type_info())
}

fn field<'a>(object: &'a Object, key: &str) -> Result<&'a Value, String> {
    object
        .get(key)
        .ok_or_else(|| format!("missing field `{key}`"))
}

pub(crate) fn int_of(value: &Value) -> Result<i64, String> {
    value
        .as_integer::<i64>()
        .map_err(|_| format!("expected an integer, found {}", type_name(value)))
}

pub(crate) fn float_of(value: &Value) -> Result<f64, String> {
    // A script can write 3 or 3.0 for a coordinate. The number must be finite.
    let number = match rune::from_value::<f64>(value.clone()) {
        Ok(f) => f,
        Err(_) => value
            .as_integer::<i64>()
            .map(|i| i as f64)
            .map_err(|_| format!("expected a number, found {}", type_name(value)))?,
    };
    if number.is_finite() {
        Ok(number)
    } else {
        Err("a number must be finite (not NaN or infinite)".to_string())
    }
}

pub(crate) fn text_of(value: &Value) -> Result<String, String> {
    let text = value
        .borrow_string_ref()
        .map_err(|_| format!("expected a string, found {}", type_name(value)))?;
    if text.len() > MAX_TEXT_BYTES {
        return Err(format!(
            "a text is {} bytes; the limit is {MAX_TEXT_BYTES}",
            text.len()
        ));
    }
    Ok(text.to_string())
}

fn get_int(object: &Object, key: &str) -> Result<i64, String> {
    int_of(field(object, key)?).map_err(|e| format!("`{key}`: {e}"))
}

fn get_bool(object: &Object, key: &str) -> Result<bool, String> {
    rune::from_value::<bool>(field(object, key)?.clone())
        .map_err(|_| format!("`{key}`: expected a bool"))
}

fn get_text(object: &Object, key: &str) -> Result<String, String> {
    text_of(field(object, key)?).map_err(|e| format!("`{key}`: {e}"))
}

fn get_point(object: &Object, key: &str) -> Result<[f64; 2], String> {
    point_of(field(object, key)?).map_err(|e| format!("`{key}`: {e}"))
}

fn get_ints(object: &Object, key: &str) -> Result<Vec<i64>, String> {
    ints_of(field(object, key)?).map_err(|e| format!("`{key}`: {e}"))
}

pub(crate) fn list_of(value: &Value) -> Result<Vec<Value>, String> {
    let list = value
        .borrow_ref::<rune::runtime::Vec>()
        .map_err(|_| format!("expected a list, found {}", type_name(value)))?;
    if list.len() > MAX_LIST {
        return Err(format!(
            "a list has {} items; the limit is {MAX_LIST}",
            list.len()
        ));
    }
    Ok(list.iter().cloned().collect())
}

pub(crate) fn ints_of(value: &Value) -> Result<Vec<i64>, String> {
    list_of(value)?.iter().map(int_of).collect()
}

pub(crate) fn point_of(value: &Value) -> Result<[f64; 2], String> {
    let items = list_of(value)?;
    match items.as_slice() {
        [x, y] => Ok([float_of(x)?, float_of(y)?]),
        other => Err(format!(
            "a point is a list of 2 numbers, found {} items",
            other.len()
        )),
    }
}

fn floats_of(value: &Value, count: usize, what: &str) -> Result<Vec<f64>, String> {
    let items = list_of(value)?;
    if items.len() != count {
        return Err(format!(
            "{what} is a list of {count} numbers, found {} items",
            items.len()
        ));
    }
    items.iter().map(float_of).collect()
}

fn parse_outcome(text: &str) -> Result<Outcome, String> {
    Outcome::parse(text).ok_or_else(|| format!("unknown outcome `{text}`"))
}

fn parse_objective_state(text: &str) -> Result<ObjectiveState, String> {
    ObjectiveState::parse(text).ok_or_else(|| format!("unknown objective state `{text}`"))
}

/// A shape: `#{ circle: [x, y, radius] }` or `#{ rect: [min_x, min_y, max_x, max_y] }`.
pub(crate) fn parse_shape(value: &Value) -> Result<AreaShape, String> {
    let object = read_object(value)?;
    if object.len() != 1 {
        return Err("a shape has one key: `circle` or `rect`".to_string());
    }
    if let Some(circle) = object.get("circle") {
        let v = floats_of(circle, 3, "`circle`")?;
        let radius_ok = v[2] > 0.0;
        if !radius_ok {
            return Err("the radius of a circle must be above 0".to_string());
        }
        return Ok(AreaShape::Circle {
            x: v[0],
            y: v[1],
            radius: v[2],
        });
    }
    if let Some(rect) = object.get("rect") {
        let v = floats_of(rect, 4, "`rect`")?;
        if !(v[0] < v[2] && v[1] < v[3]) {
            return Err("a rect needs min_x < max_x and min_y < max_y".to_string());
        }
        return Ok(AreaShape::Rect {
            min_x: v[0],
            min_y: v[1],
            max_x: v[2],
            max_y: v[3],
        });
    }
    Err("a shape has one key: `circle` or `rect`".to_string())
}

/// An area: a registered id (a string) or a shape (an object).
pub(crate) fn parse_area(value: &Value) -> Result<AreaRef, String> {
    if value.borrow_ref::<Object>().is_ok() {
        return Ok(AreaRef::Shape(parse_shape(value)?));
    }
    Ok(AreaRef::Id(text_of(value)?))
}

/// A filter: an object with the optional keys `owner`, `type`, `area`.
pub(crate) fn parse_filter(value: &Value) -> Result<UnitFilter, String> {
    let object = read_object(value)?;
    let mut filter = UnitFilter::default();
    for (key, item) in object.iter() {
        match key.as_str() {
            "owner" => filter.owner = int_of(item).map_err(|e| format!("`owner`: {e}"))?,
            "type" => filter.r#type = text_of(item).map_err(|e| format!("`type`: {e}"))?,
            "area" => filter.area = Some(parse_area(item).map_err(|e| format!("`area`: {e}"))?),
            other => {
                return Err(format!(
                    "unknown filter key `{other}`; the keys are owner, type, area"
                ));
            }
        }
    }
    Ok(filter)
}

/// A target: `-1` for none, a unit id, or a point `[x, y]`.
pub(crate) fn parse_target(value: &Value) -> Result<OrderTarget, String> {
    if value.borrow_ref::<rune::runtime::Vec>().is_ok() {
        return Ok(OrderTarget::Point(point_of(value)?));
    }
    match int_of(value)? {
        -1 => Ok(OrderTarget::None),
        id if id >= 0 => Ok(OrderTarget::Unit(id)),
        other => Err(format!(
            "a target is -1, a unit id, or [x, y]; found {other}"
        )),
    }
}
