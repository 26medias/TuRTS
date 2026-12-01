//! The owner marker (API 0.2.30, `world.owner_marker`): a ring or a disc on the ground under every
//! unit that has an owner, in the colour of its slot. The models of a package carry no team part,
//! so this is how a player tells the sides apart at a glance. Industry practice: StarCraft II and
//! Age of Empires IV tint a team-colour mask; Warcraft III, Command and Conquer and Total War: Warhammer
//! mark the ground under a unit or a building with the colour of its owner when the art has no mask.
//!
//! The marker only reads the permitted state (`Presented`, the owner of each unit in the replica); it
//! never changes the game. A unit that is not presented (fog) has no marker.

use super::*;
use crate::replica::Replica;

/// The vertical gap above the ground, in metres. The selection ring is at 0.025 and above it.
const MARKER_LIFT: f32 = 0.015;

/// The radius of the marker of each model unit: the larger half side of the model after its scale
/// and turn, times `size`. Content ids without a model have no marker.
pub(super) fn marker_radii(
    presentation: &crate::acquire::PresentationContent,
    size: f32,
) -> HashMap<String, f32> {
    presentation
        .model_visuals
        .iter()
        .filter_map(|(content, model)| {
            let (min, max) = presentation.model_bounds.get(&model.asset)?;
            let turts_mod_api::Shape::Cuboid { x, y, .. } =
                crate::acquire::model_pick_shape(model, min, max)
            else {
                return None;
            };
            Some((content.clone(), x.max(y) / 2.0 * size))
        })
        .collect()
}

/// The shared meshes and the per-slot materials of the marker.
pub(super) fn create_assets(
    style: turts_mod_api::OwnerMarkerStyle,
    palette: &[Handle<StandardMaterial>],
    materials: &mut Assets<StandardMaterial>,
    meshes: &mut Assets<Mesh>,
) -> (Handle<Mesh>, Vec<Handle<StandardMaterial>>) {
    let mesh = match style.shape {
        turts_mod_api::OwnerMarkerShape::Disc => Circle::new(1.0).mesh().resolution(48).build(),
        turts_mod_api::OwnerMarkerShape::Ring => {
            let inner = (1.0 - style.thickness).clamp(0.0, 0.98);
            Annulus::new(inner, 1.0).mesh().resolution(48).build()
        }
    };
    let opacity = style.opacity.clamp(0.0, 1.0);
    let colours: Vec<Color> = palette
        .iter()
        .map(|handle| {
            materials
                .get(handle)
                .map_or(Color::WHITE, |material| material.base_color)
        })
        .collect();
    let slots = colours
        .into_iter()
        .map(|colour| {
            materials.add(StandardMaterial {
                base_color: colour.with_alpha(opacity),
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                cull_mode: None,
                ..default()
            })
        })
        .collect();
    (meshes.add(mesh), slots)
}

