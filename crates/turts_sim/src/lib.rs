//! Authoritative headless world: fixed ticks, flat map, unit spawning, movement, command validation.
// The one `unsafe` read of this crate is in `economy/world_mark.rs`, with its own allow and SAFETY note.
#![deny(unsafe_code)]

pub(crate) mod boot_m3;
pub mod bootstrap;
pub mod command;
mod command_m3;
pub mod connections;
pub mod economy;
pub mod gameops;
pub mod grid;
pub mod harness;
pub mod ids;
pub mod map;
pub mod match_config;
pub mod match_options;
pub mod match_stats;
pub mod movement;
pub mod neutral;
pub mod orders;
pub mod outcome;
pub mod plugin;
pub mod receipts;
pub mod registry;
pub mod rules_adapter;
pub mod slots;
pub mod survey;
pub mod terrain;
pub mod unit_index;
pub mod utilities;
pub mod visibility;
pub mod world;

use economy::GatherOrder;
use economy::ledger::Inventory;
use economy::production::ProductionQueues;
use std::collections::{BTreeMap, BTreeSet};

#[derive(bevy_ecs::prelude::Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimClock {
    pub tick_hz: u16,
}

/// Fixed simulation ticks per second.
pub const DEFAULT_TICK_HZ: u16 = 20; // prototype constant: measure at M1

pub use bevy_math::Vec2;
pub use bootstrap::{
    InstalledMapIdentity, InstalledStartLocations, StagedPackage, clear_installed_package,
    install_package, stage_package, stage_package_with_map_identity, stage_package_with_terrain,
};
pub use command::{
    Applied, Command, CommandKind, CommandQueue, CommandResult, CommandResults, RejectReason,
    apply_command, drain_commands,
};
pub use economy::events::{
    CommittedTick, CompletedWorld, CostLine, EconomyEvent, EconomyEventKind, EventSource,
    MatchStopped, NextEventOrdinal, StopReason, committed_tick, completed_world,
    record_committed_event,
};
pub use economy::gather::{GatherStage, RateCarry, WaitReason, assign_gather, interrupt_order};
pub use economy::ledger::EconomyLedger;
pub use economy::production::JobStage;
pub use economy::transaction::{AuditTrail, CommandAudit, OperationAudit, TickAudit};
pub use economy::views::{
    AuditState, BalanceView, CatalogOrderAudit, CostView, EconomyChangesView, EconomyStateView,
    InventoryView, ItemView, JobView, NodeView, OrderView, QueueView, ReservationClaimView,
    ReservationEndpointView, ReservationLineView, UnitTypeView, UnitView, WorldView, audit_state,
    balance_view, hashed_extras, inventory_view, node_view, order_view, queue_view, world_view,
};
pub use economy::{EconomyOrders, SurfaceNodes};
pub use harness::headless_app;
pub use ids::{IdAllocators, JobId, NodeId};
pub use map::load_map;
pub use match_config::{MatchConfig, MatchSetting, match_started};
pub use match_options::MatchOptions;
pub use match_stats::{MatchStatistics, SlotStatistics};
pub use neutral::NeutralRules;
pub use orders::{
    Order, OrderCommand, OrderFailure, OrderPolicyAudit, OrderTargetSim,
    OrderUnitCapabilitiesAudit, QueueMode, SpawnOrders, UnitOrders, UnitOutcomes,
    install_spawn_orders, qualified_order,
};
pub use plugin::SimPlugin;
pub use plugin::SimSet;
pub use registry::{UnitTypeEntry, UnitTypes};
pub use slots::{ClaimError, SlotId, Slots};
pub use unit_index::{UnitIndex, unit_entity};
pub use utilities::{UtilityOwnerView, owner_view, owner_view_changed_tick};
pub use world::{
    ChangedThisTick, MapBounds, MoveTarget, Owner, Position, Tick, UnitId, UnitState, UnitType,
    gameplay_entity_count, snapshot,
};

/// Spawn diagnostic units with the shared checked unit allocator.
pub fn spawn_synthetic_units(
    world: &mut bevy_ecs::world::World,
    unit_type: turts_mod_api::UnitTypeId,
    positions: &[Vec2],
) -> Result<Vec<u32>, String> {
    let entry = world
        .resource::<UnitTypes>()
        .get(unit_type)
        .ok_or("unknown synthetic unit type")?;
    if entry.movement.is_none() {
        return Err("synthetic units require a mobile unit type".into());
    }
    let mut alloc = *world.resource::<IdAllocators>();
    let mut ids = Vec::with_capacity(positions.len());
    for _ in positions {
        ids.push(alloc.allocate_unit()?);
    }
    let content_id = turts_mod_api::ContentId::parse(&entry.content_id)
        .map_err(|_| "synthetic unit type has an invalid content id")?;
    let definition = world
        .resource::<bootstrap::InstalledCatalog>()
        .0
        .units
        .get(&content_id)
        .cloned()
        .ok_or("synthetic unit type is absent from the installed catalog")?;
    let capability_rows = positions
        .iter()
        .map(|position| {
            let binding = boot_m3::resolve_spawn_capability_binding(
                world,
                &definition,
                *position,
                0,
                None,
            )
            .map_err(|reason| format!("cannot bind synthetic unit capabilities: {reason:?}"))?;
            Ok(boot_m3::install_capability_rows(&definition, binding))
        })
        .collect::<Result<Vec<_>, String>>()?;
    boot_m3::initialize_m3_resources(world);
    for ((id, pos), rows) in ids.iter().zip(positions).zip(capability_rows) {
        let order_capable = orders::unit_order_capable(world, unit_type);
        let mut entity = world.spawn((
            UnitId(*id),
            world::UnitType(unit_type),
            world::Owner(crate::SlotId(0)),
            world::Position(*pos),
        ));
        if order_capable {
            crate::orders::writer::insert_default_unit_orders(&mut entity);
        }
        if let Some(inventory) = &definition.inventory {
            world
                .resource_mut::<economy::ledger::EconomyLedger>()
                .inventories
                .insert(
                    *id,
                    Inventory {
                        capacity: inventory.capacity,
                        accepted_items: inventory.accepts.iter().cloned().collect::<BTreeSet<_>>(),
                        items: BTreeMap::new(),
                    },
                );
        }
        if definition.gatherer.is_some() {
            world.resource_mut::<economy::EconomyOrders>().0.insert(
                *id,
                GatherOrder {
                    node: None,
                    deposit: None,
                    receiver: None,
                    stage: GatherStage::Idle,
                    carry: RateCarry::default(),
                },
            );
        }
        if definition.producer.is_some() {
            world
                .resource_mut::<ProductionQueues>()
                .0
                .insert(*id, Vec::new());
        }
        boot_m3::apply_capability_rows(world, *id, rows);
    }
    world.insert_resource(alloc);
    Ok(ids)
}

/// Publish the installed boot state as the first completed world without advancing a tick.
pub fn initialize_completed_world(world: &mut bevy_ecs::world::World) {
    visibility::initialize(world);
    let initial = world_view(world);
    world.insert_resource(CompletedWorld(initial));
}
