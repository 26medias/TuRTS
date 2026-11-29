//! API 0.2.26 (flight): the client draws an air unit at its flight height.
//!
//! Red when `sync_units` ignores `movement.layer`: the flyer would stand at the same height as the
//! walker (0.9, half of the capsule). The server has no height; this is presentation only.
#[path = "support/repair_catalog.rs"]
mod fixture;

use std::collections::HashMap;

use bevy::asset::AssetPlugin;
use bevy::prelude::*;
use turts_client::acquire::Acquired;
use turts_client::content::ClientContent;
use turts_client::join::AcquiredPackages;
use turts_client::present::{Presented, PresentedUnit as PresentedRecord};
use turts_client::render::{
    PresentedUnit, SlotMaterials, StatusMarker, flight_height, sync_status_markers, sync_units,
};
use turts_client::replica::{Replica, UnitReplica};
use turts_mod_api::{ContentId, MovementDef, MovementLayer, Shape};
use turts_net_protocol::Pos;

const WALKER: &str = "skirmish:worker";
const FLYER: &str = "skirmish:engineer";

fn content() -> ClientContent {
    let mut catalog = fixture::catalog();
    catalog
        .units
        .get_mut(&ContentId::parse(FLYER).unwrap())
        .unwrap()
        .movement = Some(MovementDef {
        speed: 3.0,
        layer: MovementLayer::Air { height: 5.0 },
    });
    let shape = Shape::Capsule {
        radius: 0.3,
        height: 1.8,
    };
    ClientContent {
        catalog,
        shapes: HashMap::from([
            (WALKER.to_string(), shape.clone()),
            (FLYER.to_string(), shape),
        ]),
        ..ClientContent::default()
    }
}

fn app() -> App {
    let content = content();
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<turts_client::ground::GroundMaterial>()
        .init_resource::<SlotMaterials>()
        .init_resource::<Presented>()
        .init_resource::<turts_client::ingest::ReplicaState>()
        .insert_resource(AcquiredPackages(Acquired {
            lockfile_hash: String::new(),
            verified_root_mod: None,
            visuals: content.shapes.clone(),
            map_size: (64.0, 64.0),
            unit_names: HashMap::new(),
            content,
            presentation: Default::default(),
        }))
        .add_systems(Update, (sync_units, sync_status_markers.after(sync_units)));
    let material = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::default());
    app.world_mut()
        .resource_mut::<SlotMaterials>()
        .0
        .push(material);
    app
}

fn record(unit_id: u32, content_id: &str, x: f32) -> PresentedRecord {
    PresentedRecord {
        unit_id,
        content_id: content_id.to_string(),
        pos: Pos { x, y: 3.0 },
        lo_tick: 1,
        hi_tick: 2,
        fraction: 0.0,
    }
}

#[test]
fn flight_height_reads_the_air_layer_and_is_zero_on_the_ground() {
    let content = content();
    assert_eq!(flight_height(&content.catalog, FLYER), 5.0);
    assert_eq!(flight_height(&content.catalog, WALKER), 0.0);
    assert_eq!(flight_height(&content.catalog, "pkg:unknown"), 0.0);
}

#[test]
fn sync_units_draws_an_air_unit_at_its_flight_height() {
    let mut app = app();
    app.world_mut().resource_mut::<Presented>().units =
        vec![record(1, WALKER, 8.0), record(2, FLYER, 5.0)];
    {
        let mut state = app
            .world_mut()
            .resource_mut::<turts_client::ingest::ReplicaState>();
        let replica = state.replica.get_or_insert_with(|| Replica::new(20));
        for (id, content_id) in [(1, WALKER), (2, FLYER)] {
            replica.units.insert(
                id,
                UnitReplica {
                    content_id: content_id.to_string(),
                    owner_slot: 0,
                    facing: None,
                    samples: Default::default(),
                },
            );
        }
    }
    app.update();
    let mut query = app.world_mut().query::<(&PresentedUnit, &Transform)>();
    let mut shown: Vec<(u32, Vec3)> = query
        .iter(app.world())
        .map(|(unit, transform)| (unit.0, transform.translation))
        .collect();
    shown.sort_by_key(|(id, _)| *id);
    // The capsule is 1.8 tall, so it stands 0.9 above its base; the flyer is 5 higher.
    assert_eq!(
        shown,
        vec![(1, Vec3::new(8.0, 0.9, 3.0)), (2, Vec3::new(5.0, 5.9, 3.0))]
    );
}

