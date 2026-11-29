//! Protocol 4 order resolution for the server's package catalog.

use bevy::prelude::Resource;
use turts_mod_api::{Behaviour, ContentCatalog, ContentId};
use turts_net_protocol::{
    CommandRejectReason, MAX_ORDER_UNITS, OrderResult, OrderTarget, PlayerCommand, UnitId,
    UnitRefusal,
};
use turts_sim::{
    Command, CommandKind, RejectReason, SlotId,
    orders::{OrderCommand, OrderTargetSim, QueueMode},
};

#[derive(Resource, Clone)]
pub struct ServerCatalog(pub ContentCatalog);

/// Resolve a mod-owned order through its data definition and adapt supported M2/M3 behaviours.
pub fn to_sim(
    slot: SlotId,
    command: &PlayerCommand,
    catalog: &ContentCatalog,
) -> Result<Vec<Command>, OrderResult> {
    let order = &command.order;
    // K4 limits every envelope, including behaviours that expand to one sim command per unit.
    if order.units.len() > MAX_ORDER_UNITS {
        return Err(refusal(command, CommandRejectReason::TooManyUnits));
    }
    let Ok(order_id) = ContentId::parse(&order.order) else {
        return Err(refusal(command, CommandRejectReason::UnknownOrder));
    };
    let Some(definition) = catalog.orders.get(&order_id) else {
        return Err(refusal(command, CommandRejectReason::UnknownOrder));
    };
    // A surrender is an order with no unit and no target (the packer checks the same).
    if definition.behaviour == Behaviour::Surrender {
        if !order.units.is_empty() {
            return Err(refusal(command, CommandRejectReason::NotApplicable));
        }
        if !matches!(order.target, OrderTarget::None) {
            return Err(refusal(command, CommandRejectReason::TargetInvalid));
        }
    } else if order.units.is_empty()
        && !matches!(
            (definition.behaviour, &order.target),
            (Behaviour::Move, OrderTarget::Point(_))
        )
    {
        return Err(refusal(command, CommandRejectReason::EmptyCommand));
    }
    let target = match &order.target {
        OrderTarget::None => OrderTargetSim::None,
        OrderTarget::Point(point) => OrderTargetSim::Point(bevy::math::Vec2::new(point.x, point.y)),
        OrderTarget::Unit(unit) => OrderTargetSim::Unit(unit.0),
        OrderTarget::Node(node) => OrderTargetSim::Node(turts_sim::NodeId(node.0)),
        OrderTarget::Job(job) => OrderTargetSim::Job(turts_sim::JobId(job.0)),
        OrderTarget::Content(content) => ContentId::parse(content)
            .map(OrderTargetSim::Content)
            .unwrap_or(OrderTargetSim::Invalid),
        OrderTarget::ContentAtPoint { content, point } => ContentId::parse(content)
            .map(|content| OrderTargetSim::ContentAtPoint {
                content,
                point: bevy::math::Vec2::new(point.x, point.y),
            })
            .unwrap_or(OrderTargetSim::Invalid),
        OrderTarget::TerrainWork(designation) => ContentId::parse(&designation.tool)
            .map(|tool| OrderTargetSim::TerrainWork {
                tool,
                cells: designation.cells,
                target_elevation: designation.target_elevation,
            })
            .unwrap_or(OrderTargetSim::Invalid),
        OrderTarget::UtilityRoute(route) => OrderTargetSim::UtilityRoute(route.clone()),
    };
    let order_package = order_id.package.clone();
    let queue_depth = catalog
        .order_queue_depths
        .get(&order_package)
        .copied()
        .unwrap_or(turts_mod_api::DEFAULT_QUEUE_DEPTH);
    let sim_order = OrderCommand {
        order: order_id.clone(),
        behaviour: definition.behaviour,
        target_kind: definition.target,
        policy: Some(turts_sim::OrderPolicyAudit {
            id: order_id.clone(),
            behaviour: definition.behaviour,
            target: definition.target,
            fire: definition.fire,
            engage: definition.engage,
            units: definition.units.clone(),
            queue_depth,
            unit_capabilities: catalog
                .units
                .iter()
                .map(|(id, unit)| turts_sim::OrderUnitCapabilitiesAudit {
                    terrain_worker: !unit.terrain_tools.is_empty(),
                    cargo_unloader: unit.terrain_cargo.is_some(),
                    unit: id.to_string(),
                    movement: unit.movement.is_some(),
                    weapon: unit.weapon.is_some(),
                    gatherer: unit.gatherer.is_some(),
                    producer: unit.producer.is_some(),
                    research: unit.research.is_some(),
                    removable: unit
                        .removal
                        .as_ref()
                        .is_some_and(|policy| policy.by_command),
                    toggleable: unit.extractor.is_some()
                        || unit.inserter.is_some()
                        || unit.machine.is_some()
                        || unit.research.is_some()
                        || unit.producer.is_some()
                        || unit.weapon.is_some()
                        || unit.constructor.is_some()
                        || unit.repairer.is_some()
                        || !unit.terrain_tools.is_empty()
                        || unit.terrain_cargo.is_some(),
                })
                .collect(),
        }),
        units: order.units.iter().map(|unit| unit.0).collect(),
        target,
        queue: match order.queue {
            turts_net_protocol::QueueMode::Replace => QueueMode::Replace,
            turts_net_protocol::QueueMode::Append => QueueMode::Append,
        },
        group: order.group,
        allowed_units: definition.units.clone(),
        queue_depth,
    };
    Ok(vec![Command {
        slot,
        seq: command.seq,
        kind: CommandKind::Order(Box::new(sim_order)),
    }])
}

