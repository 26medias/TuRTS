//! Health bars: the player-facing display mode, the visibility rule, and the bar geometry.

use super::materials::world_units_for_pixels;
use super::*;
use crate::{content::ClientContent, present::PresentedUnit, replica::Replica};
use turts_mod_api::StatKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthMode {
    Selected,
    DamagedOrSelected,
    Always,
}

/// Player-facing health-bar visibility. Task16 settings can write this resource directly.
#[derive(Resource, Debug, Clone, Copy)]
pub struct HealthDisplay(pub HealthMode);

impl Default for HealthDisplay {
    fn default() -> Self {
        Self(HealthMode::DamagedOrSelected)
    }
}

pub(super) fn health_bar_visible(mode: HealthMode, selected: bool, current: u64, max: u64) -> bool {
    match mode {
        HealthMode::Selected => selected,
        HealthMode::DamagedOrSelected => selected || current < max,
        HealthMode::Always => true,
    }
}

/// The width of a health bar in world units. With `world.health_bar.scale_to_footprint` (API 0.2.4,
/// row H12) the bar is as wide as the footprint of the unit; with it off, the width in pixels of
/// the style stays (`pixel_width`, already in world units). Age of Empires II and Warcraft III
/// make the bar of a building as wide as the building.
pub(super) fn health_bar_width(
    pixel_width: f32,
    scale_to_footprint: bool,
    footprint: &turts_mod_api::Footprint,
) -> f32 {
    match footprint {
        turts_mod_api::Footprint::Circle { radius } if scale_to_footprint && *radius > 0.0 => {
            2.0 * radius
        }
        turts_mod_api::Footprint::Circle { .. } => pixel_width,
    }
}

pub(super) fn health_fraction(current: u64, max: u64) -> Option<f32> {
    (max > 0).then(|| (current as f32 / max as f32).clamp(0.0, 1.0))
}

pub(super) fn update_health_fill_transform(
    transform: &mut Mut<'_, Transform>,
    fraction: f32,
) -> bool {
    // Read through `Deref` first; the first mutable field access below marks the Bevy component
    // changed, so it must only happen after the geometry comparison succeeds.
    if (transform.scale.x - fraction).abs() <= f32::EPSILON {
        return false;
    }
    transform.scale.x = fraction;
    transform.translation.x = -(1.0 - fraction) * 0.45;
    true
}

pub(super) fn sync_health_bars(
    input: HealthBarSync<'_>,
    desired: &mut HashMap<VisualId, (Handle<Mesh>, VisualMaterial, Transform)>,
    fractions: &mut HashMap<u32, f32>,
) {
    let HealthBarSync {
        healths,
        presented,
        catalog,
        selected,
        mode,
        assets,
        camera,
        camera_transform,
        generation,
        terrain,
        max_health,
    } = input;
    let (Some(mesh), Some(background), Some(fill)) =
        (&assets.bar, &assets.bar_background, &assets.bar_health)
    else {
        return;
    };
    for health in healths {
        let Some(unit) = presented.get(&health.unit.0) else {
            continue;
        };
        let Some(def) = ContentId::parse(&unit.content_id)
            .ok()
            .and_then(|id| catalog.units.get(&id))
        else {
            continue;
        };
        let Some(max) = def.health.map(|health| health.max).filter(|max| *max > 0) else {
            continue;
        };
        let max = max_health
            .get(&health.unit.0)
            .copied()
            .unwrap_or_else(|| max.max(health.current));
        let is_selected = selected.contains(&health.unit.0);
        if !health_bar_visible(mode, is_selected, health.current, max) {
            continue;
        }
        let position = world_to_scene(unit.pos)
            + Vec3::Y
                * (2.2
                    + crate::terrain::render::live_height(terrain, unit.unit_id).unwrap_or(0.)
                    + def
                        .movement
                        .as_ref()
                        .map_or(0.0, |movement| movement.layer.height()));
        let mut size =
            world_units_for_pixels(camera, camera_transform, position, assets.health_bar_size);
        size.x = health_bar_width(size.x, assets.health_bar_scale_to_footprint, &def.footprint);
        let id = VisualId {
            kind: VisualKind::HealthBackground,
            unit: health.unit.0,
            ordinal: 0,
            generation,
            identity: 0,
        };
        desired.insert(
            id,
            (
                mesh.clone(),
                background.clone().into(),
                Transform {
                    translation: position,
                    scale: Vec3::new(size.x, size.y, 0.1),
                    ..default()
                },
            ),
        );
        let Some(fraction) = health_fraction(health.current, max) else {
            continue;
        };
        let _ = fill;
        fractions.insert(health.unit.0, fraction);
    }
}

