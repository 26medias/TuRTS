use crate::{
    economy::{
        EconomyOrders, SurfaceNodes,
        ledger::EconomyLedger,
        production::{ProductionJob, ProductionQueues},
    },
    ids::{IdAllocators, NodeId},
    slots::Slots,
    world::{MapBounds, MoveTarget, Owner, Position, UnitId, UnitType},
};
use bevy_ecs::prelude::*;
use serde::{Deserialize, Serialize};
use turts_mod_api::{ContentId, CostSource, PaymentPolicy, ResourceKind, WorldPos};

mod world_pos_bits {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use turts_mod_api::WorldPos;
    pub fn serialize<S: Serializer>(p: &WorldPos, s: S) -> Result<S::Ok, S::Error> {
        [p.x.to_bits(), p.y.to_bits()].serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<WorldPos, D::Error> {
        let [x, y] = <[u32; 2]>::deserialize(d)?;
        Ok(WorldPos {
            x: f32::from_bits(x),
            y: f32::from_bits(y),
        })
    }
}
mod optional_catalog {
    use super::CatalogAudit;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;
    pub fn serialize<S: Serializer>(
        c: &Option<Arc<CatalogAudit>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        c.as_deref().serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Arc<CatalogAudit>>, D::Error> {
        Ok(Option::<CatalogAudit>::deserialize(d)?.map(Arc::new))
    }
}
mod optional_world_pos_bits {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use turts_mod_api::WorldPos;
    pub fn serialize<S: Serializer>(p: &Option<WorldPos>, s: S) -> Result<S::Ok, S::Error> {
        p.as_ref()
            .map(|p| [p.x.to_bits(), p.y.to_bits()])
            .serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<WorldPos>, D::Error> {
        Ok(Option::<[u32; 2]>::deserialize(d)?.map(|[x, y]| WorldPos {
            x: f32::from_bits(x),
            y: f32::from_bits(y),
        }))
    }
}
mod optional_producer_bits {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use turts_mod_api::{ContentId, WorldPos};
    type ProducerBits = Option<(Vec<ContentId>, u16, Vec<[u32; 2]>)>;
    type ProducerValue = Option<(Vec<ContentId>, u16, Vec<WorldPos>)>;
    pub fn serialize<S: Serializer>(v: &ProducerValue, s: S) -> Result<S::Ok, S::Error> {
        let bits = v.as_ref().map(|(a, b, c)| {
            (
                a,
                b,
                c.iter()
                    .map(|p| [p.x.to_bits(), p.y.to_bits()])
                    .collect::<Vec<_>>(),
            )
        });
        bits.serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<ProducerValue, D::Error> {
        Ok(ProducerBits::deserialize(d)?.map(|(a, b, c)| {
            (
                a,
                b,
                c.into_iter()
                    .map(|[x, y]| WorldPos {
                        x: f32::from_bits(x),
                        y: f32::from_bits(y),
                    })
                    .collect(),
            )
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BalanceView {
    pub slot: u8,
    pub resource: ContentId,
    pub on_hand: u64,
    pub reserved: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemView {
    pub resource: ContentId,
    pub on_hand: u64,
    pub reserved: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryView {
    pub unit: u32,
    pub owner_slot: u8,
    pub capacity: u64,
    pub items: Vec<ItemView>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderView {
    pub unit: u32,
    pub owner_slot: u8,
    pub node: Option<NodeId>,
    pub receiver: Option<u32>,
    pub stage: super::gather::GatherStage,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostView {
    pub source: CostSource,
    pub resource: ContentId,
    pub amount: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobView {
    pub id: u64,
    pub recipe: ContentId,
    pub stage: crate::economy::production::JobStage,
    pub elapsed_ticks: u64,
    pub duration_ticks: u64,
    pub charged: Vec<CostView>,
    pub reserved: Vec<CostView>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueView {
    pub producer: u32,
    pub owner_slot: u8,
    pub jobs: Vec<JobView>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeView {
    pub id: NodeId,
    pub content_id: ContentId,
    #[serde(with = "world_pos_bits")]
    pub pos: WorldPos,
    pub remaining: u64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitTypeView {
    pub type_id: u32,
    pub content_id: String,
    pub movement_speed: Option<f32>,
    pub radius: f32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitView {
    pub unit_id: u32,
    pub content_id: String,
    pub owner_slot: u8,
    #[serde(with = "world_pos_bits")]
    pub pos: WorldPos,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum UnitOrderTargetView {
    TerrainWork {
        tool: ContentId,
        cells: turts_mod_api::TerrainRect,
        target_elevation: i32,
    },
    ContentAtPoint {
        content: ContentId,
        point: WorldPos,
    },
    None,
    Point(WorldPos),
    Unit(u32),
    Node(NodeId),
    Job(crate::JobId),
    Content(ContentId),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitOrderSummaryView {
    pub order: String,
    pub target: UnitOrderTargetView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitOrderFailureView {
    pub order: String,
    pub reason: crate::RejectReason,
    pub tick: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitOrderActivityView {
    Idle,
    Pending,
    Moving,
    Attacking,
    Holding,
    Gathering,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitOrderView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rally: Option<WorldPos>,
    pub unit_id: u32,
    pub owner_slot: u8,
    pub activity: UnitOrderActivityView,
    pub current: Option<UnitOrderSummaryView>,
    pub queued: Vec<UnitOrderSummaryView>,
    pub last_failure: Option<UnitOrderFailureView>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReservationEndpointView {
    Slot(u8),
    Inventory(u32),
    Output(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReservationLineView {
    pub endpoint: ReservationEndpointView,
    pub resource: ContentId,
    pub amount: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReservationClaimView {
    Active {
        map_job_id: u64,
        token_job_id: u64,
        lines: Vec<ReservationLineView>,
    },
    Closed {
        map_job_id: u64,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditResourcePresence {
    pub bounds: bool,
    pub catalog: bool,
    pub durations: bool,
    pub ledger: bool,
    pub nodes: bool,
    pub orders: bool,
    pub queues: bool,
    pub unit_types: bool,
    pub slots: bool,
    pub clock: bool,
    pub allocators: bool,
    pub tick: bool,
    pub pending_events: bool,
    pub event_ordinal: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawUnitAudit {
    pub unit_id: u32,
    pub unit_type: u32,
    pub owner_slot: u8,
    #[serde(with = "world_pos_bits")]
    pub pos: WorldPos,
    #[serde(with = "optional_world_pos_bits")]
    pub move_target: Option<WorldPos>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawUnitOrdersAudit {
    pub unit_id: u32,
    pub orders: crate::orders::UnitOrders,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawInventoryAudit {
    pub unit: u32,
    pub capacity: u64,
    pub accepted_items: Vec<ContentId>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawOrderAudit {
    pub unit: u32,
    pub node: Option<NodeId>,
    pub deposit: Option<NodeId>,
    pub receiver: Option<u32>,
    pub stage: super::gather::GatherStage,
    pub rate_carry: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawReservationAudit {
    pub job_id: u64,
    pub lines: Vec<ReservationLineView>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawJobAudit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub funding: Option<super::production::FundingState>,
    pub id: u64,
    pub recipe: ContentId,
    pub stage: crate::economy::production::JobStage,
    pub elapsed_ticks: u64,
    pub duration_ticks: u64,
    pub charged: Vec<ReservationLineView>,
    pub reservation: Option<RawReservationAudit>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawQueueAudit {
    pub producer: u32,
    pub jobs: Vec<RawJobAudit>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurationAudit {
    pub recipe: ContentId,
    pub ticks: u64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogAudit {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain_materials: Vec<turts_mod_api::TerrainMaterialDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain_tools: Vec<turts_mod_api::TerrainToolDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain_movement_classes: Vec<turts_mod_api::TerrainMovementClassDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub combat: Option<turts_mod_api::CombatDef>,
    pub resource_kinds: Vec<(ContentId, ResourceKind)>,
    pub nodes: Vec<CatalogNodeAudit>,
    pub units: Vec<CatalogUnitAudit>,
    pub recipes: Vec<CatalogRecipeAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order_definitions: Vec<CatalogOrderAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub technologies: Vec<super::views_m3::CatalogTechnologyAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub item_recipes: Vec<super::views_m3::CatalogItemRecipeAudit>,
    /// Utility types (API 0.2.18), with the join radius of API 0.2.25. Absent when the catalog has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub utilities: Vec<CatalogUtilityAudit>,
}

/// What the audit needs of a utility type to derive its networks: the carried resource, the ports
/// (unit type and offset), and the join radius.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogUtilityAudit {
    pub id: ContentId,
    pub carries: ContentId,
    pub ports: Vec<(ContentId, f32, f32)>,
    pub auto_join: Option<f32>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogOrderAudit {
    pub id: ContentId,
    pub behaviour: turts_mod_api::Behaviour,
    pub target: turts_mod_api::TargetKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fire: Option<turts_mod_api::FirePolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engage: Option<turts_mod_api::EngagePolicy>,
    pub units: Vec<String>,
    pub queue_depth: u8,
    pub unit_capabilities: Vec<crate::orders::OrderUnitCapabilitiesAudit>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogNodeAudit {
    pub id: ContentId,
    pub item: ContentId,
    pub radius: f32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogUnitAudit {
    /// API 0.2.28 (G7): a belt piece or an arm has a side; its construction order needs a facing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub directed: bool,
    /// API 0.2.28 (G7): the reach of a drill beside the node that it bores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extractor_reach: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain_tools: Vec<ContentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain_cargo: Option<turts_mod_api::TerrainCargoDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain_class: Option<ContentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain_foundation: Option<turts_mod_api::TerrainFoundation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_max: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repairer: Option<turts_mod_api::RepairerDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<turts_mod_api::SupplyAmount>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consumes: Vec<turts_mod_api::SupplyAmount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub income: Option<turts_mod_api::IncomeDef>,
    /// API 0.2.25 (G13).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upkeep: Vec<turts_mod_api::UpkeepDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub producer_when_short: Vec<turts_mod_api::WhenShort>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weapon_when_short: Vec<turts_mod_api::WhenShort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armour: Option<turts_mod_api::ArmourDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acquire: Option<turts_mod_api::AcquireDef>,
    /// API 0.2.25 (G15): the sources that the unit needs, and what it loses without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub powered_by: Option<turts_mod_api::PoweredByDef>,
    /// API 0.2.26 (take control): the channel of the weapon that converts instead of shooting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon_convert: Option<turts_mod_api::ConvertDef>,
    /// The health of a new unit, for the audit of the repair of a field (API 0.2.26). Present only
    /// in a catalog that has a unit with a `field`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_health: Option<u64>,
    /// API 0.2.31: the base cooldown of the weapon. Present only in a catalog with a `StatModifier`
    /// effect (the audit applies `WeaponCooldown` to it), so no other log changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon_cooldown_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon_damage_type: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weapon_bonus: Vec<turts_mod_api::DamageBonus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constructor: Option<turts_mod_api::ResolvedConstructor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<turts_mod_api::SitePlacementDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_area: Option<f32>,
    pub id: ContentId,
    pub radius: f32,
    pub movement_speed: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon_range: Option<f32>,
    #[serde(
        default,
        skip_serializing_if = "turts_mod_api::WeaponRangeMode::is_centre"
    )]
    pub weapon_range_mode: turts_mod_api::WeaponRangeMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon_targets: Option<turts_mod_api::SlotRelation>,
    /// API 0.2.26: the layers that the weapon can hit.
    #[serde(
        default,
        skip_serializing_if = "turts_mod_api::TargetLayers::is_ground"
    )]
    pub weapon_layers: turts_mod_api::TargetLayers,
    /// API 0.2.26: the unit moves in the Air layer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub air: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removal: Option<turts_mod_api::RemovalDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_recipe: Option<ContentId>,
    pub inventory: Option<(u64, Vec<ContentId>)>,
    pub gatherer: Option<CatalogGathererAudit>,
    pub drop_off: Vec<CatalogDropOffAudit>,
    #[serde(with = "optional_producer_bits")]
    pub producer: Option<(Vec<ContentId>, u16, Vec<WorldPos>)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub research: Option<(Vec<ContentId>, u16)>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogGathererAudit {
    pub items: Vec<ContentId>,
    pub gather_per_second: u64,
    /// API 0.2.20: the fractional rate, in thousandths of an item each second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gather_per_second_milli: Option<u64>,
    pub unload_per_second: u64,
    pub interaction_range: f32,
    /// API 0.2.35: gatherers of this type pass through the own gatherers on a gather order.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pass_own_gatherers: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogDropOffAudit {
    pub item: ContentId,
    pub effect: CatalogDropOffEffectAudit,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CatalogDropOffEffectAudit {
    Store,
    Convert { balance: ContentId, per_item: u64 },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogRecipeAudit {
    pub id: ContentId,
    pub output_unit: ContentId,
    pub duration_ms: u64,
    pub costs: Vec<CostView>,
    pub payment: PaymentPolicy,
    pub refunds: turts_mod_api::CancelRefunds,
    /// API 0.2.25 (G11). Absent in the audit streams of recipes that need nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<ContentId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyView {
    pub slot: u8,
    pub resource: ContentId,
    pub provided: u64,
    pub consumed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatingRateView {
    pub unit: u32,
    pub producer: (u64, u64),
    pub constructor: (u64, u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatingJobView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub funding: Option<super::production::FundingState>,
    pub unit: u32,
    pub job: u64,
    pub done: u64,
    pub total: u64,
    pub held: bool,
    pub held_since_tick: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatingView {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<OperatingJobView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<super::operating::OperatingHold>,
    pub rate_q: u64,
    pub supply: Vec<SupplyView>,
    pub rates: Vec<OperatingRateView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatingContributionAudit {
    pub unit: u32,
    pub slot: u8,
    pub supply: Vec<(ContentId, u64, u64)>,
    pub income: Option<(ContentId, u64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upkeep: Vec<(ContentId, u8)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatingAudit {
    pub rate_q: u64,
    pub effects: Vec<SupplyView>,
    pub live_supply: Vec<SupplyView>,
    pub live_income: Vec<(u8, ContentId, u64)>,
    /// API 0.2.25 (G13). Absent when no unit has upkeep, so old audit streams keep their shape.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub live_upkeep: Vec<UpkeepGroupAudit>,
    pub active: Vec<OperatingContributionAudit>,
}

/// One upkeep group: the units of one slot and type that pay one upkeep row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpkeepGroupAudit {
    pub slot: u8,
    pub unit: ContentId,
    pub index: u8,
    pub count: u32,
    pub next_due: Option<u64>,
    pub starved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomeClockAudit {
    pub unit: u32,
    pub owner_slot: u8,
    pub resource: ContentId,
    pub amount: u64,
    pub period_ticks: u64,
    pub activation_tick: u32,
    pub next_due: u64,
    pub held: Option<crate::RejectReason>,
}

fn operating_view(world: &World) -> Option<OperatingView> {
    use super::power::{self, WorkCapability};
    world.get_resource::<power::OperatingResources>()?;
    let mut rates = Vec::new();
    if let (Some(types), Some(catalog)) = (
        world.get_resource::<crate::UnitTypes>(),
        world.get_resource::<crate::bootstrap::InstalledCatalog>(),
    ) {
        for entity in world.iter_entities() {
            let (Some(unit), Some(kind)) = (entity.get::<UnitId>(), entity.get::<UnitType>())
            else {
                continue;
            };
            let Some(entry) = types.get(kind.0) else {
                continue;
            };
            let Ok(id) = ContentId::parse(&entry.content_id) else {
                continue;
            };
            let Some(definition) = catalog.0.units.get(&id) else {
                continue;
            };
            if definition.producer.is_none() && definition.constructor.is_none() {
                continue;
            }
            let producer = power::rate_for(world, unit.0, WorkCapability::Producer);
            let constructor = power::rate_for(world, unit.0, WorkCapability::Constructor);
            rates.push(OperatingRateView {
                unit: unit.0,
                producer: (producer.numerator(), producer.denominator()),
                constructor: (constructor.numerator(), constructor.denominator()),
            });
        }
    }
    rates.sort_by_key(|row| row.unit);
    Some(OperatingView {
        jobs: world
            .get_resource::<ProductionQueues>()
            .map_or_else(Vec::new, |queues| {
                queues
                    .0
                    .iter()
                    .filter(|(unit, _)| crate::unit_entity(world, **unit).is_some())
                    .flat_map(|(unit, queue)| {
                        queue.iter().map(|job| OperatingJobView {
                            funding: job.funding.clone(),
                            unit: *unit,
                            job: job.id.0,
                            done: job.elapsed_ticks,
                            total: job.total,
                            held: job.held,
                            held_since_tick: job.held_since_tick,
                        })
                    })
                    .collect()
            }),
        holds: super::operating::holds(world),
        rate_q: power::rate_q(world),
        supply: power::supply_rows(world)
            .into_iter()
            .map(|row| SupplyView {
                slot: row.slot,
                resource: row.resource,
                provided: row.provided,
                consumed: row.consumed,
            })
            .collect(),
        rates,
    })
}

/// One audited state of the world. A clone is a count, not a copy of about 30 KB of rows (the host and the
/// validator clone states for each record: a command and its operation share two, the model of the
/// validator takes each `after`); a write copies the state when another handle holds it (`Arc::make_mut`
/// in `DerefMut`). Read and write its fields as the fields of `AuditBody`. Two handles of one body are the
/// same state (`ptr_eq`), which the sink of the host uses to write a state once (`Wire`).
#[derive(Clone)]
pub struct AuditState {
    body: std::sync::Arc<AuditBody>,
    wire: Wire,
}

/// What the sink of the host says about one state in the text of the log. It is a property of the handle,
/// not of the state: it is not in the equality, and it changes no body (a body that two records hold is
/// never copied to leave a field out). It is empty for every state that the audit reads.
#[derive(Clone, Debug, Default)]
pub struct Wire {
    /// The state is the one that sits this many places back in the list of the last states of the log
    /// (`turts_audit::StateRing`): the text holds no rows.
    pub share: Option<u32>,
    /// The tick of the state that `share` names (`economy.tick`). The reader checks it against the state that it
    /// recalls: a lost record puts its list out of line with the sink, and the ticks then differ.
    pub share_tick: Option<u32>,
    /// The catalog is left out: the first record has it (`turts_audit::elide_catalog`).
    pub catalog_elided: bool,
    /// The columns of the terrain are left out, and these are the columns that differ from the state before
    /// (`turts_audit::TerrainElider`).
    pub terrain_changes: Option<std::sync::Arc<Vec<crate::terrain::TerrainColumnAudit>>>,
}

thread_local! {
    /// The `Wire` of the state that this thread writes now (`AuditState::serialize`).
    static WIRE: std::cell::RefCell<Option<Wire>> = const { std::cell::RefCell::new(None) };
}

impl AuditState {
    pub fn new(body: AuditBody) -> Self {
        Self {
            body: std::sync::Arc::new(body),
            wire: Wire::default(),
        }
    }

    /// The same state (not only equal values): a walk of the rows is not needed.
    pub fn ptr_eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.body, &other.body)
    }

    /// What the sink says about this handle. Set by the sink, read when the state is written.
    pub fn wire(&self) -> &Wire {
        &self.wire
    }

    pub fn wire_mut(&mut self) -> &mut Wire {
        &mut self.wire
    }

    /// This handle with an empty `Wire` (what a reader holds after it has put the rows back).
    pub fn without_wire(mut self) -> Self {
        self.wire = Wire::default();
        self
    }

    /// The catalog for a write (a test that changes one definition). It copies the shared snapshot.
    pub fn catalog_mut(&mut self) -> Option<&mut CatalogAudit> {
        self.catalog.as_mut().map(std::sync::Arc::make_mut)
    }
}

impl std::ops::Deref for AuditState {
    type Target = AuditBody;
    fn deref(&self) -> &AuditBody {
        &self.body
    }
}

impl std::ops::DerefMut for AuditState {
    fn deref_mut(&mut self) -> &mut AuditBody {
        std::sync::Arc::make_mut(&mut self.body)
    }
}

impl PartialEq for AuditState {
    fn eq(&self, other: &Self) -> bool {
        self.ptr_eq(other) || *self.body == *other.body
    }
}

impl std::fmt::Debug for AuditState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.body.fmt(formatter)
    }
}

/// A state that the text of the log leaves out: the body with no row (the reader needs a whole body to parse), and
/// the place of the state that it is. About 1 KB against about 30 KB of a state of a late match.
#[derive(Serialize)]
struct SharedMarker<'a> {
    same_as_state: u32,
    same_as_tick: u32,
    #[serde(flatten)]
    empty: &'a AuditBody,
}

fn empty_body() -> &'static AuditBody {
    static EMPTY: std::sync::OnceLock<AuditBody> = std::sync::OnceLock::new();
    EMPTY.get_or_init(|| {
        serde_json::from_value(serde_json::json!({
            "tick_hz": null, "bounds": null, "resources": AuditResourcePresence::default(),
            "raw_units": [], "raw_inventories": [], "raw_orders": [], "raw_queues": [],
            "compiled_durations": [], "next_event_ordinal": null, "pending_events": [],
            "ledger_claims": [], "unit_types": [], "units": [], "nodes": [],
            "economy": {"tick": 0, "units": [], "nodes": [], "economy": {
                "balances": [], "inventories": [], "orders": [], "queues": []}},
            "allocators": {"next_unit": 1, "next_node": 1, "next_job": 1}, "claims": []
        }))
        .expect("the empty state is a state")
    })
}

impl Serialize for AuditState {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Some(place) = self.wire.share {
            return SharedMarker {
                same_as_state: place,
                same_as_tick: self.wire.share_tick.unwrap_or(self.body.economy.tick),
                empty: empty_body(),
            }
            .serialize(serializer);
        }
        WIRE.with(|wire| *wire.borrow_mut() = Some(self.wire.clone()));
        let result = self.body.serialize(serializer);
        WIRE.with(|wire| *wire.borrow_mut() = None);
        result
    }
}

impl<'de> Deserialize<'de> for AuditState {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let body = AuditBody::deserialize(deserializer)?;
        let share = body.same_as_state;
        let share_tick = body.same_as_tick;
        Ok(Self {
            body: std::sync::Arc::new(body),
            wire: Wire {
                share,
                share_tick,
                ..Wire::default()
            },
        })
    }
}

/// `serde` writer of the catalog of a state: nothing when the sink left it out.
fn serialize_catalog<S: serde::Serializer>(
    value: &Option<std::sync::Arc<CatalogAudit>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if WIRE.with(|wire| {
        wire.borrow()
            .as_ref()
            .is_some_and(|wire| wire.catalog_elided)
    }) {
        return serializer.serialize_none();
    }
    optional_catalog::serialize(value, serializer)
}

/// `serde` writer of the terrain of a state: with the columns left out and the changed columns listed when
/// the sink says so.
fn serialize_terrain<S: serde::Serializer>(
    value: &Option<crate::terrain::TerrainAudit>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let changes = WIRE.with(|wire| {
        wire.borrow()
            .as_ref()
            .and_then(|wire| wire.terrain_changes.clone())
    });
    match (value, changes) {
        (Some(terrain), Some(changes)) => {
            let mut terrain = terrain.clone();
            terrain.columns_state = crate::terrain::TerrainColumns::default();
            terrain.column_changes = changes.to_vec();
            terrain.serialize(serializer)
        }
        _ => value.serialize(serializer),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditBody {
    /// Only in the text of a log, and only in a state that the sink left out (`Wire::share`); it is `None` in
    /// every state that the audit reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as_state: Option<u32>,
    /// With `same_as_state`: the tick of that state (`Wire::share_tick`). Absent in a log that has no tick in its markers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as_tick: Option<u32>,
    /// The constant inputs of restricted sight. Absent means AllVisible; a log from before
    /// this field has no restricted dispatch rule, so it replays as AllVisible too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_sight: Option<crate::visibility::SightAudit>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_terrain"
    )]
    pub raw_terrain: Option<crate::terrain::TerrainAudit>,
    /// Immutable authored cap needed to validate ordinary construction admission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub construction_limit: Option<u16>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_repairs: Vec<super::repair::RepairAuditRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_operating_holds: Vec<super::operating::OperatingHold>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_operating: Option<OperatingAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_income_clocks: Vec<IncomeClockAudit>,
    pub tick_hz: Option<u16>,
    #[serde(with = "optional_world_pos_bits")]
    pub bounds: Option<WorldPos>,
    pub resources: AuditResourcePresence,
    pub raw_units: Vec<RawUnitAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub movement_progress: Vec<RawMovementProgressAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plain_movement_progress: Vec<RawPlainMovementProgressAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub physical_escapes: Vec<RawPhysicalEscapeAudit>,
    /// Blocked-recovery jobs (design 2026-11-18-bounded-recovery), sorted by unit id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recovery_jobs: Vec<RawRecoveryJobAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub movement_pools: Vec<crate::movement::MovementPool>,
    #[serde(
        default,
        skip_serializing_if = "crate::orders::PendingMovementOrders::is_empty"
    )]
    pub pending_movement_orders: crate::orders::PendingMovementOrders,
    #[serde(
        default,
        skip_serializing_if = "crate::orders::MovementDispatchState::is_default"
    )]
    pub movement_dispatch: crate::orders::MovementDispatchState,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unit_orders: Vec<RawUnitOrdersAudit>,
    pub raw_inventories: Vec<RawInventoryAudit>,
    pub raw_orders: Vec<RawOrderAudit>,
    pub raw_queues: Vec<RawQueueAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_output_inventories: Vec<super::views_m3::RawOutputInventoryAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_belts: Vec<super::views_m3::RawBeltAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_inserters: Vec<super::views_m3::RawInserterAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_extractors: Vec<super::views_m3::RawExtractorAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_weapons: Vec<super::views_m3::RawWeaponAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_healths: Vec<super::views_m3::RawHealthAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub research: Vec<super::views_m3::RawResearchAudit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_units: Vec<u32>,
    pub compiled_durations: Vec<DurationAudit>,
    pub next_event_ordinal: Option<u64>,
    pub pending_events: Vec<super::events::EconomyEvent>,
    /// The catalog of the match. It does not change, so every state shares one `Arc` (the sink of
    /// the host writes it in the first record only; `Initial`: a later record has `None` here).
    #[serde(
        default,
        serialize_with = "serialize_catalog",
        deserialize_with = "optional_catalog::deserialize"
    )]
    pub catalog: Option<std::sync::Arc<CatalogAudit>>,
    pub ledger_claims: Vec<ReservationClaimView>,
    pub unit_types: Vec<UnitTypeView>,
    pub units: Vec<UnitView>,
    pub nodes: Vec<NodeView>,
    pub economy: WorldView,
    pub allocators: IdAllocators,
    pub claims: Vec<Option<u64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawMovementProgressAudit {
    pub unit_id: u32,
    pub progress: crate::movement::MoveProgress,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawPlainMovementProgressAudit {
    pub unit_id: u32,
    pub progress: crate::movement::PlainMoveProgress,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawPhysicalEscapeAudit {
    pub unit_id: u32,
    pub escape: crate::movement::PhysicalEscape,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawRecoveryJobAudit {
    pub unit_id: u32,
    pub job: crate::movement::RecoverySearch,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EconomyStateView {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repairs: Vec<super::repair::RepairRow>,
    pub balances: Vec<BalanceView>,
    pub inventories: Vec<InventoryView>,
    pub orders: Vec<OrderView>,
    pub queues: Vec<QueueView>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EconomyChangesView {
    pub balances: Vec<BalanceView>,
    pub inventories: Vec<InventoryView>,
    pub orders: Vec<OrderView>,
    pub queues: Vec<QueueView>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorldView {
    /// Immutable transport cache. Privileged AuditState.raw_terrain owns authoritative equality.
    #[serde(skip)]
    pub terrain: Option<std::sync::Arc<crate::terrain::TerrainPhase>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operating: Option<OperatingView>,
    /// M6: topology and `effective` network rows of every slot. `None` when the catalog has
    /// no utility type. Read through `crate::utilities::owner_view`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utilities: Option<crate::utilities::SharedSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_outcomes: Option<crate::outcome::MatchOutcomes>,
    /// API 0.2.36: the stalemate rule and its clock. Audited state: the audit checks the clock, the
    /// warning flag and the draw against the events of each tick (`turts_audit::outcome`). `None`
    /// when the package has no `stalemate_draw`: the field is then not written, and nothing changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stalemate: Option<crate::outcome::Stalemate>,
    /// The messages and objectives that a script gave to the slots (design 14.8). `None` when no
    /// slot has any. A transport cache like `terrain`: not audited state, not in the equality.
    #[serde(skip)]
    pub notices: Option<std::sync::Arc<crate::gameops::notices::Notices>>,
    /// The connection rows of the human slots (`MatchConnections`). A transport cache like
    /// `notices`: not audited state, not in the equality.
    #[serde(skip)]
    pub connections: Option<std::sync::Arc<crate::connections::MatchConnections>>,
    /// API 0.2.26: the status effects that are active at `tick`, and whether they changed in this
    /// tick (protocol 14). `None` when no effect is active and none ended. A transport cache like
    /// `notices`: not audited state, not in the equality.
    #[serde(skip)]
    pub statuses: Option<std::sync::Arc<super::status::StatusView>>,
    /// What each slot found with a ground survey (API 0.2.28, G9). A transport cache like
    /// `notices`: not audited state, not in the equality. Read it with `crate::survey::owner_survey`.
    #[serde(skip)]
    pub surveys: Option<std::sync::Arc<crate::survey::SurveySnapshot>>,
    #[serde(
        default,
        skip_serializing_if = "super::construction::ConstructionState::is_empty"
    )]
    pub construction: super::construction::ConstructionState,
    pub tick: u32,
    #[serde(
        default,
        skip_serializing_if = "super::views_m3::M3AuditState::is_empty"
    )]
    pub m3: super::views_m3::M3AuditState,
    pub units: Vec<crate::world::UnitState>,
    pub nodes: Vec<NodeView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unit_orders: Vec<UnitOrderView>,
    pub economy: EconomyStateView,
}

impl PartialEq for WorldView {
    fn eq(&self, other: &Self) -> bool {
        // Exhaustive destructuring makes a new serialized field a compile error here.
        let Self {
            terrain: _,
            notices: _,
            connections: _,
            statuses: _,
            surveys: _,
            operating,
            utilities,
            match_outcomes,
            stalemate,
            construction,
            tick,
            m3,
            units,
            nodes,
            unit_orders,
            economy,
        } = self;
        let Self {
            terrain: _,
            notices: _,
            connections: _,
            statuses: _,
            surveys: _,
            operating: other_operating,
            utilities: other_utilities,
            match_outcomes: other_outcomes,
            stalemate: other_stalemate,
            construction: other_construction,
            tick: other_tick,
            m3: other_m3,
            units: other_units,
            nodes: other_nodes,
            unit_orders: other_orders,
            economy: other_economy,
        } = other;
        (
            operating,
            utilities,
            match_outcomes,
            stalemate,
            construction,
            tick,
            m3,
            units,
            nodes,
            unit_orders,
            economy,
        ) == (
            other_operating,
            other_utilities,
            other_outcomes,
            other_stalemate,
            other_construction,
            other_tick,
            other_m3,
            other_units,
            other_nodes,
            other_orders,
            other_economy,
        )
    }
}
impl std::ops::Deref for WorldView {
    type Target = EconomyStateView;
    fn deref(&self) -> &Self::Target {
        &self.economy
    }
}

impl std::ops::DerefMut for WorldView {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.economy
    }
}

pub fn world_view(world: &mut World) -> WorldView {
    let m3 = super::views_m3::m3_world_view(world);
    world_view_with_m3(world, m3)
}

/// `world_view` with the M3 view of the world already built (`views_m3::live_m3_view`).
pub fn world_view_with_m3(world: &mut World, m3: super::views_m3::M3AuditState) -> WorldView {
    world_view_rows(world, m3, true)
}

/// `world_view_with_m3`; `unit_orders` false leaves the rows of the unit orders out (the audit state keeps its own
/// rows of the orders, `raw_orders` and `unit_orders`, and always cleared these: the pass over every unit, with
/// the rally point of each, was about a tenth of the time of the host).
fn world_view_rows(
    world: &mut World,
    m3: super::views_m3::M3AuditState,
    with_unit_orders: bool,
) -> WorldView {
    let economy = world
        .get_resource::<EconomyLedger>()
        .cloned()
        .unwrap_or_default();
    let orders = world
        .get_resource::<EconomyOrders>()
        .cloned()
        .unwrap_or_default();
    let queues = world
        .get_resource::<ProductionQueues>()
        .cloned()
        .unwrap_or_default();
    let owners = owner_map(world);
    let tick = world
        .get_resource::<crate::world::Tick>()
        .map_or(0, |tick| tick.0);
    let units = crate::world::snapshot(world);
    let pending_moves = world.get_resource::<crate::orders::PendingMovementOrders>();
    let plain_move_identities = world.get_resource::<crate::orders::PlainMoveOrderIdentities>();
    let mut unit_orders: Vec<_> = world
        .iter_entities()
        .filter(|_| with_unit_orders)
        .filter_map(|entity| {
            let unit_id = entity.get::<UnitId>()?.0;
            let owner_slot = entity.get::<Owner>()?.0.0;
            let pending = pending_moves
                .is_some_and(|pending| pending.pending_member_counts.contains_key(&unit_id));
            let active_plain_move = pending || entity.get::<MoveTarget>().is_some();
            let plain_move_identity = plain_move_identities
                .and_then(|identities| identities.0.get(&unit_id))
                .filter(|_| active_plain_move);
            let blocked = entity
                .get::<crate::movement::MoveProgress>()
                .is_some_and(|progress| {
                    progress.activity == crate::movement::MovementActivity::Blocked
                })
                || entity
                    .get::<crate::movement::PlainMoveProgress>()
                    .is_some_and(|progress| {
                        progress.activity == crate::movement::MovementActivity::Blocked
                    })
                || entity.get::<crate::movement::PhysicalEscape>().is_some();
            let terrain_waiting = entity
                .get::<crate::terrain::navigation::TerrainMotionWait>()
                .is_some();
            let fresh_blocked =
                entity
                    .get::<crate::movement::MoveProgress>()
                    .is_some_and(|progress| {
                        progress.activity == crate::movement::MovementActivity::Blocked
                    })
                    || entity
                        .get::<crate::movement::PlainMoveProgress>()
                        .is_some_and(|progress| {
                            progress.activity == crate::movement::MovementActivity::Blocked
                                && !progress.failure_recorded
                        })
                    || entity.get::<crate::movement::PhysicalEscape>().is_some();
            let terminal_plain_blocked = entity
                .get::<crate::movement::PlainMoveProgress>()
                .is_some_and(|progress| {
                    progress.activity == crate::movement::MovementActivity::Blocked
                        && progress.failure_recorded
                });
            let physically_escaping = entity.get::<crate::movement::PhysicalEscape>().is_some();
            let active_gather = orders.0.get(&unit_id).is_some_and(|order| {
                order.node.is_some() && order.stage != crate::economy::gather::GatherStage::Idle
            });
            let Some(orders) = entity.get::<crate::orders::UnitOrders>() else {
                let activity = if pending {
                    UnitOrderActivityView::Pending
                } else if terrain_waiting || blocked {
                    UnitOrderActivityView::Blocked
                } else if active_gather {
                    UnitOrderActivityView::Gathering
                } else if entity.get::<MoveTarget>().is_some() {
                    UnitOrderActivityView::Moving
                } else if terminal_plain_blocked {
                    UnitOrderActivityView::Blocked
                } else {
                    return None;
                };
                return Some(UnitOrderView {
                    rally: None,
                    unit_id,
                    owner_slot,
                    activity,
                    current: plain_move_identity.map(unit_order_summary),
                    queued: Vec::new(),
                    last_failure: None,
                });
            };
            let activity = if pending {
                UnitOrderActivityView::Pending
            } else if terrain_waiting || physically_escaping || fresh_blocked {
                UnitOrderActivityView::Blocked
            } else if let Some(current) = &orders.current {
                match current.behaviour {
                    turts_mod_api::Behaviour::Move if entity.get::<MoveTarget>().is_some() => {
                        UnitOrderActivityView::Moving
                    }
                    turts_mod_api::Behaviour::Move => UnitOrderActivityView::Pending,
                    turts_mod_api::Behaviour::Attack => UnitOrderActivityView::Attacking,
                    turts_mod_api::Behaviour::Hold => UnitOrderActivityView::Holding,
                    turts_mod_api::Behaviour::Gather
                    | turts_mod_api::Behaviour::TerrainWork
                    | turts_mod_api::Behaviour::UnloadCargo => UnitOrderActivityView::Gathering,
                    _ => UnitOrderActivityView::Pending,
                }
            } else if !orders.queue.is_empty() {
                UnitOrderActivityView::Pending
            } else if active_gather {
                UnitOrderActivityView::Gathering
            } else if entity.get::<MoveTarget>().is_some() {
                UnitOrderActivityView::Moving
            } else if orders
                .last_failure
                .as_ref()
                .is_some_and(|failure| failure.reason == crate::RejectReason::Blocked)
                || terminal_plain_blocked
            {
                UnitOrderActivityView::Blocked
            } else {
                UnitOrderActivityView::Idle
            };
            Some(UnitOrderView {
                rally: crate::economy::production::rally_target(world, unit_id)
                    .map(|p| WorldPos { x: p.x, y: p.y }),
                unit_id,
                owner_slot,
                activity,
                current: orders
                    .current
                    .as_ref()
                    .or(plain_move_identity)
                    .map(unit_order_summary),
                queued: orders.queue.iter().map(unit_order_summary).collect(),
                last_failure: orders
                    .last_failure
                    .as_ref()
                    .map(|failure| UnitOrderFailureView {
                        order: failure.order.to_string(),
                        reason: failure.reason,
                        tick: failure.tick,
                    }),
            })
        })
        .collect();
    unit_orders.sort_by_key(|record| record.unit_id);
    let mut view = WorldView {
        terrain: crate::terrain::phase(world, turts_mod_api::ObservationPhase::Completed)
            .filter(|phase| phase.tick() == tick),
        economy: EconomyStateView {
            repairs: super::repair::status_rows(world),
            ..EconomyStateView::default()
        },
        operating: operating_view(world),
        utilities: crate::utilities::shared_snapshot(world),
        surveys: crate::survey::shared_snapshot(world),
        match_outcomes: world
            .get_resource::<crate::outcome::MatchOutcomes>()
            .cloned(),
        stalemate: world.get_resource::<crate::outcome::Stalemate>().cloned(),
        notices: world
            .get_resource::<crate::gameops::notices::Notices>()
            .filter(|notices| !notices.is_empty() || notices.changed_at.contains(&tick))
            .map(|notices| std::sync::Arc::new(notices.clone())),
        connections: world
            .get_resource::<crate::connections::MatchConnections>()
            .filter(|connections| !connections.rows.is_empty())
            .map(|connections| std::sync::Arc::new(connections.clone())),
        statuses: world
            .get_resource::<super::status::StatusEffects>()
            .filter(|effects| !effects.is_empty())
            .map(|effects| effects.view(tick))
            .filter(|view| !view.rows.is_empty() || view.changed)
            .map(std::sync::Arc::new),
        construction: world
            .get_resource::<super::construction::ConstructionState>()
            .cloned()
            .unwrap_or_default(),
        tick,
        m3,
        units,
        unit_orders,
        ..WorldView::default()
    };
    for ((slot, resource), account) in economy.balances {
        view.balances.push(BalanceView {
            slot,
            resource,
            on_hand: account.on_hand,
            reserved: account.reserved,
        });
    }
    for (unit, inventory) in economy.inventories {
        let owner_slot = owners.get(&unit).copied().unwrap_or_default();
        view.inventories.push(InventoryView {
            unit,
            owner_slot,
            capacity: inventory.capacity,
            items: inventory
                .items
                .into_iter()
                .map(|(resource, account)| ItemView {
                    resource,
                    on_hand: account.on_hand,
                    reserved: account.reserved,
                })
                .collect(),
        });
    }
    for (unit, order) in orders.0 {
        view.orders.push(OrderView {
            unit,
            owner_slot: owners.get(&unit).copied().unwrap_or_default(),
            node: order.node,
            receiver: order.receiver,
            stage: order.stage,
        });
    }
    for (producer, jobs) in queues.0 {
        view.queues.push(QueueView {
            producer,
            owner_slot: owners.get(&producer).copied().unwrap_or_default(),
            jobs: jobs.into_iter().map(job_view).collect(),
        });
    }
    view.nodes = node_views(world);
    view
}

fn unit_order_summary(order: &crate::orders::Order) -> UnitOrderSummaryView {
    UnitOrderSummaryView {
        order: order.order.to_string(),
        target: match &order.target {
            crate::orders::OrderTargetSim::TerrainWork {
                tool,
                cells,
                target_elevation,
            } => UnitOrderTargetView::TerrainWork {
                tool: tool.clone(),
                cells: *cells,
                target_elevation: *target_elevation,
            },
            crate::orders::OrderTargetSim::Invalid => UnitOrderTargetView::None,
            // M6: a route never stays on a unit queue.
            crate::orders::OrderTargetSim::UtilityRoute(_) => UnitOrderTargetView::None,
            crate::orders::OrderTargetSim::None => UnitOrderTargetView::None,
            crate::orders::OrderTargetSim::Point(position) => {
                UnitOrderTargetView::Point(WorldPos {
                    x: position.x,
                    y: position.y,
                })
            }
            crate::orders::OrderTargetSim::Unit(unit) => UnitOrderTargetView::Unit(*unit),
            crate::orders::OrderTargetSim::Node(node) => UnitOrderTargetView::Node(*node),
            crate::orders::OrderTargetSim::Job(job) => UnitOrderTargetView::Job(*job),
            crate::orders::OrderTargetSim::Content(content) => {
                UnitOrderTargetView::Content(content.clone())
            }
            crate::orders::OrderTargetSim::ContentAtPoint { content, point, .. } => {
                UnitOrderTargetView::ContentAtPoint {
                    content: content.clone(),
                    point: WorldPos {
                        x: point.x,
                        y: point.y,
                    },
                }
            }
        },
    }
}

/// Return absolute records that differ from the previous completed economy snapshot.
/// The queues that changed, as the wire sees them. The elapsed ticks of a job advance in each
/// tick while it runs, and the wire carries the progress as a rate record (`JobProgress`), so a
/// queue whose only change is `elapsed_ticks` is not a change (design 6.8, "Records with a start
/// tick and a rate"; MP1 review item 5). A new job, a stage, a cost or the job list is a change.
fn queue_replacements(previous: &[QueueView], current: &[QueueView]) -> Vec<QueueView> {
    let previous: std::collections::BTreeMap<_, _> = previous
        .iter()
        .map(|queue| (queue.producer, queue))
        .collect();
    let without_progress = |queue: &QueueView| {
        let mut copy = queue.clone();
        for job in &mut copy.jobs {
            job.elapsed_ticks = 0;
        }
        copy
    };
    current
        .iter()
        .filter(|queue| match previous.get(&queue.producer) {
            Some(old) => without_progress(old) != without_progress(queue),
            None => true,
        })
        .cloned()
        .collect()
}

pub(crate) fn economy_changes(
    previous: &EconomyStateView,
    current: &EconomyStateView,
) -> EconomyChangesView {
    fn replacements<T: Clone + PartialEq, K: Ord>(
        previous: &[T],
        current: &[T],
        key: impl Fn(&T) -> K,
    ) -> Vec<T> {
        let previous: std::collections::BTreeMap<_, _> = previous
            .iter()
            .map(|record| (key(record), record))
            .collect();
        current
            .iter()
            .filter(|record| match previous.get(&key(record)) {
                Some(old) => *old != *record,
                None => true,
            })
            .cloned()
            .collect()
    }

    let mut changes = EconomyChangesView {
        balances: replacements(&previous.balances, &current.balances, |v| {
            (v.slot, v.resource.clone())
        }),
        inventories: replacements(&previous.inventories, &current.inventories, |v| v.unit),
        orders: replacements(&previous.orders, &current.orders, |v| v.unit),
        queues: queue_replacements(&previous.queues, &current.queues),
    };
    changes
        .balances
        .sort_by_key(|record| (record.slot, record.resource.clone()));
    changes.inventories.sort_by_key(|record| record.unit);
    changes.orders.sort_by_key(|record| record.unit);
    changes.queues.sort_by_key(|record| record.producer);
    changes
}
fn job_view(job: ProductionJob) -> JobView {
    let elapsed_ticks = crate::economy::production::job_elapsed_ticks(&job);
    JobView {
        id: job.id.0,
        recipe: job.recipe,
        stage: job.stage,
        elapsed_ticks,
        duration_ticks: job.duration_ticks,
        charged: job
            .charged
            .into_iter()
            .map(|line| CostView {
                source: match line.endpoint {
                    crate::economy::ledger::Endpoint::Slot(_) => CostSource::SlotBalance,
                    crate::economy::ledger::Endpoint::Inventory(_) => CostSource::ProducerInventory,
                    crate::economy::ledger::Endpoint::Output(_) => CostSource::ProducerInventory,
                },
                resource: line.resource,
                amount: line.amount,
            })
            .collect(),
        reserved: job.reservation.map_or_else(Vec::new, |r| {
            r.lines
                .into_iter()
                .map(|line| CostView {
                    source: match line.endpoint {
                        crate::economy::ledger::Endpoint::Slot(_) => CostSource::SlotBalance,
                        crate::economy::ledger::Endpoint::Inventory(_) => {
                            CostSource::ProducerInventory
                        }
                        crate::economy::ledger::Endpoint::Output(_) => {
                            CostSource::ProducerInventory
                        }
                    },
                    resource: line.resource,
                    amount: line.amount,
                })
                .collect()
        }),
    }
}
fn owner_map(world: &mut World) -> std::collections::BTreeMap<u32, u8> {
    let mut result = std::collections::BTreeMap::new();
    let mut q = world.query::<(&UnitId, &Owner)>();
    for (unit, owner) in q.iter(world) {
        result.insert(unit.0, owner.0.0);
    }
    result
}
fn node_views(world: &World) -> Vec<NodeView> {
    world
        .get_resource::<SurfaceNodes>()
        .map_or_else(Vec::new, |nodes| {
            nodes
                .0
                .iter()
                .map(|n| NodeView {
                    id: n.id,
                    content_id: n.content_id.clone(),
                    pos: WorldPos {
                        x: n.position.0.x,
                        y: n.position.0.y,
                    },
                    remaining: n.remaining,
                })
                .collect()
        })
}
pub(crate) fn reservation_line_view(
    line: crate::economy::ledger::ReservationLine,
) -> ReservationLineView {
    ReservationLineView {
        endpoint: match line.endpoint {
            crate::economy::ledger::Endpoint::Slot(slot) => ReservationEndpointView::Slot(slot),
            crate::economy::ledger::Endpoint::Inventory(unit) => {
                ReservationEndpointView::Inventory(unit)
            }
            crate::economy::ledger::Endpoint::Output(unit) => ReservationEndpointView::Output(unit),
        },
        resource: line.resource,
        amount: line.amount,
    }
}

pub(crate) fn raw_queue_view((producer, jobs): (u32, Vec<ProductionJob>)) -> RawQueueAudit {
    RawQueueAudit {
        producer,
        jobs: jobs
            .into_iter()
            .map(|job| RawJobAudit {
                funding: job.funding.clone(),
                elapsed_ticks: crate::economy::production::job_elapsed_ticks(&job),
                id: job.id.0,
                recipe: job.recipe,
                stage: job.stage,
                duration_ticks: job.duration_ticks,
                charged: job.charged.into_iter().map(reservation_line_view).collect(),
                reservation: job.reservation.map(|reservation| RawReservationAudit {
                    job_id: reservation.job_id.0,
                    lines: reservation
                        .lines
                        .into_iter()
                        .map(reservation_line_view)
                        .collect(),
                }),
            })
            .collect(),
    }
}

/// The change tick of a resource, as a key for `cached_rows`.
fn change_tick_of<R: bevy_ecs::prelude::Resource>(world: &World) -> Option<u64> {
    world
        .get_resource_ref::<R>()
        .map(|resource| u64::from(resource.last_changed().get()))
}

/// The slot of `StaticRows` that one kind of rows lives in.
type RowsSlot<T> = fn(&mut super::transaction::StaticRows) -> &mut Option<(u64, Vec<T>)>;

/// Rows that follow one resource: the rows of the last build while the resource has the same change tick, else
/// `build`. Without a trail (no audit capture) or without the resource the rows are built each time.
fn cached_rows<T: Clone>(
    world: &mut World,
    key: Option<u64>,
    slot: RowsSlot<T>,
    build: impl FnOnce(&World) -> Vec<T>,
) -> Vec<T> {
    let Some(key) = key else {
        return build(world);
    };
    if let Some(mut trail) = world.get_resource_mut::<super::transaction::AuditTrail>()
        && let Some((cached, rows)) = slot(&mut trail.rows)
        && *cached == key
    {
        return rows.clone();
    }
    let rows = build(world);
    if let Some(mut trail) = world.get_resource_mut::<super::transaction::AuditTrail>() {
        *slot(&mut trail.rows) = Some((key, rows.clone()));
    }
    rows
}

/// The terrain of an audit state. The columns are almost all of a state of a map with terrain (695 KB
/// of 697 KB for 4,096 columns), and they change only when the terrain takes an edit (the one write of
/// a column adds one to `table_revision`). The trail keeps the columns of the last state: while the count
/// is the same, a state shares them (one `Arc`) and the sink of the host writes them once. At the start
/// and at the end of each tick the cache is compared with the live columns first (`columns_match`,
/// no allocation), so a write that skipped the count shows in the records of that tick.
fn terrain_audit(world: &mut World) -> Option<crate::terrain::TerrainAudit> {
    let revision = world
        .get_resource::<crate::terrain::TerrainState>()?
        .table_revision();
    let Some(mut trail) = world.get_resource_mut::<super::transaction::AuditTrail>() else {
        return crate::terrain::privileged_audit_with(world, None);
    };
    let verify = trail.take_verify_terrain();
    let cached = trail.cached_terrain(revision);
    let cached = cached.filter(|columns| {
        !verify
            || world
                .get_resource::<crate::terrain::TerrainState>()
                .is_some_and(|terrain| crate::terrain::columns_match(terrain, columns))
    });
    let fresh = cached.is_none();
    let audit = crate::terrain::privileged_audit_with(world, cached)?;
    if fresh && let Some(mut trail) = world.get_resource_mut::<super::transaction::AuditTrail>() {
        trail.cache_terrain(revision, audit.columns_state.clone());
    }
    Some(audit)
}

pub fn audit_state(world: &mut World) -> AuditState {
    let mut q = world.query::<(&UnitId, &UnitType, &Owner, &Position)>();
    let types = world.get_resource::<crate::UnitTypes>();
    let mut units: Vec<_> = q
        .iter(world)
        .map(|(id, kind, owner, pos)| UnitView {
            unit_id: id.0,
            content_id: types
                .and_then(|types| types.get(kind.0))
                .map_or_else(String::new, |t| t.content_id.clone()),
            owner_slot: owner.0.0,
            pos: WorldPos {
                x: pos.0.x,
                y: pos.0.y,
            },
        })
        .collect();
    units.sort_by_key(|unit| unit.unit_id);
    let nodes = node_views(world);
    let types_tick = change_tick_of::<crate::UnitTypes>(world);
    let unit_types = cached_rows(
        world,
        types_tick,
        |rows| &mut rows.unit_types,
        |world| {
            world
                .get_resource::<crate::UnitTypes>()
                .map_or_else(Vec::new, |types| {
                    types
                        .entries()
                        .iter()
                        .enumerate()
                        .map(|(type_id, entry)| UnitTypeView {
                            type_id: type_id as u32,
                            content_id: entry.content_id.clone(),
                            movement_speed: entry.movement.as_ref().map(|movement| movement.speed),
                            radius: entry.radius,
                        })
                        .collect()
                })
        },
    );
    let catalog_tick = change_tick_of::<crate::bootstrap::InstalledCatalog>(world);
    let sight_types = cached_rows(
        world,
        types_tick
            .zip(catalog_tick)
            .map(|(left, right)| (left << 32) | right),
        |rows| &mut rows.sight_types,
        crate::visibility::audit_types,
    );
    // One M3 pass: the audit rows are the state, the view of the world is the same rows of the live units.
    let m3 = super::views_m3::m3_audit_state(world);
    let economy = world_view_rows(
        world,
        super::views_m3::live_m3_view(world, m3.clone()),
        false,
    );
    let allocators = *world
        .get_resource::<IdAllocators>()
        .unwrap_or(&IdAllocators {
            next_unit: 1,
            next_node: 1,
            next_job: 1,
        });
    let claims = world
        .get_resource::<Slots>()
        .map_or_else(Vec::new, Slots::owners);
    let ledger_claims = world
        .get_resource::<EconomyLedger>()
        .map_or_else(Vec::new, |ledger| {
            ledger
                .reservation_claims
                .iter()
                .map(|(map_job_id, claim)| match claim {
                    crate::economy::ledger::ReservationClaim::Active(token) => {
                        ReservationClaimView::Active {
                            map_job_id: map_job_id.0,
                            token_job_id: token.job_id.0,
                            lines: token
                                .lines
                                .iter()
                                .map(|line| ReservationLineView {
                                    endpoint: match line.endpoint {
                                        crate::economy::ledger::Endpoint::Slot(slot) => {
                                            ReservationEndpointView::Slot(slot)
                                        }
                                        crate::economy::ledger::Endpoint::Inventory(unit) => {
                                            ReservationEndpointView::Inventory(unit)
                                        }
                                        crate::economy::ledger::Endpoint::Output(unit) => {
                                            ReservationEndpointView::Output(unit)
                                        }
                                    },
                                    resource: line.resource.clone(),
                                    amount: line.amount,
                                })
                                .collect(),
                        }
                    }
                    crate::economy::ledger::ReservationClaim::Closed => {
                        ReservationClaimView::Closed {
                            map_job_id: map_job_id.0,
                        }
                    }
                })
                .collect()
        });
    let raw_terrain = terrain_audit(world);
    let catalog_present = world.contains_resource::<crate::bootstrap::InstalledCatalog>();
    // The catalog does not change in a match: one snapshot, shared by every state (a rebuild in each
    // state cost about 87 KB of strings twice in each operation). The key is the change tick of the
    // resource; `audit_state` moves the tick on, so a later write has a new tick.
    let catalog_tick = world
        .get_resource_ref::<crate::bootstrap::InstalledCatalog>()
        .map(|installed| installed.last_changed().get());
    let cached_catalog = catalog_tick.and_then(|tick| {
        world
            .get_resource::<super::transaction::AuditTrail>()
            .and_then(|trail| trail.cached_catalog(tick))
    });
    world.increment_change_tick();
    let catalog_fresh = cached_catalog.is_none();
    let catalog = cached_catalog.or_else(|| {
        world
            .get_resource::<crate::bootstrap::InstalledCatalog>()
            .map(|installed| {
                let c = &installed.0;
                // API 0.2.31: the audit needs more base values when some technology changes a stat.
                let stat_rows = c.technologies.values().any(|technology| {
                    technology.effects.iter().any(|effect| {
                        matches!(effect, turts_mod_api::ResolvedEffect::StatModifier { .. })
                    })
                });
                CatalogAudit {
                    terrain_materials: c
                        .terrain_materials
                        .values()
                        .map(|row| turts_mod_api::TerrainMaterialDef {
                            id: row.id.to_string(),
                            name: row.name.clone(),
                            surface_color: row.surface_color.clone(),
                            hardness: row.hardness,
                            work_per_world_cube: row.work_per_world_cube,
                            natural_outputs: row
                                .natural_outputs
                                .iter()
                                .map(|rate| turts_mod_api::TerrainResourceRate {
                                    resource: rate.resource.to_string(),
                                    per_world_cube: rate.per_world_cube,
                                })
                                .collect(),
                            fill_inputs: row
                                .fill_inputs
                                .iter()
                                .map(|rate| turts_mod_api::TerrainResourceRate {
                                    resource: rate.resource.to_string(),
                                    per_world_cube: rate.per_world_cube,
                                })
                                .collect(),
                            placed_removal: row.placed_removal,
                            survey_marker: row.survey_marker.clone(),
                        })
                        .collect(),
                    terrain_tools: c
                        .terrain_tools
                        .values()
                        .map(|row| turts_mod_api::TerrainToolDef {
                            id: row.id.to_string(),
                            name: row.name.clone(),
                            operation: match &row.operation {
                                turts_mod_api::ResolvedTerrainOperation::Excavate => {
                                    turts_mod_api::TerrainOperation::Excavate
                                }
                                turts_mod_api::ResolvedTerrainOperation::Fill { material } => {
                                    turts_mod_api::TerrainOperation::Fill {
                                        material: material.to_string(),
                                    }
                                }
                            },
                            work_per_second: row.work_per_second,
                            reach: row.reach,
                            allowed_materials: row
                                .allowed_materials
                                .iter()
                                .map(ToString::to_string)
                                .collect(),
                            max_hardness: row.max_hardness,
                            output_destination: row.output_destination,
                        })
                        .collect(),
                    terrain_movement_classes: c
                        .terrain_movement_classes
                        .values()
                        .map(|row| turts_mod_api::TerrainMovementClassDef {
                            id: row.id.to_string(),
                            name: row.name.clone(),
                            max_step: row.max_step,
                            max_grade: row.max_grade,
                        })
                        .collect(),
                    combat: c.combat.clone(),
                    resource_kinds: c
                        .resources
                        .iter()
                        .map(|(id, d)| (id.clone(), d.kind))
                        .collect(),
                    nodes: c
                        .nodes
                        .iter()
                        .map(|(id, d)| CatalogNodeAudit {
                            id: id.clone(),
                            item: d.item.clone(),
                            radius: d.radius,
                        })
                        .collect(),
                    units: c
                        .units
                        .iter()
                        .map(|(id, d)| CatalogUnitAudit {
                            directed: d.inserter.is_some() || d.conveyor.is_some(),
                            extractor_reach: d.extractor.as_ref().map(|e| e.interaction_range),
                            terrain_tools: d.terrain_tools.clone(),
                            terrain_cargo: d.terrain_cargo,
                            terrain_class: d.terrain_class.clone(),
                            terrain_foundation: d.terrain_foundation,
                            health_max: (stat_rows
                                || c.units.values().any(|unit| {
                                    unit.repairer.is_some()
                                        || unit.constructor.is_some()
                                        || unit.placement.is_some()
                                })
                                || c.production.values().any(|production| {
                                    production.payment
                                        == turts_mod_api::PaymentPolicy::ChargeOverTime
                                }))
                            .then(|| d.health.as_ref().map(|health| health.max))
                            .flatten(),
                            repairer: d.repairer.clone(),
                            provides: d.provides.clone(),
                            consumes: d.consumes.clone(),
                            income: d.income.clone(),
                            upkeep: d.upkeep.clone(),
                            producer_when_short: d
                                .producer
                                .as_ref()
                                .map_or_else(Vec::new, |producer| producer.when_short.clone()),
                            weapon_when_short: d
                                .weapon
                                .as_ref()
                                .map_or_else(Vec::new, |weapon| weapon.when_short.clone()),
                            armour: d.armour.clone(),
                            acquire: d.acquire,
                            powered_by: d.powered_by.clone(),
                            weapon_convert: d
                                .weapon
                                .as_ref()
                                .and_then(|weapon| weapon.convert.clone()),
                            max_health: c
                                .units
                                .values()
                                .any(|unit| unit.field.is_some())
                                .then(|| d.health.as_ref().map(|health| health.max))
                                .flatten(),
                            weapon_cooldown_ms: stat_rows
                                .then(|| d.weapon.as_ref().map(|weapon| weapon.cooldown_ms))
                                .flatten(),
                            weapon_damage_type: d
                                .weapon
                                .as_ref()
                                .and_then(|weapon| weapon.damage_type.clone()),
                            weapon_bonus: d
                                .weapon
                                .as_ref()
                                .map_or_else(Vec::new, |weapon| weapon.bonus.clone()),
                            constructor: d.constructor.clone(),
                            placement: d.placement,
                            build_area: d.build_area,
                            id: id.clone(),
                            radius: match d.footprint {
                                turts_mod_api::Footprint::Circle { radius } => radius,
                            },
                            movement_speed: d.movement.as_ref().map(|m| m.speed),
                            weapon_range: d.weapon.as_ref().map(|weapon| weapon.range),
                            weapon_range_mode: d
                                .weapon
                                .as_ref()
                                .map_or(turts_mod_api::WeaponRangeMode::Centre, |weapon| {
                                    weapon.range_mode
                                }),
                            weapon_targets: d.weapon.as_ref().map(|weapon| weapon.targets.slots),
                            weapon_layers: d
                                .weapon
                                .as_ref()
                                .map_or_else(Default::default, |weapon| weapon.targets.layers),
                            air: d
                                .movement
                                .as_ref()
                                .is_some_and(turts_mod_api::MovementDef::is_air),
                            removal: d.removal,
                            machine_recipe: d
                                .machine
                                .as_ref()
                                .map(|machine| machine.recipe.clone()),
                            inventory: d
                                .inventory
                                .as_ref()
                                .map(|i| (i.capacity, i.accepts.clone())),
                            gatherer: d.gatherer.as_ref().map(|g| CatalogGathererAudit {
                                items: g.items.clone(),
                                gather_per_second: g.gather_per_second,
                                gather_per_second_milli: g.gather_per_second_milli,
                                unload_per_second: g.unload_per_second,
                                interaction_range: g.interaction_range,
                                pass_own_gatherers: g.pass_own_gatherers,
                            }),
                            drop_off: d.drop_off.as_ref().map_or_else(Vec::new, |d| {
                                d.rules
                                    .iter()
                                    .map(|r| CatalogDropOffAudit {
                                        item: r.item.clone(),
                                        effect: match &r.effect {
                                            turts_mod_api::ResolvedDropOffEffect::Store => {
                                                CatalogDropOffEffectAudit::Store
                                            }
                                            turts_mod_api::ResolvedDropOffEffect::Convert {
                                                balance,
                                                per_item,
                                            } => CatalogDropOffEffectAudit::Convert {
                                                balance: balance.clone(),
                                                per_item: *per_item,
                                            },
                                        },
                                    })
                                    .collect()
                            }),
                            producer: d.producer.as_ref().map(|p| {
                                (p.recipes.clone(), p.queue_capacity, p.spawn_offsets.clone())
                            }),
                            research: d.research.as_ref().map(|research| {
                                (research.technologies.clone(), research.queue_capacity)
                            }),
                        })
                        .collect(),
                    technologies: super::views_m3::catalog_technology_audits(c),
                    item_recipes: super::views_m3::catalog_item_recipe_audits(c),
                    utilities: c
                        .utilities
                        .values()
                        .map(|utility| CatalogUtilityAudit {
                            id: utility.id.clone(),
                            carries: utility.carries.clone(),
                            ports: utility
                                .ports
                                .iter()
                                .map(|(unit, offset)| (unit.clone(), offset.x, offset.y))
                                .collect(),
                            auto_join: utility.auto_join,
                        })
                        .collect(),
                    recipes: c
                        .production
                        .iter()
                        .map(|(id, r)| CatalogRecipeAudit {
                            id: id.clone(),
                            output_unit: r.output_unit.clone(),
                            duration_ms: r.duration_ms,
                            costs: r
                                .costs
                                .iter()
                                .map(|c| CostView {
                                    source: c.source,
                                    resource: c.resource.clone(),
                                    amount: c.amount,
                                })
                                .collect(),
                            payment: r.payment,
                            refunds: r.cancel_refunds,
                            requires: r.requires.clone(),
                        })
                        .collect(),
                    order_definitions: c
                        .orders
                        .iter()
                        .map(|(id, definition)| CatalogOrderAudit {
                            id: id.clone(),
                            behaviour: definition.behaviour,
                            target: definition.target,
                            fire: definition.fire,
                            engage: definition.engage,
                            units: definition.units.clone(),
                            queue_depth: c
                                .order_queue_depths
                                .get(&id.package)
                                .copied()
                                .unwrap_or(turts_mod_api::DEFAULT_QUEUE_DEPTH),
                            unit_capabilities: c
                                .units
                                .iter()
                                .map(
                                    |(unit_id, unit)| crate::orders::OrderUnitCapabilitiesAudit {
                                        unit: unit_id.to_string(),
                                        terrain_worker: !unit.terrain_tools.is_empty(),
                                        cargo_unloader: unit.terrain_cargo.is_some(),
                                        movement: unit.movement.is_some(),
                                        weapon: unit.weapon.is_some(),
                                        gatherer: unit.gatherer.is_some(),
                                        producer: unit.producer.is_some(),
                                        research: unit.research.is_some(),
                                        removable: unit
                                            .removal
                                            .as_ref()
                                            .is_some_and(|policy| policy.by_command),
                                        toggleable: crate::orders::unit_toggleable(unit),
                                    },
                                )
                                .collect(),
                        })
                        .collect(),
                }
            })
            .map(std::sync::Arc::new)
    });
    if catalog_fresh
        && let (Some(tick), Some(catalog)) = (catalog_tick, &catalog)
        && let Some(mut trail) = world.get_resource_mut::<super::transaction::AuditTrail>()
    {
        trail.cache_catalog(tick, std::sync::Arc::clone(catalog));
    }
    let mut raw_units = Vec::new();
    let mut raw_query =
        world.query::<(&UnitId, &UnitType, &Owner, &Position, Option<&MoveTarget>)>();
    raw_units.extend(
        raw_query
            .iter(world)
            .map(|(id, kind, owner, pos, target)| RawUnitAudit {
                unit_id: id.0,
                unit_type: kind.0.0,
                owner_slot: owner.0.0,
                pos: WorldPos {
                    x: pos.0.x,
                    y: pos.0.y,
                },
                move_target: target.map(|t| WorldPos { x: t.0.x, y: t.0.y }),
            }),
    );
    raw_units.sort_by_key(|u| u.unit_id);
    let mut movement_progress: Vec<_> = world
        .iter_entities()
        .filter_map(|entity| {
            Some(RawMovementProgressAudit {
                unit_id: entity.get::<UnitId>()?.0,
                progress: entity.get::<crate::movement::MoveProgress>()?.clone(),
            })
        })
        .collect();
    movement_progress.sort_by_key(|movement| movement.unit_id);
    let mut plain_movement_progress: Vec<_> = world
        .iter_entities()
        .filter_map(|entity| {
            Some(RawPlainMovementProgressAudit {
                unit_id: entity.get::<UnitId>()?.0,
                progress: entity.get::<crate::movement::PlainMoveProgress>()?.clone(),
            })
        })
        .collect();
    plain_movement_progress.sort_by_key(|movement| movement.unit_id);
    let mut physical_escapes: Vec<_> = world
        .iter_entities()
        .filter_map(|entity| {
            Some(RawPhysicalEscapeAudit {
                unit_id: entity.get::<UnitId>()?.0,
                escape: entity.get::<crate::movement::PhysicalEscape>()?.clone(),
            })
        })
        .collect();
    physical_escapes.sort_by_key(|escape| escape.unit_id);
    let mut recovery_jobs: Vec<_> = world
        .iter_entities()
        .filter_map(|entity| {
            Some(RawRecoveryJobAudit {
                unit_id: entity.get::<UnitId>()?.0,
                job: *entity.get::<crate::movement::RecoverySearch>()?,
            })
        })
        .collect();
    recovery_jobs.sort_by_key(|job| job.unit_id);
    let mut unit_orders: Vec<_> = world
        .iter_entities()
        .filter_map(|entity| {
            let unit_id = entity.get::<UnitId>()?.0;
            let orders = entity.get::<crate::orders::UnitOrders>()?;
            (*orders != crate::orders::UnitOrders::default()).then(|| RawUnitOrdersAudit {
                unit_id,
                orders: orders.clone(),
            })
        })
        .collect();
    unit_orders.sort_by_key(|orders| orders.unit_id);
    let raw_inventories = world
        .get_resource::<EconomyLedger>()
        .map_or_else(Vec::new, |ledger| {
            ledger
                .inventories
                .iter()
                .map(|(unit, inv)| RawInventoryAudit {
                    unit: *unit,
                    capacity: inv.capacity,
                    accepted_items: inv.accepted_items.iter().cloned().collect(),
                })
                .collect()
        });
    let raw_orders = world
        .get_resource::<EconomyOrders>()
        .map_or_else(Vec::new, |orders| {
            orders
                .0
                .iter()
                .map(|(unit, o)| RawOrderAudit {
                    unit: *unit,
                    node: o.node,
                    deposit: o.deposit,
                    receiver: o.receiver,
                    stage: o.stage,
                    rate_carry: o.carry.remainder(),
                })
                .collect()
        });
    let durations_tick = change_tick_of::<crate::bootstrap::ProductionDurations>(world);
    let compiled_durations = cached_rows(
        world,
        durations_tick,
        |rows| &mut rows.durations,
        |world| {
            world
                .get_resource::<crate::bootstrap::ProductionDurations>()
                .map_or_else(Vec::new, |d| {
                    d.0.iter()
                        .map(|(recipe, ticks)| DurationAudit {
                            recipe: recipe.clone(),
                            ticks: *ticks,
                        })
                        .collect()
                })
        },
    );
    let resources = AuditResourcePresence {
        bounds: world.contains_resource::<MapBounds>(),
        catalog: catalog_present,
        durations: world.contains_resource::<crate::bootstrap::ProductionDurations>(),
        ledger: world.contains_resource::<EconomyLedger>(),
        nodes: world.contains_resource::<SurfaceNodes>(),
        orders: world.contains_resource::<EconomyOrders>(),
        queues: world.contains_resource::<ProductionQueues>(),
        unit_types: world.contains_resource::<crate::registry::UnitTypes>(),
        slots: world.contains_resource::<Slots>(),
        clock: world.contains_resource::<crate::SimClock>(),
        allocators: world.contains_resource::<IdAllocators>(),
        tick: world.contains_resource::<crate::world::Tick>(),
        pending_events: world.contains_resource::<super::events::PendingEconomyEvents>(),
        event_ordinal: world.contains_resource::<super::events::NextEventOrdinal>(),
    };
    AuditState::new(AuditBody {
        same_as_state: None,
        same_as_tick: None,
        raw_sight: crate::visibility::audit_with_types(world, sight_types),
        raw_terrain,
        construction_limit: world
            .get_resource::<super::construction::ConstructionLimit>()
            .map(|limit| limit.0),
        raw_repairs: super::repair::audit_rows(world),
        raw_operating_holds: super::operating::holds(world),
        raw_operating: super::power::audit_state(world),
        raw_income_clocks: super::income::clock_audit(world)
            .into_iter()
            .map(|clock| IncomeClockAudit {
                unit: clock.unit,
                owner_slot: clock.owner_slot,
                resource: clock.resource,
                amount: clock.amount,
                period_ticks: clock.period_ticks,
                activation_tick: clock.activation_tick,
                next_due: clock.next_due,
                held: clock.held,
            })
            .collect(),
        tick_hz: world.get_resource::<crate::SimClock>().map(|c| c.tick_hz),
        next_event_ordinal: world
            .get_resource::<super::events::NextEventOrdinal>()
            .and_then(|n| n.0),
        pending_events: world
            .get_resource::<super::events::PendingEconomyEvents>()
            .map_or_else(Vec::new, |e| e.0.clone()),
        bounds: world.get_resource::<MapBounds>().map(|b| WorldPos {
            x: b.size.x,
            y: b.size.y,
        }),
        resources,
        raw_units,
        movement_progress,
        plain_movement_progress,
        physical_escapes,
        recovery_jobs,
        movement_pools: world
            .get_resource::<crate::movement::MovementPools>()
            .map_or_else(Vec::new, |pools| pools.0.values().cloned().collect()),
        pending_movement_orders: world
            .get_resource::<crate::orders::PendingMovementOrders>()
            .cloned()
            .unwrap_or_default(),
        movement_dispatch: world
            .get_resource::<crate::orders::MovementDispatchState>()
            .map_or_else(Default::default, Clone::clone),
        unit_orders,
        raw_inventories,
        raw_orders,
        raw_queues: world
            .get_resource::<ProductionQueues>()
            .map_or_else(Vec::new, |queues| {
                queues
                    .0
                    .iter()
                    .map(|(producer, jobs)| raw_queue_view((*producer, jobs.clone())))
                    .collect()
            }),
        raw_output_inventories: m3.raw_output_inventories,
        raw_belts: m3.raw_belts,
        raw_inserters: m3.raw_inserters,
        raw_extractors: m3.raw_extractors,
        raw_weapons: m3.raw_weapons,
        raw_healths: m3.raw_healths,
        research: m3.research,
        disabled: m3.disabled,
        removed_units: m3.removed_units,
        compiled_durations,
        catalog,
        ledger_claims,
        unit_types,
        units,
        nodes,
        economy,
        allocators,
        claims,
    })
}

/// Return an owned balance snapshot. The shared World borrow cannot expose writable ledger state.
pub fn balance_view(
    world: &World,
    slot: crate::SlotId,
    resource: &ContentId,
) -> Result<BalanceView, crate::RejectReason> {
    let ledger = world
        .get_resource::<EconomyLedger>()
        .ok_or(crate::RejectReason::UnknownBalance)?;
    let account = ledger
        .balances
        .get(&(slot.0, resource.clone()))
        .ok_or(crate::RejectReason::UnknownBalance)?;
    Ok(BalanceView {
        slot: slot.0,
        resource: resource.clone(),
        on_hand: account.on_hand,
        reserved: account.reserved,
    })
}

/// Return an owned inventory snapshot after checking the owner's slot first.
pub fn inventory_view(
    world: &World,
    slot: crate::SlotId,
    unit_id: u32,
) -> Result<InventoryView, crate::RejectReason> {
    let owner = world
        .iter_entities()
        .find_map(|entity| {
            (entity.get::<UnitId>().is_some_and(|unit| unit.0 == unit_id))
                .then(|| entity.get::<Owner>().map(|owner| owner.0))?
        })
        .ok_or(crate::RejectReason::UnknownInventory)?;
    if owner != slot {
        return Err(crate::RejectReason::NotOwner);
    }
    let inventory = world
        .get_resource::<EconomyLedger>()
        .and_then(|ledger| ledger.inventories.get(&unit_id))
        .ok_or(crate::RejectReason::UnknownInventory)?;
    Ok(InventoryView {
        unit: unit_id,
        owner_slot: owner.0,
        capacity: inventory.capacity,
        items: inventory
            .items
            .iter()
            .map(|(resource, account)| ItemView {
                resource: resource.clone(),
                on_hand: account.on_hand,
                reserved: account.reserved,
            })
            .collect(),
    })
}

/// Return an owned surface node snapshot.
pub fn node_view(world: &World, id: NodeId) -> Result<NodeView, crate::RejectReason> {
    world
        .get_resource::<SurfaceNodes>()
        .and_then(|nodes| nodes.0.iter().find(|node| node.id == id))
        .map(|node| NodeView {
            id: node.id,
            content_id: node.content_id.clone(),
            pos: WorldPos {
                x: node.position.0.x,
                y: node.position.0.y,
            },
            remaining: node.remaining,
        })
        .ok_or(crate::RejectReason::UnknownNode)
}

/// Return a producer queue snapshot after checking the producer's owner.
pub fn queue_view(
    world: &World,
    slot: crate::SlotId,
    unit_id: u32,
) -> Result<QueueView, crate::RejectReason> {
    let owner = unit_owner(world, unit_id)?;
    if owner != slot {
        return Err(crate::RejectReason::NotOwner);
    }
    let jobs = world
        .get_resource::<ProductionQueues>()
        .and_then(|queues| queues.0.get(&unit_id))
        .ok_or(crate::RejectReason::UnknownUnit)?;
    Ok(QueueView {
        producer: unit_id,
        owner_slot: owner.0,
        jobs: jobs.iter().cloned().map(job_view).collect(),
    })
}

/// Return an order snapshot after checking the unit's owner.
pub fn order_view(
    world: &World,
    slot: crate::SlotId,
    unit_id: u32,
) -> Result<OrderView, crate::RejectReason> {
    let owner = unit_owner(world, unit_id)?;
    if owner != slot {
        return Err(crate::RejectReason::NotOwner);
    }
    let order = world
        .get_resource::<EconomyOrders>()
        .and_then(|orders| orders.0.get(&unit_id))
        .ok_or(crate::RejectReason::UnknownUnit)?;
    Ok(OrderView {
        unit: unit_id,
        owner_slot: owner.0,
        node: order.node,
        receiver: order.receiver,
        stage: order.stage,
    })
}

fn unit_owner(world: &World, unit_id: u32) -> Result<crate::SlotId, crate::RejectReason> {
    world
        .iter_entities()
        .find_map(|entity| {
            (entity.get::<UnitId>().is_some_and(|unit| unit.0 == unit_id))
                .then(|| entity.get::<Owner>().map(|owner| owner.0))?
        })
        .ok_or(crate::RejectReason::UnknownUnit)
}

/// State that the match record hashes next to `audit_state` (`turts_server/src/matchrecord.rs`) and that
/// the audit log does not carry: the status effects of the units (API 0.2.26), the set of units that
/// have no source (`powered_by`, API 0.2.25), the channels of conversions, and the survey state
/// (`vision.survey`). `--replay` compares the hash of this text with the one of the record, so a
/// replay that reaches another status, power or survey state fails at the next check. Each part is
/// the `Debug` text of a type whose maps are ordered (no hash map), so the text is the same in every
/// process. A part that the package does not use is empty.
pub fn hashed_extras(world: &World) -> String {
    let mut text = String::new();
    if let Some(effects) = world.get_resource::<super::status::StatusEffects>()
        && !effects.is_empty()
    {
        text.push_str(&format!("status={effects:?};"));
    }
    if let Some(unpowered) = world.get_resource::<super::powered::Unpowered>()
        && !unpowered.0.is_empty()
    {
        text.push_str(&format!("unpowered={unpowered:?};"));
    }
    if let Some(channels) = world.get_resource::<super::convert::ConvertChannels>()
        && !channels.0.is_empty()
    {
        text.push_str(&format!("convert={channels:?};"));
    }
    if let Some(survey) = world.get_resource::<crate::survey::SurveyState>() {
        let rendered = format!("{survey:?}");
        // An idle survey state has only its constant type table and empty maps.
        if survey.has_state() {
            text.push_str(&format!("survey={rendered};"));
        }
    }
    text
}
