//! Package schema types for API 0.2 (0.2.4 adds the types of design 6.10, revision 6.2).

use crate::orders::CardCell;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{MapAccess, Visitor},
};
use std::{collections::BTreeMap, fmt};

pub type ContentRef = String;

/// What a package is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PackageKind {
    Game,
    Library,
}

/// Where a package runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutionContext {
    Server,
    Client,
    Shared,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Footprint {
    Circle { radius: f32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapSize {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldPos {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Shape {
    Capsule { radius: f32, height: f32 },
    Cuboid { x: f32, y: f32, z: f32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exports {
    pub units: Vec<String>,
    pub maps: Vec<String>,
    pub visuals: Vec<String>,
    pub resources: Vec<String>,
    pub nodes: Vec<String>,
    pub production: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub technologies: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orders: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interface: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<String>,
    /// API 0.2.4, row A1: files of type `CombatDef`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub combat: Vec<String>,
    /// API 0.2.4, row A2: files of type `MatchDef`. The key is `match` in RON.
    #[serde(default, rename = "match", skip_serializing_if = "Vec::is_empty")]
    pub match_files: Vec<String>,
    /// API 0.2.4, row A3: files of type `VisualEffectsDef`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub visual_effects: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain_materials: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain_movement_classes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain_tools: Vec<String>,
    /// API 0.2.15: portable bot profiles. Loading a profile does not install it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bots: Vec<String>,
    /// API 0.2.18 (M6): underground utility types.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub utilities: Vec<String>,
    /// API 0.2.19: script files (`.rn`) that the server runs. Only a Game package can export
    /// scripts, and the capability `scripts.server` goes with them (design 3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<String>,
}

/// A map that rejects duplicate keys during deserialization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct UniqueMap<K, V>(pub BTreeMap<K, V>);

impl<'de, K, V> Deserialize<'de> for UniqueMap<K, V>
where
    K: Deserialize<'de> + Ord + fmt::Display,
    V: Deserialize<'de>,
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MapVisitor<K, V>(std::marker::PhantomData<(K, V)>);
        impl<'de, K, V> Visitor<'de> for MapVisitor<K, V>
        where
            K: Deserialize<'de> + Ord + fmt::Display,
            V: Deserialize<'de>,
        {
            type Value = UniqueMap<K, V>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map with unique keys")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut map = BTreeMap::new();
                while let Some((key, value)) = access.next_entry()? {
                    if map.insert(key, value).is_some() {
                        return Err(serde::de::Error::custom("duplicate map key"));
                    }
                }
                Ok(UniqueMap(map))
            }
        }
        deserializer.deserialize_map(MapVisitor(std::marker::PhantomData))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    /// API 0.2.22: the name of the game that a player reads (the game menu, the lobby, the host
    /// list). Up to `MAX_TITLE_CHARS` characters. Empty (also when it is not written): the menu
    /// shows the package id and version. It is a plain string in RON (`title: "Holdfast"`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub version: String,
    pub kind: PackageKind,
    pub engine_api: String,
    pub dependencies: UniqueMap<String, String>,
    pub exports: Exports,
    pub context: ExecutionContext,
    pub capabilities: Vec<String>,
    pub license: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ResourceKind {
    Balance,
    Item,
    /// API 0.2.4, row S1: a count of units that exist. A `Supply` resource has no balance.
    Supply {
        scope: SupplyScope,
        counts: SupplyCounts,
    },
}

/// Who shares a `Supply` resource. `Network` is a later API (design 6.10, "additive later").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum SupplyScope {
    Slot,
    /// API 0.2.18 (M6): counted per connected network of the one utility type that carries it.
    Network,
}

/// What a `Supply` resource counts. `Queued` is reserved: the packer refuses it (row S1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum SupplyCounts {
    Completed,
    Queued,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceDef {
    pub id: String,
    pub name: String,
    pub unit_name: String,
    pub kind: ResourceKind,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementDef {
    pub speed: f32,
    /// API 0.2.26 (flight): the layer that the unit moves in. Absent means `Ground`.
    #[serde(default, skip_serializing_if = "MovementLayer::is_ground")]
    pub layer: MovementLayer,
}

/// API 0.2.26 (flight): the movement layer of a unit type.
///
/// A `Ground` unit follows the terrain, stops at obstacles and at other ground units, and moves
/// as a flock. An `Air` unit flies over ground obstacles, terrain steps and ground units. Air
/// units keep their own spacing from each other. The client draws an air unit `height` world
/// units above the ground. A weapon declares which layers it can hit (`TargetFilter::layers`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum MovementLayer {
    #[default]
    Ground,
    Air {
        height: f32,
    },
}

impl MovementLayer {
    pub fn is_ground(&self) -> bool {
        matches!(self, Self::Ground)
    }

    pub fn is_air(&self) -> bool {
        matches!(self, Self::Air { .. })
    }

    /// The flight height in world units. A ground unit has none (0).
    pub fn height(&self) -> f32 {
        match self {
            Self::Ground => 0.0,
            Self::Air { height } => *height,
        }
    }
}

/// The most world units of flight height that a package can ask for (API 0.2.26).
pub const MAX_FLIGHT_HEIGHT: f32 = 50.0;

impl MovementDef {
    /// A ground mover with this speed.
    pub fn ground(speed: f32) -> Self {
        Self {
            speed,
            layer: MovementLayer::Ground,
        }
    }

    pub fn is_air(&self) -> bool {
        self.layer.is_air()
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryDef {
    pub capacity: u64,
    pub accepts: Vec<ContentRef>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GathererDef {
    pub items: Vec<ContentRef>,
    /// Whole items each second. Write this or `gather_per_second_milli`, not both.
    #[serde(default)]
    pub gather_per_second: u64,
    /// API 0.2.20: thousandths of an item each second (1500 is 1.5 items each second), for a
    /// rate that is not whole. The sim adds the rate each tick with an exact remainder, so the
    /// total after any number of ticks is the exact product of the rate and the time, rounded
    /// down once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gather_per_second_milli: Option<u64>,
    pub unload_per_second: u64,
    pub interaction_range: f32,
    /// API 0.2.35: gatherers of this type pass through the gatherers of the same owner while both
    /// are on a gather order (they do not push, steer round or stop each other). They still collide
    /// with every other body. Default false: the gatherers push each other as any own units do.
    /// Each such gatherer also drives to its own place on the ring round its node or drop-off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pass_own_gatherers: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum DropOffEffect {
    Store,
    Convert { balance: ContentRef, per_item: u64 },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DropOffRule {
    pub item: ContentRef,
    pub effect: DropOffEffect,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DropOffDef {
    pub rules: Vec<DropOffRule>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProducerDef {
    pub recipes: Vec<ContentRef>,
    pub queue_capacity: u16,
    pub spawn_offsets: Vec<WorldPos>,
    /// API 0.2.4, row U6.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when_short: Vec<WhenShort>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Facing {
    PosX,
    NegX,
    PosY,
    NegY,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractorDef {
    pub per_second: u64,
    pub interaction_range: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConveyorDef {
    pub slots_per_piece: u8,
    pub slots_per_second: u64,
    pub accepts: Vec<ContentRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InserterDef {
    pub reach: f32,
    pub swing_ms: u64,
    pub return_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRefunds {
    pub running: RefundRatio,
    pub output_blocked: RefundRatio,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeDef {
    pub id: String,
    pub name: String,
    pub inputs: Vec<ItemStack>,
    pub outputs: Vec<ItemStack>,
    pub duration_ms: u64,
    pub cancel_refunds: RunRefunds,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineDef {
    pub recipe: ContentRef,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealthDef {
    pub max: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum SlotRelation {
    Other,
    Same,
    Any,
    /// API 0.2.4, row L1: a slot of the own team (the own slot included).
    Ally,
    /// API 0.2.4, row L1: a slot of another team.
    Enemy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetFilter {
    pub slots: SlotRelation,
    /// API 0.2.26 (flight): the movement layers that the weapon can hit. Absent means `Ground`.
    #[serde(default, skip_serializing_if = "TargetLayers::is_ground")]
    pub layers: TargetLayers,
}

impl TargetFilter {
    /// A filter that hits the ground layer only (the rule before API 0.2.26).
    pub const fn new(slots: SlotRelation) -> Self {
        Self {
            slots,
            layers: TargetLayers::Ground,
        }
    }

    /// The weapon can hit a target of this layer (`air` is true for a unit in the Air layer).
    pub fn hits_layer(&self, air: bool) -> bool {
        self.layers.hits(air)
    }
}

/// API 0.2.26 (flight): the movement layers that a weapon can hit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TargetLayers {
    #[default]
    Ground,
    Air,
    Both,
}

impl TargetLayers {
    pub fn is_ground(&self) -> bool {
        *self == Self::Ground
    }

    pub fn hits(self, air: bool) -> bool {
        match self {
            Self::Ground => !air,
            Self::Air => air,
            Self::Both => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AmmoDef {
    pub item: ContentRef,
    pub per_shot: u64,
}

/// How a weapon measures its authored range (API 0.2.8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WeaponRangeMode {
    #[default]
    Centre,
    Surface,
    /// Range to the target footprint, without adding the source radius (API 0.2.12).
    TargetSurface,
}

impl WeaponRangeMode {
    pub fn is_centre(&self) -> bool {
        *self == Self::Centre
    }

    /// Convert authored reach to center distance. Centre preserves the old arithmetic.
    pub fn centre_reach(self, range: f32, source_radius: f32, target_radius: f32) -> f32 {
        match self {
            Self::Centre => range,
            Self::TargetSurface => (range + target_radius).min(f32::MAX),
            Self::Surface => (range + source_radius + target_radius).min(f32::MAX),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponDef {
    pub range: f32,
    #[serde(default, skip_serializing_if = "WeaponRangeMode::is_centre")]
    pub range_mode: WeaponRangeMode,
    pub cooldown_ms: u64,
    pub damage: u64,
    pub ammo: Option<AmmoDef>,
    pub targets: TargetFilter,
    /// API 0.2.4, row U2: a damage type of the combat table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damage_type: Option<ContentRef>,
    /// API 0.2.12: additive rows that match a target class or tag.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bonus: Vec<DamageBonus>,
    /// API 0.2.4, row U6.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when_short: Vec<WhenShort>,
    /// API 0.2.26 (status effects): effects that a hit puts on the target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_hit: Vec<OnHitDef>,
    /// API 0.2.26 (take control): the weapon does not shoot. It channels on a target in range and
    /// changes the owner of the target when the channel ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub convert: Option<ConvertDef>,
}

/// API 0.2.26 (status effects): the closed list of effects that a hit can apply.
///
/// - `Stun`: the target can neither fire nor move.
/// - `Slow { percent }`: the target moves at `percent` percent of its speed (1 to 99).
/// - `DisableWeapon`: the target cannot fire; it can still move.
///
/// Rules, in the package guide: one effect of each kind is active on a target. A new hit of the
/// same kind sets the end to the later of the old end and the new end (refresh, no stacking); a
/// `Slow` keeps the stronger (lower) percent while both are active. Different kinds are active
/// together. A hit that kills the target applies nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum StatusEffect {
    Stun,
    Slow { percent: u8 },
    DisableWeapon,
}

/// API 0.2.26 (status effects): one effect of a weapon hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnHitDef {
    pub effect: StatusEffect,
    /// How long the effect lasts, from the tick of the hit. Above 0.
    pub duration_ms: u64,
    /// Only a target with one of these armour classes or armour tags takes the effect (the same
    /// name space as `weapon.bonus`). Empty: every target takes it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub against: Vec<ContentRef>,
}

/// API 0.2.26 (take control): a weapon that converts a target.
///
/// The weapon picks a target as any weapon does (`targets`, `layers`, range, fog). While the same
/// target stays legal and in range, the channel runs. When it has run `channel_ms`, the target
/// changes its owner to the owner of the weapon. The channel starts again from 0 when the target
/// leaves range, dies, or stops being a legal target, and, when `break_on_damage` is set, when
/// the converter loses health.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConvertDef {
    pub channel_ms: u64,
    /// The channel starts again when the converter loses health.
    #[serde(default)]
    pub break_on_damage: bool,
    /// Only a target with one of these armour classes or tags can be converted. Empty: any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub against: Vec<ContentRef>,
}

/// API 0.2.26 (fields): a bonus that a unit gives to units near it.
///
/// A unit inside `radius` of the source (centre distance) that matches `slots` and `affects` gets
/// the weapon and armour modifiers, and the repair. The bonuses use the rules of research
/// (`WeaponModifier`, `ArmourModifier`: docs/modding/damage.md). A unit takes the effect of one
/// source of each source type: two Pylons do not stack, a Pylon and a Beacon do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldDef {
    pub radius: f32,
    /// Which slots get the effect, from the point of view of the owner of the source. Absent: the
    /// own slot (`Same`).
    #[serde(default = "field_same", skip_serializing_if = "field_is_same")]
    pub slots: SlotRelation,
    /// Only a unit with one of these armour classes or tags gets the effect. Empty: every unit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affects: Vec<ContentRef>,
    /// Added to the damage of each hit of a unit inside (a `WeaponModifier` of Damage).
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub weapon_damage: u64,
    /// Armour changes of a unit inside (an `ArmourModifier` for each row).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub armour: Vec<FieldArmour>,
    /// Health that a damaged unit inside gets back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<FieldRepair>,
}

fn field_same() -> SlotRelation {
    SlotRelation::Same
}

fn field_is_same(value: &SlotRelation) -> bool {
    *value == SlotRelation::Same
}

/// API 0.2.26 (fields): one armour row of a field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldArmour {
    pub stat: ArmourStat,
    pub add: u64,
}

/// API 0.2.26 (fields): `amount` health every `period_ms`, at the ticks where the match tick is a
/// multiple of the period (all units of one field heal together).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldRepair {
    pub amount: u64,
    pub period_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ContentsPolicy {
    Destroy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemovalDef {
    pub by_command: bool,
    pub contents: ContentsPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum WeaponStat {
    Damage,
}

/// API 0.2.31: a stat that a technology can change (`EffectDef::StatModifier`). Each stat has one
/// unit of number for `StatOp::Add`; `unit` of the effect names the unit type that the stat belongs
/// to. The list and the units are in the package guide ("Research effects of API 0.2.31").
///
/// | stat | the unit type | `Add` counts |
/// | --- | --- | --- |
/// | `MoveSpeed` | `movement.speed` | thousandths of a world unit each second |
/// | `SightRadius` | `vision.radius` | thousandths of a world unit |
/// | `MaxHealth` | `health.max` | health points |
/// | `WeaponRange` | `weapon.range` | thousandths of a world unit |
/// | `WeaponCooldown` | `weapon.cooldown_ms` | milliseconds |
/// | `ProductionTime` | the producer; `recipe` limits it to one recipe | milliseconds |
/// | `SupplyProvided` | `provides` (`resource` limits it to one resource) | supply points |
/// | `BuildRadius` | `build_area` | thousandths of a world unit |
/// | `RecipeCost` | the producer; `recipe`, `resource` limit it | resource points |
/// | `GatherRate` | `gatherer` | thousandths of an item each second |
/// | `CarryAmount` | `inventory.capacity` | items |
/// | `RepairRate` | `repairer.rate_per_second` | thousandths of a health point each second |
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum StatKind {
    MoveSpeed,
    SightRadius,
    MaxHealth,
    WeaponRange,
    WeaponCooldown,
    ProductionTime,
    SupplyProvided,
    BuildRadius,
    RecipeCost,
    GatherRate,
    CarryAmount,
    RepairRate,
}

/// API 0.2.31: how a `StatModifier` changes a stat. The result of all the modifiers of a stat is
/// `round((base + sum of all Add) x (100 + sum of all Percent) / 100)`, with one rounding (half up)
/// at the end, so the order of the research never changes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum StatOp {
    /// Add a signed number, in the unit of the stat (table of `StatKind`).
    Add(i64),
    /// Change by a signed whole percent of the sum of the base and all `Add` (`Percent(-20)` is 20 percent less).
    Percent(i32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum EffectDef {
    ArmourModifier {
        unit: ContentRef,
        stat: ArmourStat,
        add: u64,
    },
    WeaponModifier {
        unit: ContentRef,
        stat: WeaponStat,
        add: u64,
    },
    /// API 0.2.31: change a stat of a unit type for the slot that researched the technology.
    StatModifier {
        stat: StatKind,
        unit: ContentRef,
        /// `ProductionTime` and `RecipeCost` only: the one recipe of the producer that the effect
        /// changes. Absent: every recipe of the producer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recipe: Option<ContentRef>,
        /// `SupplyProvided` and `RecipeCost` only: the one resource that the effect changes.
        /// Absent: every resource.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resource: Option<ContentRef>,
        op: StatOp,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TechnologyDef {
    pub id: String,
    pub name: String,
    pub prerequisites: Vec<ContentRef>,
    pub duration_ms: u64,
    pub costs: Vec<Cost>,
    pub payment: PaymentPolicy,
    pub cancel_refunds: CancelRefunds,
    pub effects: Vec<EffectDef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStationDef {
    pub technologies: Vec<ContentRef>,
    pub queue_capacity: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeltLinePlacement {
    pub conveyor: ContentRef,
    pub owner_slot: u8,
    pub start: WorldPos,
    pub facing: Facing,
    pub pieces: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitDef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain_class: Option<ContentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain_cargo: Option<crate::TerrainCargoDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain_foundation: Option<crate::TerrainFoundation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain_tools: Vec<ContentRef>,
    /// API16: completed-unit sight; absence contributes no sight in fog mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<crate::visibility::VisionDef>,
    pub id: String,
    pub name: String,
    pub footprint: Footprint,
    #[serde(deserialize_with = "required_option")]
    pub movement: Option<MovementDef>,
    #[serde(deserialize_with = "required_option")]
    pub inventory: Option<InventoryDef>,
    #[serde(deserialize_with = "required_option")]
    pub gatherer: Option<GathererDef>,
    #[serde(deserialize_with = "required_option")]
    pub drop_off: Option<DropOffDef>,
    #[serde(deserialize_with = "required_option")]
    pub producer: Option<ProducerDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_inventory: Option<InventoryDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extractor: Option<ExtractorDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conveyor: Option<ConveyorDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inserter: Option<InserterDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub research: Option<ResearchStationDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<HealthDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon: Option<WeaponDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removal: Option<RemovalDef>,
    /// API 0.2.4, row U1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armour: Option<ArmourDef>,
    /// API 0.2.4, row U4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acquire: Option<AcquireDef>,
    /// API 0.2.4, row U5.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<SupplyAmount>,
    /// API 0.2.4, row U5.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consumes: Vec<SupplyAmount>,
    /// API 0.2.4, row U7.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub income: Option<IncomeDef>,
    /// API 0.2.25, G13: the costs that the owner pays while the unit lives.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upkeep: Vec<UpkeepDef>,
    /// API 0.2.25, G15: the source that the unit needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub powered_by: Option<PoweredByDef>,
    /// API 0.2.4, row U8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawn_order: Option<StartOrder>,
    /// API 0.2.4, row K1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constructor: Option<ConstructorDef>,
    /// API 0.2.4, row K2: the unit can be built on a site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<SitePlacementDef>,
    /// API 0.2.4, row K3: the radius around the unit in which sites may stand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_area: Option<f32>,
    /// API 0.2.4, row R1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repairer: Option<RepairerDef>,
    /// API 0.2.26 (fields): a bonus that the unit gives to the units near it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<FieldDef>,
}

/// API 0.2.4, row U1: an armour class and a flat reduction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArmourDef {
    pub class: ContentRef,
    #[serde(default)]
    pub flat: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<ContentRef>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub points: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flat_by_type: Vec<(ContentRef, u64)>,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

/// API 0.2.12: one additive weapon bonus against a target class or tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DamageBonus {
    pub against: ContentRef,
    pub add: u64,
}

/// API 0.2.12: the optional points-based armour curve.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ArmourCurve {
    #[default]
    None,
    Ratio {
        k: Ratio,
    },
    Percent {
        per_point: Ratio,
        #[serde(default = "RefundRatio::one")]
        cap: Ratio,
    },
}

impl ArmourCurve {
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

/// API 0.2.12: a slot-owned armour upgrade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ArmourStat {
    Flat,
    Points,
    FlatByType(ContentRef),
}

/// API 0.2.4, row U4: how far an idle unit looks for a target, and how far it chases one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcquireDef {
    pub range: f32,
    pub leash: f32,
}

/// API 0.2.4, row U5: an amount of a `Supply` resource.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupplyAmount {
    pub resource: ContentRef,
    pub amount: u64,
}

/// API 0.2.4, row U7: `amount` of a balance resource in each period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncomeDef {
    pub resource: ContentRef,
    pub amount: u64,
    pub period_ms: u32,
}

/// API 0.2.25, G13: what a unit loses while its owner cannot pay its upkeep, or while it has no source in
/// range. A closed list. `DisableWeapon`: the weapon neither fires nor acquires (the same rule as
/// `WhenShort` `Disable` on a weapon). `StopProduction`: the jobs of a producer do not advance; the
/// producer shows a hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LossEffect {
    DisableWeapon,
    StopProduction,
}

/// API 0.2.25, G13: a cost that the owner of a unit pays in each period while the unit lives (fuel
/// for a vehicle, food for infantry). The engine adds the costs of all units of one type that one
/// slot owns and takes the sum from the slot balance in one payment at each period (exact
/// integers; no write for each unit). When the balance cannot pay the whole sum, the whole group
/// of that unit type is "short": the `when_short` effects apply to every unit of the group until
/// a later payment succeeds. The payment is not backfilled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpkeepDef {
    /// A `Balance` resource.
    pub resource: ContentRef,
    pub amount: u64,
    pub period_ms: u32,
    pub when_short: Vec<LossEffect>,
}

/// API 0.2.25, G15: a unit that needs a source of its owner (a pylon, a generator) in range. Without
/// one, the `when_unpowered` effects apply. The engine rechecks it on each tick; the unit works
/// again on the tick that a source is in range again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoweredByDef {
    /// The unit types that are a source. A source counts while it is a finished unit that is alive.
    pub sources: Vec<ContentRef>,
    /// The largest distance between the centres of the two units.
    pub range: f32,
    pub when_unpowered: Vec<LossEffect>,
}

/// API 0.2.4, rows U8 and M3: an order that a unit gets when it spawns or is placed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartOrder {
    pub order: ContentRef,
    pub target: StartTarget,
    #[serde(default)]
    pub ground_rally: GroundRally,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum StartTarget {
    Node(u32),
    Point(WorldPos),
    NearestNode,
}

/// Does a ground rally apply to the spawn order? (design 6.10 row U8)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum GroundRally {
    /// The spawn order ignores a ground rally.
    #[default]
    Ignore,
    /// The ground rally follow order comes first, and the spawn order is queued after it.
    ApplyFirst,
}

/// API 0.2.4, row U6: what a short supply does to one capability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhenShort {
    pub resource: ContentRef,
    pub effect: ShortEffect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ShortEffect {
    /// Progress runs at the ratio (producer and constructor only).
    Rate(Ratio),
    /// The weapon neither fires nor acquires (weapon only).
    Disable,
    /// Reserved: the packer refuses it.
    BlockStart,
}

/// API 0.2.4, row K1: a unit that places sites for buildings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConstructorDef {
    pub buildings: Vec<ContentRef>,
    pub concurrent_sites: u16,
    pub queue_capacity: u16,
    #[serde(default)]
    pub progress: ConstructProgress,
    #[serde(default)]
    pub when_short: Vec<WhenShort>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ConstructProgress {
    #[default]
    Autonomous,
    /// Reserved: the packer refuses it.
    NeedsBuilder { reach: f32 },
}

/// API 0.2.4, row K2: where a unit can stand as a building.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SitePlacementDef {
    pub gap: f32,
    #[serde(default)]
    pub node_clearance: f32,
    #[serde(default)]
    pub in_build_area: bool,
    #[serde(default = "RefundRatio::one")]
    pub site_health: Ratio,
}

/// API 0.2.4, row R1: a unit that heals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairerDef {
    pub rate_per_second: u64,
    pub reach: f32,
    pub cost: Vec<RepairCost>,
    pub targets: TargetFilter,
    #[serde(default)]
    pub classes: Vec<ContentRef>,
    #[serde(default)]
    pub auto_range: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairCost {
    pub resource: ContentRef,
    pub amount: u64,
    pub per_health: u64,
}

fn required_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeDef {
    pub id: String,
    pub name: String,
    pub item: ContentRef,
    pub radius: f32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CostSource {
    SlotBalance,
    ProducerInventory,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cost {
    pub resource: ContentRef,
    pub amount: u64,
    pub source: CostSource,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaymentPolicy {
    ChargeOnQueue,
    ReserveThenCharge,
    /// API 0.2.4, row P1: the cost is charged while the job runs (design 6.4).
    ChargeOverTime,
}
/// A ratio `numerator / denominator`. The packer refuses a denominator of 0 (design 6.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefundRatio {
    pub numerator: u32,
    pub denominator: u32,
}

/// The `Ratio` of design 6.10: the shape of `RefundRatio` (one type, one definition).
pub type Ratio = RefundRatio;

impl RefundRatio {
    /// 0/1: nothing.
    pub const ZERO: RefundRatio = RefundRatio {
        numerator: 0,
        denominator: 1,
    };
    /// 1/1: everything.
    pub const ONE: RefundRatio = RefundRatio {
        numerator: 1,
        denominator: 1,
    };

    /// 1/1, as a function for `#[serde(default = ...)]`.
    pub fn one() -> RefundRatio {
        Self::ONE
    }

    /// True for 0/1 only: the form that `skip_serializing_if` leaves out.
    pub fn is_zero(&self) -> bool {
        *self == Self::ZERO
    }
}

/// 0/1: no refund (the `destroyed` default of design 6.10 row K5).
impl Default for RefundRatio {
    fn default() -> Self {
        Self::ZERO
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelRefunds {
    pub queued: RefundRatio,
    pub running: RefundRatio,
    pub output_blocked: RefundRatio,
    /// API 0.2.4, row K5: the refund when the producer or the site is destroyed.
    #[serde(default, skip_serializing_if = "RefundRatio::is_zero")]
    pub destroyed: RefundRatio,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductionDef {
    pub id: String,
    pub name: String,
    pub output_unit: ContentRef,
    pub duration_ms: u64,
    pub costs: Vec<Cost>,
    pub payment: PaymentPolicy,
    pub cancel_refunds: CancelRefunds,
    /// API 0.2.4, row O8: an input action name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<String>,
    /// API 0.2.4, row O10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<CardCell>,
    /// API 0.2.25, G11: units or technologies that the owner needs before this recipe can be
    /// queued (a producer) or placed (a constructor). A unit counts while the owner has a
    /// finished one alive; a technology counts when the owner has researched it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<ContentRef>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemStack {
    pub item: ContentRef,
    pub amount: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BalanceAmount {
    pub balance: ContentRef,
    pub amount: u64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub unit: ContentRef,
    pub owner_slot: u8,
    pub pos: WorldPos,
    pub contents: Vec<ItemStack>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing: Option<Facing>,
    /// API 0.2.4, row M3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_order: Option<StartOrder>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodePlacement {
    pub node: ContentRef,
    pub pos: WorldPos,
    pub remaining: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotEconomyInit {
    pub slot: u8,
    pub balances: Vec<BalanceAmount>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapDef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain: Option<crate::TerrainDef>,
    /// API16: map knowledge policy; absence preserves AllVisible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<crate::visibility::VisibilityDef>,
    /// Optional client presentation. It never changes the authoritative map dimensions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<EnvironmentDef>,
    /// Optional ground presentation. It never participates in simulation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<GroundDef>,
    pub id: String,
    pub size: MapSize,
    pub placements: Vec<Placement>,
    pub nodes: Vec<NodePlacement>,
    #[serde(deserialize_with = "unique_slot_economy")]
    pub slot_economy: Vec<SlotEconomyInit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub belts: Vec<BeltLinePlacement>,
}

fn unique_slot_economy<'de, D>(deserializer: D) -> Result<Vec<SlotEconomyInit>, D::Error>
where
    D: Deserializer<'de>,
{
    let entries = Vec::<SlotEconomyInit>::deserialize(deserializer)?;
    let mut slots = std::collections::BTreeSet::new();
    let mut balances = std::collections::BTreeSet::new();
    for entry in &entries {
        if !slots.insert(entry.slot) {
            return Err(serde::de::Error::custom("duplicate slot economy entry"));
        }
        for balance in &entry.balances {
            if !balances.insert((entry.slot, balance.balance.as_str())) {
                return Err(serde::de::Error::custom("duplicate balance seed for slot"));
            }
        }
    }
    Ok(entries)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VisualTarget {
    Unit(ContentRef),
    Node(ContentRef),
    /// API 0.2.39: one item of a resource of `kind: Item`, where the client draws single items (an item on
    /// a belt). The visual is optional: an item with no visual gets a small box. Only `shape`, and `model`
    /// with `asset`, `scale`, `yaw_deg` and `lift`, apply to an item.
    Resource(ContentRef),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualDef {
    pub target: VisualTarget,
    pub shape: Shape,
    /// API 0.2.4, row V2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelDef>,
    /// API 0.2.4, row V4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<VisualEffectRefs>,
    /// API 0.2.28 (G16): a prop that the client shows at the work place of the unit while it works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_prop: Option<WorkPropDef>,
    /// API 0.2.28: how a building looks while it is a site (a stage and a team outline).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<SiteLookDef>,
    /// API 0.2.28: a wreck that stays in the world for a time after the unit died.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wreck: Option<WreckDef>,
    /// API 0.2.40: the look of a belt piece. Only the visual of a unit with `conveyor` has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub belt: Option<BeltLookDef>,
}

/// API 0.2.40: the look of a belt piece (a unit with `conveyor`). It is client presentation only:
/// it never changes a rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeltLookDef {
    /// The height of the carrying surface above the ground, in metres. The items ride on it.
    /// Absent: the top of `shape`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carry_height: Option<f32>,
    /// A moving surface that the engine draws on each piece, at the carrying height. With no
    /// `model`, the engine also draws the bed of the belt in place of `shape`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<BeltSurfaceDef>,
}

/// API 0.2.40: the moving surface of a belt piece. It moves at the speed of the belt. On a piece
/// that turns it is a quarter arc.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeltSurfaceDef {
    /// The width across the belt, in metres: above 0, and at most the pitch of the belt (two
    /// times the footprint radius).
    pub width: f32,
    /// The colour of the surface (`#RRGGBB`). Absent: a dark grey.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
    /// The colour of the cross bars of the surface, one bar for each slot (`#RRGGBB`). Absent: a
    /// light grey.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
}

/// API 0.2.28: a plain shape with a colour (`#RRGGBB`). A prop, a stage and a wreck use it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropDef {
    pub shape: Shape,
    pub colour: String,
}

/// API 0.2.28 (G16): the work that shows a prop. `Survey` is a ground survey (`vision.survey`);
/// `Gather` is a gatherer that takes from a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum WorkActivity {
    Survey,
    Gather,
}

/// API 0.2.28 (G16): a prop at the work place of a unit while it works. A survey works where the
/// unit stands; a gatherer works at its node. `offset` is the distance from that place along the
/// x axis of the map. The prop is client presentation only: it never changes a rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkPropDef {
    pub when: WorkActivity,
    pub prop: PropDef,
    #[serde(default)]
    pub offset: f32,
}

/// API 0.2.28: the look of a building while it is a site. `stage` is a shape that rises from 15
/// percent of its height to the whole height as the site progresses. `outline` draws a ring of the
/// colour of the owner team around the footprint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteLookDef {
    #[serde(default)]
    pub stage: Option<PropDef>,
    #[serde(default)]
    pub outline: bool,
    /// API 0.2.32: a model for the site (a foundation with scaffolding). It stands on the ground at the
    /// place of the building for the whole time of the construction and sinks away at the end,
    /// while the finished model of the unit rises out of the ground.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<PropModelDef>,
}

/// API 0.2.32: a model asset for a site or a wreck. `scale`, `yaw_deg` and `lift` have the meaning that
/// they have in `ModelDef`. The pack check fits the scaled model to the footprint of the unit (0.5 to
/// 1.5 times) and wants its lowest point on the ground.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropModelDef {
    pub asset: ContentRef,
    #[serde(default = "model_scale")]
    pub scale: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yaw_deg: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub lift: f32,
}

/// API 0.2.28: a wreck stays `secs` seconds where a unit of this visual died. It is presentation
/// only: a wreck never blocks a unit and it has no rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WreckDef {
    pub prop: PropDef,
    pub secs: u32,
    /// API 0.2.32: a model for the wreck. The client draws it in place of `prop` when the model is
    /// loaded; `prop` stays the plain shape of a client that has not loaded it yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<PropModelDef>,
}

/// API 0.2.4, row V2: a 3D model for a visual. The three names default to `None`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelDef {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lods: Vec<ModelLod>,
    #[serde(default = "model_scale")]
    pub scale: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animations: Option<ModelAnimations>,
    pub asset: ContentRef,
    #[serde(default)]
    pub team_material: Option<String>,
    #[serde(default)]
    pub turret_node: Option<String>,
    #[serde(default)]
    pub muzzle_node: Option<String>,
    /// API 0.2.30: turn the model about the vertical axis, in degrees, before the unit facing.
    /// The engine looks along +Z. A model whose front is along +X needs -90; along -X, 90; along -Z, 180.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yaw_deg: f32,
    /// API 0.2.30: move the model up, in metres, after the scale. A static model that is centred
    /// on the origin needs half its scaled height. The pack check wants the lowest point of the
    /// scaled model (plus this value) within 0.05 m of the ground.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub lift: f32,
    /// API 0.2.30: models fixed to bones of this model (a weapon in a hand). The model needs
    /// `animations` and a skeleton.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<ModelAttachment>,
    /// API 0.2.32: how fast `turret_node` turns toward the target of the unit, in degrees a second. The
    /// client turns the node about its own up axis. Absent: 120.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turret_rate_deg: Option<f32>,
    /// API 0.2.32: the seconds after its last target that `turret_node` waits before it turns back to the
    /// front of the unit. Absent: 1.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turret_return_secs: Option<f32>,
    /// API 0.2.32: nodes that spin about their own up axis while the unit lives (the rotors of a drone).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spin: Vec<NodeSpin>,
    /// API 0.2.38: whether the client tilts the drawn model (pitch and roll) to the slope of a ramp under it.
    /// Presentation only. Absent: a rigid model (no `animations`: a vehicle, a turret hull) tilts, and a model
    /// with `animations` (a figure that walks on legs) stays upright. `Some(true)` makes a figure tilt;
    /// `Some(false)` keeps a vehicle level. A unit that flies never tilts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope_tilt: Option<bool>,
}

/// API 0.2.32: a node of the model that spins about its own up axis. A negative rate turns the other way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeSpin {
    pub node: String,
    pub deg_per_sec: f32,
    /// Spin only while the unit moves. Default: spin while the unit lives.
    #[serde(default)]
    pub only_moving: bool,
}

fn model_scale() -> f32 {
    1.0
}
fn is_zero(value: &f32) -> bool {
    *value == 0.0
}
fn attachment_scale() -> f32 {
    1.0
}

/// API 0.2.30: a model fixed to a bone of another model. The offset, the rotation and the scale are
/// in the space of the bone, in model units (the figure files are 1.0 tall, so 0.1 is a tenth of the
/// height). The rotation is in degrees, applied as X, then Y, then Z.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelAttachment {
    pub asset: ContentRef,
    /// The node that carries the model: a bone or a socket (API 0.2.32: any node of the model). The
    /// model sits in this node in every action that has no node of its own below.
    pub bone: String,
    /// API 0.2.32: the node that carries the model while the unit idles, moves, attacks or dies.
    /// Absent: `bone`. A figure holds a weapon in a carry node while it walks and in an aim node
    /// while it shoots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<AttachmentNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#move: Option<AttachmentNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack: Option<AttachmentNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub death: Option<AttachmentNode>,
    #[serde(default)]
    pub offset: (f32, f32, f32),
    #[serde(default)]
    pub rotation_deg: (f32, f32, f32),
    #[serde(default = "attachment_scale")]
    pub scale: f32,
}

/// API 0.2.32: the node that carries an attachment for one action. A name uses the `offset` and the
/// `rotation_deg` of the attachment. A name with an offset and a rotation of its own is for a node whose
/// axes are not those of the first node (a carry socket and an aim socket are made at two poses).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AttachmentNode {
    Name(String),
    Placed(PlacedNode),
}

impl AttachmentNode {
    pub fn name(&self) -> &str {
        match self {
            Self::Name(name) => name,
            Self::Placed(placed) => &placed.node,
        }
    }
}

/// API 0.2.32: a node of an attachment with its own offset and rotation (same units as the attachment).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacedNode {
    pub node: String,
    #[serde(default)]
    pub offset: (f32, f32, f32),
    #[serde(default)]
    pub rotation_deg: (f32, f32, f32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelLod {
    pub asset: ContentRef,
    pub below_screen_height: f32,
}

/// A named clip, with optional timing and movement metadata. Legacy strings still load.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AnimationClipDef {
    Name(String),
    Settings(AnimationClipSettings),
}
impl AnimationClipDef {
    pub fn clip(&self) -> &str {
        match self {
            Self::Name(name) => name,
            Self::Settings(settings) => &settings.clip,
        }
    }
    pub fn settings(&self) -> Option<&AnimationClipSettings> {
        match self {
            Self::Name(_) => None,
            Self::Settings(settings) => Some(settings),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnimationClipSettings {
    pub clip: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stride: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fire_at: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<String>,
    #[serde(default)]
    pub yaw_offset_deg: f32,
    /// API 0.2.30: play only this part of the clip, from the first second to the second (the clip
    /// loops inside it). `fire_at` is a fraction of the part. Absent: the whole clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<(f32, f32)>,
}
/// Client animation selection. Missing actions fall back to idle, then the bind pose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ModelAnimations {
    pub idle: Option<AnimationClipDef>,
    pub r#move: Option<AnimationClipDef>,
    pub attack: Option<AnimationClipDef>,
    pub death: Option<AnimationClipDef>,
    pub work: Option<AnimationClipDef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hit: Option<AnimationClipDef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundDef {
    /// API 0.2.11: a bounded, client-only colour and texture layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay: Option<GroundOverlayDef>,
    /// API 0.2.34: up to four layers painted over the base ground, with anti-tiling. Client only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<crate::ground_layers::GroundLayersDef>,
    /// API 0.2.34: models that the client scatters over the ground. Client only. API 0.2.37: a map with
    /// a terrain heightfield can have decoration too; the objects follow the surface (`DecorTerrainDef`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decoration: Vec<crate::ground_layers::DecorationDef>,
    /// API 0.2.37: the look of the cliff walls of a map with a terrain heightfield. Client only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cliff: Option<crate::ground_layers::CliffDef>,
    /// API 0.2.37: terrain rectangles that the client draws as a slope. Client only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ramps: Vec<crate::ground_layers::RampDef>,
    pub base_colour: ContentRef,
    #[serde(default)]
    pub normal: Option<ContentRef>,
    pub tile_size: f32,
}

/// A second ground layer. Masks use world coordinates, independent of ground mesh topology.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundOverlayDef {
    pub colour: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_colour: Option<ContentRef>,
    pub tile_size: f32,
    #[serde(default = "ground_layer_one")]
    pub roughness: f32,
    pub patches: Vec<GroundPatchDef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundPatchDef {
    pub centre: WorldPos,
    pub size: MapSize,
    #[serde(default)]
    pub rotation_deg: f32,
    pub feather: f32,
    #[serde(default = "ground_layer_one")]
    pub opacity: f32,
}
fn ground_layer_one() -> f32 {
    1.0
}

/// API 0.2.10: map-owned environment settings. These values never affect simulation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentDef {
    pub background: String,
    #[serde(default)]
    pub ground_margin: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary_colour: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fog: Option<DistanceFogDef>,
    #[serde(default)]
    pub antialiasing: Antialiasing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DistanceFogDef {
    pub colour: String,
    pub start: f32,
    pub end: f32,
    #[serde(default = "default_fog_opacity")]
    pub opacity: f32,
}
fn default_fog_opacity() -> f32 {
    0.2
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Antialiasing {
    Off,
    #[default]
    Fxaa,
}

/// API 0.2.4, row V4: the effects of a unit visual, each a reference to an effect of the
/// visual effects file (`VisualEffectsDef`). `hit_reduced` absent uses `hit`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualEffectRefs {
    #[serde(default)]
    pub fire: Option<ContentRef>,
    #[serde(default)]
    pub hit: Option<ContentRef>,
    #[serde(default)]
    pub hit_reduced: Option<ContentRef>,
    #[serde(default)]
    pub death: Option<ContentRef>,
    #[serde(default)]
    pub damaged: Option<crate::effects::DamagedEffects>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projectile: Option<ContentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<ContentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<ContentRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DamagedEffect {
    pub effect: ContentRef,
    pub below: Ratio,
}

/// API 0.2.4, row V3: the file of `exports.visual_effects`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualEffectsDef {
    pub effects: Vec<VisualEffectDef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualEffectDef {
    pub id: String,
    #[serde(default)]
    pub kind: EffectKind,
    #[serde(default = "effect_white")]
    pub colour: String,
    #[serde(default = "effect_size")]
    pub size: f32,
    #[serde(default = "effect_ms")]
    pub ms: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<crate::effects::EffectLayer>,
    #[serde(default, skip_serializing_if = "crate::effects::EffectCost::is_small")]
    pub cost: crate::effects::EffectCost,
    #[serde(default)]
    pub sound: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub enum EffectKind {
    #[default]
    Flash,
    Spark,
    Tracer,
    Burst,
    Smoke,
}

fn effect_white() -> String {
    "#ffffff".into()
}
fn effect_size() -> f32 {
    1.
}
fn effect_ms() -> u32 {
    100
}

/// API 0.2.4, rows C1 to C4: the file of `exports.combat`, the damage table of a match. It has
/// no `id` and no `name`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CombatDef {
    pub damage_types: Vec<String>,
    pub armour_classes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "ArmourCurve::is_none")]
    pub curve: ArmourCurve,
    pub cells: Vec<DamageCell>,
    pub minimum: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DamageCell {
    pub damage: ContentRef,
    pub armour: ContentRef,
    pub ratio: Ratio,
}

/// API 0.2.4, rows A2, K6, M1, M2 (design 6.7.4): the file of `exports.match`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchDef {
    /// Absent: `Immediate`.
    #[serde(default)]
    pub start: StartPolicy,
    /// Absent: the engine never ends the match (D28).
    #[serde(default)]
    pub victory: Option<VictoryRule>,
    /// The site cap of design 6.1.
    #[serde(default)]
    pub open_sites_per_slot: Option<u16>,
    /// API 0.2.27 (G1): what each player picks in the lobby for the own slot (for example the
    /// faction). Absent: no option.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<crate::options::LobbyOptionDef>,
    /// API 0.2.27 (G1): the units, the balances and the belt lines that a slot gets for a choice.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub start_sets: Vec<crate::options::StartSetDef>,
    /// API 0.2.27 (G10): the unit types of the neutral owner. Absent: no neutral unit.
    #[serde(default, skip_serializing_if = "crate::options::NeutralDef::is_empty")]
    pub neutral: crate::options::NeutralDef,
    /// API 0.2.36: a draw when no unit and no building of a slot took damage for a time. Absent: no
    /// such rule (a match with no victory can stand for ever). It needs a `victory` rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stalemate_draw: Option<StalemateDrawDef>,
}

/// API 0.2.36: the `stalemate_draw` rule of `match.ron`. The count starts at the match start and starts again
/// in each tick in which a unit or a building of a slot takes damage from any source (a weapon or a
/// script). A repair or a heal does not start it again, and damage on a neutral unit does not count.
/// When `no_damage_secs` seconds pass, each slot with no result gets a Draw and the match ends. The
/// reason of the Draw is the script reason `reason` (the result screen reads it with
/// `Bind(OutcomeReason)`, or the HUD tests it with `OutcomeScriptKeyIs`). A victory that the other rules
/// give in the same tick wins over the draw.
///
/// ```ron
/// stalemate_draw: Some((no_damage_secs: 600, reason: "no_fight_for_10_minutes",
///     warn_secs: 60, warning: Some("No shot for 9 minutes. The match is a draw in {secs} seconds.")))
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StalemateDrawDef {
    /// The seconds with no damage that end the match. At least 1.
    pub no_damage_secs: u32,
    /// The reason key of the Draw: 1 to 24 characters of `a-z`, `0-9` and `_` (`ReasonKey`).
    /// `Bind(OutcomeReason)` shows it with a capital and spaces: `no_fight_for_10_minutes` reads
    /// "No fight for 10 minutes". `draw` and `end_match` are the keys of the script operations and are refused.
    pub reason: String,
    /// The seconds before the draw at which the warning starts. Default 60. 0: no warning. It
    /// must be below `no_damage_secs`.
    #[serde(
        default = "default_warn_secs",
        skip_serializing_if = "is_default_warn_secs"
    )]
    pub warn_secs: u32,
    /// The text of the warning: a message on the notices of each slot of the match, shown by
    /// `List(source: Messages, ...)`. `{secs}` stands for `warn_secs`. The message leaves the list when
    /// a unit or a building takes damage, and when the match ends. Absent: no message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// The default warning time of `stalemate_draw`.
pub const DEFAULT_STALEMATE_WARN_SECS: u32 = 60;
fn default_warn_secs() -> u32 {
    DEFAULT_STALEMATE_WARN_SECS
}
fn is_default_warn_secs(secs: &u32) -> bool {
    *secs == DEFAULT_STALEMATE_WARN_SECS
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum StartPolicy {
    /// Boot goes to Running; claims happen at `Hello`.
    #[default]
    Immediate,
    AllSeatedReady {
        countdown_secs: u32,
    },
    AllSeated {
        countdown_secs: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum VictoryRule {
    LastTeamStanding {
        defeat: Vec<DefeatClause>,
    },
    /// API 0.2.19: a script decides who wins and loses (the operations `set_outcome`,
    /// `end_match`). `defeat` is the optional built-in defeat list, with the conditions of
    /// `LastTeamStanding`. An empty list has no built-in defeat and no built-in end.
    Scripted {
        defeat: Vec<DefeatClause>,
    },
}

impl VictoryRule {
    /// The built-in defeat conditions of the rule.
    pub fn defeat(&self) -> &[DefeatClause] {
        match self {
            VictoryRule::LastTeamStanding { defeat } | VictoryRule::Scripted { defeat } => defeat,
        }
    }

    /// True when a script decides outcomes.
    pub fn is_scripted(&self) -> bool {
        matches!(self, VictoryRule::Scripted { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum DefeatClause {
    KeyUnitsLost { units: Vec<ContentRef> },
    DisconnectedFor { secs: u32 },
}
