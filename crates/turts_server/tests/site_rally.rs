//! Release 1, lane place3: a rally on a building site, and the spots of the held construction orders.
//! The orders travel the server path (`orders::to_sim`, then the commands of the simulation); the
//! construction, the production and the walk are the real systems of the package `holdfast`.

#[path = "../src/orders.rs"]
#[allow(dead_code)]
mod orders;

use std::path::PathBuf;

use bevy_math::Vec2;
use turts_mod_api::{ContentCatalog, SourceDef};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_net_protocol::{OrderEnvelope, OrderTarget, PlayerCommand, Pos, QueueMode, UnitId};
use turts_sim::{
    CommandResult, RejectReason, SlotId, UnitOrders, UnitTypes, apply_command, headless_app,
    install_package, stage_package,
};

struct Game {
    app: bevy_app::App,
    catalog: ContentCatalog,
    seq: u32,
}

/// The castle of slot 0 (at 18,48; it builds two sites at once and holds four orders) and 1000 credits.
fn game() -> Game {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
    let archive = PackageArchive::parse(&pack_dir(&path).expect("pack holdfast"))
        .expect("parse holdfast archive");
    let catalog = archive.content().expect("resolve holdfast catalog");
    let (file, mut map) = archive.maps().expect("read maps").remove(0);
    map.placements
        .retain(|placement| placement.owner_slot == 0 && placement.unit == "holdfast:base");
    for slot in &mut map.slot_economy {
        for balance in &mut slot.balances {
            balance.amount = 3000;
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
    turts_sim::visibility::initialize_context(app.world_mut(), 0, &[0, 1])
        .expect("finalize the sight context");
    // The match limit of open sites for one slot (`open_sites_per_slot` of the match definition).
    app.insert_resource(turts_sim::economy::construction::ConstructionLimit(8));
    Game {
        app,
        catalog,
        seq: 0,
    }
}

impl Game {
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
        let result = apply_command(self.app.world_mut(), &converted[0]);
        eprintln!("{order}: {:?} {:?}", result.outcome, result.units);
        result
    }

    fn build(&mut self, constructor: u32, x: f32, y: f32) -> CommandResult {
        self.send(
            "holdfast:order_construct",
            constructor,
            OrderTarget::ContentAtPoint {
                content: "holdfast:build_barracks".into(),
                point: Pos { x, y },
                facing: None,
            },
        )
    }

    fn orders_of(&self, unit: u32) -> Option<UnitOrders> {
        self.app
            .world()
            .iter_entities()
            .find(|entity| {
                entity
                    .get::<turts_sim::UnitId>()
                    .is_some_and(|id| id.0 == unit)
            })
            .map(|entity| entity.get::<UnitOrders>().cloned().unwrap_or_default())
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

    fn is_site(&self, unit: u32) -> bool {
        self.app
            .world()
            .resource::<turts_sim::economy::construction::ConstructionState>()
            .sites
            .contains_key(&unit)
    }

    fn held(&self) -> usize {
        self.app
            .world()
            .resource::<turts_sim::economy::construction::ConstructionState>()
            .held
            .values()
            .map(Vec::len)
            .sum()
    }

    /// Run until the site is a finished building (at most 3000 ticks).
    fn finish(&mut self, site: u32) {
        for _ in 0..3000 {
            if !self.is_site(site) {
                return;
            }
            self.app.update();
        }
        panic!("site {site} did not finish in 3000 ticks");
    }
}

fn accepted(result: &CommandResult, unit: u32) -> bool {
    result.units.accepted == vec![unit]
}

/// The player sets a rally on the site of a barracks. The rally stays on the same unit when the
/// building completes, and the first soldier walks to it. Red when a site refuses `SetRally`
/// (`validate_member` answers `NotApplicable` for any order on a site): the first assert fails.
#[test]
fn a_rally_set_on_a_site_stays_at_completion_and_the_first_soldier_walks_there() {
    let mut game = game();
    let castle = game.units_of("holdfast:base")[0];
    let built = game.build(castle, 8.0, 42.0);
    assert!(accepted(&built, castle), "{:?}", built.units);
    let site = game.units_of("holdfast:barracks")[0];
    assert!(game.is_site(site), "the barracks is a site first");
    let set = game.send(
        "holdfast:order_rally",
        site,
        OrderTarget::Point(Pos { x: 8.0, y: 62.0 }),
    );
    assert!(
        accepted(&set, site),
        "a site must take a rally: {:?}",
        set.units
    );
    assert_eq!(
        game.orders_of(site).and_then(|orders| orders.rally),
        Some(Vec2::new(8.0, 62.0)),
        "the site holds the rally"
    );
    game.finish(site);
    assert_eq!(
        game.orders_of(site).and_then(|orders| orders.rally),
        Some(Vec2::new(8.0, 62.0)),
        "the finished barracks keeps the rally"
    );
    let train = game.send(
        "holdfast:order_produce",
        site,
        OrderTarget::Content("holdfast:train_soldier".into()),
    );
    assert!(accepted(&train, site), "{:?}", train.units);
    let mut soldier = None;
    for _ in 0..800 {
        game.app.update();
        soldier = game.units_of("holdfast:soldier").first().copied();
        if soldier.is_some() {
            break;
        }
    }
    let soldier = soldier.expect("the soldier is trained");
    for _ in 0..400 {
        game.app.update();
    }
    let place = game.position(soldier);
    assert!(
        place.distance(Vec2::new(8.0, 62.0)) < 4.0,
        "the first soldier walks to the rally of the site, at {place:?}"
    );
}

/// A site takes a rally and no other order. Red when the exception is too wide (any behaviour passes).
#[test]
fn a_site_still_refuses_every_other_order() {
    let mut game = game();
    let castle = game.units_of("holdfast:base")[0];
    assert!(accepted(&game.build(castle, 8.0, 42.0), castle));
    let site = game.units_of("holdfast:barracks")[0];
    let train = game.send(
        "holdfast:order_produce",
        site,
        OrderTarget::Content("holdfast:train_soldier".into()),
    );
    assert!(train.units.accepted.is_empty(), "{:?}", train.units);
    assert_eq!(
        train.units.refused,
        vec![(site, RejectReason::NotApplicable)]
    );
    // A rally on a site is checked as a rally of a finished building is: outside the map is refused.
    let mut other = game.send(
        "holdfast:order_rally",
        site,
        OrderTarget::Point(Pos { x: -5.0, y: 62.0 }),
    );
    assert!(other.units.accepted.is_empty(), "a rally outside the map");
    other = game.send(
        "holdfast:order_rally",
        castle,
        OrderTarget::Point(Pos { x: 8.0, y: 62.0 }),
    );
    assert!(accepted(&other, castle), "the castle still takes a rally");
}

/// A site that is cancelled drops its rally: the unit is gone, and a new site on the same spot
/// starts with no rally. Red when the new site inherits the old orders.
#[test]
fn a_cancelled_site_drops_its_rally() {
    let mut game = game();
    let castle = game.units_of("holdfast:base")[0];
    assert!(accepted(&game.build(castle, 8.0, 42.0), castle));
    let site = game.units_of("holdfast:barracks")[0];
    assert!(accepted(
        &game.send(
            "holdfast:order_rally",
            site,
            OrderTarget::Point(Pos { x: 8.0, y: 62.0 })
        ),
        site
    ));
    // The order that cancels a site is written by a package (`CancelConstruction`); the rule is this call.
    for _ in 0..5 {
        game.app.update();
    }
    turts_sim::economy::construction::cancel_site(game.app.world_mut(), SlotId(0), site)
        .expect("the site is cancelled");
    assert!(game.orders_of(site).is_none(), "the site is gone");
    assert!(accepted(&game.build(castle, 8.0, 42.0), castle));
    let again = game.units_of("holdfast:barracks")[0];
    assert!(game.is_site(again));
    assert_eq!(
        game.orders_of(again).and_then(|orders| orders.rally),
        None,
        "a new site has no rally of the old one"
    );
}

/// The order of the held construction: the castle builds two sites at once, so the third and the
/// fourth order are held. A second order on a spot that a held order already takes is refused at
/// once. Without the refusal the second order waits behind the first, finds its spot taken when the
/// first starts, and stops the whole queue of the constructor.
#[test]
fn a_second_order_on_a_queued_spot_is_refused() {
    let mut game = game();
    let castle = game.units_of("holdfast:base")[0];
    assert!(accepted(&game.build(castle, 8.0, 34.0), castle));
    assert!(accepted(&game.build(castle, 8.0, 42.0), castle));
    assert_eq!(game.held(), 0, "two sites start at once");
    let held = game.build(castle, 8.0, 50.0);
    assert!(accepted(&held, castle), "{:?}", held.units);
    assert_eq!(game.held(), 1, "the third order is held");
    let same = game.build(castle, 8.0, 50.0);
    assert!(
        same.units.accepted.is_empty(),
        "the spot of a held order is taken: {:?}",
        same.units
    );
    assert_eq!(
        same.units.refused,
        vec![(castle, RejectReason::SiteBlocked)],
        "the cause is the one of a building on the spot"
    );
    let near = game.build(castle, 8.0, 52.0);
    assert!(near.units.accepted.is_empty(), "{:?}", near.units);
    assert_eq!(game.held(), 1);
    // A spot that is free is still accepted and held.
    let free = game.build(castle, 8.0, 58.0);
    assert!(accepted(&free, castle), "{:?}", free.units);
    assert_eq!(game.held(), 2);
}

/// The held order is placed when a site finishes, and the queue then runs on to the next one.
#[test]
fn the_held_orders_start_in_order_when_the_sites_finish() {
    let mut game = game();
    let castle = game.units_of("holdfast:base")[0];
    for y in [34.0, 42.0, 50.0, 58.0] {
        assert!(accepted(&game.build(castle, 8.0, y), castle), "{y}");
    }
    assert_eq!(game.held(), 2);
    let first = game.units_of("holdfast:barracks");
    assert_eq!(first.len(), 2);
    // The two sites start together and end together: the two held orders start at once.
    game.finish(first[0]);
    game.app.update();
    assert_eq!(
        game.units_of("holdfast:barracks").len(),
        4,
        "both held orders started"
    );
    assert_eq!(game.held(), 0);
}
