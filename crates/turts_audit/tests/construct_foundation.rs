//! A Construct order on a map with a heightfield: the audit must know the foundation rule.
//!
//! A building stands on cells of one height (`flat_foundation`, `max_step` 0; guide "A building on two
//! heights"). The server refuses a footprint over a height step with `SiteBlocked`, before every other part of
//! the placement (`economy/construction.rs`, `check_placement`). The audit had no such check: it said "no
//! refusal" and the stream stopped on a computer-against-computer match of `mods/hvm` (seeds 1100 and 5100, tick 6280:
//! "refusal for unit 6 differs from independent validation: expected None, got Some(SiteBlocked)").
//! Each test here is red on a build whose audit lacks `terrain::foundation_refused`.
use turts_audit::{EconomyLogRecord, validate_records};
use turts_mod_api::*;
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{
    AuditTrail, Command, CommandKind, OrderCommand, OrderPolicyAudit, OrderTargetSim, QueueMode,
    RejectReason, SlotId, Vec2,
};
fn id(local: &str) -> ContentId {
    ContentId::parse(&format!("quarry:{local}")).unwrap()
}
/// The records of one Construct order of the depot of slot 0 (a shed, radius 1.0, in the build area) and the
/// result that the server gave. The map "field" of `mods/quarry` has a raised strip: the cells x 15 and 16 are
/// 4 steps (1 m) higher than the cells around them, so a footprint at x = 15.0 lies over a step.
fn construct_at(point: Vec2) -> (Vec<EconomyLogRecord>, Result<(), RejectReason>) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/quarry");
    let archive = PackageArchive::parse(&pack_dir(&path).unwrap()).unwrap();
    let catalog = archive.content().unwrap();
    let (file, mut map) = archive.maps().unwrap().remove(0);
    // The sight model is a separate check; these tests are about the foundation only.
    map.visibility = None;
    let resolved = turts_mod_runtime::terrain::validate_terrain_map(
        &PackageId("quarry".into()),
        &file,
        &map,
        &catalog,
    )
    .unwrap();
    let mut app = turts_sim::headless_app(20);
    let staged = turts_sim::stage_package_with_terrain(
        app.world(),
        catalog,
        SourceDef { file, value: map },
        20,
        id("field"),
        resolved,
        Some(turts_sim::terrain::PrivateTerrainSeed::new(17)),
    )
    .unwrap();
    turts_sim::install_package(app.world_mut(), staged);
    turts_sim::visibility::initialize_context(app.world_mut(), 91, &[0, 1]).unwrap();
    app.insert_resource(turts_sim::economy::construction::ConstructionLimit(4));
    app.update();
    app.world_mut().resource_mut::<AuditTrail>().enable();
    let initial = turts_sim::audit_state(app.world_mut());
    let depot = initial
        .raw_units
        .iter()
        .find(|unit| unit.owner_slot == 0 && unit.pos == WorldPos { x: 4.0, y: 4.0 })
        .unwrap()
        .unit_id;
    let definition = initial
        .catalog
        .as_ref()
        .unwrap()
        .order_definitions
        .iter()
        .find(|definition| definition.id == id("order_construct"))
        .unwrap();
    let command = Command {
        slot: SlotId(0),
        seq: 1,
        kind: CommandKind::Order(Box::new(OrderCommand {
            order: definition.id.clone(),
            behaviour: definition.behaviour,
            target_kind: definition.target,
            policy: Some(OrderPolicyAudit {
                id: definition.id.clone(),
                behaviour: definition.behaviour,
                target: definition.target,
                fire: definition.fire,
                engage: definition.engage,
                units: definition.units.clone(),
                queue_depth: definition.queue_depth,
                unit_capabilities: definition.unit_capabilities.clone(),
            }),
            units: vec![depot],
            target: OrderTargetSim::ContentAtPoint {
                content: id("build_shed"),
                point,
                facing: None,
            },
            queue: QueueMode::Replace,
            group: 0,
            allowed_units: definition.units.clone(),
            queue_depth: definition.queue_depth,
        })),
    };
    let result = turts_sim::apply_command(app.world_mut(), &command);
    let mut trail = app.world_mut().resource_mut::<AuditTrail>();
    let mut records = vec![EconomyLogRecord::Initial(initial)];
    records.extend(
        trail
            .drain_commands()
            .into_iter()
            .map(EconomyLogRecord::CommandBoundary),
    );
    records.extend(
        trail
            .drain_operations()
            .into_iter()
            .map(EconomyLogRecord::Operation),
    );
    (records, result.outcome.map(|_| ()))
}
/// The server refuses a footprint over a height step with `SiteBlocked`, and the audit agrees. Red on a build
/// whose audit has no foundation check: `expected None, got Some(SiteBlocked)`.
#[test]
fn a_site_over_a_height_step_is_refused_and_the_audit_agrees() {
    let (records, outcome) = construct_at(Vec2::new(15.0, 20.0));
    assert_eq!(outcome, Err(RejectReason::SiteBlocked), "the server rule");
    validate_records(&records).expect("the audit accepts the refusal of the server");
}
/// A site on flat ground is accepted by the server and by the audit. This keeps the check from refusing
/// everything: a foundation check that refuses each site on a map with terrain turns this test red.
#[test]
fn a_site_on_flat_ground_is_accepted_and_the_audit_agrees() {
    let (records, outcome) = construct_at(Vec2::new(8.0, 20.0));
    assert_eq!(outcome, Ok(()), "the server rule");
    validate_records(&records).expect("the audit accepts the order of the server");
}