fn put_units(app: &mut App) {
    app.world_mut().resource_mut::<Presented>().units =
        vec![record(1, WALKER, 8.0), record(2, FLYER, 5.0)];
    let mut state = app
        .world_mut()
        .resource_mut::<turts_client::ingest::ReplicaState>();
    let replica = state.replica.get_or_insert_with(|| Replica::new(20));
    for (id, content_id) in [(1, WALKER), (2, FLYER)] {
        replica.units.insert(
            id,
            UnitReplica {
                content_id: content_id.to_string(),
                owner_slot: 0,
                facing: None,
                samples: Default::default(),
            },
        );
    }
}

fn markers(app: &mut App) -> Vec<(u32, Vec3)> {
    let mut query = app.world_mut().query::<(&StatusMarker, &Transform)>();
    let mut rows: Vec<(u32, Vec3)> = query
        .iter(app.world())
        .map(|(marker, transform)| (marker.0, transform.translation))
        .collect();
    rows.sort_by_key(|(id, _)| *id);
    rows
}

/// Red when the marker is missing, when it ignores the flight height, or when it stays after the
/// last tick of the effect.
#[test]
fn a_status_marker_shows_above_the_unit_while_the_effect_lasts() {
    use turts_net_protocol::{StatusKind, StatusRecord, UnitId};
    let mut app = app();
    put_units(&mut app);
    {
        let mut state = app
            .world_mut()
            .resource_mut::<turts_client::ingest::ReplicaState>();
        let replica = state.replica.as_mut().unwrap();
        replica.last_applied_tick = Some(10);
        replica.statuses = vec![
            StatusRecord {
                unit: UnitId(1),
                effect: StatusKind::Stun,
                until_tick: 20,
            },
            StatusRecord {
                unit: UnitId(2),
                effect: StatusKind::Slow { percent: 50 },
                until_tick: 12,
            },
        ];
    }
    app.update();
    // Above the unit (2.9), and the flyer's marker is 5 higher.
    assert_eq!(
        markers(&mut app),
        vec![(1, Vec3::new(8.0, 2.9, 3.0)), (2, Vec3::new(5.0, 7.9, 3.0))]
    );
    // After tick 12 the flyer's slow is over; the stun lasts to tick 20.
    app.world_mut()
        .resource_mut::<turts_client::ingest::ReplicaState>()
        .replica
        .as_mut()
        .unwrap()
        .last_applied_tick = Some(13);
    app.update();
    assert_eq!(markers(&mut app), vec![(1, Vec3::new(8.0, 2.9, 3.0))]);
    app.world_mut()
        .resource_mut::<turts_client::ingest::ReplicaState>()
        .replica
        .as_mut()
        .unwrap()
        .last_applied_tick = Some(21);
    app.update();
    assert!(
        markers(&mut app).is_empty(),
        "no marker after the last tick"
    );
}

/// API 0.2.30 (`ModelDef.lift`) with API 0.2.26 (`MovementLayer::Air`): a model draws at the lift plus the
/// flight height. The root of the unit sits at the flight height plus the lift of the placeholder shape
/// (`sync_units`), and each model part adds `model_y_offset` (the model lift less the shape lift), so
/// the lowest point of a model that is centred on its origin (-0.5 before the scale 6, `lift: 3`) is at
/// 5.0 for the flyer and 0.0 for the walker. Red when the two heights do not add up (for example when
/// the flight height replaces the lift, or the lift is added twice).
#[test]
fn a_model_with_lift_draws_at_the_lift_plus_the_flight_height() {
    let mut app = app();
    put_units(&mut app);
    app.update();
    let mut query = app.world_mut().query::<(&PresentedUnit, &Transform)>();
    let roots: HashMap<u32, f32> = query
        .iter(app.world())
        .map(|(unit, transform)| (unit.0, transform.translation.y))
        .collect();
    let shape_lift = turts_client::render::mesh_lift(&Shape::Capsule {
        radius: 0.3,
        height: 1.8,
    });
    let (scale, lift, lowest) = (6.0_f32, 3.0_f32, -0.5_f32);
    let base = |unit: u32| {
        roots[&unit] + turts_client::models::model_y_offset(lift, shape_lift) + lowest * scale
    };
    assert!((base(1) - 0.0).abs() < 1e-5, "walker base {}", base(1));
    assert!((base(2) - 5.0).abs() < 1e-5, "flyer base {}", base(2));
}
