//! Release 1: a castle whose rally is a tree stand trains villagers that gather there with no
//! further order. The rally order travels the server path (`orders::to_sim`, then the commands of
//! the simulation); the production, the walk, the gathering and the delivery are the real systems
//! of the package `holdfast`. Every other rally case keeps its old behaviour.

#[path = "../src/orders.rs"]
#[allow(dead_code)]
mod orders;

use std::path::PathBuf;

use bevy_math::Vec2;
use turts_mod_api::{Behaviour, ContentCatalog, ContentId, SourceDef};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_net_protocol::{OrderEnvelope, OrderTarget, PlayerCommand, Pos, QueueMode, UnitId};
use turts_sim::{
    CommandResult, NodeId, Owner, RejectReason, SlotId, UnitOrders, UnitTypes, apply_command,
    balance_view, headless_app, install_package, node_view, stage_package,
};

struct Game {
    app: bevy_app::App,
    catalog: ContentCatalog,
    seq: u32,
}

fn game() -> Game {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
    let archive = PackageArchive::parse(&pack_dir(&path).expect("pack holdfast"))
        .expect("parse holdfast archive");
    let catalog = archive.content().expect("resolve holdfast catalog");
    let (file, mut map) = archive.maps().expect("read maps").remove(0);
    // The castle and one barracks of slot 0 only: the one unit that can earn is the new one.
    map.placements
        .retain(|placement| placement.owner_slot == 0 && placement.unit == "holdfast:base");
    let mut barracks = map.placements[0].clone();
    barracks.unit = "holdfast:barracks".parse().expect("unit id");
    barracks.pos = turts_mod_api::WorldPos { x: 30.0, y: 48.0 };
    map.placements.push(barracks);
    for slot in &mut map.slot_economy {
        for balance in &mut slot.balances {
            balance.amount = 1000;
        }
    }
    let mut app = headless_app(20);
    let staged = stage_package(
        app.world(),
        catalog.clone(),
        SourceDef { file, value: map },
        20,
    )
    .expect("stage holdfast");
    install_package(app.world_mut(), staged);
    // The host finalizes the sight context before the first tick; until then nothing is visible.
    turts_sim::visibility::initialize_context(app.world_mut(), 0, &[0, 1])
        .expect("finalize the sight context");
    Game {
        app,
        catalog,
        seq: 0,
    }
}

impl Game {
    fn unit_of(&self, content: &str) -> u32 {
        let types = self.app.world().resource::<UnitTypes>().clone();
        self.app
            .world()
            .iter_entities()
            .find_map(|entity| {
                let kind = entity.get::<turts_sim::UnitType>()?;
                (entity.get::<Owner>()?.0 == SlotId(0) && types.get(kind.0)?.content_id == content)
                    .then(|| entity.get::<turts_sim::UnitId>().map(|id| id.0))?
            })
            .unwrap_or_else(|| panic!("a unit {content}"))
    }

    fn units_of(&self, content: &str) -> Vec<u32> {
        let types = self.app.world().resource::<UnitTypes>().clone();
        let mut ids: Vec<u32> = self
            .app
            .world()
            .iter_entities()
            .filter_map(|entity| {
                let kind = entity.get::<turts_sim::UnitType>()?;
                (types.get(kind.0)?.content_id == content)
                    .then(|| entity.get::<turts_sim::UnitId>().map(|id| id.0))?
            })
            .collect();
        ids.sort_unstable();
        ids
    }

    fn stand(&self) -> NodeId {
        (0..32)
            .map(NodeId)
            .find(|id| {
                node_view(self.app.world(), *id)
                    .is_ok_and(|node| node.pos.x == 26.0 && node.pos.y == 41.0)
            })
            .expect("the stand at 26,41")
    }

    /// One player order through the server resolution, at the next tick boundary.
    fn send(&mut self, order: &str, unit: u32, target: OrderTarget) -> CommandResult {
        self.seq += 1;
        let command = PlayerCommand {
            seq: self.seq,
            order: OrderEnvelope {
                order: order.into(),
                units: vec![UnitId(unit)],
                target,
                queue: QueueMode::Replace,
                group: 0,
            },
        };
        let converted = orders::to_sim(SlotId(0), &command, &self.catalog)
            .unwrap_or_else(|error| panic!("{order} must resolve: {error:?}"));
        apply_command(self.app.world_mut(), &converted[0])
    }

    fn train(&mut self, producer: u32, recipe: &str) -> u32 {
        let before = self.units_of(if recipe == "holdfast:train_worker" {
            "holdfast:worker"
        } else {
            "holdfast:soldier"
        });
        let result = self.send(
            "holdfast:order_produce",
            producer,
            OrderTarget::Content(recipe.into()),
        );
        assert_eq!(result.units.accepted, vec![producer], "{:?}", result.units);
        let content = if recipe == "holdfast:train_worker" {
            "holdfast:worker"
        } else {
            "holdfast:soldier"
        };
        for _ in 0..400 {
            self.app.update();
            if let Some(new) = self
                .units_of(content)
                .into_iter()
                .find(|id| !before.contains(id))
            {
                return new;
            }
        }
        panic!("{recipe} did not finish in 400 ticks");
    }

    fn orders_of(&self, unit: u32) -> UnitOrders {
        self.app
            .world()
            .iter_entities()
            .find(|entity| {
                entity
                    .get::<turts_sim::UnitId>()
                    .is_some_and(|id| id.0 == unit)
            })
            .and_then(|entity| entity.get::<UnitOrders>().cloned())
            .unwrap_or_default()
    }

