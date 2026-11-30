//! Lane E economy (API 0.2.25): G3 `BlockStart`, G11 `requires`, G13 `upkeep`, G15 `when_unpowered`.
//! The tests run the real simulation systems on a catalog built from `mods/cedar`.
#![allow(dead_code)]
use std::{collections::BTreeMap, path::Path};

use bevy_app::App;
use turts_mod_api::*;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{
    Command, CommandKind, RejectReason, SlotId, Vec2,
    economy::{
        construction, production,
        views::{AuditState, WorldView},
    },
};

fn cid(local: &str) -> ContentId {
    ContentId::parse(&format!("cedar:{local}")).unwrap()
}
fn short(local: &str, denominator: u32) -> WhenShort {
    WhenShort {
        resource: cid(local).to_string(),
        effect: ShortEffect::Rate(Ratio {
            numerator: 1,
            denominator,
        }),
    }
}
fn amount(local: &str, amount: u64) -> SupplyAmount {
    SupplyAmount {
        resource: cid(local).to_string(),
        amount,
    }
}
fn placement(local: &str, x: f32, y: f32) -> Placement {
    Placement {
        unit: cid(local).to_string(),
        owner_slot: 0,
        pos: WorldPos { x, y },
        contents: vec![],
        facing: None,
        start_order: None,
    }
}
fn bare(base: &ResolvedUnit, local: &str, mobile: bool) -> ResolvedUnit {
    let mut unit = base.clone();
    unit.id = cid(local);
    unit.name = local.into();
    unit.footprint = Footprint::Circle {
        radius: if mobile { 0.5 } else { 1.0 },
    };
    unit.movement = mobile.then_some(MovementDef::ground(3.0));
    unit.inventory = None;
    unit.gatherer = None;
    unit.drop_off = None;
    unit.producer = None;
    unit.constructor = None;
    unit.placement = None;
    unit.build_area = None;
    unit.output_inventory = None;
    unit.extractor = None;
    unit.conveyor = None;
    unit.inserter = None;
    unit.machine = None;
    unit.research = None;
    unit.health = Some(HealthDef { max: 100 });
    unit.weapon = None;
    unit.armour = None;
    unit.acquire = None;
    unit.provides.clear();
    unit.consumes.clear();
    unit.income = None;
    unit.removal = Some(RemovalDef {
        by_command: true,
        contents: ContentsPolicy::Destroy,
    });
    unit
}
fn recipe(local: &str, output: &str, ticks: u64, cost: u64) -> ResolvedProduction {
    ResolvedProduction {
        requires: Vec::new(),
        id: cid(local),
        name: local.into(),
        output_unit: cid(output),
        duration_ms: ticks * 50,
        costs: vec![ResolvedCost {
            resource: cid("credits"),
            amount: cost,
            source: CostSource::SlotBalance,
        }],
        payment: PaymentPolicy::ChargeOnQueue,
        cancel_refunds: CancelRefunds {
            queued: RefundRatio::ONE,
            running: RefundRatio::ONE,
            output_blocked: RefundRatio::ONE,
            destroyed: RefundRatio::ZERO,
        },
    }
}
struct Fixture {
    catalog: ContentCatalog,
    map: MapDef,
}
impl Fixture {
    fn new() -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/cedar");
        let archive = PackageArchive::parse(&pack_dir(&path).unwrap()).unwrap();
        let mut catalog = archive.content().unwrap();
        let mut map = archive.maps().unwrap().remove(0).1;
        let base = catalog.units[&cid("worker")].clone();
        let mut factory = bare(&base, "factory", false);
        factory.producer = Some(ResolvedProducer {
            recipes: vec![cid("train"), cid("train_b")],
            queue_capacity: 8,
            spawn_offsets: vec![WorldPos { x: 0.0, y: 3.0 }, WorldPos { x: 0.0, y: -3.0 }],
            when_short: vec![],
        });
        factory.placement = Some(SitePlacementDef {
            gap: 1.5,
            node_clearance: 0.0,
            in_build_area: false,
            site_health: Ratio {
                numerator: 1,
                denominator: 4,
            },
        });
        let mut builder = bare(&base, "builder", false);
        builder.constructor = Some(ResolvedConstructor {
            buildings: vec![cid("build_relay"), cid("build_factory")],
            concurrent_sites: 8,
            queue_capacity: 8,
            progress: ConstructProgress::Autonomous,
            when_short: vec![],
        });
        builder.build_area = Some(60.0);
        let mut relay = bare(&base, "relay", false);
        relay.placement = factory.placement;
        let supply = bare(&base, "supply", false);
        let product = bare(&base, "product", true);
        let product_b = bare(&base, "product_b", true);
        catalog.units = [factory, builder, relay, supply, product, product_b]
            .into_iter()
            .map(|unit| (unit.id.clone(), unit))
            .collect();
        catalog.resources = [
            (
                "power",
                ResourceKind::Supply {
                    scope: SupplyScope::Slot,
                    counts: SupplyCounts::Completed,
                },
            ),
            (
                "capacity",
                ResourceKind::Supply {
                    scope: SupplyScope::Slot,
                    counts: SupplyCounts::Completed,
                },
            ),
            ("credits", ResourceKind::Balance),
        ]
        .into_iter()
        .map(|(local, kind)| {
            (
                cid(local),
                ResourceDef {
                    id: local.into(),
                    name: local.into(),
                    unit_name: String::new(),
                    kind,
                },
            )
        })
        .collect();
        catalog.production = [
            recipe("train", "product", 1, 7),
            recipe("train_b", "product_b", 1, 7),
            recipe("build_relay", "relay", 2, 11),
            recipe("build_factory", "factory", 1, 13),
        ]
        .into_iter()
        .map(|recipe| (recipe.id.clone(), recipe))
        .collect();
        catalog.nodes.clear();
        catalog.recipes.clear();
        catalog.technologies.clear();
        catalog.orders.clear();
        catalog.combat = None;
        catalog.source_files = BTreeMap::new();
        map.size = MapSize { x: 64.0, y: 64.0 };
        map.nodes.clear();
        map.belts.clear();
        map.environment = None;
        map.ground = None;
        map.placements = vec![
            placement("factory", 8.0, 8.0),
            placement("builder", 54.0, 8.0),
            placement("supply", 54.0, 24.0),
        ];
        map.slot_economy = vec![SlotEconomyInit {
            slot: 0,
            balances: vec![BalanceAmount {
                balance: cid("credits").to_string(),
                amount: 1000,
            }],
        }];
        Self { catalog, map }
    }
    fn unit(&mut self, name: &str) -> &mut ResolvedUnit {
        self.catalog.units.get_mut(&cid(name)).unwrap()
    }
    fn ticks(&mut self, name: &str, ticks: u64) {
        self.catalog
            .production
            .get_mut(&cid(name))
            .unwrap()
            .duration_ms = ticks * 50;
    }
    fn app(self) -> App {
        let mut app = turts_sim::headless_app(20);
        let staged = turts_sim::stage_package(
            app.world(),
            self.catalog,
            SourceDef {
                file: "operating-engine/field.ron".into(),
                value: self.map,
            },
            20,
        )
        .unwrap();
        turts_sim::install_package(app.world_mut(), staged);
        app.world_mut()
            .insert_resource(construction::ConstructionLimit(8));
        turts_sim::initialize_completed_world(app.world_mut());
        app
    }
}
fn audit(app: &mut App) -> AuditState {
    turts_sim::audit_state(app.world_mut())
}
fn balance(state: &AuditState) -> u64 {
    state
        .economy
        .balances
        .iter()
        .find(|row| row.slot == 0 && row.resource == cid("credits"))
        .unwrap()
        .on_hand
}
fn unit_id(app: &App, name: &str) -> u32 {
    view(app)
        .units
        .iter()
        .find(|unit| {
            unit.content_id == cid(name).to_string()
                && !view(app).construction.sites.contains_key(&unit.unit_id)
        })
        .unwrap()
        .unit_id
}
fn view(app: &App) -> &WorldView {
    turts_sim::completed_world(app.world())
}
fn build(app: &mut App, builder: u32, recipe: &str, x: f32, y: f32) -> u32 {
    construction::construct(
        app.world_mut(),
        SlotId(0),
        builder,
        cid(recipe),
        Vec2::new(x, y),
    )
    .unwrap();
    let state = turts_sim::world_view(app.world_mut());
    *state
        .construction
        .sites
        .iter()
        .find(|(_, site)| site.recipe == cid(recipe))
        .unwrap()
        .0
}
fn queue(app: &mut App, factory: u32, recipe: &str) {
    production::queue_production(app.world_mut(), SlotId(0), factory, cid(recipe)).unwrap();
}
fn remove(app: &mut App, unit: u32) {
    let result = turts_sim::apply_command(
        app.world_mut(),
        &Command {
            slot: SlotId(0),
            seq: 100 + unit,
            kind: CommandKind::Remove { unit_id: unit },
        },
    );
    assert!(
        result.outcome.is_ok(),
        "remove failed: {:?}",
        result.outcome
    );
}
fn health(app: &App, unit: u32) -> u64 {
    view(app)
        .m3
        .raw_healths
        .iter()
        .find(|row| row.unit == unit)
        .unwrap()
        .current
}
fn raw_job(state: &AuditState, factory: u32) -> &turts_sim::economy::views::RawJobAudit {
    &state
        .raw_queues
        .iter()
        .find(|queue| queue.producer == factory)
        .unwrap()
        .jobs[0]
}
fn job_done(app: &App, factory: u32) -> u64 {
    view(app)
        .operating
        .as_ref()
        .unwrap()
        .jobs
        .iter()
        .find(|row| row.unit == factory)
        .unwrap()
        .done
}

