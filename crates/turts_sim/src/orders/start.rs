//! Start orders (design 6.5, rows M3 and U8): an order that a unit gets with no player input. A
//! map placement can carry one (`start_order`) and a unit type can carry one (`spawn_order`). In
//! the shipped RTS games it is a rule of the game, not of the engine: Age of Empires 2 starts its
//! villagers idle, StarCraft 2 starts its workers already mining. A package chooses with data; the
//! engine holds no default, so a unit with no start order gets none.
//!
//! The engine gives the order through `engine_order`: the same path as a command of a player
//! (`apply_command`), with sequence 0, no token, no `OrderResult` on the wire, and the audit
//! origin `Engine` (`CommandOrigin`). The economy-log audit records it as a command and checks it
//! with the rules of any order; it asks for no witness. A refusal leaves the unit idle.
//!
//! - A placed unit gets its order on the first tick of the match, before the commands of that
//!   tick (`command::drain_commands`). `load_package` copies the `spawn_order` of the type into
//!   each placement that has no `start_order`, so a placed unit has one order at most.
//! - A produced unit gets the `spawn_order` of its type on the tick that it appears. A rally on a
//!   resource node applies in place of it. A ground rally does not apply to a unit with a spawn
//!   order (`ground_rally: Ignore`, the only form that is built).

use crate::bootstrap::InstalledCatalog;
use crate::command::{Command, CommandKind, CommandResult, apply_command};
use crate::economy::SurfaceNodes;
use crate::gameops::CommandOrigin;
use crate::orders::{OrderCommand, OrderTargetSim, QueueMode, order_policy_audit};
use crate::registry::UnitTypes;
use crate::unit_index::unit_entity;
use crate::{NodeId, Owner, Position, SlotId, UnitType};
use bevy_ecs::prelude::{Resource, World};
use bevy_math::Vec2;
use std::collections::BTreeMap;
use turts_mod_api::{Behaviour, ContentId, StartOrder, StartTarget};

/// Where a start order points, once the map is known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PendingTarget {
    Node(NodeId),
    Point(Vec2),
    /// The nearest node with something left that the order can use, chosen when the order is
    /// applied (distance, then node id).
    NearestNode,
}

/// A start order that waits for the first tick of the match.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PendingStart {
    pub(crate) unit: u32,
    pub(crate) owner: SlotId,
    pub(crate) order: ContentId,
    pub(crate) target: PendingTarget,
}

#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub(crate) struct PendingStartOrders(pub(crate) Vec<PendingStart>);

/// The `spawn_order` of each unit type of the installed package: the unit type and the id of the
/// order. The target is always the nearest node (a unit type is not bound to a map).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct SpawnOrders(pub(crate) BTreeMap<ContentId, ContentId>);

/// Install the spawn orders of the package (the host calls this after `install_package`).
pub fn install_spawn_orders(world: &mut World, orders: BTreeMap<ContentId, ContentId>) {
    world.insert_resource(SpawnOrders(orders));
}

/// Resolve the start order of one placed unit against the nodes of the map.
pub(crate) fn pending(
    unit: u32,
    owner: SlotId,
    start: &StartOrder,
    package: &turts_mod_api::PackageId,
    nodes: &[crate::economy::NodeRecord],
) -> Result<PendingStart, String> {
    let order = qualified(&start.order, package)?;
    let target = match start.target {
        StartTarget::Node(index) => PendingTarget::Node(
            nodes
                .get(index as usize)
                .map(|node| node.id)
                .ok_or_else(|| {
                    format!(
                        "node index {index} is outside the {} map nodes",
                        nodes.len()
                    )
                })?,
        ),
        StartTarget::Point(point) => PendingTarget::Point(Vec2::new(point.x, point.y)),
        StartTarget::NearestNode => PendingTarget::NearestNode,
    };
    Ok(PendingStart {
        unit,
        owner,
        order,
        target,
    })
}

/// An order reference: `package:name`, or a bare name in the package of the unit.
pub fn qualified(reference: &str, package: &turts_mod_api::PackageId) -> Result<ContentId, String> {
    if reference.contains(':') {
        ContentId::parse(reference)
    } else {
        Ok(ContentId::new(package, reference))
    }
}

/// Give the waiting start orders. The first tick of the match calls this before the commands.
pub(crate) fn apply_pending(world: &mut World) {
    let Some(mut pending) = world.get_resource_mut::<PendingStartOrders>() else {
        return;
    };
    if pending.0.is_empty() {
        return;
    }
    for start in std::mem::take(&mut pending.0) {
        apply_start(world, start.unit, start.owner, &start.order, start.target);
    }
}

