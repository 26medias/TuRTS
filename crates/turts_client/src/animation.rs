//! Client-only animation state, skinned model hierarchies, and bounded visual bodies.
use crate::{ingest::ReplicaState, models::Quality, present::Presented, render::PresentedUnit};
use bevy::{
    animation::{AnimatedBy, AnimationTargetId},
    gltf::{Gltf, GltfMesh, GltfNode, GltfSkin},
    mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
    prelude::*,
};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use turts_mod_api::{AnimationClipDef, ModelAnimations};
mod mesh_batch;
mod rigid_attachment;
pub(crate) mod shared_skin;
pub use shared_skin::{SharedSkinSettings, SharedSkinStats};

#[derive(Resource, Default)]
pub struct VisualEvents {
    pub raw: Vec<crate::replica::VisualEvent>,
    pub fired: HashSet<u32>,
    pub destroyed: HashSet<u32>,
    sequence: u64,
    snapshot: Option<(Option<u64>, Option<u32>)>,
}
pub fn collect_events(
    state: Res<ReplicaState>,
    presented: Option<Res<Presented>>,
    mut events: ResMut<VisualEvents>,
) {
    events.raw.clear();
    events.fired.clear();
    events.destroyed.clear();
    let Some(replica) = state.replica.as_ref() else {
        return;
    };
    let snapshot = (
        state.welcome.map(|welcome| welcome.match_id),
        replica.snapshot_tick,
    );
    if events.snapshot != Some(snapshot) {
        events.sequence = 0;
        events.snapshot = Some(snapshot);
    }
    let presentation_tick = presented
        .as_ref()
        .filter(|shown| shown.latest_tick > 0 && shown.t.is_finite())
        .map_or_else(
            || replica.last_applied_tick.unwrap_or(0),
            |shown| shown.t.max(0.).floor() as u32,
        );
    for event in &replica.visual_events {
        if event.sequence <= events.sequence {
            continue;
        }
        events.sequence = event.sequence;
        if event.tick.saturating_add(4) < presentation_tick {
            continue;
        }
        events.raw.push(event.clone());
        match event.effect {
            turts_net_protocol::Effect::Fired { unit, .. } => {
                events.fired.insert(unit.0);
            }
            turts_net_protocol::Effect::Destroyed { unit } => {
                events.destroyed.insert(unit.0);
            }
            _ => {}
        }
    }
}

#[derive(Clone)]
pub struct Clip {
    pub node: AnimationNodeIndex,
    pub duration: f32,
}
#[derive(Clone)]
pub struct ClipSet {
    pub graph: Handle<AnimationGraph>,
    pub clips: HashMap<String, Clip>,
}
#[derive(Resource, Default)]
pub struct AnimationLibrary {
    clips: HashMap<AssetId<Gltf>, ClipSet>,
    meshes: HashMap<AssetId<Gltf>, Vec<mesh_batch::RigPrimitive>>,
}
#[derive(Component)]
pub struct UnitAnimation {
    pub player: Entity,
    pub pose_nodes: Vec<Entity>,
    pub bind_pose: Vec<Transform>,
    pub clips: ClipSet,
    pub mapping: ModelAnimations,
    pub current: Option<String>,
    pub distance_loops: f32,
    pub previous: Vec2,
    pub shot_left: f32,
    pub dead: bool,
    pub screen_height: f32,
    pub quality: Quality,
    pub visible: bool,
    pub yaw_offset: f32,
    /// `ModelDef.yaw_deg` in radians: the model turn under the unit facing (API 0.2.30).
    pub base_yaw: f32,
    /// The attached models that change their node with the action (API 0.2.32).
    pub attachments: Vec<AttachmentSlot>,
    pub action: RigAction,
    phase: f32,
    pending_time: f32,
}
#[derive(Component)]
pub struct VisualBody {
    pub age: f32,
    pub ground_y: f32,
    pub serial: u64,
}
#[derive(Resource, Default)]
pub struct BodySerial(pub u64);

pub type GpuChildren = Vec<(Entity, AssetId<Mesh>, bevy::asset::UntypedAssetId)>;

/// A static model fixed to a bone of a rig (`ModelDef.attachments`, API 0.2.30). `transform` is the
/// attachment in the space of the bone; each part has its own transform in the attached model.
pub(crate) struct RigAttachment {
    /// The node that carries the model for each action, with the transform of the model in that node:
    /// idle, move, attack, death (API 0.2.32).
    pub nodes: [(String, Transform); 4],
    /// The node `muzzle` of the attached model, in its own space: the shot starts there.
    pub muzzle: Option<Transform>,
    pub parts: Vec<(
        Handle<Mesh>,
        Handle<crate::fx::flash::ModelMaterial>,
        Transform,
    )>,
}

/// What a rig does now, for the node that carries each attachment (API 0.2.32).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RigAction {
    #[default]
    Idle,
    Move,
    Attack,
    Death,
}

impl RigAction {
    fn index(self) -> usize {
        self as usize
    }
}

/// An attached model on its way between the nodes of a rig: `root` is a child of the node of the current action.
pub struct AttachmentSlot {
    pub root: Entity,
    /// The node entity for each action, in the order of `RigAction`.
    pub nodes: [Entity; 4],
    /// The transform of `root` in the node of each action.
    pub transforms: [Transform; 4],
    pub current: RigAction,
}

/// The pose of the model under its unit: the turn about the vertical axis in degrees and the lift in
/// metres (`ModelDef.yaw_deg`, `ModelDef.lift`, API 0.2.30).
#[derive(Clone, Copy, Default)]
pub(crate) struct RigPose {
    pub yaw_deg: f32,
    pub lift: f32,
}

