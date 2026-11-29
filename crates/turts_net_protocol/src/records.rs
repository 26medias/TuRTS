//! The records of protocol 5 (design 6.7.13 and 6.8): lobby, match start, match state, match
//! result, rate records, supply, held construction orders and effects.
//!
//! Lane 0 freezes these shapes. Each feature lane builds its own writer. This module has no
//! `bevy*` type and no engine-internal id. Every unit is a `UnitId`; a content name is a
//! `ContentRef` (a string); a client never needs a recompile for a new mod unit.

use crate::economy::{ContentRef, NodeId};
use crate::messages::{Pos, SlotId, UnitId};
use serde::{Deserialize, Serialize};
use turts_mod_api::Cost;

/// The job state of one site or one production job (design 1.1, "Job state"). The words on the
/// screen are the `states` texts of the mod (6.10 row H3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordState {
    Running,
    Slowed,
    WaitingForFunds(ContentRef),
    OutputBlocked,
    Held,
    /// Protocol 14 (G3): the next job waits because a `BlockStart` rule of this supply resource
    /// stops it. The client shows "Not enough <resource>".
    SupplyBlocked(ContentRef),
}

/// A value at a tick and a rate (design 6.8, "Records with a start tick and a rate"):
/// `done` of `total` at `at_tick`, and `per_tick` more in each following tick.
///
/// Units (ruling of the L0-WIRE follow-up): `done`, `total` and `per_tick` count RAW UNITS of 1/Q
/// tick, where Q is the least common multiple of every `Rate` denominator of the catalog (design
/// 6.4, "Progress in integers"). Today Q is 1, so the units are ticks. The client derives the ticks
/// with `turts_rules::progress::base_ticks_done(units, duration_ticks, total)`, where
/// `duration_ticks` comes from the `JobState` (`Replica::job_elapsed_ticks`). Example: Q = 2, a job of
/// 100 ticks at rate 1/2: `total` 200, `per_tick` 1 (a tick adds `rate_step(Q, rate)` units), and 50
/// ticks later `done` is 50 units, which is 25 ticks of base time. The record is
/// sent when rate, state, paid amounts, or `held` change. The client
/// evaluates it at the tick of its last applied delta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateRecord {
    pub done: u64,
    pub total: u64,
    pub per_tick: u64,
    pub at_tick: u32,
    pub state: RecordState,
    pub charged: Vec<Cost>,
    /// Funding recovery display flag. Actual state and per_tick control prediction.
    pub held: bool,
    /// The tick at which `held` became true. 0 when `held` is false.
    pub held_since_tick: u32,
}

/// The progress of one site (a building under construction). Owner only.
///
/// Store rule (ruling for `L0-STORE`, MP1 review item 6): the store drops a `SiteProgress` when the
/// unit is in `DeltaRecords::sites_completed` or in `WorldDelta::removed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteProgress {
    /// Exact construction recipe. Different recipes may produce the same unit.
    pub production: ContentRef,
    /// The site unit. A site that leaves the world in the message that carries its record has no
    /// record in that message (`removed` is the only mention).
    pub unit: UnitId,
    pub progress: RateRecord,
}

/// The progress of one production job. Owner only. The same form as `SiteProgress`.
///
/// Store rule (ruling for `L0-STORE`): the store drops a `JobProgress` whose `(producer, job)` is no
/// longer in the `QueueState` of the producer (the job completed or was cancelled), and one whose
/// producer is removed. The side store of the replica does this
/// (`crates/turts_client/src/replica_store.rs`, `held_jobs` and `RecordStore::apply`). The elapsed
/// ticks of a job are `turts_rules::progress::value_at` of this record at the last applied tick,
/// as ticks with `base_ticks_done`: `JobState` has no `elapsed_ticks` since protocol 5.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobProgress {
    /// The producer unit.
    pub producer: UnitId,
    pub job: crate::economy::JobId,
    pub progress: RateRecord,
}

/// One held `Construct` order of a constructor: a content and a point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeldOrder {
    pub content: ContentRef,
    pub point: Pos,
}

