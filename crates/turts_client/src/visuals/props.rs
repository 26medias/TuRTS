//! Props, the site look, the wreck and the survey markers (API 0.2.28, G9 and G16).
//!
//! This is client presentation only. It reads the replica (the survey view of the own slot, the
//! sites, the gatherers) and the declared visuals, and it changes no rule. A prop is a plain shape:
//! a work prop shows where a unit works, a stage shows how far a site has come, a wreck stays for a
//! time where a unit died, and a marker shows a deposit that an own unit surveyed.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use turts_mod_api::{ContentId, PropDef, PropModelDef, WorkActivity};

use super::materials::parse_hex;
use crate::{
    fx::CombatPresentation,
    ingest::ReplicaState,
    join::AcquiredPackages,
    present::Presented,
    render::{SlotMaterials, mesh_for, mesh_lift},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PropKey {
    Work(u32),
    Stage(u32),
    Wreck(u64),
}

#[derive(Debug, Clone)]
struct Wreck {
    id: u64,
    at: Vec2,
    /// The height of the ground where the unit died (a hill is not at 0).
    ground: f32,
    prop: PropDef,
    /// API 0.2.32: the model of the wreck; the plain `prop` stands in until it is loaded.
    model: Option<PropModelDef>,
    until: f64,
}

#[derive(Resource, Default)]
pub(super) struct PropState {
    entities: HashMap<PropKey, (Entity, Vec3)>,
    wrecks: Vec<Wreck>,
    /// The content, the place, the ground height and the time (seconds) at which each unit was last shown.
    last_seen: HashMap<u32, (String, Vec2, f32, f64)>,
    processed_deaths: HashSet<u32>,
    next_wreck: u64,
}

/// One prop that this frame wants: where it stands and how tall it is (a stage rises).
struct Want {
    key: PropKey,
    prop: PropDef,
    at: Vec2,
    /// The height of the ground under `at`.
    ground: f32,
    rise: f32,
}

/// Where a plain prop stands and how it is scaled: its base is on the ground at `at`, whatever the height of
/// the ground there, and it grows upward from its base as `rise` goes from 0 to 1.
fn centre(prop: &PropDef, at: Vec2, ground: f32, rise: f32) -> (Vec3, Vec3) {
    let lift = mesh_lift(&prop.shape) * rise;
    (
        Vec3::new(at.x, ground + lift, at.y),
        Vec3::new(1.0, rise, 1.0),
    )
}

/// The key of the model of a site in `PropModelWants`: the unit id. The key of a wreck model has the bit 40.
fn wreck_model_key(id: u64) -> u64 {
    (1 << 40) | id
}

/// How long the last place of a unit that is no longer shown stays known, in seconds: the death of a unit
/// can reach the wreck code a few frames after the unit left the list of shown units (API 0.2.32).
const LAST_SEEN_HOLD_SECS: f64 = 5.0;

fn retain_last_seen(
    last_seen: &mut HashMap<u32, (String, Vec2, f32, f64)>,
    seen_now: &HashSet<u32>,
    now: f64,
) {
    last_seen.retain(|id, row| seen_now.contains(id) || now - row.3 <= LAST_SEEN_HOLD_SECS);
}

/// How far a site model has sunk at a progress: it stays whole until 85 percent, then goes down by its own
/// height until the building is done. API 0.2.32. How shipped games do it: a scaffold stands for the whole
/// build and goes away at the end (Warcraft III, Age of Empires, Command & Conquer); here the finished model
/// rises out of the ground in the same time (`construction_offset`) and the scaffold sinks as the last part comes out.
pub(crate) fn site_model_sink(height: f32, progress: f32) -> f32 {
    height * ((progress - 0.85) / 0.15).clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)] // a Bevy system: each argument is one system parameter