/// Build the same named hierarchy and skin links as the glTF loader, with shared render assets.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_rig(
    commands: &mut Commands,
    root: Entity,
    id: u32,
    flash_unit: Option<u32>,
    pos: Vec2,
    lift: f32,
    pose: RigPose,
    attachments: &[RigAttachment],
    scale: f32,
    gltf: &Gltf,
    asset: AssetId<Gltf>,
    nodes: &Assets<GltfNode>,
    meshes: &Assets<GltfMesh>,
    mesh_assets: &mut Assets<Mesh>,
    skins: &Assets<GltfSkin>,
    bindposes: &Assets<SkinnedMeshInverseBindposes>,
    clips: &Assets<AnimationClip>,
    graphs: &mut Assets<AnimationGraph>,
    library: &mut AnimationLibrary,
    materials: &HashMap<AssetId<bevy::gltf::GltfMaterial>, Handle<crate::fx::flash::ModelMaterial>>,
    mapping: &ModelAnimations,
    muzzle_node: Option<&str>,
    shared: &mut shared_skin::SharedSkinAssets,
    material_assets: &Assets<crate::fx::flash::ModelMaterial>,
) -> Option<(Entity, GpuChildren)> {
    let source = gltf.source.as_ref()?;
    let set = library
        .clips
        .entry(asset)
        .or_insert_with(|| {
            let mut named: Vec<_> = gltf.named_animations.iter().collect();
            named.sort_by(|a, b| a.0.cmp(b.0));
            let (graph, indices) =
                AnimationGraph::from_clips(named.iter().map(|(_, h)| (*h).clone()));
            ClipSet {
                graph: graphs.add(graph),
                clips: named
                    .into_iter()
                    .zip(indices)
                    .map(|((name, handle), node)| {
                        (
                            name.to_string(),
                            Clip {
                                node,
                                duration: clips.get(handle).map_or(0., AnimationClip::duration),
                            },
                        )
                    })
                    .collect(),
            }
        })
        .clone();
    if let std::collections::hash_map::Entry::Vacant(entry) = library.meshes.entry(asset) {
        let primitives = mesh_batch::prepare(gltf, nodes, meshes, skins, bindposes, mesh_assets)?;
        entry.insert(primitives);
    }
    let primitives = library.meshes.get(&asset)?;
    let player = commands
        .spawn((
            Transform::from_xyz(0., crate::models::model_y_offset(pose.lift, lift), 0.)
                .with_rotation(Quat::from_rotation_y(pose.yaw_deg.to_radians()))
                .with_scale(Vec3::splat(scale)),
            Visibility::default(),
            ChildOf(root),
            AnimationPlayer::default(),
            AnimationTransitions::default(),
            AnimationGraphHandle(set.graph.clone()),
        ))
        .id();
    let mut entities = HashMap::new();
    let mut parents = HashMap::new();
    for node in source.nodes() {
        for child in node.children() {
            parents.insert(child.index(), node.index());
        }
    }
    for node in source.nodes() {
        let data = nodes.get(&gltf.nodes[node.index()])?;
        entities.insert(
            node.index(),
            commands
                .spawn((
                    data.transform,
                    Visibility::default(),
                    Name::new(data.name.clone()),
                ))
                .id(),
        );
    }
    let mut gpu = Vec::new();
    for node in source.nodes() {
        let data = nodes.get(&gltf.nodes[node.index()])?;
        let entity = entities[&node.index()];
        if muzzle_node.is_some_and(|name| name == data.name)
            && !attachments
                .iter()
                .any(|attachment| attachment.muzzle.is_some())
        {
            commands.entity(entity).insert(crate::fx::UnitMuzzle(id));
        }
        let parent = parents.get(&node.index()).map_or(player, |p| entities[p]);
        commands.entity(entity).insert(ChildOf(parent));
        let mut path = vec![Name::new(data.name.clone())];
        let mut cursor = node.index();
        while let Some(parent) = parents.get(&cursor) {
            if path.len() > 128 {
                return None;
            }
            path.push(Name::new(nodes.get(&gltf.nodes[*parent])?.name.clone()));
            cursor = *parent;
        }
        path.reverse();
        commands.entity(entity).insert((
            AnimationTargetId::from_names(path.iter()),
            AnimatedBy(player),
        ));
    }
    for primitive in primitives {
        let material = materials.get(&primitive.material)?.clone();
        let anchor = entities[&primitive.node];
        let skin = if let Some(handle) = &primitive.skin {
            let skin = skins.get(handle)?;
            Some(SkinnedMesh {
                inverse_bindposes: skin.inverse_bind_matrices.clone(),
                joints: skin
                    .joints
                    .iter()
                    .map(|h| nodes.get(h).and_then(|n| entities.get(&n.index)).copied())
                    .collect::<Option<Vec<_>>>()?,
            })
        } else {
            None
        };
        let prepared = primitive
            .skin
            .as_ref()
            .zip(skin.as_ref())
            .and_then(|(handle, skin)| {
                shared.prepare(
                    player,
                    anchor,
                    primitive.node,
                    handle,
                    skin.clone(),
                    &primitive.mesh,
                    &material,
                    mesh_assets,
                    material_assets,
                )
            });
        let mut child = commands.spawn((
            bevy::mesh::MeshTag::new(0),
            Transform::IDENTITY,
            ChildOf(anchor),
        ));
        if let Some(unit) = flash_unit {
            child.insert(crate::fx::flash::ModelFlash(unit));
        }
        if let Some(prepared) = prepared {
            let mesh = prepared.mesh.clone();
            let material = prepared.material.clone();
            child.insert((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                bevy::camera::visibility::NoFrustumCulling,
            ));
            let child = child.id();
            prepared.install(commands, child);
            gpu.push((child, mesh.id(), material.id().untyped()));
        } else {
            child.insert((
                Mesh3d(primitive.mesh.clone()),
                MeshMaterial3d(material.clone()),
            ));
            if let Some(skin) = skin {
                child.insert((skin, bevy::camera::visibility::NoFrustumCulling));
            }
            gpu.push((child.id(), primitive.mesh.id(), material.id().untyped()));
        }
    }
    let find_node = |name: &str| {
        source.nodes().find_map(|node| {
            let data = nodes.get(&gltf.nodes[node.index()])?;
            (data.name == name).then(|| entities[&node.index()])
        })
    };
    let mut slots = Vec::new();
    let mut muzzle_marked = false;
    for attachment in attachments {
        // The node of the idle action first: an action whose node is missing uses it.
        let Some(idle) = find_node(&attachment.nodes[RigAction::Idle.index()].0) else {
            continue;
        };
        let carriers = attachment
            .nodes
            .clone()
            .map(|(name, _)| find_node(&name).unwrap_or(idle));
        let transforms = attachment.nodes.clone().map(|(_, transform)| transform);
        let holder = commands
            .spawn((
                transforms[RigAction::Idle.index()],
                Visibility::default(),
                ChildOf(idle),
            ))
            .id();
        for (mesh, material, part) in &attachment.parts {
            let mut child = commands.spawn((
                bevy::mesh::MeshTag::new(0),
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                *part,
                ChildOf(holder),
            ));
            if let Some(unit) = flash_unit {
                child.insert(crate::fx::flash::ModelFlash(unit));
            }
            gpu.push((child.id(), mesh.id(), material.id().untyped()));
        }
        if let Some(muzzle) = attachment.muzzle
            && !muzzle_marked
        {
            muzzle_marked = true;
            commands.spawn((muzzle, ChildOf(holder), crate::fx::UnitMuzzle(id)));
        }
        slots.push(AttachmentSlot {
            root: holder,
            nodes: carriers,
            transforms,
            current: RigAction::Idle,
        });
    }
    commands.entity(root).insert(UnitAnimation {
        base_yaw: pose.yaw_deg.to_radians(),
        player,
        pose_nodes: (0..gltf.nodes.len()).map(|i| entities[&i]).collect(),
        bind_pose: gltf
            .nodes
            .iter()
            .filter_map(|h| nodes.get(h).map(|n| n.transform))
            .collect(),
        clips: set,
        mapping: mapping.clone(),
        current: None,
        distance_loops: 0.,
        previous: pos,
        shot_left: 0.,
        dead: false,
        screen_height: 1.,
        quality: Quality::High,
        visible: true,
        yaw_offset: 0.,
        attachments: slots,
        action: RigAction::Idle,
        phase: ((id.wrapping_mul(2654435761) % 1000) as f32) / 1000.,
        pending_time: 0.,
    });
    Some((player, gpu))
}