fn block(local: &str) -> WhenShort {
    WhenShort {
        resource: cid(local).to_string(),
        effect: ShortEffect::BlockStart,
    }
}
fn count(app: &App, name: &str) -> usize {
    view(app)
        .units
        .iter()
        .filter(|unit| unit.content_id == cid(name).to_string())
        .count()
}
fn block_fixture(provided: u64) -> Fixture {
    let mut fixture = Fixture::new();
    fixture
        .unit("factory")
        .producer
        .as_mut()
        .unwrap()
        .when_short = vec![block("capacity")];
    fixture.unit("supply").provides = if provided == 0 {
        vec![]
    } else {
        vec![amount("capacity", provided)]
    };
    fixture.unit("product").consumes = vec![amount("capacity", 1)];
    fixture.ticks("train", 3);
    fixture.ticks("train_b", 3);
    fixture
}
fn run(app: &mut App, ticks: u32) {
    for _ in 0..ticks {
        app.update();
    }
}
fn head_state(app: &App, factory: u32) -> Option<turts_sim::economy::events::RecordStateRow> {
    let world = view(app);
    production::queue_progress_rows(world, &world.economy.queues, world.tick)
        .into_iter()
        .find(|row| row.unit == factory)
        .map(|row| row.state)
}

/// G3. Red when `BlockStart` is not applied: the factory then trains all four jobs and
/// `count` is 4. Red when the hold is not published: `head_state` is not `SupplyBlocked`.
#[test]
fn a_producer_stops_at_the_supply_limit_and_goes_on_when_a_unit_dies() {
    let mut app = block_fixture(2).app();
    let factory = unit_id(&app, "factory");
    for _ in 0..4 {
        queue(&mut app, factory, "train");
    }
    run(&mut app, 40);
    assert_eq!(count(&app, "product"), 2, "the limit is 2 and it is hard");
    assert_eq!(
        head_state(&app, factory),
        Some(turts_sim::economy::events::RecordStateRow::SupplyBlocked(
            cid("capacity")
        ))
    );
    let stuck = view(&app)
        .economy
        .queues
        .iter()
        .find(|q| q.producer == factory)
        .unwrap();
    assert_eq!(stuck.jobs.len(), 2, "two jobs wait with their payment kept");
    assert_eq!(stuck.jobs[0].stage, production::JobStage::Queued);
    // The slot pays for a job when it is queued (ChargeOnQueue): the 2 waiting jobs keep it.
    let before = balance(&audit(&mut app));
    let product = unit_id(&app, "product");
    remove(&mut app, product);
    run(&mut app, 12);
    assert_eq!(
        count(&app, "product"),
        2,
        "one place is free again: one more starts"
    );
    assert_eq!(
        view(&app)
            .economy
            .queues
            .iter()
            .find(|q| q.producer == factory)
            .unwrap()
            .jobs
            .len(),
        1
    );
    assert_eq!(
        balance(&audit(&mut app)),
        before,
        "a start charges nothing more"
    );
}

