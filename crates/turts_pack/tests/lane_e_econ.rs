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
    unit.movement = mobile.then_some(MovementDef { speed: 3.0 });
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