pub(super) fn sync_props(
    mut commands: Commands,
    mut props: ResMut<PropState>,
    replica_state: Res<ReplicaState>,
    acquired: Option<Res<AcquiredPackages>>,
    presented: Res<Presented>,
    palette: Option<Res<SlotMaterials>>,
    combat: Option<Res<CombatPresentation>>,
    mut prop_models: Option<ResMut<crate::models::PropModelWants>>,
    model_state: Option<Res<crate::models::ModelState>>,
    time: Res<Time>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut transforms: Query<&mut Transform>,
    mut gizmos: Gizmos,
) {
    let (Some(replica), Some(acquired)) = (replica_state.replica.as_ref(), acquired) else {
        for (_, (entity, _)) in props.entities.drain() {
            commands.entity(entity).despawn();
        }
        props.wrecks.clear();
        return;
    };
    let package = &acquired.0.presentation;
    let now = time.elapsed_secs_f64();
    let mut wants: Vec<Want> = Vec::new();
    if let Some(models) = prop_models.as_mut() {
        models.0.clear();
    }
    let ready = |asset: &str| {
        model_state
            .as_deref()
            .is_some_and(|state| state.has_template(asset))
    };

    // Survey markers of the own slot: a ring and a column for each deposit layer, in the colour of
    // the material, and a faint square for each surveyed cell.
    if let (Some(view), Some(terrain)) = (replica.surveys.as_ref(), replica.terrain.as_ref()) {
        let width = terrain.layout.cell_width();
        let cell_centre =
            |x: u32, y: u32| Vec2::new((x as f32 + 0.5) * width, (y as f32 + 0.5) * width);
        let faint = Color::srgba(1.0, 1.0, 1.0, 0.18);
        for cell in &view.surveyed {
            let at = cell_centre(cell.x, cell.y);
            let half = width * 0.5;
            let (a, b) = (
                Vec3::new(at.x - half, 0.05, at.y - half),
                Vec3::new(at.x + half, 0.05, at.y + half),
            );
            gizmos.line(a, Vec3::new(b.x, 0.05, a.z), faint);
            gizmos.line(Vec3::new(b.x, 0.05, a.z), b, faint);
            gizmos.line(b, Vec3::new(a.x, 0.05, b.z), faint);
            gizmos.line(Vec3::new(a.x, 0.05, b.z), a, faint);
        }
        for deposit in &view.deposits {
            let at = cell_centre(deposit.cell.x, deposit.cell.y);
            for (index, layer) in deposit.layers.iter().enumerate() {
                let colour = ContentId::parse(&layer.material)
                    .ok()
                    .and_then(|id| acquired.0.content.catalog.terrain_materials.get(&id))
                    .and_then(|row| row.survey_marker.as_ref())
                    .map_or(Color::WHITE, |marker| parse_hex(&marker.colour));
                let height =
                    0.4 + 0.25 * index as f32 + 0.15 * (layer.top - layer.bottom).max(1) as f32;
                gizmos.circle(
                    Isometry3d::new(
                        Vec3::new(at.x, 0.1, at.y),
                        Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
                    ),
                    width * 0.32,
                    colour,
                );
                gizmos.line(
                    Vec3::new(at.x, 0.1, at.y),
                    Vec3::new(at.x, 0.1 + height, at.y),
                    colour,
                );
                gizmos.sphere(
                    Isometry3d::from_translation(Vec3::new(at.x, 0.1 + height, at.y)),
                    0.18,
                    colour,
                );
            }
        }
    }

    // Work props, stages, outlines and the record of where each unit stood.
    let mut seen_now = HashSet::new();
    for unit in &presented.units {
        let at = Vec2::new(unit.pos.x, unit.pos.y);
        let site = replica.is_site(unit.unit_id);
        let ground = crate::terrain::render::live_height_at(
            replica.terrain.as_ref(),
            unit.unit_id,
            unit.pos.x,
            unit.pos.y,
        )
        .unwrap_or(0.0);
        seen_now.insert(unit.unit_id);
        if !site {
            props
                .last_seen
                .insert(unit.unit_id, (unit.content_id.clone(), at, ground, now));
        }
        let Some(unit_props) = package.props.get(&unit.content_id) else {
            continue;
        };
        if let Some(work) = &unit_props.work_prop {
            let place = match work.when {
                WorkActivity::Survey => replica
                    .surveys
                    .as_ref()
                    .is_some_and(|view| view.working.iter().any(|id| id.0 == unit.unit_id))
                    .then_some(at),
                WorkActivity::Gather => replica
                    .economy
                    .orders
                    .iter()
                    .find(|order| {
                        order.unit.0 == unit.unit_id
                            && matches!(order.stage, turts_net_protocol::GatherStage::Gathering)
                    })
                    .and_then(|order| order.node)
                    .and_then(|node| replica.nodes.get(&node))
                    .map(|node| Vec2::new(node.pos.x, node.pos.y)),
            };
            if let Some(place) = place {
                wants.push(Want {
                    key: PropKey::Work(unit.unit_id),
                    prop: work.prop.clone(),
                    at: place + Vec2::new(work.offset, 0.0),
                    ground,
                    rise: 1.0,
                });
            }
        }
        if site && let Some(look) = &unit_props.site {
            let progress = replica.site_progress(unit.unit_id).map_or(0.0, |row| {
                if row.total == 0 {
                    1.0
                } else {
                    (row.done as f32 / row.total as f32).clamp(0.0, 1.0)
                }
            });
            // API 0.2.32: a model for the site, once it is loaded; the plain stage stands in until then.
            let site_model = look.model.as_ref().filter(|model| ready(&model.asset));
            if let Some(model) = site_model {
                let height = package
                    .model_bounds
                    .get(&model.asset)
                    .map_or(0.0, |(min, max)| (max[1] - min[1]) * model.scale);
                if let Some(models) = prop_models.as_mut() {
                    models.0.push(crate::models::PropModelWant {
                        key: u64::from(unit.unit_id),
                        asset: model.asset.clone(),
                        at: Vec3::new(at.x, ground, at.y),
                        yaw_deg: model.yaw_deg,
                        scale: model.scale,
                        lift: model.lift,
                        sink: site_model_sink(height, progress),
                        tint: None,
                    });
                }
            } else if let Some(stage) = &look.stage {
                wants.push(Want {
                    key: PropKey::Stage(unit.unit_id),
                    prop: stage.clone(),
                    at,
                    ground,
                    rise: 0.15 + 0.85 * progress,
                });
            }
            if look.outline {
                let radius = ContentId::parse(&unit.content_id)
                    .ok()
                    .and_then(|id| acquired.0.content.catalog.units.get(&id))
                    .map_or(1.0, |def| match def.footprint {
                        turts_mod_api::Footprint::Circle { radius } => radius,
                    });
                let colour = replica
                    .units
                    .get(&unit.unit_id)
                    .and_then(|row| palette.as_ref()?.0.get(usize::from(row.owner_slot)))
                    .and_then(|handle| materials.get(handle))
                    .map_or(Color::WHITE, |material| material.base_color);
                // Outside the footprint: a ring on the footprint itself hides under the body of the unit.
                for grow in [0.35, 0.42] {
                    gizmos.circle(
                        Isometry3d::new(
                            Vec3::new(at.x, ground + 0.08, at.y),
                            Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
                        ),
                        radius + grow,
                        colour,
                    );
                }
            }
        }
    }

    // A wreck: the unit died (the combat presentation released its death), and its visual has one.
    if let Some(combat) = combat.as_ref() {
        let dead: Vec<u32> = combat
            .released_deaths
            .iter()
            .chain(combat.destroyed.iter())
            .copied()
            .filter(|id| !props.processed_deaths.contains(id))
            .collect();
        for id in dead {
            props.processed_deaths.insert(id);
            let Some((content, at, ground, _)) = props.last_seen.get(&id).cloned() else {
                continue;
            };
            if let Some(wreck) = package
                .props
                .get(&content)
                .and_then(|row| row.wreck.as_ref())
            {
                let wreck_id = props.next_wreck;
                props.next_wreck += 1;
                props.wrecks.push(Wreck {
                    id: wreck_id,
                    at,
                    ground,
                    prop: wreck.prop.clone(),
                    model: wreck.model.clone(),
                    until: now + f64::from(wreck.secs),
                });
            }
        }
    }
    retain_last_seen(&mut props.last_seen, &seen_now, now);
    props.wrecks.retain(|wreck| wreck.until > now);
    for wreck in &props.wrecks {
        if let Some(model) = wreck.model.as_ref().filter(|model| ready(&model.asset)) {
            if let Some(models) = prop_models.as_mut() {
                models.0.push(crate::models::PropModelWant {
                    key: wreck_model_key(wreck.id),
                    asset: model.asset.clone(),
                    at: Vec3::new(wreck.at.x, wreck.ground, wreck.at.y),
                    yaw_deg: model.yaw_deg,
                    scale: model.scale,
                    lift: model.lift,
                    sink: 0.0,
                    tint: None,
                });
            }
            continue;
        }
        wants.push(Want {
            key: PropKey::Wreck(wreck.id),
            prop: wreck.prop.clone(),
            at: wreck.at,
            ground: wreck.ground,
            rise: 1.0,
        });
    }

    // Reconcile the entities with what the frame wants.
    let wanted: HashSet<PropKey> = wants.iter().map(|want| want.key).collect();
    let stale: Vec<PropKey> = props
        .entities
        .keys()
        .filter(|key| !wanted.contains(key))
        .copied()
        .collect();
    for key in stale {
        if let Some((entity, _)) = props.entities.remove(&key) {
            commands.entity(entity).despawn();
        }
    }
    for want in wants {
        let (translation, scale) = centre(&want.prop, want.at, want.ground, want.rise);
        if let Some((entity, _)) = props.entities.get(&want.key) {
            if let Ok(mut transform) = transforms.get_mut(*entity) {
                transform.translation = translation;
                transform.scale = scale;
            }
            continue;
        }
        let entity = commands
            .spawn((
                Mesh3d(meshes.add(mesh_for(&want.prop.shape))),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color: parse_hex(&want.prop.colour),
                    unlit: true,
                    ..default()
                })),
                Transform {
                    translation,
                    scale,
                    ..default()
                },
            ))
            .id();
        props.entities.insert(want.key, (entity, translation));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use turts_mod_api::Shape;

    /// A stage (site look) and a wreck are plain shapes on the ground at the position of the unit.
    /// Their height does not read the `lift` or the `yaw_deg` of the model of the unit (API 0.2.30):
    /// the base of the stage stays on the ground (scene y 0) while it rises, under a model that its
    /// own `lift` raises. Red when the base of the stage leaves the ground at any progress.
    #[test]
    fn the_base_of_a_stage_stays_on_the_ground_while_it_rises() {
        let prop = PropDef {
            shape: Shape::Cuboid {
                x: 4.0,
                y: 4.0,
                z: 3.0,
            },
            colour: "#888888".into(),
        };
        for rise in [0.15, 0.5, 1.0] {
            let (translation, scale) = centre(&prop, Vec2::new(10.0, 20.0), 0.0, rise);
            let half = 3.0 / 2.0 * scale.y;
            assert!(
                (translation.y - half).abs() < 1e-6,
                "rise {rise}: the base is at {} not 0",
                translation.y - half
            );
            assert_eq!((translation.x, translation.z), (10.0, 20.0));
        }
    }

    /// API 0.2.32. The wreck of a unit needs its last place after the unit left the list of shown units: the
    /// death can come a frame later. Red when the place is dropped in the frame the unit leaves (the wreck of
    /// a building was never drawn in the browser), or kept for ever.
    #[test]
    fn the_last_place_of_a_unit_stays_for_a_few_seconds() {
        let mut map = HashMap::from([(
            7,
            ("t:barracks".to_string(), Vec2::new(3.0, 4.0), 0.0, 10.0),
        )]);
        let none = HashSet::new();
        retain_last_seen(&mut map, &none, 10.0);
        assert!(map.contains_key(&7), "the frame in which the unit left");
        retain_last_seen(&mut map, &none, 12.0);
        assert!(map.contains_key(&7), "two seconds later");
        retain_last_seen(&mut map, &none, 16.0);
        assert!(!map.contains_key(&7), "after the hold time it is gone");
        let mut shown = HashMap::from([(8, ("t:x".to_string(), Vec2::ZERO, 0.0, 0.0))]);
        retain_last_seen(&mut shown, &HashSet::from([8]), 500.0);
        assert!(shown.contains_key(&8), "a unit that is shown stays");
    }

    /// API 0.2.32. A stage or a wreck on a hill stood on the plane y = 0 and sank into the ground.
    /// Red when the height of the ground is not added: on a hill at 5.0 the base of the prop is at 5.0.
    #[test]
    fn a_prop_on_a_hill_stands_on_the_hill() {
        let prop = PropDef {
            shape: Shape::Cuboid {
                x: 2.0,
                y: 2.0,
                z: 2.0,
            },
            colour: "#888888".into(),
        };
        for rise in [0.15, 1.0] {
            let (translation, scale) = centre(&prop, Vec2::new(1.0, 2.0), 5.0, rise);
            let base = translation.y - 2.0 / 2.0 * scale.y;
            assert!((base - 5.0).abs() < 1e-6, "rise {rise}: base at {base}");
        }
    }

    /// API 0.2.32. The scaffold of a site model stays whole to 85 percent and is gone under the ground at
    /// 100 percent. Red when it sinks from the start (no scaffold at 30 percent) or never.
    #[test]
    fn a_site_model_sinks_only_in_the_last_part() {
        assert_eq!(site_model_sink(6.0, 0.0), 0.0);
        assert_eq!(site_model_sink(6.0, 0.30), 0.0);
        assert_eq!(site_model_sink(6.0, 0.80), 0.0);
        assert!((site_model_sink(6.0, 0.925) - 3.0).abs() < 1e-4);
        assert!((site_model_sink(6.0, 1.0) - 6.0).abs() < 1e-4);
    }
}