/// G3. Two producers of one slot and one free place: only one may start. Red when the
/// running jobs of other producers are not counted: both start and the slot ends at 2 of 1.
#[test]
fn two_producers_cannot_start_into_the_last_free_place() {
    let mut fixture = block_fixture(1);
    fixture.map.placements.push(placement("factory", 8.0, 30.0));
    let mut app = fixture.app();
    let factories: Vec<u32> = view(&app)
        .units
        .iter()
        .filter(|unit| unit.content_id == cid("factory").to_string())
        .map(|unit| unit.unit_id)
        .collect();
    assert_eq!(factories.len(), 2);
    for factory in &factories {
        queue(&mut app, *factory, "train");
    }
    run(&mut app, 30);
    assert_eq!(count(&app, "product"), 1);
    let blocked = factories
        .iter()
        .filter(|id| {
            matches!(
                head_state(&app, **id),
                Some(turts_sim::economy::events::RecordStateRow::SupplyBlocked(_))
            )
        })
        .count();
    assert_eq!(blocked, 1);
}

/// G3. A recipe whose output does not use the supply starts at any time, so a producer that
/// also makes the provider cannot lock itself. Red when the rule blocks on "short" alone.
#[test]
fn an_output_that_uses_no_supply_is_never_blocked() {
    let mut app = block_fixture(0).app();
    let factory = unit_id(&app, "factory");
    queue(&mut app, factory, "train_b");
    queue(&mut app, factory, "train");
    run(&mut app, 20);
    assert_eq!(count(&app, "product_b"), 1);
    assert_eq!(count(&app, "product"), 0);
    assert!(matches!(
        head_state(&app, factory),
        Some(turts_sim::economy::events::RecordStateRow::SupplyBlocked(_))
    ));
}