/// Collect the health-bar visuals of the replicated healths into `desired` and `health_fractions`.
#[allow(clippy::too_many_arguments)]
pub(super) fn collect_health_bars(
    replica: &Replica,
    presented_by_id: &HashMap<u32, &PresentedUnit>,
    content: &ClientContent,
    selected_ids: &HashSet<u32>,
    display: &HealthDisplay,
    assets: &VisualAssets,
    camera: &Camera,
    camera_transform: &GlobalTransform,
    visuals: &VisualState,
    desired: &mut DesiredVisuals,
    health_fractions: &mut HashMap<u32, f32>,
    combat: Option<&crate::fx::CombatPresentation>,
) {
    let mut healths = replica.healths.clone();
    let pending: Vec<_> = combat
        .into_iter()
        .flat_map(|combat| {
            combat
                .death_at
                .iter()
                .filter(|(_, at)| **at > combat.now)
                .filter_map(|(&id, _)| {
                    let actor = combat.actors.get(&id)?;
                    Some(crate::present::PresentedUnit {
                        unit_id: id,
                        content_id: actor.content.clone(),
                        pos: turts_net_protocol::Pos {
                            x: actor.position.x,
                            y: actor.position.z,
                        },
                        lo_tick: 0,
                        hi_tick: 0,
                        fraction: 0.,
                    })
                })
        })
        .collect();
    let mut retained = std::borrow::Cow::Borrowed(presented_by_id);
    for unit in &pending {
        retained.to_mut().insert(unit.unit_id, unit);
        if !healths.iter().any(|health| health.unit.0 == unit.unit_id)
            && let Some(value) =
                combat.and_then(|combat| combat.displayed_health.get(&unit.unit_id))
        {
            healths.push(turts_net_protocol::HealthRecord {
                unit: turts_net_protocol::UnitId(unit.unit_id),
                current: *value,
            });
        }
    }
    if let Some(combat) = combat {
        for health in &mut healths {
            if let Some(value) = combat.displayed_health.get(&health.unit.0) {
                health.current = *value;
            }
        }
    }
    // API 0.2.31: research changes the maximum health of the own units of a type.
    let max_health: HashMap<u32, u64> = replica
        .own_stats(&content.catalog)
        .map(|(slot, table)| {
            replica
                .units
                .iter()
                .filter(|(_, unit)| unit.owner_slot == slot)
                .filter_map(|(id, unit)| {
                    let def = ContentId::parse(&unit.content_id)
                        .ok()
                        .and_then(|id| content.catalog.units.get(&id))?;
                    let base = def.health?.max;
                    Some((
                        *id,
                        table.apply_u64(StatKind::MaxHealth, &unit.content_id, None, None, base),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    sync_health_bars(
        HealthBarSync {
            max_health: &max_health,
            healths: &healths,
            presented: &retained,
            catalog: &content.catalog,
            selected: selected_ids,
            mode: display.0,
            assets,
            camera,
            camera_transform,
            generation: visuals.generation,
            terrain: replica.terrain.as_ref(),
        },
        desired,
        health_fractions,
    );
}

/// Move each retained health-bar fill to the fraction of its unit.
pub(super) fn update_health_fills(
    fills: &mut Query<(Entity, &HealthFill, &mut Transform), Without<VisualId>>,
    health_fractions: &HashMap<u32, f32>,
) {
    for (_, fill, mut transform) in &mut *fills {
        if let Some(fraction) = health_fractions.get(&fill.0) {
            update_health_fill_transform(&mut transform, *fraction);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use turts_mod_api::Footprint;

    /// Red when `scale_to_footprint` is ignored (the bar keeps the width of the style), when it
    /// is applied with the flag off, or when a footprint of 0 gives a bar of no width.
    #[test]
    fn the_bar_is_as_wide_as_the_footprint_only_when_the_style_asks_for_it() {
        let castle = Footprint::Circle { radius: 2.5 };
        assert_eq!(health_bar_width(0.9, true, &castle), 5.0);
        assert_eq!(health_bar_width(0.9, false, &castle), 0.9);
        assert_eq!(
            health_bar_width(0.9, true, &Footprint::Circle { radius: 0.0 }),
            0.9
        );
    }
}
