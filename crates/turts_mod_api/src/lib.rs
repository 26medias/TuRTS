//! Public mod API: content ids, package schema types, the UnitRegistry trait, ModError.

pub mod armour;
pub mod assets;
pub mod bots;
pub mod content;
pub mod effects;
pub mod error;
pub mod ids;
pub mod input;
pub mod interface;
pub mod keys;
pub mod lock;
pub mod options;
pub use options::*;
pub mod orders;
pub mod reason;
pub mod registry;
pub mod schema;
pub use effects::{DamagedEffects, EffectBlend, EffectCost, EffectLayer, EffectLayerKind};
pub mod terrain;
pub use terrain::*;
pub mod utilities;
pub use utilities::*;
pub mod stats;
pub mod visibility;
pub mod written;
pub use visibility::*;

pub use assets::{AssetsDef, CursorAsset, FileAsset, ImageAsset};
pub use bots::*;
pub use content::{
    ContentCatalog, ContentRef, ResolvedAmmo, ResolvedConstructor, ResolvedConveyor, ResolvedCost,
    ResolvedDropOff, ResolvedDropOffEffect, ResolvedDropOffRule, ResolvedEffect, ResolvedGatherer,
    ResolvedInventory, ResolvedItemStack, ResolvedMachine, ResolvedNode, ResolvedProducer,
    ResolvedProduction, ResolvedRecipe, ResolvedResearchStation, ResolvedTechnology, ResolvedUnit,
    ResolvedWeapon, SourceDef,
};
pub use error::ModError;
pub use ids::{ContentId, PackageId, UnitTypeId};
pub use input::{
    ActionDef, Binding, Button, EngineOverride, InputMapDef, KNOWN_KEY_CODES, Mod,
    RESERVED_BROWSER_KEYS, WheelDirection,
};
pub use interface::{
    ActionField, AlertDef, AlertKind, AlertTrigger, Anchor, At, BarStyle, ButtonAction, ButtonIcon,
    CameraDef, CameraStart, DEFAULT_ALERT_ROW_SECS, DEFAULT_NOTICE_SECS, Dimension, Direction,
    Fill, FloatTextStyle, GuidePage, HintCondition, HintDef, HintKind, HintTarget, IconField,
    InterfaceDef, ItemField, LabelShow, LabelStyle, LightDef, LineStyle, MAX_MUSIC_FADE_SECS,
    MAX_PLAYLIST_TRACKS, MusicDef, OutcomeKind, OutcomeReasonKind, OwnUnitState, OwnerMarkerShape,
    OwnerMarkerStyle, Placement as WidgetPlacement, PlacementStyle, PlaylistOrder, Predicate,
    PrimaryField, Primitive, RepairStateKind, Size, SoundWhen, Source, StatField, SupplySide,
    TextAlign, TextValue, TooltipStyle, UiSoundsDef, UnitPresentation, Value, Widget, WorldPoint,
    WorldStyle,
};
pub use lock::{LockEntry, Lockfile};
pub use orders::{
    Behaviour, Capability, CardCell, DEFAULT_QUEUE_DEPTH, EngagePolicy, FirePolicy, OrderDef,
    OrderRulesDef, SmartOrder, SmartTarget, TargetKind,
};
pub use reason::ReasonKey;
pub use registry::UnitRegistry;
pub use schema::{
    AcquireDef, AmmoDef, AnimationClipDef, AnimationClipSettings, Antialiasing, ArmourCurve,
    ArmourDef, ArmourStat, AttachmentNode, BalanceAmount, BeltLinePlacement, CancelRefunds,
    CombatDef, ConstructProgress, ConstructorDef, ContentsPolicy, ConvertDef, ConveyorDef, Cost,
    CostSource, DamageBonus, DamageCell, DamagedEffect, DefeatClause, DistanceFogDef, DropOffDef,
    DropOffEffect, DropOffRule, EffectDef, EffectKind, EnvironmentDef, ExecutionContext, Exports,
    ExtractorDef, Facing, FieldArmour, FieldDef, FieldRepair, Footprint, GathererDef, GroundDef,
    GroundOverlayDef, GroundPatchDef, GroundRally, HealthDef, IncomeDef, InserterDef, InventoryDef,
    ItemStack, LossEffect, MAX_FLIGHT_HEIGHT, MachineDef, Manifest, MapDef, MapSize, MatchDef,
    ModelAnimations, ModelAttachment, ModelDef, ModelLod, MovementDef, MovementLayer, NodeDef,
    NodePlacement, NodeSpin, OnHitDef, PackageKind, PaymentPolicy, PlacedNode, Placement,
    PoweredByDef, ProducerDef, ProductionDef, PropModelDef, Ratio, RecipeDef, RefundRatio,
    RemovalDef, RepairCost, RepairerDef, ResearchStationDef, ResourceDef, ResourceKind, RunRefunds,
    Shape, ShortEffect, SitePlacementDef, SlotEconomyInit, SlotRelation, StartOrder, StartPolicy,
    StartTarget, StatKind, StatOp, StatusEffect, SupplyAmount, SupplyCounts, SupplyScope,
    TargetFilter, TargetLayers, TechnologyDef, UniqueMap, UnitDef, UpkeepDef, VictoryRule,
    VisualDef, VisualEffectDef, VisualEffectRefs, VisualEffectsDef, VisualTarget, WeaponDef,
    WeaponRangeMode, WeaponStat, WhenShort, WorldPos,
};