fn requires_fixture() -> Fixture {
    let mut fixture = Fixture::new();
    for name in ["train", "build_factory"] {
        fixture
            .catalog
            .production
            .get_mut(&cid(name))
            .unwrap()
            .requires = vec![cid("relay")];
    }
    fixture.ticks("build_relay", 3);
    fixture
}

/// G11. A recipe that `requires` a building is refused until the owner has a finished one,
/// for a producer (queue) and for a constructor (place), and is refused again when it dies.
/// Red when the check is missing: the first `queue_production` succeeds.
#[test]
fn a_recipe_that_requires_a_building_is_refused_until_the_owner_has_it() {
    let mut app = requires_fixture().app();
    let factory = unit_id(&app, "factory");
    let builder = unit_id(&app, "builder");
    let refused = |app: &mut App| {
        production::queue_production(app.world_mut(), SlotId(0), factory, cid("train"))
    };
    assert_eq!(refused(&mut app), Err(RejectReason::PrerequisitesMissing));
    assert_eq!(
        construction::construct(
            app.world_mut(),
            SlotId(0),
            builder,
            cid("build_factory"),
            Vec2::new(30.0, 30.0)
        ),
        Err(RejectReason::PrerequisitesMissing)
    );
    // A site is not a finished building.
    let site = build(&mut app, builder, "build_relay", 30.0, 8.0);
    assert_eq!(refused(&mut app), Err(RejectReason::PrerequisitesMissing));
    run(&mut app, 20);
    assert!(
        !view(&app).construction.sites.contains_key(&site),
        "the relay is done"
    );
    assert!(refused(&mut app).is_ok(), "a finished relay is enough");
    assert!(
        construction::construct(
            app.world_mut(),
            SlotId(0),
            builder,
            cid("build_factory"),
            Vec2::new(30.0, 30.0)
        )
        .is_ok()
    );
    remove(&mut app, site);
    run(&mut app, 2);
    assert_eq!(refused(&mut app), Err(RejectReason::PrerequisitesMissing));
}

/// G11. The requirement is owner by owner: a relay of another slot does not count.
#[test]
fn a_required_building_of_another_slot_does_not_count() {
    let mut fixture = requires_fixture();
    let mut foreign = placement("relay", 30.0, 40.0);
    foreign.owner_slot = 1;
    fixture.map.placements.push(foreign);
    let mut app = fixture.app();
    let factory = unit_id(&app, "factory");
    assert_eq!(
        production::queue_production(app.world_mut(), SlotId(0), factory, cid("train")),
        Err(RejectReason::PrerequisitesMissing)
    );
}

fn weapon(damage: u64) -> ResolvedWeapon {
    ResolvedWeapon {
        range: 30.0,
        range_mode: WeaponRangeMode::Centre,
        cooldown_ms: 500,
        damage,
        ammo: None,
        targets: TargetFilter::new(SlotRelation::Other),
        damage_type: None,
        bonus: vec![],
        when_short: vec![],
        on_hit: Vec::new(),
        convert: None,
    }
}
fn add_unit(
    fixture: &mut Fixture,
    local: &str,
    mobile: bool,
    edit: impl FnOnce(&mut ResolvedUnit),
) {
    let base = fixture.catalog.units[&cid("factory")].clone();
    let mut unit = bare(&base, local, mobile);
    unit.health = Some(HealthDef { max: 1000 });
    edit(&mut unit);
    fixture.catalog.units.insert(cid(local), unit);
}
fn upkeep(amount: u64, effects: Vec<LossEffect>) -> UpkeepDef {
    UpkeepDef {
        resource: cid("credits").to_string(),
        amount,
        period_ms: 1000,
        when_short: effects,
    }
}
fn upkeep_fixture(credits: u64, products: usize) -> Fixture {
    let mut fixture = Fixture::new();
    fixture.unit("product").upkeep = vec![upkeep(2, vec![LossEffect::DisableWeapon])];
    fixture.map.placements = vec![];
    for index in 0..products {
        fixture
            .map
            .placements
            .push(placement("product", 10.0 + index as f32 * 3.0, 20.0));
    }
    fixture.map.slot_economy = vec![SlotEconomyInit {
        slot: 0,
        balances: vec![BalanceAmount {
            balance: cid("credits").to_string(),
            amount: credits,
        }],
    }];
    fixture
}
fn groups(app: &mut App) -> Vec<turts_sim::economy::views::UpkeepGroupAudit> {
    audit(app).raw_operating.clone().unwrap().live_upkeep
}

/// G13. A group of 5 units pays one sum (5 x 2) in each period, and the engine keeps one group.
/// Red when the upkeep is not charged: the balance stays 1000. Red when it is charged for each
/// unit with a separate group: `groups` has 5 rows.
#[test]
fn upkeep_is_one_payment_for_the_whole_group_in_each_period() {
    let mut app = upkeep_fixture(1000, 5).app();
    run(&mut app, 45);
    let rows = groups(&mut app);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].count, 5);
    assert!(!rows[0].starved);
    assert_eq!(
        balance(&audit(&mut app)),
        1000 - 2 * 5 * 2,
        "two periods of 5 x 2"
    );
}