/// The held orders of one constructor (design 6.1). Owner only. The record is complete: an
/// empty `orders` list replaces the held orders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConstructionQueue {
    pub constructor: UnitId,
    pub orders: Vec<HeldOrder>,
}

/// The supply of one slot and one resource (design 6.2). Owner only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyRecord {
    pub slot: SlotId,
    pub resource: ContentRef,
    pub provided: u64,
    pub consumed: u64,
}

/// The rally of a producer (design 6.5). It is a field of `UnitOrderRecord`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum RallyTarget {
    Point(Pos),
    Unit(UnitId),
    Node(NodeId),
}

/// An effect of one tick (design 6.8, "Effects are never replayed"). Effects ride the
/// unreliable state channel. An effect is an event, not state: the client does not check it
/// against its unit table, because `Fired` and `Destroyed` name a unit that the same delta
/// removes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    /// `weapon` is the index of the weapon on the unit, not a content id (6 B, not 20 B).
    Fired {
        unit: UnitId,
        target: UnitId,
        weapon: u8,
        reduced: bool,
    },
    Destroyed {
        unit: UnitId,
    },
    /// A delivery or a refund at a unit, for the "+N" text. Owner only.
    Credited {
        unit: UnitId,
        resource: ContentRef,
        amount: u64,
    },
}

/// The seat of a lobby (design 6.7.13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub index: u8,
    pub occupant: SeatOccupant,
    pub ready: bool,
    pub colour: u8,
    /// Protocol 14 (G1): the choice of each lobby option of the package, as the index of the choice
    /// in the order of `match.ron`. Empty when the package declares no option.
    pub options: Vec<u8>,
}

/// A seat never carries a `player_id` (design 6.8): the id is a bearer value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeatOccupant {
    Open,
    Human { label: String },
    Bot { content: ContentRef },
}

/// One match setting. The list is empty in MP1 (the mod settings schema is M9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingEntry {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LobbyStart {
    Waiting,
    Countdown { remaining_ms: u32 },
}

/// The lobby of a room. Server to client, reliable, to the room members.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LobbyState {
    pub revision: u32,
    pub you: Option<u8>,
    pub seats: Vec<Seat>,
    pub settings: Vec<SettingEntry>,
    pub start: LobbyStart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LobbyActionKind {
    SetReady(bool),
    SetColour(u8),
    /// Protocol 14 (G1): pick the choice `choice` of the lobby option `option` (both are indexes in the
    /// order of `match.ron`) for the own seat.
    SetOption {
        option: u8,
        choice: u8,
    },
}

/// A lobby action. Client to server, reliable.
///
/// The receiver takes the player from the connection that sent the message, never from the
/// message: it has no slot and no player id. It has no receiver in lane 0 and costs no bucket
/// token; owner `L-MATCH-SRV1` (limit the message there).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LobbyAction {
    pub revision: u32,
    pub action: LobbyActionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LobbyRefusal {
    ColourTaken,
    ColourUnknown,
    LobbyChanged,
    NotInLobby,
    /// Protocol 14: the option or the choice does not exist in the package.
    OptionUnknown,
    /// Protocol 14: the option is `distinct` and another seat holds the choice.
    OptionTaken,
}

impl LobbyRefusal {
    pub const ALL: &'static [Self] = &[
        Self::ColourTaken,
        Self::ColourUnknown,
        Self::LobbyChanged,
        Self::NotInLobby,
        Self::OptionUnknown,
        Self::OptionTaken,
    ];
    /// The shell text key. These are not mod `reasons` keys.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ColourTaken => "colour_taken",
            Self::ColourUnknown => "colour_unknown",
            Self::LobbyChanged => "lobby_changed",
            Self::NotInLobby => "not_in_lobby",
            Self::OptionUnknown => "option_unknown",
            Self::OptionTaken => "option_taken",
        }
    }
}

/// The refusal of a lobby action. Server to client, reliable, to the sender.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LobbyRefused {
    pub revision: u32,
    pub reason: LobbyRefusal,
}

