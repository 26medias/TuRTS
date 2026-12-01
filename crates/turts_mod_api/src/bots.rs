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
    /// API 0.2.27 (G1). When set, the profile plays a slot that holds this lobby choice (for
    /// example `(option: "faction", is: "machines")`). `--computer-slot` picks the one profile
    /// whose `for_option` fits the option of the computer slot; a profile with no `for_option` fits
    /// every choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_option: Option<crate::options::OptionTest>,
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
    /// API 0.2.29. Counter rules: the computer reads the enemy unit types that its slot has
    /// seen (in sight now, or remembered) and raises its production targets by a declared table.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub counters: Vec<BotCounter>,
}

/// API 0.2.29. One counter rule: for every `per` enemy units of the `seen_roles` that the slot has
/// seen, the production target `target` grows by `add`, and by `max_add` at the most. Shipped
/// computer players do the same: Age of Empires 2 and StarCraft AI scripts train the unit that
/// counters what they scouted. The count is made of facts that the slot may know: units in its sight
/// now and units that it remembers from its own earlier sight (each unit once). A unit identifier
/// never decides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotCounter {
    pub key: String,
    /// The roles (of `knowledge.roles`) that list the enemy unit types to count. A role may list
    /// units of any package of the game.
    pub seen_roles: Vec<String>,
    /// One step for every `per` seen units (at least 1).
    pub per: u32,
    /// The `key` of a production target in `knowledge.production`.
    pub target: String,
    /// What one step adds to the count of the target.
    pub add: u32,
    /// The most that this rule adds in all.
    pub max_add: u32,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotRecipeBinding {
    pub key: String,
    pub recipe: ContentRef,
    pub actor_role: String,
    pub order: String,
    pub kind: BotRecipeKind,
    /// API 0.2.29. Where the computer puts a building (only with `kind: Construct`). Default: a
    /// ring around the builder, nearest point first. The engine still checks the site (footprint,
    /// build area, nodes, occupancy, sight) before the order: a rule only chooses where to ask.
    #[serde(default, skip_serializing_if = "BotPlacement::is_default")]
    pub placement: BotPlacement,
}

/// API 0.2.29. Rules that choose the site of a building. The controller makes a list of
/// candidate points, drops the points that a rule forbids, ranks the rest, and asks the engine
/// about them one after the other (the engine's own placement check decides). The list is
/// bounded: at most `MAX_PLACEMENT_CANDIDATES` points. Shipped computer players do the same:
/// StarCraft builds around its pylons and at its next base, Age of Empires 2 builds a defence
/// on the side of the enemy and keeps buildings apart.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotPlacement {
    /// Where the candidate points lie. Default: around the builder.
    #[serde(default)]
    pub around: BotPlaceAround,
    /// How the candidate points are ranked. Default: nearest to the builder first.
    #[serde(default)]
    pub toward: BotToward,
    /// Drop a point that is nearer than this to a resource node that the slot sees (0: off).
    /// It keeps a building out of the way of the workers.
    #[serde(default)]
    pub avoid_nodes: f32,
    /// Drop a point that is nearer than `distance` to an own unit of `role`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep_apart: Vec<BotKeepApart>,
}

impl BotPlacement {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The most candidate points that one placement rule asks the engine about.
pub const MAX_PLACEMENT_CANDIDATES: usize = 96;

/// Where the candidate points of a placement rule lie.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum BotPlaceAround {
    /// Rings of points around the builder (the behaviour before API 0.2.29).
    #[default]
    Actor,
    /// Rings of points around each own unit of `role`, up to `reach` from it. With a role of
    /// the units that carry a build area (a grid of pylons), the points lie in that area.
    Role { role: String, reach: f32 },
    /// Rings of points around the nearest resource nodes (of `resources`, with something left)
    /// that no own unit of `covered_by` stands within `radius` of. This is the site of a
    /// second base.
    Field {
        resources: Vec<ContentRef>,
        covered_by: String,
        radius: f32,
    },
}

/// How a placement rule ranks its candidate points.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum BotToward {
    /// Nearest to the builder first.
    #[default]
    Nothing,
    /// Nearest to an enemy start location first. The start locations are public map knowledge
    /// (`VisibilityDef::start_locations`). A map with none ranks as `Nothing`.
    Enemy,
    /// Nearest to the nearest uncovered resource field first (see `BotPlaceAround::Field`). With
    /// no uncovered field the rule proposes no site. With `around: Role` this puts a forward
    /// building (a pylon) toward the next field.
    Field {
        resources: Vec<ContentRef>,
        covered_by: String,
        radius: f32,
    },
}