/// The part of a clip that plays: its first second and its length. `range` (API 0.2.30) picks a part
/// of the clip; an absent or empty range plays the whole clip.
pub(crate) fn clip_part(
    settings: Option<&turts_mod_api::AnimationClipSettings>,
    duration: f32,
) -> (f32, f32) {
    let Some((from, to)) = settings.and_then(|s| s.range) else {
        return (0., duration);
    };
    let from = from.clamp(0., duration);
    let to = to.clamp(from, duration);
    if to - from <= 0.001 {
        (0., duration)
    } else {
        (from, to - from)
    }
}

/// Unit movement is inferred from shown displacement, so blocked units do not walk in place.
#[allow(clippy::too_many_arguments)] // a Bevy system: each argument is one system parameter
pub fn animate_units(
    mut commands: Commands,
    time: Res<Time>,
    presented: Res<Presented>,
    replica: Res<ReplicaState>,
    events: Res<VisualEvents>,
    mut rigs: Query<(Option<&PresentedUnit>, &mut UnitAnimation)>,
    mut players: Query<(&mut AnimationPlayer, &mut AnimationTransitions)>,
    mut transforms: Query<&mut Transform>,
) {
    let positions: HashMap<_, _> = presented
        .units
        .iter()
        .map(|u| (u.unit_id, Vec2::new(u.pos.x, u.pos.y)))
        .collect();
    for (unit, mut rig) in &mut rigs {
        let Ok((mut player, mut transitions)) = players.get_mut(rig.player) else {
            continue;
        };
        let dt = time.delta_secs();
        let id = unit.map(|u| u.0);
        let pos = id
            .and_then(|id| positions.get(&id).copied())
            .unwrap_or(rig.previous);
        let distance = pos.distance(rig.previous);
        rig.previous = pos;
        let moving = distance > 0.00001;
        let fired = id.is_some_and(|id| events.fired.contains(&id));
        let activity = id.and_then(|id| {
            replica
                .replica
                .as_ref()?
                .unit_orders
                .get(&id)
                .map(|r| r.activity)
        });
        // A terrain order reads `Gathering` also while its worker only waits.
        let terrain_waits = id.is_some_and(|id| {
            replica
                .replica
                .as_ref()
                .and_then(|r| r.terrain.as_ref()?.work.get(&id))
                .is_some_and(|work| work.wait.is_some())
        });
        let attacking = activity == Some(turts_net_protocol::Activity::Attacking)
            || id.is_some_and(|id| {
                replica.replica.as_ref().is_some_and(|r| {
                    r.weapons
                        .iter()
                        .any(|w| w.unit.0 == id && w.last_target.is_some())
                })
            });
        if fired {
            rig.shot_left = 0.001;
        }
        // The node that carries an attached model follows the action (API 0.2.32). The action is the one
        // that the clip below follows: death, a shot, a move, then an attack that holds.
        let action = if rig.dead {
            RigAction::Death
        } else if fired || rig.shot_left > 0. || (!moving && attacking) {
            RigAction::Attack
        } else if moving {
            RigAction::Move
        } else {
            RigAction::Idle
        };
        if rig.action != action {
            rig.action = action;
            let slots = &mut rig.attachments;
            for slot in slots.iter_mut() {
                if slot.current != action {
                    slot.current = action;
                    commands.entity(slot.root).insert((
                        ChildOf(slot.nodes[action.index()]),
                        slot.transforms[action.index()],
                    ));
                }
            }
        }
        let idle = rig.mapping.idle.as_ref();
        let entry: Option<&AnimationClipDef> = if rig.dead {
            rig.mapping.death.as_ref().or(idle)
        } else if fired || rig.shot_left > 0. {
            rig.mapping.attack.as_ref().or(idle)
        } else if moving {
            rig.mapping.r#move.as_ref().or(idle)
        } else if activity == Some(turts_net_protocol::Activity::Gathering) && !terrain_waits {
            rig.mapping.work.as_ref().or(idle)
        } else if attacking {
            rig.mapping.attack.as_ref().or(idle)
        } else {
            idle
        };
        let Some(entry) = entry.cloned() else {
            if rig.current.is_none() {
                continue;
            }
            player.stop_all();
            *transitions = AnimationTransitions::default();
            rig.current = None;
            rig.yaw_offset = 0.;
            if let Ok(mut transform) = transforms.get_mut(rig.player) {
                transform.rotation = Quat::from_rotation_y(rig.base_yaw);
            }
            for (node, rest) in rig.pose_nodes.iter().zip(&rig.bind_pose) {
                if let Ok(mut transform) = transforms.get_mut(*node) {
                    *transform = *rest;
                }
            }
            continue;
        };
        let holding = attacking && !fired && rig.shot_left <= 0. && !moving && !rig.dead;
        let settings = entry.settings();
        let name = if holding {
            settings
                .and_then(|s| s.hold.as_deref())
                .or_else(|| idle.map(AnimationClipDef::clip))
                .unwrap_or(entry.clip())
        } else {
            entry.clip()
        }
        .to_owned();
        let Some(clip) = rig.clips.clips.get(&name).cloned() else {
            continue;
        };
        rig.yaw_offset = if attacking && !rig.dead {
            settings.map_or(0., |s| s.yaw_offset_deg.to_radians())
        } else {
            0.
        };
        // The range belongs to the clip of the entry. A hold clip of another name plays whole.
        let (part_start, part_len) = if name == entry.clip() {
            clip_part(settings, clip.duration)
        } else {
            (0., clip.duration)
        };
        let rotation = Quat::from_rotation_y(rig.base_yaw + rig.yaw_offset);
        if let Ok(mut transform) = transforms.get_mut(rig.player)
            && transform.rotation != rotation
        {
            transform.rotation = rotation;
        }
        let changed = rig.current.as_ref() != Some(&name) || fired;
        if changed {
            let active = transitions.play(&mut player, clip.node, Duration::from_secs_f32(0.15));
            if !rig.dead && !(fired || rig.shot_left > 0.) {
                active.repeat();
                active.seek_to(part_start + rig.phase * part_len);
            } else if rig.dead {
                active.seek_to(part_start);
            }
            if fired {
                let release =
                    part_start + settings.and_then(|s| s.fire_at).unwrap_or(0.) * part_len;
                let start = (release - 0.05).max(part_start);
                active.seek_to(start);
                rig.shot_left = (part_start + part_len - start).max(0.001);
            }
            rig.current = Some(name);
        }
        let visible = rig.visible || rig.dead;
        let cadence = match rig.quality {
            Quality::High => 0.,
            Quality::Medium if rig.screen_height < 0.04 => 1. / 15.,
            Quality::Low if rig.screen_height < 0.07 => 1. / 10.,
            _ => 0.,
        };
        rig.pending_time += dt;
        // The distance drives the move clip. A unit that moves while it attacks (it walks to its target) has the
        // move clip too: `action` is `Move` exactly when the clip is the move clip.
        if action == RigAction::Move
            && let Some(stride) = settings.and_then(|s| s.stride)
        {
            rig.distance_loops += distance / stride;
        }
        if let Some(active) = player.animation_mut(clip.node) {
            // Manual advancement supports culling and quality cadence without changing game time.
            active.resume().set_speed(0.);
            if visible
                && rig.pending_time >= cadence
                && action == RigAction::Move
                && settings.and_then(|s| s.stride).is_some()
            {
                active.seek_to(part_start + ((rig.phase + rig.distance_loops) % 1.) * part_len);
            } else if visible && rig.pending_time >= cadence {
                let next = active.seek_time() + rig.pending_time;
                let end = part_start + part_len;
                active.seek_to(if rig.dead || rig.shot_left > 0. {
                    next.min((end - f32::EPSILON * end.max(1.)).max(0.))
                } else {
                    part_start + (next - part_start).rem_euclid(part_len.max(0.001))
                });
            }
        }
        if rig.pending_time >= cadence || !visible {
            rig.pending_time = 0.;
        }
        rig.shot_left = (rig.shot_left - dt).max(0.);
    }
}

