//! Bounded queries expose permitted facts and identical metadata for equivalent permissions.
use crate::{budget::BudgetUsage, types::*};
use serde::{Deserialize, Serialize};
use turts_mod_api::{Capability, ContentId, SlotRelation, WorldPos};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitObservation {
    pub unit: UnitId,
    pub owner_slot: u8,
    pub content: ContentId,
    pub position: WorldPos,
    pub radius: f32,
    pub capabilities: Vec<Capability>,
    pub health: Option<(u64, u64)>,
    pub site: bool,
    /// Permitted physical contact. It grants no adjacent terrain/material facts.
    #[serde(default)]
    pub ground_elevation: Option<i32>,
    /// Present only for this bot's own units. Enemy orders/enable state are private.
    pub own: Option<OwnUnitObservation>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OwnActivity {
    Idle,
    Pending,
    Moving,
    Attacking,
    Holding,
    Gathering,
    Working,
    Blocked,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnUnitObservation {
    pub enabled: bool,
    pub activity: OwnActivity,
    pub current_order: Option<BotOrder>,
    pub queued_orders: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeObservation {
    pub node: NodeId,
    pub content: ContentId,
    /// Public item definition produced by this node, not private geology.
    pub item: ContentId,
    pub position: WorldPos,
    pub radius: f32,
    pub remaining: u64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitQuery {
    pub relation: SlotRelation,
    pub content: Vec<ContentId>,
    pub center: Option<WorldPos>,
    pub radius: Option<f32>,
}
impl UnitQuery {
    pub fn own(content: Vec<ContentId>) -> Self {
        Self {
            relation: SlotRelation::Same,
            content,
            center: None,
            radius: None,
        }
    }
}
/// Public start locations of the map. They are the same fact that a person reads from the
/// map. The query reveals no unit and no live state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartLocationQuery {
    pub relation: SlotRelation,
}
/// One authored start location. `explored` is the knowledge of this slot: true when its
/// own sight has covered the cell once (or when the map has no fog).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StartLocationObservation {
    pub slot: u8,
    pub position: WorldPos,
    pub explored: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeQuery {
    pub resources: Vec<ContentId>,
    pub center: Option<WorldPos>,
    pub radius: Option<f32>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacementQuery {
    pub actor: UnitId,
    pub production: ContentId,
    pub point: WorldPos,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AffordabilityQuery {
    pub actor: UnitId,
    pub production: ContentId,
}

/// API 0.2.28 (G9): the buried deposits that the own slot surveyed. The rows are the finds of the
/// slot and nothing else: a cell that the slot did not survey is not a row, and a deposit of
/// another slot is never one. `material` keeps the layers of one material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepositQuery {
    pub material: Option<ContentId>,
}

/// One layer of a surveyed deposit, in elevation steps of the datum (`[bottom, top)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepositLayerObservation {
    pub material: ContentId,
    pub bottom: i32,
    pub top: i32,
}

/// A surveyed cell with at least one deposit layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepositObservation {
    pub cell: turts_mod_api::TerrainCell,
    pub layers: Vec<DepositLayerObservation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainQuery {
    /// Public coordinate enumeration, bounded to 256 cells before reading facts.
    pub cells: turts_mod_api::TerrainRect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainSurfaceObservation {
    pub elevation: i32,
    pub material: Option<ContentId>,
    pub provenance: Option<turts_mod_api::TerrainProvenance>,
    pub observed_tick: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerrainCellKnowledge {
    Unknown,
    Current(TerrainSurfaceObservation),
    Remembered(TerrainSurfaceObservation),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainCellObservation {
    pub cell: turts_mod_api::TerrainCell,
    pub knowledge: TerrainCellKnowledge,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Query {
    Units(UnitQuery),
    Nodes(NodeQuery),
    LookupUnit(UnitId),
    Accounts(Vec<SpendKey>),
    Works,
    RememberedUnits(UnitQuery),
    RememberedNodes(NodeQuery),
    Placement(PlacementQuery),
    Affordability(AffordabilityQuery),
    Terrain(TerrainQuery),
    StartLocations(StartLocationQuery),
    /// API 0.2.28 (G9).
    Deposits(DepositQuery),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryCursor {
    pub basis: BasisId,
    pub token: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageState {
    Complete,
    More(QueryCursor),
    UnresolvedTie(QueryCursor),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Coverage {
    Complete,
    NotObserved,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Advice<T> {
    Known(T),
    NotObserved,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlacementAdvice {
    Allowed,
    Blocked,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostQuote {
    pub costs: Vec<AccountAmount>,
    pub affordable: bool,
    /// API 0.2.25 (G11): the units and technologies of `requires` that the slot lacks.
    #[serde(default)]
    pub missing: Vec<ContentId>,
}
// Keep the single lookup row inline. Boxing would allocate for each lookup and
// change the public query API solely to reduce this bounded enum's stack size.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum QueryData {
    Units(Vec<UnitObservation>),
    Nodes(Vec<NodeObservation>),
    Lookup(Advice<UnitObservation>),
    Accounts(Vec<AccountObservation>),
    Works(Vec<WorkObservation>),
    RememberedUnits(RememberedRows<turts_mod_api::RememberedUnit>),
    RememberedNodes(RememberedRows<turts_mod_api::RememberedNode>),
    Placement(Advice<PlacementAdvice>),
    Affordability(Advice<CostQuote>),
    /// One row per submitted coordinate, including explicit Unknown entries.
    Terrain(Vec<TerrainCellObservation>),
    StartLocations(Vec<StartLocationObservation>),
    /// API 0.2.28 (G9): the surveyed deposits of the own slot, in cell order.
    Deposits(Vec<DepositObservation>),
}
/// Stale permitted facts. These are never live handles or a current-health query.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RememberedRows<T> {
    pub rows: Vec<T>,
    pub retention_truncated: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryPage {
    pub basis: BasisId,
    pub completed_tick: u32,
    pub data: QueryData,
    pub state: PageState,
    /// Complete enumeration of permitted rows; placement/hidden lookup can instead be NotObserved.
    /// Complete never asserts that an unobserved region contains no other objects.
    pub coverage: Coverage,
    pub usage: BudgetUsage,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueryError {
    Budget,
    ExpiredBasis,
    InvalidContinuation,
    InvalidQuery,
    NotObserved,
}
/// Every examined count and cursor describes permitted candidates only.
/// Private projection scans are accounted by the host, outside public metadata.
pub trait BotQueries {
    /// Retain this candidate basis across query calls and scheduled steps for this controller.
    fn pin_basis(&mut self, basis: BasisId) -> Result<(), QueryError>;
    /// Release only when the complete selection is consumed or explicitly abandoned.
    fn release_basis(&mut self, basis: BasisId) -> Result<(), QueryError>;
    fn query(
        &mut self,
        query: Query,
        continuation: Option<QueryCursor>,
        limit: u32,
    ) -> Result<QueryPage, QueryError>;
}
