//! Typed API 0.2 references and resolved content catalog entries.

use std::collections::BTreeMap;

use crate::{ContentId, schema::*};

/// A qualified reference as authored in RON. Runtime validation resolves this into `ContentId`.
pub type ContentRef = String;

/// A definition paired with its archive path for source-aware diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceDef<T> {
    pub file: String,
    pub value: T,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedInventory {
    pub capacity: u64,
    pub accepts: Vec<ContentId>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedGatherer {
    pub items: Vec<ContentId>,
    /// Whole items each second. It is 0 when `gather_per_second_milli` is set.
    pub gather_per_second: u64,
    /// API 0.2.20: thousandths of an item each second. When it is set, it is the rate.
    pub gather_per_second_milli: Option<u64>,
    pub unload_per_second: u64,
    pub interaction_range: f32,
    /// API 0.2.35: see `GathererDef::pass_own_gatherers`.
    pub pass_own_gatherers: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedDropOffEffect {
    Store,
    Convert { balance: ContentId, per_item: u64 },
}
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedDropOffRule {
    pub item: ContentId,
    pub effect: ResolvedDropOffEffect,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedDropOff {
    pub rules: Vec<ResolvedDropOffRule>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedProducer {
    pub recipes: Vec<ContentId>,
    pub queue_capacity: u16,
    pub spawn_offsets: Vec<WorldPos>,
    pub when_short: Vec<WhenShort>,
}
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ResolvedConstructor {
    pub buildings: Vec<ContentId>,
    pub concurrent_sites: u16,
    pub queue_capacity: u16,
    pub progress: ConstructProgress,
    pub when_short: Vec<WhenShort>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedConveyor {
    pub slots_per_piece: u8,
    pub slots_per_second: u64,
    pub accepts: Vec<ContentId>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMachine {
    pub recipe: ContentId,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedResearchStation {
    pub technologies: Vec<ContentId>,
    pub queue_capacity: u16,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAmmo {
    pub item: ContentId,
    pub per_shot: u64,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedWeapon {
    pub damage_type: Option<ContentRef>,
    pub bonus: Vec<DamageBonus>,
    pub range: f32,
    pub range_mode: crate::WeaponRangeMode,
    pub cooldown_ms: u64,
    pub damage: u64,
    pub ammo: Option<ResolvedAmmo>,
    pub targets: TargetFilter,
    pub when_short: Vec<WhenShort>,
    /// API 0.2.26: effects of a hit.
    pub on_hit: Vec<crate::OnHitDef>,
    /// API 0.2.26: the weapon channels a conversion instead of shooting.
    pub convert: Option<crate::ConvertDef>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedUnit {
    pub terrain_class: Option<ContentId>,
    pub terrain_cargo: Option<crate::TerrainCargoDef>,
    pub terrain_foundation: Option<crate::TerrainFoundation>,
    pub terrain_tools: Vec<ContentId>,
    /// Validated API16 sight circle. It contains no private runtime facts.
    pub vision: Option<crate::visibility::VisionDef>,
    pub armour: Option<ArmourDef>,
    pub acquire: Option<AcquireDef>,
    pub id: ContentId,
    pub name: String,
    pub footprint: Footprint,
    pub movement: Option<MovementDef>,
    pub inventory: Option<ResolvedInventory>,
    pub gatherer: Option<ResolvedGatherer>,
    pub drop_off: Option<ResolvedDropOff>,
    pub producer: Option<ResolvedProducer>,
    pub constructor: Option<ResolvedConstructor>,
    /// API 0.2.14: validated repair definition with qualified Balance references.
    pub repairer: Option<RepairerDef>,
    pub placement: Option<SitePlacementDef>,
    pub build_area: Option<f32>,
    pub output_inventory: Option<ResolvedInventory>,
    pub extractor: Option<ExtractorDef>,
    pub conveyor: Option<ResolvedConveyor>,
    pub inserter: Option<InserterDef>,
    pub machine: Option<ResolvedMachine>,
    pub research: Option<ResolvedResearchStation>,
    pub health: Option<HealthDef>,
    pub weapon: Option<ResolvedWeapon>,
    pub removal: Option<RemovalDef>,
    /// Validated supply rows with qualified resource references.
    pub provides: Vec<SupplyAmount>,
    pub consumes: Vec<SupplyAmount>,
    /// Validated balance reference. The server converts its period at boot.
    pub income: Option<IncomeDef>,
    /// API 0.2.25, G13: validated upkeep rows with qualified balance references.
    pub upkeep: Vec<UpkeepDef>,
    /// API 0.2.25, G15: the validated source rule.
    pub powered_by: Option<PoweredByDef>,
    /// API 0.2.26: the field that the unit gives to the units near it.
    pub field: Option<crate::FieldDef>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedNode {
    pub id: ContentId,
    pub name: String,
    pub item: ContentId,
    pub radius: f32,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCost {
    pub resource: ContentId,
    pub amount: u64,
    pub source: CostSource,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProduction {
    pub id: ContentId,
    pub name: String,
    pub output_unit: ContentId,
    pub duration_ms: u64,
    pub costs: Vec<ResolvedCost>,
    pub payment: PaymentPolicy,
    pub cancel_refunds: CancelRefunds,
    /// API 0.2.25, G11: validated units and technologies that the owner needs.
    pub requires: Vec<ContentId>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedItemStack {
    pub item: ContentId,
    pub amount: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRecipe {
    pub id: ContentId,
    pub name: String,
    pub inputs: Vec<ResolvedItemStack>,
    pub outputs: Vec<ResolvedItemStack>,
    pub duration_ms: u64,
    pub cancel_refunds: RunRefunds,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedEffect {
    ArmourModifier {
        unit: ContentId,
        stat: ArmourStat,
        add: u64,
    },
    WeaponModifier {
        unit: ContentId,
        stat: WeaponStat,
        add: u64,
    },
    /// API 0.2.31.
    StatModifier {
        stat: crate::StatKind,
        unit: ContentId,
        recipe: Option<ContentId>,
        resource: Option<ContentId>,
        op: crate::StatOp,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTechnology {
    pub id: ContentId,
    pub name: String,
    pub prerequisites: Vec<ContentId>,
    pub duration_ms: u64,
    pub costs: Vec<ResolvedCost>,
    pub payment: PaymentPolicy,
    pub cancel_refunds: CancelRefunds,
    pub effects: Vec<ResolvedEffect>,
}

/// Fully resolved definitions, keyed by their package-qualified ids.
#[derive(Debug, Clone, PartialEq)]
pub struct ContentCatalog {
    pub terrain_materials: BTreeMap<ContentId, crate::ResolvedTerrainMaterial>,
    pub terrain_movement_classes: BTreeMap<ContentId, crate::ResolvedTerrainMovementClass>,
    pub terrain_tools: BTreeMap<ContentId, crate::ResolvedTerrainTool>,
    /// API 0.2.18 (M6): validated utility types.
    pub utilities: BTreeMap<ContentId, crate::ResolvedUtility>,
    /// Validated profiles with qualified references. Host factories activate separately.
    pub bots: BTreeMap<ContentId, crate::bots::BotDef>,
    pub combat: Option<CombatDef>,
    pub resources: BTreeMap<ContentId, ResourceDef>,
    pub units: BTreeMap<ContentId, ResolvedUnit>,
    pub nodes: BTreeMap<ContentId, ResolvedNode>,
    pub production: BTreeMap<ContentId, ResolvedProduction>,
    pub recipes: BTreeMap<ContentId, ResolvedRecipe>,
    pub technologies: BTreeMap<ContentId, ResolvedTechnology>,
    pub orders: BTreeMap<ContentId, crate::orders::OrderDef>,
    /// Package-authored per-unit order queue depth (default 16).
    pub order_queue_depths: BTreeMap<crate::PackageId, u8>,
    /// The smart rules of each package (`orders/rules.ron`, `smart`). The server reads them to
    /// give a new unit the order that a right-click on its rally target would give (design 6.5).
    pub smart_orders: BTreeMap<crate::PackageId, Vec<crate::SmartOrder>>,
    pub source_files: BTreeMap<ContentId, String>,
}
