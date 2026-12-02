//! Client visual validation and shape lookup.

use std::collections::{BTreeMap, HashMap};

use turts_mod_api::{
    BeltLookDef, Footprint, ModError, ResourceKind, Shape, VisualDef, VisualTarget,
};

use crate::archive::{MANIFEST_PATH, PackageArchive};

/// Shape for every authored unit and node in the supplied archives.
///
/// A unit and a node have exactly one visual. An item (a resource of `kind: Item`) has at most one
/// (API 0.2.39); its visual is checked here, and its shape is not in the result. The `belt` block of
/// a visual (API 0.2.40) is checked here too.
pub fn visuals_by_content(archives: &[PackageArchive]) -> Result<HashMap<String, Shape>, ModError> {
    let mut defined: BTreeMap<String, (String, &'static str)> = BTreeMap::new();
    let mut resources: BTreeMap<String, &'static str> = BTreeMap::new();
    // The pitch of each belt unit: two times the radius of its footprint.
    let mut belt_pitch: BTreeMap<String, f32> = BTreeMap::new();
    for archive in archives {
        let package = archive.id();
        let catalog = archive.content_for_catalog()?;
        for (id, unit) in &catalog.units {
            defined.insert(id.to_string(), (package.0.clone(), "unit"));
            if unit.conveyor.is_some() {
                let Footprint::Circle { radius } = unit.footprint;
                belt_pitch.insert(id.to_string(), 2.0 * radius);
            }
        }
        for id in catalog.nodes.keys() {
            defined.insert(id.to_string(), (package.0.clone(), "node"));
        }
        for (id, resource) in &catalog.resources {
            let kind = match resource.kind {
                ResourceKind::Balance => "Balance",
                ResourceKind::Item => "Item",
                ResourceKind::Supply { .. } => "Supply",
            };
            resources.insert(id.to_string(), kind);
        }
    }
    let mut found: HashMap<String, (String, Shape)> = HashMap::new();
    let mut item_files: BTreeMap<String, String> = BTreeMap::new();
    for archive in archives {
        let package = archive.manifest.id.as_str();
        for (file, visual) in archive.visuals()? {
            let error = |field: &str, message: String| {
                ModError::new(package, field, message).with_file(&file)
            };
            let second = |target: &str, first: &str| {
                error(
                    "target",
                    format!(
                        "target `{target}` already has a visual in `{first}`; a target has exactly one"
                    ),
                )
            };
            let (target, expected_kind) = match &visual.target {
                VisualTarget::Unit(target) => (target.clone(), "unit"),
                VisualTarget::Node(target) => (target.clone(), "node"),
                VisualTarget::Resource(target) => {
                    check_item_visual(&resources, &visual, target)
                        .map_err(|(field, message)| error(field, message))?;
                    if let Some(first) = item_files.get(target) {
                        return Err(second(target, first));
                    }
                    item_files.insert(target.clone(), file);
                    continue;
                }
            };
            if !defined.contains_key(&target) {
                let allowed = defined
                    .iter()
                    .filter(|(_, (_, kind))| *kind == expected_kind)
                    .map(|(id, _)| id.clone())
                    .collect::<Vec<_>>();
                let error = error(
                    "target",
                    format!(
                        "visual target `{target}` is not defined as a {expected_kind} by the archives"
                    ),
                );
                return Err(if allowed.len() <= 20 {
                    error.with_allowed(allowed)
                } else {
                    error
                });
            }
            if defined[&target].1 != expected_kind {
                return Err(error(
                    "target",
                    format!(
                        "visual target `{target}` is a {}, but this visual declares a {expected_kind}",
                        defined[&target].1
                    ),
                ));
            }
            if let Some(belt) = &visual.belt {
                check_belt_look(belt, &target, belt_pitch.get(&target).copied())
                    .map_err(|(field, message)| error(field, message))?;
            }
            if let Some((first, _)) = found.get(&target) {
                return Err(second(&target, first));
            }
            found.insert(target, (file, visual.shape));
        }
    }
    if let Some((target, (package, kind))) = defined.iter().find(|(id, _)| !found.contains_key(*id))
    {
        return Err(ModError::new(package, "exports.visuals", format!("{kind} `{target}` has no visual; add a file under visuals/ for it and list the file in exports.visuals")).with_file(MANIFEST_PATH));
    }
    for archive in archives {
        crate::models::validate_models(archive)?;
    }
    Ok(found
        .into_iter()
        .map(|(id, (_, shape))| (id, shape))
        .collect())
}

/// The most that `belt.carry_height` can be, in metres.
const MAX_CARRY_HEIGHT: f32 = 50.0;

/// API 0.2.40: the checks of the `belt` block of the visual of `target`. `pitch` is the pitch of the
/// belt, or `None` when the target is not a unit with `conveyor`. `Err` holds the field and the
/// message.
fn check_belt_look(
    belt: &BeltLookDef,
    target: &str,
    pitch: Option<f32>,
) -> Result<(), (&'static str, String)> {
    let Some(pitch) = pitch else {
        return Err((
            "belt",
            format!(
                "`belt` applies only to the visual of a unit with `conveyor`; `{target}` is not such a unit"
            ),
        ));
    };
    if let Some(height) = belt.carry_height
        && !(0.0..=MAX_CARRY_HEIGHT).contains(&height)
    {
        return Err((
            "belt.carry_height",
            format!("must be a number from 0 to {MAX_CARRY_HEIGHT}, got {height}"),
        ));
    }
    let Some(surface) = &belt.surface else {
        return Ok(());
    };
    if !(surface.width > 0.0 && surface.width <= pitch) {
        return Err((
            "belt.surface.width",
            format!(
                "must be above 0 and at most {pitch} (the pitch of the belt: two times the footprint radius), got {}",
                surface.width
            ),
        ));
    }
    for (field, colour) in [
        ("belt.surface.colour", &surface.colour),
        ("belt.surface.mark", &surface.mark),
    ] {
        if let Some(colour) = colour
            && !crate::models::hex_colour(colour)
        {
            return Err((field, format!("must be #RRGGBB, got `{colour}`")));
        }
    }
    Ok(())
}

/// API 0.2.39: the checks of the visual of an item. The target is a resource of `kind: Item`, and the
/// visual has only the fields that apply to an item. `Err` holds the field and the message.
fn check_item_visual(
    resources: &BTreeMap<String, &'static str>,
    visual: &VisualDef,
    target: &str,
) -> Result<(), (&'static str, String)> {
    match resources.get(target) {
        None => {
            return Err((
                "target",
                format!("visual target `{target}` is not defined as a resource by the archives"),
            ));
        }
        Some(&kind) if kind != "Item" => {
            return Err((
                "target",
                format!(
                    "visual target `{target}` is a resource of kind {kind}; only a resource of `kind: Item` has a visual"
                ),
            ));
        }
        Some(_) => {}
    }
    let model = visual.model.as_ref();
    let written = [
        ("effects", visual.effects.is_some()),
        ("work_prop", visual.work_prop.is_some()),
        ("site", visual.site.is_some()),
        ("wreck", visual.wreck.is_some()),
        ("belt", visual.belt.is_some()),
        ("model.lods", model.is_some_and(|m| !m.lods.is_empty())),
        (
            "model.animations",
            model.is_some_and(|m| m.animations.is_some()),
        ),
        (
            "model.team_material",
            model.is_some_and(|m| m.team_material.is_some()),
        ),
        (
            "model.turret_node",
            model.is_some_and(|m| m.turret_node.is_some()),
        ),
        (
            "model.muzzle_node",
            model.is_some_and(|m| m.muzzle_node.is_some()),
        ),
        (
            "model.attachments",
            model.is_some_and(|m| !m.attachments.is_empty()),
        ),
        (
            "model.turret_rate_deg",
            model.is_some_and(|m| m.turret_rate_deg.is_some()),
        ),
        (
            "model.turret_return_secs",
            model.is_some_and(|m| m.turret_return_secs.is_some()),
        ),
        ("model.spin", model.is_some_and(|m| !m.spin.is_empty())),
        (
            "model.slope_tilt",
            model.is_some_and(|m| m.slope_tilt.is_some()),
        ),
    ];
    match written.into_iter().find(|(_, written)| *written) {
        Some((field, _)) => Err((
            field,
            format!(
                "`{field}` does not apply to the visual of a resource; an item has `shape`, and `model` with `asset`, `scale`, `yaw_deg` and `lift`"
            ),
        )),
        None => Ok(()),
    }
}