/// Write the marker of every presented unit that has an owner and a model into `desired`.
pub(super) fn draw_owner_markers(
    desired: &mut DesiredVisuals,
    presented: &Presented,
    replica: &Replica,
    assets: &VisualAssets,
    generation: u64,
) {
    let Some(mesh) = assets.owner_mesh.as_ref() else {
        return;
    };
    for unit in &presented.units {
        let Some(radius) = assets.owner_radii.get(&unit.content_id) else {
            continue;
        };
        let Some(replica_unit) = replica.units.get(&unit.unit_id) else {
            continue;
        };
        // The materials follow the palette: the slot colours, then the neutral colour (a unit of
        // the neutral owner, 255, takes the last one and never a slot colour).
        let last = assets.owner_materials.len().saturating_sub(1);
        let slot = crate::palette::owner_palette_index(
            replica_unit.owner_slot,
            assets.owner_materials.len(),
        )
        .min(last);
        let Some(material) = assets.owner_materials.get(slot).cloned() else {
            continue;
        };
        let height = crate::terrain::render::live_height_at(
            replica.terrain.as_ref(),
            unit.unit_id,
            unit.pos.x,
            unit.pos.y,
        )
        .unwrap_or(0.);
        desired.insert(
            VisualId {
                kind: VisualKind::OwnerMarker,
                unit: unit.unit_id,
                ordinal: 0,
                generation,
                identity: 0,
            },
            (
                mesh.clone(),
                VisualMaterial::Standard(material),
                Transform {
                    translation: world_to_scene(unit.pos) + Vec3::Y * (height + MARKER_LIFT),
                    rotation: Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
                    scale: Vec3::splat(*radius),
                },
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{present::PresentedUnit, replica::UnitReplica};
    use std::collections::VecDeque;
    use turts_net_protocol::Pos;

    fn fixture() -> (Presented, Replica, VisualAssets) {
        let mut replica = Replica::new(20);
        for (id, slot) in [(1, 0), (2, 1), (3, 1)] {
            replica.units.insert(
                id,
                UnitReplica {
                    content_id: "t:tank".into(),
                    owner_slot: slot,
                    facing: None,
                    samples: VecDeque::from([(1, Pos { x: 0.0, y: 0.0 })]),
                },
            );
        }
        let shown = |unit_id, content: &str| PresentedUnit {
            unit_id,
            content_id: content.into(),
            pos: Pos {
                x: 4.0 * unit_id as f32,
                y: 2.0,
            },
            lo_tick: 1,
            hi_tick: 1,
            fraction: 0.0,
        };
        let presented = Presented {
            units: vec![shown(1, "t:tank"), shown(2, "t:tank"), shown(3, "t:shape")],
            ..Default::default()
        };
        let mut assets = VisualAssets::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let palette = vec![
            materials.add(unlit(Color::srgb(0.0, 0.0, 1.0))),
            materials.add(unlit(Color::srgb(1.0, 0.0, 0.0))),
        ];
        let style = turts_mod_api::OwnerMarkerStyle {
            shape: turts_mod_api::OwnerMarkerShape::Ring,
            size: 1.0,
            opacity: 0.5,
            thickness: 0.2,
        };
        let (mesh, slots) = create_assets(style, &palette, &mut materials, &mut meshes);
        assets.owner_mesh = Some(mesh);
        assets.owner_materials = slots;
        assets.owner_radii = HashMap::from([("t:tank".to_string(), 3.0)]);
        (presented, replica, assets)
    }

    /// Red when a model unit gets no marker, when the marker takes the colour of the wrong slot,
    /// or when a unit without a model (`t:shape`) gets one.
    #[test]
    fn each_owned_model_unit_gets_a_marker_in_its_slot_colour_on_the_ground() {
        let (presented, replica, assets) = fixture();
        let mut desired = DesiredVisuals::new();
        draw_owner_markers(&mut desired, &presented, &replica, &assets, 1);
        assert_eq!(desired.len(), 2, "unit 3 has no model");
        let id = |unit| VisualId {
            kind: VisualKind::OwnerMarker,
            unit,
            ordinal: 0,
            generation: 1,
            identity: 0,
        };
        let (_, own, transform) = &desired[&id(1)];
        let (_, other, _) = &desired[&id(2)];
        let (VisualMaterial::Standard(own), VisualMaterial::Standard(other)) = (own, other) else {
            panic!("the marker uses a standard material");
        };
        assert_eq!(own, &assets.owner_materials[0]);
        assert_eq!(other, &assets.owner_materials[1]);
        assert_ne!(own, other, "two slots, two colours");
        assert_eq!(transform.scale, Vec3::splat(3.0));
        assert!((transform.translation.y - MARKER_LIFT).abs() < 1e-6);
        assert_eq!(transform.translation.x, 4.0);
    }

    /// Red when a neutral unit (owner 255) gets the marker of a slot, or gets none. The palette is the
    /// two slot colours and the neutral colour, as the client builds it.
    #[test]
    fn a_neutral_unit_gets_the_neutral_colour_and_never_a_slot_colour() {
        let mut replica = Replica::new(20);
        for (id, owner) in [(1, 0), (2, 1), (3, turts_mod_api::NEUTRAL_OWNER)] {
            replica.units.insert(
                id,
                UnitReplica {
                    content_id: "t:tank".into(),
                    owner_slot: owner,
                    facing: None,
                    samples: VecDeque::from([(1, Pos { x: 0.0, y: 0.0 })]),
                },
            );
        }
        let presented = Presented {
            units: (1..=3)
                .map(|unit_id| PresentedUnit {
                    unit_id,
                    content_id: "t:tank".into(),
                    pos: Pos { x: 4.0, y: 2.0 },
                    lo_tick: 1,
                    hi_tick: 1,
                    fraction: 0.0,
                })
                .collect(),
            ..Default::default()
        };
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let palette: Vec<_> = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.6, 0.6, 0.6]]
            .into_iter()
            .map(|[r, g, b]| materials.add(unlit(Color::srgb(r, g, b))))
            .collect();
        let style = turts_mod_api::OwnerMarkerStyle {
            shape: turts_mod_api::OwnerMarkerShape::Ring,
            size: 1.0,
            opacity: 0.5,
            thickness: 0.2,
        };
        let (mesh, slots) = create_assets(style, &palette, &mut materials, &mut meshes);
        let assets = VisualAssets {
            owner_mesh: Some(mesh),
            owner_materials: slots,
            owner_radii: HashMap::from([("t:tank".to_string(), 3.0)]),
            ..Default::default()
        };
        let mut desired = DesiredVisuals::new();
        draw_owner_markers(&mut desired, &presented, &replica, &assets, 1);
        let material_of = |unit| {
            let id = VisualId {
                kind: VisualKind::OwnerMarker,
                unit,
                ordinal: 0,
                generation: 1,
                identity: 0,
            };
            match &desired[&id].1 {
                VisualMaterial::Standard(handle) => handle.clone(),
                _ => panic!("the marker uses a standard material"),
            }
        };
        assert_eq!(
            material_of(3),
            assets.owner_materials[2],
            "the neutral colour"
        );
        assert_ne!(material_of(3), material_of(1), "not the colour of slot 0");
        assert_ne!(material_of(3), material_of(2), "not the colour of slot 1");
    }

    /// Red when the marker keeps the old colour after the owner of a unit changes (a convert or a
    /// change of owner): the replica changes the owner of the same unit id in place, and the marker
    /// reads it in each frame. The model of the unit, with the weapons fixed to its bones, is the
    /// same entity and does not depend on the owner.
    #[test]
    fn the_marker_follows_a_change_of_owner() {
        let (presented, mut replica, assets) = fixture();
        let colour_of = |replica: &Replica| {
            let mut desired = DesiredVisuals::new();
            draw_owner_markers(&mut desired, &presented, replica, &assets, 1);
            let id = VisualId {
                kind: VisualKind::OwnerMarker,
                unit: 1,
                ordinal: 0,
                generation: 1,
                identity: 0,
            };
            match &desired[&id].1 {
                VisualMaterial::Standard(handle) => handle.clone(),
                _ => panic!("the marker uses a standard material"),
            }
        };
        assert_eq!(colour_of(&replica), assets.owner_materials[0]);
        replica.units.get_mut(&1).unwrap().owner_slot = 1;
        assert_eq!(colour_of(&replica), assets.owner_materials[1]);
    }

    /// Red when the marker colour is not the slot colour with the opacity of the style.
    #[test]
    fn the_marker_material_has_the_slot_colour_and_the_style_opacity() {
        let mut materials = Assets::<StandardMaterial>::default();
        let mut meshes = Assets::<Mesh>::default();
        let palette = vec![materials.add(unlit(Color::srgb(0.0, 1.0, 0.0)))];
        let style = turts_mod_api::OwnerMarkerStyle {
            shape: turts_mod_api::OwnerMarkerShape::Disc,
            size: 1.0,
            opacity: 0.25,
            thickness: 0.2,
        };
        let (_, slots) = create_assets(style, &palette, &mut materials, &mut meshes);
        let material = materials.get(&slots[0]).unwrap();
        assert_eq!(
            material.base_color,
            Color::srgb(0.0, 1.0, 0.0).with_alpha(0.25)
        );
        assert_eq!(material.alpha_mode, AlphaMode::Blend);
    }
}
