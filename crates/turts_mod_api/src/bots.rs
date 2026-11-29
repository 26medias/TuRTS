//! Portable bot authoring data. Controller execution belongs to the host framework.

use crate::{Capability, ContentRef, UniqueMap};
use serde::{Deserialize, Serialize};

/// One explicitly selected opponent profile. Importing it does not claim a slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotDef {
    pub id: String,
    pub name: String,
    pub decision_ms: u32,
    pub start_when: BotStartWhen,
    pub knowledge: BotKnowledge,
    pub controllers: Vec<BotControllerDef>,
    /// API 0.2.23. A small, seeded variation of the stock controllers, so that two matches with
    /// different seeds are two different matches. Default: none (the same data and the same
    /// seed always give the same match, and so do different seeds).
    #[serde(default, skip_serializing_if = "BotVariation::is_none")]
    pub variation: BotVariation,
}

/// How far the stock controllers of a profile may differ from one match to the next. A seeded
/// draw decides each difference: the same seed gives the same match. Each field has a hard
/// limit that the packer checks. Shipped computer players do the same: StarCraft, Age of
/// Empires 2 and Warcraft 3 vary the time of a build step and the army size of an attack, and
/// pick among equal targets by chance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotVariation {
    /// Each stock controller waits a time between 0 and this many milliseconds (of the time
    /// that the bot is active) before its first proposal. The most is `MAX_VARIATION_DELAY_MS`.
    #[serde(default)]
    pub start_delay_ms: u32,
    /// The `min_units` of each squad rule changes by up to this many percent, up or down (it
    /// stays at 1 or more), so the attack starts earlier or later. The most is
    /// `MAX_VARIATION_PERCENT`.
    #[serde(default)]
    pub squad_size_percent: u8,
    /// A squad target or a gather node with an equal rank is chosen by the seed. Without it,
    /// the controller refuses to choose (a unit identifier never decides).
    #[serde(default)]
    pub choose_ties: bool,
}

/// The longest start delay that `BotVariation::start_delay_ms` can ask for (two minutes).
pub const MAX_VARIATION_DELAY_MS: u32 = 120_000;
/// The largest change of a squad size that `BotVariation::squad_size_percent` can ask for.
pub const MAX_VARIATION_PERCENT: u8 = 50;

impl BotVariation {
    /// True when no field asks for a variation (the default).
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }
}

/// A per-tick guard. Pausing retains pending work and controller state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BotStartWhen {
    MatchRunning,
    HumanPresent,
}

/// An authored instance key determines its independent seed and quota.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotControllerDef {
    pub key: String,
    pub factory: ContentRef,
    #[serde(default)]
    pub config: BotValue,
    pub quota: BotQuota,
}

/// Each controller owns these limits. Registration order does not distribute them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotQuota {
    pub queries: u32,
    pub candidates: u32,
    pub rows: u32,
    pub proposals: u32,
}

/// Configuration data, never executable package code. Maps reject duplicate keys.
/// The loader also limits encoded bytes, nesting, and aggregate item count.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BotValue {
    #[default]
    Null,
    Bool(bool),
    Integer(i64),
    String(String),
    List(Vec<BotValue>),
    Map(UniqueMap<String, BotValue>),
}

/// Explicit game knowledge shared by composed controllers.
/// Keys identify roles and bindings; list order ranks authored goals only.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotKnowledge {
    #[serde(default)]
    pub roles: Vec<BotRole>,
    #[serde(default)]
    pub orders: Vec<BotOrderBinding>,
    #[serde(default)]
    pub recipes: Vec<BotRecipeBinding>,
    #[serde(default)]
    pub opening: Vec<BotGoal>,
    #[serde(default)]
    pub recovery: Vec<BotGoal>,
    #[serde(default)]
    pub production: Vec<BotProductionTarget>,
    #[serde(default)]
    pub squads: Vec<BotSquadRule>,
}

/// A role explicitly lists content. It does not infer a faction's game rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotRole {
    pub key: String,
    pub units: Vec<ContentRef>,
    #[serde(default)]
    pub requires: Vec<Capability>,
}

/// A named ordinary order and the role that can issue it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotOrderBinding {
    pub key: String,
    pub order: ContentRef,
    pub actor_role: String,
}

/// Construction, unit production and research remain distinct authored actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BotRecipeKind {
    Produce,
    Construct,
    /// API 0.2.29. The `recipe` of the binding is a technology. The actor role is a role of
    /// research stations (units with `research`), and its order is an order with the behaviour
    /// `Produce` that takes a content id (a human researches with the same order).
    Research,
}

/// A recipe binding names its source role and ordinary order binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotRecipeBinding {
    pub key: String,
    pub recipe: ContentRef,
    pub actor_role: String,
    pub order: String,
    pub kind: BotRecipeKind,
}

/// Stable keys identify goals across pending results and profile list order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotGoal {
    pub key: String,
    pub priority: u32,
    pub action: BotGoalAction,
}

/// Reusable economic goals. Every string binding resolves within this profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BotGoalAction {
    EnsureUnits {
        role: String,
        count: u32,
        recipe: String,
    },
    Gather {
        role: String,
        resource: ContentRef,
        order: String,
    },
    EnsureSupply {
        resource: ContentRef,
        amount: u64,
        provider_role: String,
        recipe: String,
    },
    /// API 0.2.29. Research the technology of a recipe binding of the kind `Research` when it is
    /// not yet researched and no station of the slot works on it. The computer pays like a person:
    /// the coordinator refuses the order when the balance cannot pay, and it asks again at the
    /// next decision.
    Research { recipe: String },
}

/// Desired completed and pending production, rather than repeated queue requests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotProductionTarget {
    pub key: String,
    pub role: String,
    pub count: u32,
    pub recipe: String,
    pub priority: u32,
}

/// Simple assembly, defense, and attack policy supplied by a game package.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotSquadRule {
    pub key: String,
    pub role: String,
    pub min_units: u32,
    pub anchor_role: String,
    pub attack_order: String,
    pub move_order: String,
    pub defend_radius: f32,
    pub assemble_radius: f32,
    /// Empty accepts any permitted hostile type. Otherwise use these role sets.
    #[serde(default)]
    pub target_roles: Vec<String>,
    pub priority: u32,
    /// API 0.2.19. When the squad is ready, sees no enemy, and remembers none, it walks to the
    /// nearest enemy start location that this slot has not explored, then the next. The start
    /// locations are public map knowledge (`VisibilityDef::start_locations`). Default: off.
    #[serde(default)]
    pub search_starts: bool,
}