/// The final model emerges through the opaque ground as construction progresses.
pub fn construction_offset(height: f32, fraction: f32) -> f32 {
    -height * (1. - fraction.clamp(0., 1.))
}

pub fn age_bodies(
    mut commands: Commands,
    time: Res<Time>,
    mut bodies: Query<(Entity, &mut VisualBody, &mut Transform)>,
) {
    let mut order = Vec::new();
    for (entity, mut body, mut transform) in &mut bodies {
        body.age += time.delta_secs();
        transform.translation.y = body.ground_y - ((body.age - 3.).max(0.) / 1.5).min(1.);
        if body.age >= 4.5 {
            commands.entity(entity).despawn();
        } else {
            order.push((body.serial, entity));
        }
    }
    order.sort_unstable_by_key(|(serial, _)| *serial);
    for (_, entity) in order.iter().take(order.len().saturating_sub(64)) {
        commands.entity(*entity).despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::present::PresentedUnit as Shown;
    use turts_net_protocol::{Activity, Pos, UnitId, UnitOrderRecord};
    fn fixture() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.insert_resource(Time::<()>::default())
            .init_resource::<Presented>()
            .init_resource::<ReplicaState>()
            .init_resource::<VisualEvents>();
        app.add_systems(Update, (animate_units, age_bodies).chain());
        let mut graph = AnimationGraph::new();
        let clips = ["Idle", "Walk", "Shoot", "Aim", "Work", "Death"]
            .into_iter()
            .map(|name| {
                (
                    name.into(),
                    Clip {
                        node: graph.add_clip(Handle::default(), 1., graph.root),
                        duration: 1.,
                    },
                )
            })
            .collect();
        let player = app
            .world_mut()
            .spawn((
                AnimationPlayer::default(),
                AnimationTransitions::default(),
                Transform::default(),
            ))
            .id();
        let mapping = ron::from_str::<ModelAnimations>(r#"(idle: Some((clip: "Idle")),move: Some((clip: "Walk",stride: Some(0.5))),attack: Some((clip: "Shoot",fire_at: Some(0.5),hold: Some("Aim"))),work: Some((clip: "Work")),death: Some((clip: "Death")))"#).unwrap();
        let root = app
            .world_mut()
            .spawn((
                PresentedUnit(1),
                Transform::default(),
                UnitAnimation {
                    player,
                    pose_nodes: Vec::new(),
                    bind_pose: Vec::new(),
                    clips: ClipSet {
                        graph: Handle::default(),
                        clips,
                    },
                    mapping,
                    current: None,
                    distance_loops: 0.,
                    previous: Vec2::ZERO,
                    shot_left: 0.,
                    dead: false,
                    screen_height: 1.,
                    quality: Quality::High,
                    visible: true,
                    yaw_offset: 0.,
                    base_yaw: 0.,
                    attachments: Vec::new(),
                    action: RigAction::Idle,
                    phase: 0.,
                    pending_time: 0.,
                },
            ))
            .id();
        app.world_mut().resource_mut::<ReplicaState>().replica =
            Some(crate::replica::Replica::new(20));
        (app, root, player)
    }
    fn step(app: &mut App, x: f32, dt: f32, activity: Activity) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(dt));
        app.world_mut().resource_mut::<Presented>().units = vec![Shown {
            unit_id: 1,
            content_id: "test:soldier".into(),
            pos: Pos { x, y: 0. },
            lo_tick: 1,
            hi_tick: 1,
            fraction: 0.,
        }];
        app.world_mut()
            .resource_mut::<ReplicaState>()
            .replica
            .as_mut()
            .unwrap()
            .unit_orders
            .insert(
                1,
                UnitOrderRecord {
                    unit: UnitId(1),
                    activity,
                    current: None,
                    queued: vec![],
                    last_failure: None,
                    rally: None,
                },
            );
        app.update();
    }
    /// API 0.2.32. A weapon sits in a carry node while the unit moves, in an aim node while it attacks, and
    /// back in the carry node when it idles. Red when the attachment never leaves its first node, or when it
    /// follows the wrong action.
    #[test]
    fn an_attached_weapon_changes_its_node_with_the_action() {
        let (mut app, root, _) = fixture();
        let carry = app.world_mut().spawn(Transform::default()).id();
        let aim = app.world_mut().spawn(Transform::default()).id();
        let weapon = app
            .world_mut()
            .spawn((Transform::default(), ChildOf(carry)))
            .id();
        app.world_mut()
            .entity_mut(root)
            .get_mut::<UnitAnimation>()
            .unwrap()
            .attachments = vec![AttachmentSlot {
            root: weapon,
            // idle, move, attack, death
            nodes: [carry, carry, aim, aim],
            transforms: [Transform::default(); 4],
            current: RigAction::Idle,
        }];
        let parent = |app: &App| app.world().get::<ChildOf>(weapon).unwrap().parent();
        step(&mut app, 0., 0.016, Activity::Idle);
        assert_eq!(parent(&app), carry, "idle: carry");
        step(&mut app, 1., 0.016, Activity::Moving);
        assert_eq!(parent(&app), carry, "move: carry");
        app.world_mut()
            .resource_mut::<VisualEvents>()
            .fired
            .insert(1);
        step(&mut app, 1., 0.016, Activity::Attacking);
        assert_eq!(parent(&app), aim, "a shot: aim");
        app.world_mut().resource_mut::<VisualEvents>().fired.clear();
        for _ in 0..200 {
            step(&mut app, 1., 0.016, Activity::Attacking);
        }
        assert_eq!(parent(&app), aim, "an attack that holds keeps the aim node");
        for _ in 0..5 {
            step(&mut app, 1., 0.016, Activity::Idle);
        }
        assert_eq!(parent(&app), carry, "idle again: carry");
        app.world_mut()
            .entity_mut(root)
            .get_mut::<UnitAnimation>()
            .unwrap()
            .dead = true;
        step(&mut app, 1., 0.016, Activity::Idle);
        assert_eq!(parent(&app), aim, "death: aim");
    }

    /// API 0.2.30. Red when `range` is ignored (the whole clip plays) or not clamped to the clip.
    #[test]
    fn a_clip_range_picks_a_part_of_the_clip() {
        let ranged: turts_mod_api::AnimationClipSettings =
            ron::from_str(r#"(clip: "Shoot", range: Some((1.0, 3.0)))"#).unwrap();
        assert_eq!(clip_part(Some(&ranged), 9.0), (1.0, 2.0));
        assert_eq!(clip_part(None, 9.0), (0.0, 9.0));
        let late: turts_mod_api::AnimationClipSettings =
            ron::from_str(r#"(clip: "Shoot", range: Some((8.0, 20.0)))"#).unwrap();
        assert_eq!(
            clip_part(Some(&late), 9.0),
            (8.0, 1.0),
            "the end is the end of the clip"
        );
        let empty: turts_mod_api::AnimationClipSettings =
            ron::from_str(r#"(clip: "Shoot", range: Some((9.0, 12.0)))"#).unwrap();
        assert_eq!(
            clip_part(Some(&empty), 9.0),
            (0.0, 9.0),
            "an empty part plays the clip"
        );
    }
    /// API 0.2.30. Red when the attack clip is played from its start or to its end, not inside the
    /// range: the shot starts at `range.0 + fire_at * length - 0.05` and ends at `range.1`.
    #[test]
    fn a_ranged_attack_plays_only_its_part() {
        let (mut app, root, player) = fixture();
        app.world_mut()
            .entity_mut(root)
            .get_mut::<UnitAnimation>()
            .unwrap()
            .mapping = ron::from_str::<ModelAnimations>(
            r#"(idle: Some((clip: "Idle")),attack: Some((clip: "Shoot", fire_at: Some(0.5), range: Some((0.2, 0.6)))))"#,
        )
        .unwrap();
        app.world_mut()
            .resource_mut::<VisualEvents>()
            .fired
            .insert(1);
        step(&mut app, 0., 0.016, Activity::Attacking);
        let rig = app.world().get::<UnitAnimation>(root).unwrap();
        let time = app
            .world()
            .get::<AnimationPlayer>(player)
            .unwrap()
            .animation(rig.clips.clips["Shoot"].node)
            .unwrap()
            .seek_time();
        assert!(
            (time - 0.35).abs() <= 0.03,
            "start 0.2 + 0.5 * 0.4 - 0.05, got {time}"
        );
        assert!(
            (rig.shot_left - (0.6 - 0.35 - 0.016)).abs() < 0.01,
            "the shot ends at 0.6 s of the clip: {}",
            rig.shot_left
        );
    }
    /// API 0.2.30. Red when the hold clip, which has the name of the attack clip, plays outside the
    /// range of the attack: between two shots the pose must stay inside the range.
    #[test]
    fn a_hold_clip_of_the_same_name_loops_inside_the_range() {
        let (mut app, root, player) = fixture();
        app.world_mut()
            .entity_mut(root)
            .get_mut::<UnitAnimation>()
            .unwrap()
            .mapping = ron::from_str::<ModelAnimations>(
            r#"(idle: Some((clip: "Idle")),attack: Some((clip: "Shoot", fire_at: Some(0.5), range: Some((0.2, 0.6)), hold: Some("Shoot"))))"#,
        )
        .unwrap();
        for _ in 0..200 {
            step(&mut app, 0., 0.016, Activity::Attacking);
            let rig = app.world().get::<UnitAnimation>(root).unwrap();
            let Some(active) = app
                .world()
                .get::<AnimationPlayer>(player)
                .unwrap()
                .animation(rig.clips.clips["Shoot"].node)
            else {
                continue;
            };
            let time = active.seek_time();
            assert!(
                (0.2 - 1e-3..=0.6 + 1e-3).contains(&time),
                "time {time} left the range"
            );
        }
        let rig = app.world().get::<UnitAnimation>(root).unwrap();
        assert_eq!(rig.current.as_deref(), Some("Shoot"), "the hold clip plays");
    }
    /// A terrain order reads `Gathering` for its whole life. The operator's case (2026-11-26): units that waited out
    /// of reach played the dig clip.
    #[test]
    fn a_terrain_worker_plays_work_only_while_it_works() {
        use turts_net_protocol::terrain::{TerrainWorkRecord, TerrainWorkWait};
        let (mut app, root, _) = fixture();
        let mut terrain = crate::terrain::store::tests::state();
        for (wait, clip) in [
            (Some(TerrainWorkWait::Approaching), "Idle"),
            (None, "Work"),
            (Some(TerrainWorkWait::Blocked), "Idle"),
        ] {
            terrain.work.insert(
                1,
                TerrainWorkRecord {
                    unit: UnitId(1),
                    designation: turts_mod_api::TerrainDesignation {
                        tool: "test:spade".into(),
                        cells: turts_mod_api::TerrainRect {
                            min: turts_mod_api::TerrainCell { x: 0, y: 0 },
                            max: turts_mod_api::TerrainCell { x: 1, y: 1 },
                        },
                        target_elevation: 0,
                    },
                    current_cell: None,
                    completed_work: 0,
                    required_work: None,
                    wait,
                },
            );
            app.world_mut()
                .resource_mut::<ReplicaState>()
                .replica
                .as_mut()
                .unwrap()
                .terrain = Some(terrain.clone());
            step(&mut app, 0., 0.016, Activity::Gathering);
            let rig = app.world().get::<UnitAnimation>(root).unwrap();
            assert_eq!(rig.current.as_deref(), Some(clip), "wait {wait:?}");
        }
    }
    #[test]
    fn stable_rig_rotation_keeps_transform_clean_and_changed_rotation_is_still_applied() {
        #[derive(Resource, Default)]
        struct ChangedRigCount(usize);
        let (mut app, _, player) = fixture();
        app.init_resource::<ChangedRigCount>().add_systems(
            Last,
            |changed: Query<(), (With<AnimationPlayer>, Changed<Transform>)>,
             mut count: ResMut<ChangedRigCount>| {
                count.0 = changed.iter().count();
            },
        );
        step(&mut app, 0., 0.016, Activity::Idle);
        step(&mut app, 0., 0.016, Activity::Idle);
        assert_eq!(
            app.world().resource::<ChangedRigCount>().0,
            0,
            "an unchanged rig rotation must not dirty every bone descendant"
        );
        app.world_mut()
            .get_mut::<Transform>(player)
            .unwrap()
            .rotation = Quat::from_rotation_y(0.4);
        step(&mut app, 0., 0.016, Activity::Idle);
        assert_eq!(
            app.world().get::<Transform>(player).unwrap().rotation,
            Quat::IDENTITY
        );
    }

    #[test]
    fn an9_construction_shows_half_height_at_half_progress_and_full_height_at_completion() {
        assert_eq!(construction_offset(4., 0.5), -2.);
        assert_eq!(construction_offset(4., 1.), 0.);
        assert_eq!(construction_offset(4., 0.), -4.);
    }
    #[test]
    fn review_offscreen_moving_unit_does_not_advance_pose() {
        let (mut app, root, player) = fixture();
        step(&mut app, 0.01, 0.016, Activity::Moving);
        app.world_mut()
            .get_mut::<UnitAnimation>(root)
            .unwrap()
            .visible = false;
        let node = app.world().get::<UnitAnimation>(root).unwrap().clips.clips["Walk"].node;
        let before = app
            .world()
            .get::<AnimationPlayer>(player)
            .unwrap()
            .animation(node)
            .unwrap()
            .seek_time();
        step(&mut app, 0.02, 0.016, Activity::Moving);
        let after = app
            .world()
            .get::<AnimationPlayer>(player)
            .unwrap()
            .animation(node)
            .unwrap()
            .seek_time();
        assert_eq!(
            before, after,
            "offscreen motion must not evaluate a new pose"
        );
    }
    #[test]
    fn review_low_quality_far_motion_waits_for_animation_cadence() {
        let (mut app, root, player) = fixture();
        step(&mut app, 0.01, 0.016, Activity::Moving);
        {
            let mut rig = app.world_mut().get_mut::<UnitAnimation>(root).unwrap();
            rig.quality = Quality::Low;
            rig.screen_height = 0.01;
        }
        let node = app.world().get::<UnitAnimation>(root).unwrap().clips.clips["Walk"].node;
        let before = app
            .world()
            .get::<AnimationPlayer>(player)
            .unwrap()
            .animation(node)
            .unwrap()
            .seek_time();
        step(&mut app, 0.02, 0.016, Activity::Moving);
        let after = app
            .world()
            .get::<AnimationPlayer>(player)
            .unwrap()
            .animation(node)
            .unwrap()
            .seek_time();
        assert_eq!(
            before, after,
            "far low-quality motion must wait for the 10 Hz cadence"
        );
    }

    #[test]
    fn review_destroyed_live_root_becomes_unpickable_visual_body() {
        let (mut app, root, _) = fixture();
        let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/skirmish");
        let bytes = turts_mod_runtime::pack::pack_dir(&package).unwrap();
        let archive = turts_mod_runtime::archive::PackageArchive::parse(&bytes).unwrap();
        let acquired = crate::acquire::build_acquired(&[archive], String::new()).unwrap();
        app.insert_resource(crate::join::AcquiredPackages(acquired))
            .insert_resource(Assets::<Mesh>::default())
            .init_resource::<crate::render::SlotMaterials>()
            .init_resource::<BodySerial>()
            .add_systems(Update, crate::render::sync_units.before(animate_units));
        app.world_mut()
            .resource_mut::<VisualEvents>()
            .destroyed
            .insert(1);
        app.world_mut().resource_mut::<Presented>().units.clear();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(0.016));
        app.update();
        assert!(
            app.world().get_entity(root).is_ok(),
            "AN5: Destroyed must preserve a visual body"
        );
        assert!(
            app.world().get::<VisualBody>(root).is_some(),
            "AN5: body marker missing"
        );
        assert!(
            app.world().get::<PresentedUnit>(root).is_none(),
            "AN5: dead body must not be pickable as a unit"
        );
        assert_eq!(
            app.world()
                .get::<UnitAnimation>(root)
                .unwrap()
                .current
                .as_deref(),
            Some("Death")
        );
    }
    #[test]
    fn review_missing_idle_returns_to_bind_pose_after_movement() {
        let (mut app, root, player) = fixture();
        app.world_mut()
            .get_mut::<UnitAnimation>(root)
            .unwrap()
            .mapping
            .idle = None;
        step(&mut app, 0.1, 0.016, Activity::Moving);
        let node = app.world().get::<UnitAnimation>(root).unwrap().clips.clips["Walk"].node;
        step(&mut app, 0.1, 0.016, Activity::Idle);
        assert!(
            !app.world()
                .get::<AnimationPlayer>(player)
                .unwrap()
                .is_playing_animation(node),
            "missing idle must return to bind pose, not retain the last walking pose"
        );
    }
    #[test]
    fn completed_death_stays_on_its_terminal_pose_below_the_loop_boundary() {
        let (mut app, root, player) = fixture();
        app.world_mut().get_mut::<UnitAnimation>(root).unwrap().dead = true;
        for _ in 0..120 {
            step(&mut app, 0., 1. / 60., Activity::Idle);
        }
        let rig = app.world().get::<UnitAnimation>(root).unwrap();
        let seek = app
            .world()
            .get::<AnimationPlayer>(player)
            .unwrap()
            .animation(rig.clips.clips["Death"].node)
            .unwrap()
            .seek_time();
        assert!(
            (0.999..1.).contains(&seek),
            "death must hold its last frame without wrapping, got {seek}"
        );
    }
    #[test]
    fn an1_motion_selects_walk_and_a_stationary_move_order_selects_idle() {
        let (mut app, root, _) = fixture();
        step(&mut app, 0.1, 0.1, Activity::Moving);
        assert_eq!(
            app.world()
                .get::<UnitAnimation>(root)
                .unwrap()
                .current
                .as_deref(),
            Some("Walk")
        );
        step(&mut app, 0.1, 0.1, Activity::Moving);
        assert_eq!(
            app.world()
                .get::<UnitAnimation>(root)
                .unwrap()
                .current
                .as_deref(),
            Some("Idle")
        );
    }
    #[test]
    fn an2_five_seconds_of_motion_follow_measured_stride() {
        let (mut app, root, player) = fixture();
        for frame in 1..=300 {
            step(&mut app, frame as f32 * 0.01, 1. / 60., Activity::Moving);
        }
        let rig = app.world().get::<UnitAnimation>(root).unwrap();
        assert!(
            (rig.distance_loops - 6.).abs() < 0.0001,
            "3 map units at stride 0.5 must play 6 loops"
        );
        assert!(
            app.world()
                .get::<AnimationPlayer>(player)
                .unwrap()
                .animation(rig.clips.clips["Walk"].node)
                .is_some()
        );
    }
    /// Cycles of the move clip = distance / stride, so a unit with twice the speed plays twice the
    /// cycles in the same time (a MoveSpeed technology does not make the feet slide). Red when the
    /// loops follow the frame time and not the distance.
    #[test]
    fn a_faster_unit_plays_more_cycles_of_the_same_clip() {
        let loops_at = |speed: f32| {
            let (mut app, root, _) = fixture();
            for frame in 1..=120 {
                step(
                    &mut app,
                    frame as f32 * speed / 60.,
                    1. / 60.,
                    Activity::Moving,
                );
            }
            app.world()
                .get::<UnitAnimation>(root)
                .unwrap()
                .distance_loops
        };
        let (slow, fast) = (loops_at(1.), loops_at(2.));
        assert!(
            (slow - 4.).abs() < 0.001,
            "1 unit a second, stride 0.5, 2 s: {slow}"
        );
        assert!((fast - 2. * slow).abs() < 0.001, "twice the speed: {fast}");
    }
    /// A unit that walks to its target (its activity is `Attacking` while it moves) has the move clip, so the
    /// distance must drive it too: 3 units at stride 0.5 are 6 cycles. Red when the loops count only for
    /// `Moving` (the feet then slide while a unit closes in on an enemy).
    #[test]
    fn a_unit_that_walks_to_its_target_plays_the_move_clip_by_distance() {
        let (mut app, root, _) = fixture();
        for frame in 1..=300 {
            step(&mut app, frame as f32 * 0.01, 1. / 60., Activity::Attacking);
        }
        let rig = app.world().get::<UnitAnimation>(root).unwrap();
        assert_eq!(rig.current.as_deref(), Some("Walk"));
        assert!(
            (rig.distance_loops - 6.).abs() < 0.0001,
            "{}",
            rig.distance_loops
        );
    }
    /// A move clip with no `stride` is not driven by the distance: `distance_loops` stays 0 and the
    /// clip runs on the frame time as before. Red when an absent `stride` is read as a default.
    #[test]
    fn a_move_clip_without_stride_ignores_the_distance() {
        let (mut app, root, _) = fixture();
        app.world_mut()
            .entity_mut(root)
            .get_mut::<UnitAnimation>()
            .unwrap()
            .mapping
            .r#move = Some(AnimationClipDef::Name("Walk".into()));
        for frame in 1..=120 {
            step(&mut app, frame as f32 * 0.05, 1. / 60., Activity::Moving);
        }
        let rig = app.world().get::<UnitAnimation>(root).unwrap();
        assert_eq!(rig.distance_loops, 0.);
    }
    #[test]
    fn an3_shot_release_is_within_a_tenth_second_then_aims_between_shots() {
        let (mut app, root, player) = fixture();
        app.world_mut()
            .resource_mut::<VisualEvents>()
            .fired
            .insert(1);
        step(&mut app, 0., 0.016, Activity::Attacking);
        let rig = app.world().get::<UnitAnimation>(root).unwrap();
        let time = app
            .world()
            .get::<AnimationPlayer>(player)
            .unwrap()
            .animation(rig.clips.clips["Shoot"].node)
            .unwrap()
            .seek_time();
        assert!(
            (time - 0.5).abs() <= 0.1,
            "release fraction 0.5, got {time}"
        );
        app.world_mut().resource_mut::<VisualEvents>().fired.clear();
        for _ in 0..80 {
            step(&mut app, 0., 0.016, Activity::Attacking);
        }
        assert_eq!(
            app.world()
                .get::<UnitAnimation>(root)
                .unwrap()
                .current
                .as_deref(),
            Some("Aim")
        );
    }
    #[test]
    fn an4_stationary_gatherer_works_and_returning_gatherer_walks() {
        let (mut app, root, _) = fixture();
        step(&mut app, 0., 0.016, Activity::Gathering);
        assert_eq!(
            app.world()
                .get::<UnitAnimation>(root)
                .unwrap()
                .current
                .as_deref(),
            Some("Work")
        );
        step(&mut app, 0.05, 0.016, Activity::Gathering);
        assert_eq!(
            app.world()
                .get::<UnitAnimation>(root)
                .unwrap()
                .current
                .as_deref(),
            Some("Walk")
        );
    }
    #[test]
    fn an5_body_is_visual_only_and_expires_after_four_and_a_half_seconds() {
        let (mut app, root, _) = fixture();
        app.world_mut()
            .entity_mut(root)
            .remove::<PresentedUnit>()
            .insert(VisualBody {
                age: 0.,
                ground_y: 0.8,
                serial: 1,
            });
        app.world_mut().get_mut::<UnitAnimation>(root).unwrap().dead = true;
        step(&mut app, 0., 0.1, Activity::Idle);
        assert_eq!(
            app.world()
                .get::<UnitAnimation>(root)
                .unwrap()
                .current
                .as_deref(),
            Some("Death")
        );
        assert!(app.world().get::<PresentedUnit>(root).is_none());
        for _ in 0..43 {
            step(&mut app, 0., 0.1, Activity::Idle);
        }
        assert!(app.world().get_entity(root).is_ok());
        assert!(app.world().get::<Transform>(root).unwrap().translation.y < 0.);
        for _ in 0..2 {
            step(&mut app, 0., 0.1, Activity::Idle);
        }
        assert!(app.world().get_entity(root).is_err());
    }
    #[test]
    fn an5_sixty_fifth_body_removes_oldest() {
        let (mut app, _, _) = fixture();
        let mut first = None;
        for serial in 1..=65 {
            let id = app
                .world_mut()
                .spawn((
                    VisualBody {
                        age: 0.,
                        ground_y: 0.,
                        serial,
                    },
                    Transform::default(),
                ))
                .id();
            if first.is_none() {
                first = Some(id);
            }
        }
        step(&mut app, 0., 0.016, Activity::Idle);
        assert!(app.world().get_entity(first.unwrap()).is_err());
        assert_eq!(
            app.world_mut()
                .query::<&VisualBody>()
                .iter(app.world())
                .count(),
            64
        );
    }
}

/// Evaluate equal crowd poses once, then copy local bone transforms to their instances.
/// Phase buckets retain individual movement clocks and blend weights. No gameplay state is shared.
#[derive(Resource, Default)]
pub struct SharedPoses {
    copies: Vec<(Entity, Entity)>,
    pub(crate) masters: HashMap<Entity, Entity>,
    pub evaluated_rigs: usize,
    pub shared_rigs: usize,
}
#[allow(clippy::type_complexity)]
pub fn group_crowd_poses(
    rigs: Query<&UnitAnimation>,
    players: Query<&AnimationPlayer>,
    mut targets: Query<&mut AnimatedBy>,
    mut poses: ResMut<SharedPoses>,
) {
    let mut groups: HashMap<
        (AssetId<AnimationGraph>, Vec<(usize, i32, i32)>),
        (Entity, Vec<Entity>),
    > = HashMap::new();
    poses.copies.clear();
    poses.masters.clear();
    poses.evaluated_rigs = 0;
    poses.shared_rigs = 0;
    for rig in &rigs {
        let Ok(player) = players.get(rig.player) else {
            continue;
        };
        if !rig.visible && !rig.dead {
            for node in &rig.pose_nodes {
                if let Ok(mut by) = targets.get_mut(*node) {
                    by.0 = Entity::PLACEHOLDER;
                }
            }
            continue;
        }
        let mut phases: Vec<_> = player
            .playing_animations()
            .map(|(node, active)| {
                (
                    node.index(),
                    (active.seek_time() * 30.).round() as i32,
                    (active.weight() * 32.).round() as i32,
                )
            })
            .collect();
        phases.sort_unstable();
        let key = (rig.clips.graph.id(), phases);
        if let Some((master, source)) = groups.get(&key) {
            poses.masters.insert(rig.player, *master);
            poses.shared_rigs += 1;
            for (node, master) in rig.pose_nodes.iter().zip(source) {
                if let Ok(mut by) = targets.get_mut(*node) {
                    by.0 = Entity::PLACEHOLDER;
                }
                poses.copies.push((*node, *master));
            }
        } else {
            poses.evaluated_rigs += 1;
            for node in &rig.pose_nodes {
                if let Ok(mut by) = targets.get_mut(*node) {
                    by.0 = rig.player;
                }
            }
            poses.masters.insert(rig.player, rig.player);
            groups.insert(key, (rig.player, rig.pose_nodes.clone()));
        }
    }
}
/// Run after Bevy evaluates the master poses and before global transforms propagate.
pub fn copy_crowd_poses(poses: Res<SharedPoses>, mut transforms: Query<&mut Transform>) {
    for (target, source) in &poses.copies {
        let Ok(value) = transforms.get(*source).copied() else {
            continue;
        };
        if let Ok(mut transform) = transforms.get_mut(*target)
            && *transform != value
        {
            *transform = value;
        }
    }
}

#[cfg(test)]
mod crowd_tests {
    use super::*;
    #[test]
    fn equal_phases_share_evaluation_and_copy_local_pose_without_copying_world_position() {
        let mut app = App::new();
        app.init_resource::<SharedPoses>()
            .add_systems(Update, (group_crowd_poses, copy_crowd_poses).chain());
        let graph = Handle::<AnimationGraph>::default();
        let mut nodes = Vec::new();
        for x in [1., 10.] {
            let player = app
                .world_mut()
                .spawn((AnimationPlayer::default(), Transform::from_xyz(x, 0., 0.)))
                .id();
            let node = app
                .world_mut()
                .spawn((
                    Transform::from_xyz(x, 1., 0.),
                    AnimatedBy(player),
                    ChildOf(player),
                ))
                .id();
            nodes.push((player, node));
            app.world_mut().spawn(UnitAnimation {
                player,
                pose_nodes: vec![node],
                bind_pose: vec![Transform::default()],
                clips: ClipSet {
                    graph: graph.clone(),
                    clips: HashMap::new(),
                },
                mapping: ModelAnimations::default(),
                current: None,
                distance_loops: 0.,
                previous: Vec2::ZERO,
                shot_left: 0.,
                dead: false,
                screen_height: 1.,
                quality: Quality::High,
                visible: true,
                yaw_offset: 0.,
                base_yaw: 0.,
                attachments: Vec::new(),
                action: RigAction::Idle,
                phase: 0.,
                pending_time: 0.,
            });
        }
        app.update();
        let poses = app.world().resource::<SharedPoses>();
        assert_eq!((poses.evaluated_rigs, poses.shared_rigs), (1, 1));
        assert_eq!(
            app.world().get::<Transform>(nodes[0].1),
            app.world().get::<Transform>(nodes[1].1)
        );
        assert_eq!(
            app.world()
                .get::<Transform>(nodes[1].0)
                .unwrap()
                .translation
                .x,
            10.
        );
    }
}

#[cfg(test)]
mod effect_freshness_tests {
    use super::*;
    use crate::replica::{Replica, VisualEvent};
    use turts_net_protocol::{Effect, UnitId};
    #[test]
    fn fx8_stale_events_do_not_start_and_a_new_snapshot_resets_the_cursor() {
        let mut replica = Replica::new(20);
        replica.last_applied_tick = Some(20);
        replica.visual_events.push_back(VisualEvent {
            sequence: 50,
            tick: 1,
            effect: Effect::Fired {
                reduced: false,
                unit: UnitId(1),
                target: UnitId(2),
                weapon: 0,
            },
        });
        let mut app = App::new();
        app.insert_resource(ReplicaState {
            replica: Some(replica),
            ..Default::default()
        })
        .init_resource::<VisualEvents>()
        .add_systems(Update, collect_events);
        app.update();
        assert!(app.world().resource::<VisualEvents>().raw.is_empty());
        {
            let mut state = app.world_mut().resource_mut::<ReplicaState>();
            let replica = state.replica.as_mut().unwrap();
            replica.snapshot_tick = Some(20);
            replica.last_applied_tick = Some(21);
            replica.visual_events.clear();
            replica.visual_events.push_back(VisualEvent {
                sequence: 1,
                tick: 21,
                effect: Effect::Fired {
                    reduced: false,
                    unit: UnitId(1),
                    target: UnitId(2),
                    weapon: 0,
                },
            });
        }
        app.update();
        assert!(app.world().resource::<VisualEvents>().fired.contains(&1));
        app.update();
        assert!(app.world().resource::<VisualEvents>().raw.is_empty());
    }
    #[test]
    fn fx8_freshness_uses_the_presentation_tick() {
        let mut replica = Replica::new(20);
        replica.last_applied_tick = Some(20);
        replica.visual_events.push_back(VisualEvent {
            sequence: 1,
            tick: 9,
            effect: Effect::Fired {
                reduced: false,
                unit: UnitId(1),
                target: UnitId(2),
                weapon: 0,
            },
        });
        let mut app = App::new();
        app.insert_resource(ReplicaState {
            replica: Some(replica),
            ..Default::default()
        })
        .insert_resource(Presented {
            t: 12.,
            latest_tick: 20,
            ..Default::default()
        })
        .init_resource::<VisualEvents>()
        .add_systems(Update, collect_events);
        app.update();
        assert!(app.world().resource::<VisualEvents>().fired.contains(&1));
    }
}