/// A placement rule: keep at least `distance` from own units of `role`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotKeepApart {
    pub role: String,
    pub distance: f32,
}

/// API 0.2.29. A condition on an authored goal. Every condition of the list must hold for the
/// goal to act. A condition reads only what the slot may know.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BotCondition {
    /// At least `count` completed own units of the role.
    RoleAtLeast { role: String, count: u32 },
    /// Fewer than `count` completed own units of the role.
    RoleBelow { role: String, count: u32 },
    /// At least `amount` of the slot balance `resource`, not reserved.
    StockAtLeast { resource: ContentRef, amount: u64 },
    /// The nodes of `resources` within `radius` of an own unit of `near_role` hold less than
    /// `below` together (the amount that the slot sees now, or saw last). This is "the home
    /// field runs dry". With no unit of the role it does not hold.
    FieldBelow {
        resources: Vec<ContentRef>,
        near_role: String,
        radius: f32,
        below: u64,
    },
}

/// Stable keys identify goals across pending results and profile list order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotGoal {
    pub key: String,
    pub priority: u32,
    pub action: BotGoalAction,
    /// API 0.2.29. The goal acts only when every condition holds. Default: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<BotCondition>,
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
        /// API 0.2.29. Keep this many units of the role on this resource (units that carry out a
        /// gather order at a stand of it). Idle units fill the gap first; when too few are idle, one
        /// unit at a time moves from a resource whose goal has no target or a surplus. Two goals
        /// with targets, or one goal with a target and one without, balance a unit role between
        /// two resources. A goal with a target needs a higher `priority` than the goal without one.
        /// Default: none (every idle unit of the role goes to this resource).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workers: Option<u32>,
    },
    EnsureSupply {
        resource: ContentRef,
        amount: u64,
        provider_role: String,
        recipe: String,
        /// API 0.2.29. Count the supply that work in progress will provide and consume (units in
        /// production, buildings under construction), so that the next provider is ordered
        /// before the limit stops production, and more than one provider may be in progress.
        /// Default: false (the supply of finished units, one provider at a time).
        #[serde(default, skip_serializing_if = "is_false")]
        include_pending: bool,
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
    /// API 0.2.29. The stall breaker. When above 0, the squad attacks with the units that it has
    /// after this many seconds of waiting (counted from the start of the match, and from the end
    /// of each attack or retreat), if it has at least `patience_min_units` units. Without it an
    /// army below `min_units` waits for ever: two computer players with no stock left both wait,
    /// and the match has no result. Shipped computer players do the same (StarCraft and Age of
    /// Empires 2 attack on a timer). Default: 0 (the squad waits for `min_units`).
    /// API 0.2.36: a squad with a patience never stays with no order. With nothing in sight, nothing
    /// remembered and no enemy start left to search it sweeps the map (remembered enemy places, the
    /// start locations, a lattice), and a tie between equal targets is broken by the seed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub patience_secs: u32,
    /// API 0.2.29. The fewest units that a patient attack needs. Default: 1.
    #[serde(default = "one_unit", skip_serializing_if = "is_one")]
    pub patience_min_units: u32,
    /// API 0.2.29. The retreat rule. Default: none (the squad fights on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retreat: Option<BotRetreat>,
}

fn one_unit() -> u32 {
    1
}
// Defaults are not written, so a profile of an older API keeps the same encoding and the same hash.
fn is_zero(value: &u32) -> bool {
    *value == 0
}
fn is_one(value: &u32) -> bool {
    *value == 1
}
fn is_false(value: &bool) -> bool {
    !*value
}

/// API 0.2.29. A squad that loses a fight turns back to its anchor. The strength of a side is the
/// health of its armed units (own: the units of the squad; enemy: the armed enemy units in sight)
/// within `enemy_radius` of the centre of the squad. The squad retreats when its strength times 100
/// is below the enemy strength times `strength_percent` (60: it retreats when it has less than
/// 60 percent of the enemy health). It walks to the anchor with the move order, and does not
/// attack again before `regroup_secs` have passed since it turned back. Only what the slot sees
/// counts: an enemy that the squad cannot see does not make it retreat. An attack that the
/// patience started (`patience_secs`, the army below `min_units`) is the last resort and never retreats.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotRetreat {
    pub enemy_radius: f32,
    pub strength_percent: u32,
    pub regroup_secs: u32,
}