/// G13. When the slot cannot pay the whole sum, the group is short and the weapon is disabled for
/// every unit of the group; a later income lets it pay and the weapon works again. Red when
/// `DisableWeapon` is not applied (the dummy keeps losing health while short).
#[test]
fn a_short_upkeep_group_loses_its_weapon_until_the_slot_can_pay() {
    let mut fixture = upkeep_fixture(12, 0);
    fixture.map.placements = vec![
        placement("product", 20.0, 20.0),
        placement("provider", 40.0, 40.0),
        placement("dummy", 24.0, 20.0),
    ];
    fixture.map.placements[2].owner_slot = 1;
    fixture.unit("product").weapon = Some(weapon(7));
    fixture.unit("product").acquire = Some(AcquireDef {
        range: 30.0,
        leash: 30.0,
    });
    fixture.unit("product").upkeep[0].amount = 10;
    add_unit(&mut fixture, "dummy", false, |_| {});
    add_unit(&mut fixture, "provider", false, |unit| {
        unit.income = Some(IncomeDef {
            resource: cid("credits").to_string(),
            amount: 100,
            period_ms: 5000,
        });
    });
    let mut app = fixture.app();
    let dummy = unit_id(&app, "dummy");
    run(&mut app, 30);
    let early = health(&app, dummy);
    assert!(
        early < 1000,
        "funded: the first period is paid and the weapon fires"
    );
    run(&mut app, 30);
    assert!(groups(&mut app)[0].starved, "2 credits cannot pay 10");
    let frozen = health(&app, dummy);
    run(&mut app, 30);
    assert_eq!(health(&app, dummy), frozen, "short: no shot");
    run(&mut app, 50);
    assert!(!groups(&mut app)[0].starved, "the income paid the group");
    assert!(health(&app, dummy) < frozen, "paid: the weapon works again");
}

fn power_fixture() -> Fixture {
    let mut fixture = Fixture::new();
    fixture.map.placements = vec![
        placement("factory", 8.0, 8.0),
        placement("builder", 54.0, 8.0),
        placement("turret", 30.0, 14.0),
        placement("dummy", 30.0, 40.0),
    ];
    fixture.map.placements[3].owner_slot = 1;
    add_unit(&mut fixture, "turret", false, |unit| {
        unit.weapon = Some(weapon(7));
        unit.acquire = Some(AcquireDef {
            range: 30.0,
            leash: 30.0,
        });
        unit.powered_by = Some(PoweredByDef {
            sources: vec![cid("relay").to_string()],
            range: 8.0,
            when_unpowered: vec![LossEffect::DisableWeapon],
        });
    });
    add_unit(&mut fixture, "dummy", false, |_| {});
    fixture.unit("factory").powered_by = Some(PoweredByDef {
        sources: vec![cid("relay").to_string()],
        range: 25.0,
        when_unpowered: vec![LossEffect::StopProduction],
    });
    fixture.ticks("build_relay", 3);
    fixture.ticks("train", 3);
    fixture
}

/// G15. A turret and a factory need a relay in range. With no relay the weapon does not fire and
/// the job does not advance; a relay that is finished in range gives both back; when the relay is
/// destroyed they stop again. Red when `powered_by` is not applied (the dummy loses health in the
/// first phase) and when the source is not rechecked (the turret fires after the relay is gone).
#[test]
fn a_unit_without_a_source_in_range_loses_its_weapon_and_its_production() {
    let mut app = power_fixture().app();
    let dummy = unit_id(&app, "dummy");
    let factory = unit_id(&app, "factory");
    let builder = unit_id(&app, "builder");
    queue(&mut app, factory, "train");
    run(&mut app, 30);
    assert_eq!(
        health(&app, dummy),
        1000,
        "no relay: the turret does not fire"
    );
    assert_eq!(
        count(&app, "product"),
        0,
        "no relay: the factory does not train"
    );
    assert!(
        matches!(
            head_state(&app, factory),
            Some(turts_sim::economy::events::RecordStateRow::Held)
        ),
        "the job shows a hold: {:?}",
        head_state(&app, factory)
    );
    let relay = build(&mut app, builder, "build_relay", 30.0, 8.0);
    run(&mut app, 25);
    assert!(
        health(&app, dummy) < 1000,
        "a relay in range: the turret fires"
    );
    assert_eq!(
        count(&app, "product"),
        1,
        "a relay in range: the factory trains"
    );
    let seen = health(&app, dummy);
    remove(&mut app, relay);
    run(&mut app, 3);
    let after_loss = health(&app, dummy);
    run(&mut app, 30);
    assert_eq!(
        health(&app, dummy),
        after_loss,
        "the relay is gone: no more shots"
    );
    assert!(after_loss <= seen);
}