/// Apply one order as the engine: a command of `owner` with sequence 0 and the audit origin
/// `Engine`. It takes the path of a player command, so the validation and the audit record are
/// the same ones.
pub(crate) fn engine_order(world: &mut World, owner: SlotId, order: OrderCommand) -> CommandResult {
    let command = Command {
        slot: owner,
        seq: 0,
        kind: CommandKind::Order(Box::new(order)),
    };
    crate::economy::transaction::with_command_origin(world, CommandOrigin::Engine, |world| {
        apply_command(world, &command)
    })
}

/// True when the type of the unit has a `spawn_order`.
pub(crate) fn has_spawn_order(world: &World, unit: u32) -> bool {
    content_of(world, unit).is_some_and(|content| {
        world
            .get_resource::<SpawnOrders>()
            .is_some_and(|orders| orders.0.contains_key(&content))
    })
}

/// Give a produced unit the `spawn_order` of its type. True when the unit took the order.
pub(crate) fn apply_spawn_order(world: &mut World, unit: u32, owner: SlotId) -> bool {
    let Some(order) = content_of(world, unit).and_then(|content| {
        world
            .get_resource::<SpawnOrders>()?
            .0
            .get(&content)
            .cloned()
    }) else {
        return false;
    };
    apply_start(world, unit, owner, &order, PendingTarget::NearestNode)
}

fn apply_start(
    world: &mut World,
    unit: u32,
    owner: SlotId,
    order: &ContentId,
    target: PendingTarget,
) -> bool {
    let Some(command) = command_for(world, unit, order, target) else {
        return false;
    };
    engine_order(world, owner, command)
        .units
        .accepted
        .contains(&unit)
}

fn content_of(world: &World, unit: u32) -> Option<ContentId> {
    let entity = unit_entity(world, unit)?;
    let kind = world.get::<UnitType>(entity)?.0;
    ContentId::parse(&world.get_resource::<UnitTypes>()?.get(kind)?.content_id).ok()
}

fn command_for(
    world: &World,
    unit: u32,
    order: &ContentId,
    target: PendingTarget,
) -> Option<OrderCommand> {
    let catalog = &world.get_resource::<InstalledCatalog>()?.0;
    let definition = catalog.orders.get(order)?;
    let target = match target {
        PendingTarget::Node(node) => OrderTargetSim::Node(node),
        PendingTarget::Point(point) => OrderTargetSim::Point(point),
        PendingTarget::NearestNode => {
            OrderTargetSim::Node(nearest_node(world, unit, definition.behaviour)?)
        }
    };
    let queue_depth = catalog
        .order_queue_depths
        .get(&order.package)
        .copied()
        .unwrap_or(turts_mod_api::DEFAULT_QUEUE_DEPTH);
    Some(OrderCommand {
        order: order.clone(),
        behaviour: definition.behaviour,
        target_kind: definition.target,
        policy: Some(order_policy_audit(catalog, order, definition, queue_depth)),
        units: vec![unit],
        target,
        queue: QueueMode::Replace,
        group: 0,
        allowed_units: definition.units.clone(),
        queue_depth,
    })
}

/// The nearest node that has something left, that the unit can gather (for a `Gather` order),
/// and that its slot may see. Ties go to the lower node id: the unit id decides nothing.
fn nearest_node(world: &World, unit: u32, behaviour: Behaviour) -> Option<NodeId> {
    let entity = unit_entity(world, unit)?;
    let position = world.get::<Position>(entity)?.0;
    let owner = world.get::<Owner>(entity)?.0;
    let catalog = &world.get_resource::<InstalledCatalog>()?.0;
    let definition = catalog.units.get(&content_of(world, unit)?)?;
    let items: Option<&[ContentId]> = (behaviour == Behaviour::Gather).then(|| {
        definition
            .gatherer
            .as_ref()
            .map_or(&[][..], |gatherer| gatherer.items.as_slice())
    });
    let basis = crate::visibility::active_basis(world);
    world
        .get_resource::<SurfaceNodes>()?
        .0
        .iter()
        .filter(|node| node.remaining > 0)
        .filter(|node| basis.is_none_or(|basis| basis.node_permitted(owner.0, node.id.0)))
        .filter(|node| {
            items.is_none_or(|items| {
                catalog
                    .nodes
                    .get(&node.content_id)
                    .is_some_and(|definition| items.contains(&definition.item))
            })
        })
        .min_by(|left, right| {
            left.position
                .0
                .distance_squared(position)
                .total_cmp(&right.position.0.distance_squared(position))
                .then_with(|| left.id.0.cmp(&right.id.0))
        })
        .map(|node| node.id)
}