/// The start of a match: a part of `Welcome` (design 6.7.13). `teams`, `colours` and `options` are
/// indexed by slot.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MatchStart {
    pub start_tick: u32,
    pub teams: Vec<u8>,
    pub colours: Vec<u8>,
    /// Protocol 14 (G1): for each slot, the choice of each lobby option of the package (the index in
    /// the order of `match.ron`). Empty when the package declares no option. Public: every
    /// player sees which faction the other player picked, as in a StarCraft lobby.
    pub options: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotConnection {
    pub slot: SlotId,
    pub connected: bool,
    pub since_tick: u32,
    /// Protocol 13: the tick at which the host defeats this slot if it is still away (the tick it
    /// went away plus the grace time). `None` when the slot is connected, or when the host does
    /// not forfeit it any more (it already has a result). A client counts the time left from it.
    pub forfeit_tick: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Victory,
    Defeat,
    Draw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutcomeReason {
    KeyUnitsLost,
    Surrendered,
    Disconnected,
    OpponentsDefeated,
    /// Protocol 12: the script of the package decided. The key is the reason key that it gave.
    Scripted(turts_mod_api::ReasonKey),
    /// Protocol 12: the script stopped for good and the match ended as a Draw.
    ScriptFault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotOutcome {
    pub outcome: Outcome,
    pub reason: OutcomeReason,
    pub tick: u32,
}

/// The public match state: the connection of each slot and the outcome of each slot. It rides
/// the delta on change, and the `Snapshot` holds it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MatchState {
    pub connections: Vec<SlotConnection>,
    pub outcomes: Vec<Option<SlotOutcome>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultSlot {
    pub slot: SlotId,
    pub label: String,
    pub outcome: Outcome,
    pub reason: OutcomeReason,
    pub tick: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatheredStat {
    pub resource: ContentRef,
    pub amount: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotStats {
    pub slot: SlotId,
    pub units_trained: u32,
    pub units_lost: u32,
    pub units_destroyed: u32,
    /// Protocol 14 (G10): the units of the neutral owner that this slot killed. They are not in
    /// `units_destroyed`.
    pub neutral_destroyed: u32,
    pub structures_completed: u32,
    pub structures_lost: u32,
    /// Protocol 13: the structures of the other teams that this slot destroyed.
    pub structures_destroyed: u32,
    pub gathered: Vec<GatheredStat>,
    /// Protocol 13: what the paid work of this slot took from each `Balance` resource (the same
    /// entry type as `gathered`).
    pub spent: Vec<GatheredStat>,
}

/// The result of the match: reliable, once, public, and only after the end tick. The
/// statistics are in no other message (row RES1). Protocol 13: `stats` holds one row for each slot
/// and the server sends this message to every session after the final `Snapshot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchResult {
    pub end_tick: u32,
    pub slots: Vec<ResultSlot>,
    pub stats: Vec<SlotStats>,
    pub duration_ticks: u32,
}

/// A client leaves the match. Client to server, reliable.
///
/// The receiver takes the player from the connection that sent the message, never from the
/// message (it has no field). It has no receiver in lane 0 and costs no bucket token; owner
/// `L-MATCH-SRV1` (limit the message there).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaveMatch;

/// The text of `JoinRejected` for a `Hello` after the end of the match (design 6.8).
pub const REASON_MATCH_OVER: &str = "The match is over";

/// Protocol 8: an absolute owner-only repair action, keyed by its source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairRecord {
    pub repairer: UnitId,
    pub target: UnitId,
    pub state: RepairState,
}

/// Working describes the active in-range action; authoritative diagnostics can hold it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepairState {
    Approaching,
    Working,
    WaitingForFunds(ContentRef),
}

/// Protocol 14: one status effect on one unit (API 0.2.26). It is public: every viewer that may see
/// the unit gets it. `until_tick` is the LAST tick of the effect. The effect is active while the
/// tick of the client is at most `until_tick`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusRecord {
    pub unit: UnitId,
    pub effect: StatusKind,
    pub until_tick: u32,
}