/// G13 cost at 1,000 units. Not a pass or fail test of speed (a machine decides that); it prints
/// the mean tick time of 1,000 immobile units with no upkeep, with upkeep that is paid, and with
/// upkeep that is short, and it asserts only that upkeep stays one group. Run:
/// `cargo test --release -p turts_pack --test lane_e_econ -- --ignored --nocapture upkeep_cost`.
#[test]
#[ignore]
fn upkeep_cost_at_one_thousand_units() {
    let measure = |label: &str, with_upkeep: bool, credits: u64| {
        let mut fixture = upkeep_fixture(credits, 0);
        fixture
            .catalog
            .units
            .get_mut(&cid("product"))
            .unwrap()
            .movement = None;
        if !with_upkeep {
            fixture.unit("product").upkeep.clear();
        }
        for index in 0..1000 {
            let (column, row) = (index % 28, index / 28);
            fixture.map.placements.push(placement(
                "product",
                2.0 + column as f32 * 2.2,
                2.0 + row as f32 * 1.7,
            ));
        }
        let mut app = fixture.app();
        run(&mut app, 20);
        let start = std::time::Instant::now();
        run(&mut app, 400);
        let micros = start.elapsed().as_micros() as f64 / 400.0;
        if with_upkeep {
            let rows = groups(&mut app);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].count, 1000);
        }
        println!("{label}: {micros:.1} us for each tick (1,000 units)");
        micros
    };
    for round in 0..2 {
        let none = measure("no upkeep      ", false, 1_000_000_000);
        let paid = measure("upkeep paid    ", true, 1_000_000_000);
        let short = measure("upkeep short   ", true, 0);
        println!(
            "round {round}: paid - none = {:.1} us, short - none = {:.1} us",
            paid - none,
            short - none
        );
    }
}

// ---- Release v1 merge: interactions of lane E economy with lane E combat, lobby and logistics ----

fn credits_of(state: &AuditState, slot: u8) -> u64 {
    state
        .economy
        .balances
        .iter()
        .find(|row| row.slot == slot && row.resource == cid("credits"))
        .map_or(0, |row| row.on_hand)
}
fn owner_of(app: &App, unit: u32) -> u8 {
    view(app)
        .units
        .iter()
        .find(|row| row.unit_id == unit)
        .unwrap()
        .owner_slot
}
fn damage(app: &mut App, unit: u32, amount: u64) {
    app.world_mut()
        .resource_mut::<turts_sim::gameops::GameOpQueue>()
        .0
        .push(turts_sim::gameops::GameOp::Damage { unit, amount });
    app.update();
}
/// A weapon that channels a conversion of `ticks` ticks, range 5.
fn converter_weapon(channel_ms: u64) -> ResolvedWeapon {
    let mut converter = weapon(1);
    converter.range = 5.0;
    converter.targets = TargetFilter::new(SlotRelation::Enemy);
    converter.convert = Some(ConvertDef {
        channel_ms,
        break_on_damage: false,
        against: vec![],
    });
    converter
}
fn rows_of(rows: &[turts_sim::economy::views::UpkeepGroupAudit], slot: u8) -> u32 {
    rows.iter()
        .filter(|row| row.slot == slot)
        .map(|row| row.count)
        .sum()
}

/// Interaction 1 (API 0.2.26 conversion with 0.2.25 upkeep and supply). A unit that a converter
/// takes pays its upkeep and uses its supply for the new owner at once. Red when the upkeep group
/// or the supply total stays with the old owner (slot 0 keeps 3 units and slot 1 has none).
#[test]
fn a_converted_unit_takes_its_upkeep_and_supply_rows_to_the_new_owner() {
    let mut fixture = Fixture::new();
    fixture.unit("product").upkeep = vec![upkeep(2, vec![LossEffect::DisableWeapon])];
    fixture.unit("product").consumes = vec![amount("capacity", 1)];
    fixture.unit("supply").provides = vec![amount("capacity", 10)];
    add_unit(&mut fixture, "converter", false, |unit| {
        unit.weapon = Some(converter_weapon(100));
        unit.acquire = Some(AcquireDef {
            range: 5.0,
            leash: 5.0,
        });
    });
    fixture.map.placements = vec![
        placement("supply", 54.0, 24.0),
        placement("product", 10.0, 20.0),
        placement("product", 40.0, 20.0),
        placement("product", 50.0, 20.0),
        placement("converter", 12.0, 20.0),
    ];
    fixture.map.placements[4].owner_slot = 1;
    fixture.map.slot_economy = (0..2)
        .map(|slot| SlotEconomyInit {
            slot,
            balances: vec![BalanceAmount {
                balance: cid("credits").to_string(),
                amount: 1000,
            }],
        })
        .collect();
    let mut app = fixture.app();
    let taken = view(&app)
        .units
        .iter()
        .find(|row| row.content_id == cid("product").to_string() && row.pos.x == 10.0)
        .unwrap()
        .unit_id;
    let before = groups(&mut app);
    assert_eq!((rows_of(&before, 0), rows_of(&before, 1)), (3, 0));
    run(&mut app, 10);
    assert_eq!(owner_of(&app, taken), 1, "the converter took the unit");
    let rows = groups(&mut app);
    assert_eq!(
        (rows_of(&rows, 0), rows_of(&rows, 1)),
        (2, 1),
        "the upkeep group follows the owner: {rows:?}"
    );
    let supply = audit(&mut app).raw_operating.clone().unwrap().live_supply;
    let consumed = |slot: u8| {
        supply
            .iter()
            .find(|row| row.slot == slot && row.resource == cid("capacity"))
            .map_or(0, |row| row.consumed)
    };
    assert_eq!((consumed(0), consumed(1)), (2, 1), "{supply:?}");
    let start = audit(&mut app);
    run(&mut app, 45);
    let end = audit(&mut app);
    assert!(
        credits_of(&end, 1) < credits_of(&start, 1),
        "the new owner pays the upkeep of the unit"
    );
}