/// Convert simulation per-unit outcomes to the protocol result.
pub fn to_wire(results: &[turts_sim::CommandResult], command: &PlayerCommand) -> OrderResult {
    let mut wire_result = OrderResult {
        seq: command.seq,
        tick: 0,
        accepted: Vec::new(),
        refused: Vec::new(),
        envelope: None,
        job_id: None,
    };
    if let Some(sim_result) = results.first()
        && (!sim_result.units.accepted.is_empty() || !sim_result.units.refused.is_empty())
    {
        wire_result.accepted = sim_result
            .units
            .accepted
            .iter()
            .copied()
            .map(UnitId)
            .collect();
        wire_result.refused = sim_result
            .units
            .refused
            .iter()
            .map(|(unit, reason)| UnitRefusal {
                unit: UnitId(*unit),
                reason: wire_reason(*reason),
            })
            .collect();
        wire_result.job_id = sim_result
            .outcome
            .as_ref()
            .ok()
            .and_then(|applied| applied.job_id)
            .map(|job| turts_net_protocol::JobId(job.0));
        if wire_result.accepted.is_empty() && command.order.units.is_empty() {
            wire_result.envelope = wire_result.refused.first().map(|refusal| refusal.reason);
        }
        return wire_result;
    }
    if let Some(outcome) = results.first().map(|result| &result.outcome) {
        match outcome {
            Ok(applied) => {
                wire_result.accepted.clone_from(&command.order.units);
                wire_result.job_id = applied.job_id.map(|job| turts_net_protocol::JobId(job.0));
            }
            Err(reason) => {
                let reason = wire_reason(*reason);
                if command.order.units.is_empty() {
                    wire_result.envelope = Some(reason);
                } else {
                    wire_result.refused = refusals(&command.order.units, reason);
                }
            }
        }
    } else if command.order.units.is_empty() {
        wire_result.envelope = Some(CommandRejectReason::Internal);
    } else {
        wire_result.refused = refusals(&command.order.units, CommandRejectReason::Internal);
    }
    wire_result
}

pub fn refusal(command: &PlayerCommand, reason: CommandRejectReason) -> OrderResult {
    OrderResult {
        seq: command.seq,
        tick: 0,
        accepted: Vec::new(),
        refused: refusals(&command.order.units, reason),
        envelope: command.order.units.is_empty().then_some(reason),
        job_id: None,
    }
}

fn refusals(units: &[UnitId], reason: CommandRejectReason) -> Vec<UnitRefusal> {
    units
        .iter()
        .copied()
        .map(|unit| UnitRefusal { unit, reason })
        .collect()
}