/// Protocol 14: the kinds of status effect. `Slow` carries the percent of the speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatusKind {
    Stun,
    Slow { percent: u8 },
    DisableWeapon,
}

/// Protocol 14: a unit that changed its owner (a conversion, or the script operation
/// `change_owner`). The client sets the owner of the unit in its table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerChange {
    pub unit: UnitId,
    pub owner: SlotId,
}

/// The records of protocol 5 that ride the delta next to `unit_orders`. The writers of every
/// field except `orders_cleared` are empty at the lane-0 exit; a feature lane fills its own.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DeltaRecords {
    #[serde(default)]
    pub terrain: Option<crate::terrain::TerrainDelta>,
    /// Protocol 11 (M6): `Some` replaces the whole owner utility view; `None` is no change.
    #[serde(default)]
    pub utilities: Option<crate::utilities::UtilityView>,
    /// Protocol 14 (G9): `Some` replaces the whole survey view of the viewer slot; `None` is no change.
    #[serde(default)]
    pub surveys: Option<crate::survey::SurveyView>,
    /// Protocol 12: `Some` replaces the whole notice state of the viewer slot (the messages and
    /// objectives that a script gave it); `None` is no change.
    #[serde(default)]
    pub notices: Option<crate::notices::SlotNotices>,
    #[serde(default)]
    pub repairs: Vec<RepairRecord>,
    #[serde(default)]
    pub repairs_cleared: Vec<UnitId>,
    /// Sites that completed in this tick (design 6.8, "Site existence and footprint").
    pub sites_completed: Vec<UnitId>,
    pub sites: Vec<SiteProgress>,
    pub jobs: Vec<JobProgress>,
    pub construction_queues: Vec<ConstructionQueue>,
    pub supply: Vec<SupplyRecord>,
    /// The units whose `UnitOrderRecord` left the view in this tick. A removed unit is not
    /// listed: `removed` is its only mention.
    pub orders_cleared: Vec<UnitId>,
    pub effects: Vec<Effect>,
    /// `None` means no change. The `Snapshot` holds the whole state.
    pub match_state: Option<MatchState>,
    /// Protocol 14: `Some` replaces all status effects of the units that the viewer may see (a
    /// tick in which an effect started or ended); `None` is no change.
    #[serde(default)]
    pub statuses: Option<Vec<StatusRecord>>,
    /// Protocol 14: the units that changed their owner in this tick, that the viewer may see.
    #[serde(default)]
    pub owner_changes: Vec<OwnerChange>,
}

/// The records of protocol 5 that the `Snapshot` holds next to `unit_orders`.
///
/// Rule (ruling for `L0-STORE`, MP1 review item 6): every `Snapshot` carries `Some(match_state)`.
/// The lane-0 value for "no match state yet" is the empty state (no connection row, no outcome),
/// written by `export::snapshot_for`. A reader that finds `None` reads it as that empty state. In
/// a delta, `match_state: None` means "no change".
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SnapshotRecords {
    #[serde(default)]
    pub terrain: Option<crate::terrain::TerrainSnapshot>,
    /// Protocol 11 (M6): the owner utility view.
    #[serde(default)]
    pub utilities: Option<crate::utilities::UtilityView>,
    /// Protocol 14 (G9): the survey view of the viewer slot. `None` when it surveyed nothing.
    #[serde(default)]
    pub surveys: Option<crate::survey::SurveyView>,
    /// Protocol 12: the notices of the viewer slot. `None` when it has none.
    #[serde(default)]
    pub notices: Option<crate::notices::SlotNotices>,
    #[serde(default)]
    pub repairs: Vec<RepairRecord>,
    pub sites: Vec<SiteProgress>,
    pub jobs: Vec<JobProgress>,
    pub construction_queues: Vec<ConstructionQueue>,
    pub supply: Vec<SupplyRecord>,
    pub match_state: Option<MatchState>,
    /// Protocol 14: the status effects of the units that the viewer may see.
    #[serde(default)]
    pub statuses: Vec<StatusRecord>,
}