/// Interaction 2 (flight with powered_by and fields). Ranges use the ground position: a flyer at
/// a height of 40 is in range of a relay and a field that are 6 units away on the ground. Red when
/// the height joins the distance (the turret stays unpowered, the flyer is not healed).
#[test]
fn an_air_unit_is_powered_and_healed_by_its_ground_position() {
    let mut fixture = power_fixture();
    fixture.unit("turret").movement = Some(MovementDef {
        speed: 3.0,
        layer: MovementLayer::Air { height: 40.0 },
    });
    add_unit(&mut fixture, "beacon", false, |unit| {
        unit.field = Some(FieldDef {
            radius: 10.0,
            slots: SlotRelation::Any,
            affects: vec![],
            weapon_damage: 0,
            armour: vec![],
            repair: Some(FieldRepair {
                amount: 5,
                period_ms: 100,
            }),
        });
    });
    add_unit(&mut fixture, "flyer", true, |unit| {
        unit.movement = Some(MovementDef {
            speed: 3.0,
            layer: MovementLayer::Air { height: 40.0 },
        });
    });
    fixture.map.placements.push(placement("beacon", 54.0, 40.0));
    fixture.map.placements.push(placement("flyer", 50.0, 40.0));
    let mut app = fixture.app();
    let flyer = unit_id(&app, "flyer");
    let dummy = unit_id(&app, "dummy");
    let builder = unit_id(&app, "builder");
    damage(&mut app, flyer, 500);
    run(&mut app, 30);
    assert_eq!(
        health(&app, dummy),
        1000,
        "no relay: the flying turret does not fire"
    );
    assert!(
        health(&app, flyer) > 500,
        "the flyer is 4 units from the beacon on the ground: it heals ({})",
        health(&app, flyer)
    );
    build(&mut app, builder, "build_relay", 30.0, 8.0);
    run(&mut app, 25);
    assert!(
        health(&app, dummy) < 1000,
        "the relay is 6 units away on the ground: the flying turret is powered"
    );
}

/// Interaction 4a (neutral owner with status effects). A hostile neutral unit takes a stun, and a
/// stunned unit does not fire. Red when the status does not reach a unit of owner 255 (the guard
/// goes on shooting, the health of the stunner keeps falling).
#[test]
fn a_hostile_neutral_unit_can_be_stunned() {
    let run_case = |stun: bool| -> u64 {
        let mut fixture = Fixture::new();
        add_unit(&mut fixture, "stunner", false, |unit| {
            let mut gun = weapon(1);
            gun.targets = TargetFilter::new(SlotRelation::Enemy);
            gun.cooldown_ms = 100;
            if stun {
                gun.on_hit = vec![OnHitDef {
                    effect: StatusEffect::Stun,
                    duration_ms: 3000,
                    against: vec![],
                }];
            }
            unit.weapon = Some(gun);
            unit.acquire = Some(AcquireDef {
                range: 30.0,
                leash: 30.0,
            });
        });
        add_unit(&mut fixture, "guard", false, |unit| {
            let mut gun = weapon(1);
            gun.targets = TargetFilter::new(SlotRelation::Enemy);
            gun.cooldown_ms = 100;
            unit.weapon = Some(gun);
            unit.acquire = Some(AcquireDef {
                range: 30.0,
                leash: 30.0,
            });
        });
        fixture.map.placements = vec![
            placement("stunner", 10.0, 10.0),
            placement("guard", 20.0, 10.0),
        ];
        fixture.map.placements[1].owner_slot = NEUTRAL_OWNER;
        let mut app = fixture.app();
        app.world_mut()
            .insert_resource(turts_sim::NeutralRules::new(&NeutralDef {
                units: vec![NeutralUnitDef {
                    unit: cid("guard").to_string(),
                    stance: NeutralStance::Hostile,
                }],
            }));
        let stunner = unit_id(&app, "stunner");
        run(&mut app, 40);
        health(&app, stunner)
    };
    let control = run_case(false);
    let stunned = run_case(true);
    assert!(control < 1000, "the control guard shoots: {control}");
    assert!(
        stunned > control + 10,
        "the stunned guard fires far less: {stunned} against {control}"
    );
}