fn wire_reason(reason: RejectReason) -> CommandRejectReason {
    use RejectReason as R;
    match reason {
        R::MatchOver => CommandRejectReason::MatchOver,
        R::UtilityNotObserved => CommandRejectReason::UtilityNotObserved,
        R::UtilityLimitReached => CommandRejectReason::UtilityLimitReached,
        R::SlotDefeated => CommandRejectReason::SlotDefeated,
        R::SiteOutsideMap => CommandRejectReason::SiteOutsideMap,
        R::SiteOutOfArea => CommandRejectReason::SiteOutOfArea,
        R::SiteBlocked => CommandRejectReason::SiteBlocked,
        R::SiteNearBuilding => CommandRejectReason::SiteNearBuilding,
        R::SiteNearResource => CommandRejectReason::SiteNearResource,
        R::ConstructionQueueFull => CommandRejectReason::ConstructionQueueFull,
        R::EmptyCommand => CommandRejectReason::EmptyCommand,
        R::TooManyUnits => CommandRejectReason::TooManyUnits,
        R::DuplicateUnit => CommandRejectReason::DuplicateUnit,
        R::UnknownUnit => CommandRejectReason::UnknownUnit,
        R::NotOwner => CommandRejectReason::NotOwner,
        R::NotMobile => CommandRejectReason::NotMobile,
        R::TargetNotFinite => CommandRejectReason::TargetNotFinite,
        R::TargetOutsideMap => CommandRejectReason::TargetOutsideMap,
        R::MissingCapability => CommandRejectReason::MissingCapability,
        R::UnknownNode => CommandRejectReason::UnknownNode,
        R::IncompatibleItem => CommandRejectReason::IncompatibleItem,
        R::NodeDepleted => CommandRejectReason::NodeDepleted,
        R::UnknownRecipe => CommandRejectReason::UnknownRecipe,
        R::RecipeNotEnabled => CommandRejectReason::RecipeNotEnabled,
        R::QueueFull => CommandRejectReason::QueueFull,
        R::RateLimited => CommandRejectReason::RateLimited,
        R::InsufficientBalance | R::UnknownBalance => CommandRejectReason::InsufficientBalance,
        R::InsufficientItems | R::UnknownInventory | R::InvalidAmount => {
            CommandRejectReason::InsufficientItems
        }
        R::UnknownJob => CommandRejectReason::UnknownJob,
        R::RefundDestinationFull => CommandRejectReason::RefundDestinationFull,
        R::RefundDestinationOverflow => CommandRejectReason::RefundDestinationOverflow,
        R::ArithmeticOverflow => CommandRejectReason::ArithmeticOverflow,
        R::IdExhausted => CommandRejectReason::IdExhausted,
        R::BadSequence => CommandRejectReason::BadSequence,
        R::NotRemovable => CommandRejectReason::NotRemovable,
        R::NotToggleable => CommandRejectReason::NotToggleable,
        R::PrerequisitesMissing => CommandRejectReason::PrerequisitesMissing,
        R::AlreadyResearched => CommandRejectReason::AlreadyResearched,
        R::ResearchInProgress => CommandRejectReason::ResearchInProgress,
        R::IntegrityViolation => CommandRejectReason::Internal,
        R::NotApplicable => CommandRejectReason::NotApplicable,
        R::TargetInvalid => CommandRejectReason::TargetInvalid,
        R::TargetGone => CommandRejectReason::TargetGone,
        R::OutOfRange => CommandRejectReason::OutOfRange,
        R::NotQueueable => CommandRejectReason::NotQueueable,
        R::Blocked => CommandRejectReason::Blocked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use turts_net_protocol::OrderEnvelope;

    fn envelope(units: Vec<UnitId>) -> PlayerCommand {
        PlayerCommand {
            seq: 1,
            order: OrderEnvelope {
                order: "unknown:order".into(),
                units,
                target: OrderTarget::None,
                queue: turts_net_protocol::QueueMode::Replace,
                group: 0,
            },
        }
    }

    fn empty_catalog() -> ContentCatalog {
        ContentCatalog {
            utilities: Default::default(),
            terrain_materials: Default::default(),
            terrain_movement_classes: Default::default(),
            terrain_tools: Default::default(),
            combat: None,
            resources: Default::default(),
            units: Default::default(),
            nodes: Default::default(),
            production: Default::default(),
            recipes: Default::default(),
            technologies: Default::default(),
            orders: Default::default(),
            order_queue_depths: std::collections::BTreeMap::new(),
            smart_orders: std::collections::BTreeMap::new(),
            source_files: Default::default(),
            bots: Default::default(),
        }
    }

    #[test]
    fn k4_caps_non_move_envelopes_before_catalog_or_simulation_work() {
        let command = envelope((0..=MAX_ORDER_UNITS as u32).map(UnitId).collect());
        let result = to_sim(SlotId(0), &command, &empty_catalog())
            .expect_err("the universal envelope cap is 4096 units");
        assert_eq!(result.envelope, None);
        assert_eq!(result.refused.len(), MAX_ORDER_UNITS + 1);
        assert!(
            result
                .refused
                .iter()
                .all(|refusal| refusal.reason == CommandRejectReason::TooManyUnits)
        );
    }

    #[test]
    fn empty_move_reaches_the_simulation_validator() {
        let mut catalog = empty_catalog();
        let id = ContentId::parse("test:move").unwrap();
        catalog.orders.insert(
            id.clone(),
            turts_mod_api::OrderDef {
                id: id.local.clone(),
                name: "Move".into(),
                behaviour: Behaviour::Move,
                target: turts_mod_api::TargetKind::Point,
                fire: None,
                engage: None,
                icon: String::new(),
                hotkey: String::new(),
                cursor: None,
                card: None,
                units: Vec::new(),
                description: String::new(),
            },
        );
        let command = PlayerCommand {
            seq: 2,
            order: OrderEnvelope {
                order: id.to_string(),
                units: Vec::new(),
                target: OrderTarget::Point(turts_net_protocol::Pos { x: 2.0, y: 3.0 }),
                queue: turts_net_protocol::QueueMode::Replace,
                group: 0,
            },
        };
        let converted = to_sim(SlotId(0), &command, &catalog).expect("Move maps to sim");
        assert_eq!(converted.len(), 1);
        assert!(matches!(
            &converted[0].kind,
            CommandKind::Order(order) if order.units.is_empty()
        ));
    }

    /// A construction target keeps its content and point across the wire adapter.
    #[test]
    fn a_content_at_point_target_keeps_its_content_and_point() {
        let mut catalog = empty_catalog();
        let id = ContentId::parse("test:move").unwrap();
        catalog.orders.insert(
            id.clone(),
            turts_mod_api::OrderDef {
                id: id.local.clone(),
                name: "Move".into(),
                behaviour: Behaviour::Move,
                target: turts_mod_api::TargetKind::Point,
                fire: None,
                engage: None,
                icon: String::new(),
                hotkey: String::new(),
                cursor: None,
                card: None,
                units: Vec::new(),
                description: String::new(),
            },
        );
        let command = PlayerCommand {
            seq: 3,
            order: OrderEnvelope {
                order: id.to_string(),
                units: vec![UnitId(1)],
                target: OrderTarget::ContentAtPoint {
                    content: "test:depot".into(),
                    point: turts_net_protocol::Pos { x: 2.0, y: 3.0 },
                },
                queue: turts_net_protocol::QueueMode::Replace,
                group: 0,
            },
        };
        let converted = to_sim(SlotId(0), &command, &catalog).expect("the envelope converts");
        assert!(matches!(
            &converted[0].kind,
            CommandKind::Order(order) if order.target == OrderTargetSim::ContentAtPoint { content: ContentId::parse("test:depot").unwrap(), point: bevy::math::Vec2::new(2.0, 3.0) }
        ));
    }

    #[test]
    fn wire_reason_covers_every_sim_reason() {
        use RejectReason as R;

        let cases = [
            (R::EmptyCommand, CommandRejectReason::EmptyCommand),
            (R::TooManyUnits, CommandRejectReason::TooManyUnits),
            (R::DuplicateUnit, CommandRejectReason::DuplicateUnit),
            (R::UnknownUnit, CommandRejectReason::UnknownUnit),
            (R::NotOwner, CommandRejectReason::NotOwner),
            (R::NotMobile, CommandRejectReason::NotMobile),
            (R::TargetNotFinite, CommandRejectReason::TargetNotFinite),
            (R::TargetOutsideMap, CommandRejectReason::TargetOutsideMap),
            (R::MissingCapability, CommandRejectReason::MissingCapability),
            (R::UnknownNode, CommandRejectReason::UnknownNode),
            (R::IncompatibleItem, CommandRejectReason::IncompatibleItem),
            (R::NodeDepleted, CommandRejectReason::NodeDepleted),
            (R::UnknownRecipe, CommandRejectReason::UnknownRecipe),
            (R::RecipeNotEnabled, CommandRejectReason::RecipeNotEnabled),
            (R::QueueFull, CommandRejectReason::QueueFull),
            (
                R::InsufficientBalance,
                CommandRejectReason::InsufficientBalance,
            ),
            (R::UnknownBalance, CommandRejectReason::InsufficientBalance),
            (R::InsufficientItems, CommandRejectReason::InsufficientItems),
            (R::UnknownInventory, CommandRejectReason::InsufficientItems),
            (R::InvalidAmount, CommandRejectReason::InsufficientItems),
            (R::UnknownJob, CommandRejectReason::UnknownJob),
            (
                R::RefundDestinationFull,
                CommandRejectReason::RefundDestinationFull,
            ),
            (
                R::RefundDestinationOverflow,
                CommandRejectReason::RefundDestinationOverflow,
            ),
            (
                R::ArithmeticOverflow,
                CommandRejectReason::ArithmeticOverflow,
            ),
            (R::IdExhausted, CommandRejectReason::IdExhausted),
            (R::BadSequence, CommandRejectReason::BadSequence),
            (R::NotRemovable, CommandRejectReason::NotRemovable),
            (R::NotToggleable, CommandRejectReason::NotToggleable),
            (
                R::PrerequisitesMissing,
                CommandRejectReason::PrerequisitesMissing,
            ),
            (R::AlreadyResearched, CommandRejectReason::AlreadyResearched),
            (
                R::ResearchInProgress,
                CommandRejectReason::ResearchInProgress,
            ),
            (R::IntegrityViolation, CommandRejectReason::Internal),
        ];
        for (reason, expected) in cases {
            assert_eq!(wire_reason(reason), expected, "{}", reason.as_str());
        }
    }
}
