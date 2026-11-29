//! The host side of the queries (design 6, 14.4). The server implements `GameHost` over the
//! completed world of the tick. The runtime counts the queries and the rows; the host counts
//! the candidates that it looks at and stops at the allowance that it is given.

use crate::data::{NodeInfo, SlotInfo, UnitFilter, UnitInfo};

/// Why a query gave no answer. The script sees the text as an `Err` value; it is not a fault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryError {
    /// The call used its query, candidate or row budget.
    OverBudget,
    /// The slot, the resource, the type, the unit or the node is not known.
    Unknown(&'static str),
}

impl QueryError {
    pub fn reason(&self) -> &'static str {
        match self {
            QueryError::OverBudget => "over_budget",
            QueryError::Unknown(reason) => reason,
        }
    }
}

/// One page of `units`, and how many candidates the host looked at to build it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnitPage {
    pub rows: Vec<UnitInfo>,
    pub examined: u32,
}

/// The answer of `count_units`, and how many candidates the host looked at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CountAnswer {
    pub count: i64,
    pub examined: u32,
}

/// The whole-match view that a script reads (design S4: no fog). Every method is a pure function
/// of the committed state of the tick. The runtime never calls a method more than the budget of
/// the call allows.
pub trait GameHost {
    fn tick(&self) -> i64;
    fn seconds(&self) -> f64;
    fn slots(&self) -> Vec<SlotInfo>;
    fn balance(&self, slot: i64, resource: &str) -> Result<i64, QueryError>;
    /// Count the units that match. Look at no more than `max_examined` candidates; return
    /// `OverBudget` when the count needs more.
    fn count_units(
        &self,
        filter: &UnitFilter,
        max_examined: u32,
    ) -> Result<CountAnswer, QueryError>;
    /// One page (0-based) of at most `max_rows` matching units, in ascending unit id. Look at no
    /// more than `max_examined` candidates.
    fn units(
        &self,
        filter: &UnitFilter,
        page: u32,
        max_rows: usize,
        max_examined: u32,
    ) -> Result<UnitPage, QueryError>;
    fn unit(&self, id: i64) -> Result<UnitInfo, QueryError>;
    fn node(&self, id: i64) -> Result<NodeInfo, QueryError>;
}