    fn position(&self, unit: u32) -> Vec2 {
        self.app
            .world()
            .iter_entities()
            .find(|entity| {
                entity
                    .get::<turts_sim::UnitId>()
                    .is_some_and(|id| id.0 == unit)
            })
            .and_then(|entity| entity.get::<turts_sim::Position>().map(|p| p.0))
            .expect("position")
    }

    fn credits(&self) -> u64 {
        balance_view(
            self.app.world(),
            SlotId(0),
            &ContentId::parse("holdfast:credits").unwrap(),
        )
        .expect("balance")
        .on_hand
    }

    /// The credits at the end of `ticks` ticks, and the most that the balance reached.
    fn run(&mut self, ticks: u32) -> u64 {
        let mut best = self.credits();
        for _ in 0..ticks {
            self.app.update();
            best = best.max(self.credits());
        }
        best
    }
}

/// (a) The new villager gathers at the stand and the balance rises, with no order after the rally.
/// Red without the follow rule of `production.rs`: the villager walks to the stand and stops.
#[test]
fn villager_trained_with_a_rally_on_a_stand_gathers_and_earns() {
    let mut game = game();
    let castle = game.unit_of("holdfast:base");
    let stand = game.stand();
    let set = game.send(
        "holdfast:order_rally_node",
        castle,
        OrderTarget::Node(turts_net_protocol::NodeId(stand.0)),
    );
    assert_eq!(
        set.units.accepted,
        vec![castle],
        "rally refused: {:?}",
        set.units
    );
    let rally = game.orders_of(castle);
    assert_eq!(rally.rally_node, Some(stand));
    assert_eq!(
        rally.rally,
        Some(Vec2::new(26.0, 41.0)),
        "the marker is on the stand"
    );

    let villager = game.train(castle, "holdfast:train_worker");
    let after_payment = game.credits();
    let current = game.orders_of(villager).current;
    assert!(
        current.as_ref().is_some_and(|order| {
            order.behaviour == Behaviour::Gather
                && order.target == turts_sim::OrderTargetSim::Node(stand)
        }),
        "the new villager must hold the gather order on the stand, found {current:?}"
    );
    let best = game.run(1200);
    assert!(
        best > after_payment,
        "no order was given: the balance must rise above {after_payment}, best {best}"
    );
}

/// With no node rally the villager stays where it was, as before: no order, no income.
#[test]
fn villager_trained_with_a_ground_rally_walks_there_and_does_not_gather() {
    let mut game = game();
    let castle = game.unit_of("holdfast:base");
    let stand = game.stand();
    // A node rally first, then a ground rally: the ground rally must clear the node.
    game.send(
        "holdfast:order_rally_node",
        castle,
        OrderTarget::Node(turts_net_protocol::NodeId(stand.0)),
    );
    let set = game.send(
        "holdfast:order_rally",
        castle,
        OrderTarget::Point(Pos { x: 18.0, y: 56.0 }),
    );
    assert_eq!(set.units.accepted, vec![castle], "{:?}", set.units);
    assert_eq!(
        game.orders_of(castle).rally_node,
        None,
        "a ground rally clears the node"
    );
    let villager = game.train(castle, "holdfast:train_worker");
    let after_payment = game.credits();
    let best = game.run(600);
    assert_eq!(
        best, after_payment,
        "a villager that was never ordered earns nothing"
    );
    assert!(
        game.orders_of(villager).current.is_none(),
        "no gather order: {:?}",
        game.orders_of(villager).current
    );
    assert!(
        game.position(villager).distance(Vec2::new(18.0, 56.0)) < 3.0,
        "the villager walks to the ground rally, at {:?}",
        game.position(villager)
    );
}

/// A unit that cannot gather walks to the stand: the order of the right-click is not given to it.
#[test]
fn soldier_trained_with_a_rally_on_a_stand_walks_there() {
    let mut game = game();
    let barracks = game.unit_of("holdfast:barracks");
    let stand = game.stand();
    let set = game.send(
        "holdfast:order_rally_node",
        barracks,
        OrderTarget::Node(turts_net_protocol::NodeId(stand.0)),
    );
    assert_eq!(set.units.accepted, vec![barracks], "{:?}", set.units);
    let soldier = game.train(barracks, "holdfast:train_soldier");
    game.run(600);
    assert!(game.orders_of(soldier).current.is_none());
    let place = game.position(soldier);
    assert!(
        place.distance(Vec2::new(26.0, 41.0)) < 4.0,
        "the soldier walks to the stand, at {place:?}"
    );
}

/// A rally on a node that does not exist is refused and changes nothing.
#[test]
fn rally_on_an_unknown_node_is_refused() {
    let mut game = game();
    let castle = game.unit_of("holdfast:base");
    let set = game.send(
        "holdfast:order_rally_node",
        castle,
        OrderTarget::Node(turts_net_protocol::NodeId(9999)),
    );
    assert!(set.units.accepted.is_empty(), "{:?}", set.units);
    // With the fog of war on, a node that the player cannot see is refused as an invalid target.
    assert!(
        set.units
            .refused
            .iter()
            .any(|(unit, reason)| *unit == castle
                && matches!(
                    reason,
                    RejectReason::UnknownNode | RejectReason::TargetInvalid
                )),
        "{:?}",
        set.units
    );
    assert_eq!(game.orders_of(castle).rally_node, None);
}