/// Interaction 4b (neutral owner with take control). A neutral unit can be converted. It becomes
/// a normal unit of the slot of the converter. Red when the conversion refuses owner 255 or the
/// unit stays neutral.
#[test]
fn a_neutral_unit_can_be_converted_into_a_unit_of_the_converter() {
    let mut fixture = Fixture::new();
    add_unit(&mut fixture, "converter", false, |unit| {
        unit.weapon = Some(converter_weapon(100));
        unit.acquire = Some(AcquireDef {
            range: 5.0,
            leash: 5.0,
        });
    });
    add_unit(&mut fixture, "idol", false, |_| {});
    fixture.map.placements = vec![
        placement("converter", 12.0, 20.0),
        placement("idol", 10.0, 20.0),
    ];
    fixture.map.placements[0].owner_slot = 1;
    fixture.map.placements[1].owner_slot = NEUTRAL_OWNER;
    let mut app = fixture.app();
    app.world_mut()
        .insert_resource(turts_sim::NeutralRules::new(&NeutralDef {
            units: vec![NeutralUnitDef {
                unit: cid("idol").to_string(),
                stance: NeutralStance::Hostile,
            }],
        }));
    let idol = unit_id(&app, "idol");
    assert_eq!(owner_of(&app, idol), NEUTRAL_OWNER);
    run(&mut app, 10);
    assert_eq!(owner_of(&app, idol), 1, "the idol is a unit of slot 1 now");
}

/// Interaction 4c (neutral owner with fields). A field of a slot, even with the relation `Any`,
/// does not reach a neutral unit. Red when the damaged neutral unit heals.
#[test]
fn the_field_of_a_slot_does_not_reach_a_neutral_unit() {
    let mut fixture = Fixture::new();
    add_unit(&mut fixture, "beacon", false, |unit| {
        unit.field = Some(FieldDef {
            radius: 20.0,
            slots: SlotRelation::Any,
            affects: vec![],
            weapon_damage: 0,
            armour: vec![],
            repair: Some(FieldRepair {
                amount: 5,
                period_ms: 100,
            }),
        });
    });
    add_unit(&mut fixture, "idol", false, |_| {});
    add_unit(&mut fixture, "pawn", false, |_| {});
    fixture.map.placements = vec![
        placement("beacon", 20.0, 20.0),
        placement("idol", 22.0, 20.0),
        placement("pawn", 18.0, 20.0),
    ];
    fixture.map.placements[0].owner_slot = 1;
    fixture.map.placements[1].owner_slot = NEUTRAL_OWNER;
    let mut app = fixture.app();
    app.world_mut()
        .insert_resource(turts_sim::NeutralRules::new(&NeutralDef {
            units: vec![NeutralUnitDef {
                unit: cid("idol").to_string(),
                stance: NeutralStance::Passive,
            }],
        }));
    let (idol, pawn) = (unit_id(&app, "idol"), unit_id(&app, "pawn"));
    damage(&mut app, idol, 500);
    damage(&mut app, pawn, 500);
    run(&mut app, 30);
    assert!(health(&app, pawn) > 500, "a unit of slot 0 heals");
    assert_eq!(health(&app, idol), 500, "a neutral unit does not heal");
}

/// Interaction 8 (BlockStart with construction). A supply-blocked producer does not stop the
/// constructor of the same slot: a construction is not a producer start. Red when the relay does
/// not finish while the factory waits.
#[test]
fn a_supply_blocked_producer_does_not_stop_the_constructor() {
    let mut app = block_fixture(0).app();
    let factory = unit_id(&app, "factory");
    let builder = unit_id(&app, "builder");
    queue(&mut app, factory, "train");
    run(&mut app, 5);
    assert!(matches!(
        head_state(&app, factory),
        Some(turts_sim::economy::events::RecordStateRow::SupplyBlocked(_))
    ));
    build(&mut app, builder, "build_relay", 30.0, 8.0);
    run(&mut app, 20);
    assert_eq!(count(&app, "relay"), 1, "the relay finished");
    assert_eq!(count(&app, "product"), 0, "the factory is still blocked");
    assert!(matches!(
        head_state(&app, factory),
        Some(turts_sim::economy::events::RecordStateRow::SupplyBlocked(_))
    ));
}