pub use written::Written;
pub mod field;
pub mod ground_layers;

pub use ground_layers::{
    CliffDef, DecorKeepOutDef, DecorModelDef, DecorTerrainDef, DecorationDef, GroundLayerDef,
    GroundLayersDef, GroundShapeDef, GroundShapeKind, GroundVariationDef, RampDef,
};
pub use schema::{BeltLookDef, BeltSurfaceDef};
pub use schema::{DEFAULT_STALEMATE_WARN_SECS, StalemateDrawDef};
pub use schema::{PropDef, SiteLookDef, WorkActivity, WorkPropDef, WreckDef};

/// Version of the engine API that this crate defines.
pub const ENGINE_API_VERSION: &str = "0.2.40";

/// Engine API versions released by the project, in ascending order.
pub const RELEASED_ENGINE_APIS: &[&str] = &[
    "0.1.0", "0.2.0", "0.2.1", "0.2.2", "0.2.3", "0.2.4", "0.2.5", "0.2.6", "0.2.7", "0.2.8",
    "0.2.9", "0.2.10", "0.2.11", "0.2.12", "0.2.13", "0.2.14", "0.2.15", "0.2.16", "0.2.17",
    "0.2.18", "0.2.19", "0.2.20", "0.2.21", "0.2.22", "0.2.23", "0.2.24", "0.2.25", "0.2.26",
    "0.2.27", "0.2.28", "0.2.29", "0.2.30", "0.2.31", "0.2.32", "0.2.33", "0.2.34", "0.2.35",
    "0.2.36", "0.2.37", "0.2.38", "0.2.39", "0.2.40",
];

/// The number of player slots of a match, which is the number of seats that the lobby offers
/// (design 6.7.5, "The seat count is the player-slot count"; 2 in MP1). The simulation, the server
/// and the packer read this one constant; a match file or map file does not declare it (design
/// 6.10 row H15: one different colour for each seat).
pub const SLOT_COUNT: u8 = 2;

/// Capabilities that package manifests may request. `scripts.server` (API 0.2.19) lets a Game
/// package export script files that the server runs; the capability and `exports.scripts` go
/// together (design 3).
pub const KNOWN_CAPABILITIES: &[&str] = &[SCRIPTS_SERVER_CAPABILITY];

/// The capability of a package that exports server scripts (API 0.2.19).
pub const SCRIPTS_SERVER_CAPABILITY: &str = "scripts.server";

/// The most script files that a package can export (API 0.2.19, design 3).
pub const MAX_SCRIPT_FILES: usize = 16;

/// The most bytes of script source that a package can hold in all its script files (API 0.2.19).
pub const MAX_SCRIPT_BYTES: usize = 256 * 1024;

/// The most characters of the manifest `title` (API 0.2.22). The match host takes the same limit
/// for the title of a game on its list (`scripts/host/turts_host.py`).
pub const MAX_TITLE_CHARS: usize = 60;

#[cfg(test)]
mod tests {
    use super::{DEFAULT_QUEUE_DEPTH, ENGINE_API_VERSION, RELEASED_ENGINE_APIS};

    #[test]
    fn released_list_ends_with_engine_version() {
        assert_eq!(
            RELEASED_ENGINE_APIS.last().copied(),
            Some(ENGINE_API_VERSION)
        );
    }

    #[test]
    fn current_release_and_historical_versions_are_stable() {
        assert_eq!(ENGINE_API_VERSION, "0.2.40");
        assert_eq!(RELEASED_ENGINE_APIS.len(), 41);
        assert_eq!(RELEASED_ENGINE_APIS[4], "0.2.3");
        assert_eq!(RELEASED_ENGINE_APIS[15], "0.2.14");
        assert_eq!(RELEASED_ENGINE_APIS[16], "0.2.15");
    }

    #[test]
    fn order_queue_default_is_sixteen() {
        assert_eq!(DEFAULT_QUEUE_DEPTH, 16);
    }
}
