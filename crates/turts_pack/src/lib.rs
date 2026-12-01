//! Package tooling: the only public path from a package archive into a simulation world.

use std::path::Path;

use bevy_ecs::world::World;
use turts_mod_api::{ModError, PackageKind, SourceDef};
use turts_mod_runtime::archive::{MANIFEST_PATH, PackageArchive};
use turts_mod_runtime::pack::pack_dir;
use turts_mod_runtime::visuals::visuals_by_content;
use turts_sim::{
    DEFAULT_TICK_HZ, SimClock, headless_app, install_package, stage_package_with_terrain,
};

/// Validate the complete portable catalog and map, then install them atomically.
pub fn load_package(world: &mut World, archive: &PackageArchive) -> Result<(), ModError> {
    load_package_with_terrain_seed(world, archive, None)
}

/// Host-only generation input. The archive never stores this seed or the selected strata.
pub fn load_package_with_terrain_seed(
    world: &mut World,
    archive: &PackageArchive,
    seed: Option<turts_sim::terrain::PrivateTerrainSeed>,
) -> Result<(), ModError> {
    load_package_with_options(world, archive, None, seed)
}

/// Load the package for the lobby choices `options` (API 0.2.27, G1). `None` gives every slot the
/// default choice of each option. The start sets that the choices pick join the map before the one
/// staging step, so every check of a placement applies to them too.
pub fn load_package_with_options(
    world: &mut World,
    archive: &PackageArchive,
    options: Option<&turts_mod_api::SlotOptions>,
    seed: Option<turts_sim::terrain::PrivateTerrainSeed>,
) -> Result<(), ModError> {
    turts_mod_runtime::resolve::resolve(&archive.manifest, &[])?;
    let catalog = archive.content()?;
    let maps = archive.maps()?;
    let [(file, map)] = maps.as_slice() else {
        return Err(ModError::new(
            &archive.manifest.id,
            "exports.maps",
            format!("a package exports exactly one map, found {}", maps.len()),
        )
        .with_file(MANIFEST_PATH));
    };
    let tick_hz = world
        .get_resource::<SimClock>()
        .map_or(DEFAULT_TICK_HZ, |clock| clock.tick_hz);
    let origin = turts_mod_api::PackageId(archive.manifest.id.clone());
    let matches = archive.match_defs()?;
    let resolved_map;
    let mut chosen = None;
    let map = match matches.first() {
        Some((_, definition))
            if !definition.options.is_empty() || !definition.start_sets.is_empty() =>
        {
            let slots = options.cloned().unwrap_or_else(|| {
                turts_mod_api::SlotOptions::defaults(definition, turts_mod_api::SLOT_COUNT)
            });
            resolved_map = definition.resolve_map(map, &slots);
            chosen = Some(turts_sim::MatchOptions::new(definition, slots));
            &resolved_map
        }
        _ => map,
    };
    turts_mod_runtime::terrain::validate_terrain_catalog(&origin, &catalog)?;
    let terrain = turts_mod_runtime::terrain::validate_terrain_map(&origin, file, map, &catalog)?;
    // Start orders (design 6.5, rows M3 and U8): a placed unit with no `start_order` of its own
    // gets the `spawn_order` of its type. A produced unit gets it at its spawn tick.
    let spawn_orders = spawn_orders(archive, &origin)?;
    let mut staged_map = map.clone();
    for placement in &mut staged_map.placements {
        if placement.start_order.is_none()
            && let Some(order) = turts_mod_api::ContentId::parse(&placement.unit)
                .ok()
                .and_then(|unit| spawn_orders.get(&unit))
        {
            placement.start_order = Some(turts_mod_api::StartOrder {
                order: order.to_string(),
                target: turts_mod_api::StartTarget::NearestNode,
                ground_rally: turts_mod_api::GroundRally::Ignore,
            });
        }
    }
    let staged = stage_package_with_terrain(
        world,
        catalog,
        SourceDef {
            file: file.clone(),
            value: staged_map,
        },
        tick_hz,
        turts_mod_api::ContentId {
            package: turts_mod_api::PackageId(archive.manifest.id.clone()),
            local: map.id.clone(),
        },
        terrain,
        seed,
    )?;
    let construction_limit = matches
        .first()
        .and_then(|(_, definition)| definition.open_sites_per_slot);
    let victory_rule = matches
        .first()
        .and_then(|(_, definition)| definition.victory.as_ref());
    let scripted = victory_rule.is_some_and(|victory| victory.is_scripted());
    let match_rules = victory_rule
        .map(|victory| {
            // `LastTeamStanding` and `Scripted` both carry the built-in defeat list. A `Scripted`
            // rule also lets the script decide outcomes; an empty list has no built-in end
            // (`turts_sim::outcome::install_scripted_rule`).
            let key_groups = victory
                .defeat()
                .iter()
                .filter_map(|clause| match clause {
                    turts_mod_api::DefeatClause::KeyUnitsLost { units } => Some(
                        units
                            .iter()
                            .map(|id| {
                                turts_mod_api::ContentId::parse(id).map_err(|message| {
                                    ModError::new(&archive.manifest.id, "victory", message)
                                })
                            })
                            .collect(),
                    ),
                    turts_mod_api::DefeatClause::DisconnectedFor { .. } => None,
                })
                .collect::<Result<Vec<Vec<_>>, ModError>>()?;
            // The validator allows the clause at most once (`DisconnectedFor` secs above 0).
            let disconnected_for = victory.defeat().iter().find_map(|clause| match clause {
                turts_mod_api::DefeatClause::DisconnectedFor { secs } => Some(*secs),
                turts_mod_api::DefeatClause::KeyUnitsLost { .. } => None,
            });
            Ok::<_, ModError>((key_groups, disconnected_for))
        })
        .transpose()?;
    install_package(world, staged);
    world.insert_resource(chosen.unwrap_or_default());
    world.insert_resource(turts_sim::NeutralRules::new(
        matches
            .first()
            .map_or(&Default::default(), |(_, definition)| &definition.neutral),
    ));
    turts_sim::install_spawn_orders(world, spawn_orders);
    if let Some(limit) = construction_limit {
        world.insert_resource(turts_sim::economy::construction::ConstructionLimit(limit));
    }
    if let Some((key_groups, disconnected_for)) = match_rules {
        // API 0.2.36: the stalemate rule. The validator has checked the numbers and the reason key.
        if let Some(draw) = matches
            .first()
            .and_then(|(_, definition)| definition.stalemate_draw.as_ref())
        {
            let invalid = |field: &str, message: String| {
                ModError::new(
                    &archive.manifest.id,
                    &format!("stalemate_draw.{field}"),
                    message,
                )
            };
            let ticks = |field: &str, secs: u32| {
                secs.checked_mul(u32::from(tick_hz))
                    .ok_or_else(|| invalid(field, "too many ticks".into()))
            };
            let reason = turts_mod_api::ReasonKey::new(&draw.reason).ok_or_else(|| {
                invalid("reason", format!("`{}` is not a reason key", draw.reason))
            })?;
            world.insert_resource(turts_sim::outcome::Stalemate::new(
                ticks("no_damage_secs", draw.no_damage_secs)?,
                ticks("warn_secs", draw.warn_secs)?,
                reason,
                draw.warning.clone(),
            ));
        }
        if let Some(secs) = disconnected_for {
            world.insert_resource(turts_sim::outcome::DisconnectedForSecs(secs));
        }
        if scripted {
            turts_sim::outcome::install_scripted_rule(world, key_groups);
        } else {
            let participants = (0..turts_mod_api::SLOT_COUNT).collect();
            world.insert_resource(turts_sim::outcome::MatchOutcomes {
                slots: vec![None; usize::from(turts_mod_api::SLOT_COUNT)],
                end_tick: None,
            });
            world.insert_resource(turts_sim::outcome::MatchRules {
                key_groups,
                participants,
            });
        }
        turts_sim::initialize_completed_world(world);
    }
    Ok(())
}

/// The `spawn_order` of each unit type of the package: unit type, then the id of its order.
fn spawn_orders(
    archive: &PackageArchive,
    origin: &turts_mod_api::PackageId,
) -> Result<std::collections::BTreeMap<turts_mod_api::ContentId, turts_mod_api::ContentId>, ModError>
{
    let mut found = std::collections::BTreeMap::new();
    for (file, unit) in archive.units()? {
        let Some(start) = unit.spawn_order else {
            continue;
        };
        let order = turts_sim::qualified_order(&start.order, origin).map_err(|message| {
            ModError::new(&archive.manifest.id, "spawn_order.order", message).with_file(&file)
        })?;
        found.insert(turts_mod_api::ContentId::new(origin, &unit.id), order);
    }
    Ok(found)
}

/// Load the package once for each legal combination of lobby choices (API 0.2.27, G1): a start set
/// that overlaps a placement of the map, or a slot with no start at all, is an error of the
/// package, not a surprise in the lobby. The message names the combination.
fn check_option_combinations(archive: &PackageArchive) -> Result<(), ModError> {
    let matches = archive.match_defs()?;
    let Some((_, definition)) = matches.first() else {
        return Ok(());
    };
    if definition.options.is_empty() {
        return Ok(());
    }
    for slots in definition.all_slot_options(turts_mod_api::SLOT_COUNT) {
        let mut app = headless_app(DEFAULT_TICK_HZ);
        load_package_with_options(
            app.world_mut(),
            archive,
            Some(&slots),
            Some(turts_sim::terrain::PrivateTerrainSeed::new(0)),
        )
        .map_err(|mut error| {
            let combination = (0..turts_mod_api::SLOT_COUNT)
                .map(|slot| {
                    let picks = definition
                        .options
                        .iter()
                        .map(|option| {
                            let key = definition
                                .choice_key(&slots, slot, &option.key)
                                .unwrap_or("?");
                            format!("{}={key}", option.key)
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("slot {slot}: {picks}")
                })
                .collect::<Vec<_>>()
                .join("; ");
            error.message = format!("{} (for the choices {combination})", error.message);
            error
        })?;
    }
    Ok(())
}

/// Refuse a bot profile whose controller factory the host does not register. The server
/// builds its registry from the stock factories (`turts_server/src/bots/mod.rs`); the same
/// registry gives the known names here, so the packer and the host cannot disagree.
fn check_bot_factories(archive: &PackageArchive) -> Result<(), ModError> {
    let mut registry = turts_bot::ControllerRegistry::new();
    turts_bot::controllers::register_stock(&mut registry)
        .expect("the stock factories register once into an empty registry");
    let known: Vec<String> = registry.ids().map(ToString::to_string).collect();
    turts_mod_runtime::bots::check_factories(&archive.id(), &archive.bots()?, &known)
}

/// Check the package on the server path and client visual path, then the authoring checks:
/// the HUD colours and `Format` texts, and the bot controller factories.
pub fn check_package(archive: &PackageArchive) -> Result<(), ModError> {
    match archive.manifest.kind {
        PackageKind::Game => {
            let mut app = headless_app(DEFAULT_TICK_HZ);
            // Validate authoring with a disposable realization. Neither the seed
            // nor generated columns enter the returned public archive bytes.
            load_package_with_terrain_seed(
                app.world_mut(),
                archive,
                Some(turts_sim::terrain::PrivateTerrainSeed::new(0)),
            )?;
            check_option_combinations(archive)?;
            visuals_by_content(std::slice::from_ref(archive))?;
        }
        PackageKind::Library => {
            archive.content()?;
            visuals_by_content(std::slice::from_ref(archive))?;
        }
    }
    turts_mod_runtime::authoring::check_hud(archive)?;
    check_scripts(archive)?;
    check_bot_factories(archive)
}

/// Compile the script files of the package and check that `init` and `on_events` exist (API
/// 0.2.19). A problem is a `ModError` with the file, and the line in the message. Native only: the
/// wasm32 build has no Rune and no server, so it checks no script.
#[cfg(not(target_family = "wasm"))]
fn check_scripts(archive: &PackageArchive) -> Result<(), ModError> {
    let files = archive.scripts()?;
    if files.is_empty() {
        return Ok(());
    }
    let sources: Vec<turts_script::SourceFile> = files
        .into_iter()
        .map(|(path, text)| turts_script::SourceFile { path, text })
        .collect();
    turts_script::check_sources(&sources).map_err(|error| {
        let prefix = match error.kind {
            turts_script::ScriptErrorKind::Syntax => "syntax error: ",
            _ => "",
        };
        let message = match error.line {
            Some(line) => format!("{prefix}{} at line {line}", error.message),
            None => format!("{prefix}{}", error.message),
        };
        // A script that is missing an entry point is a problem of the list, not of one file.
        let file = error.file.as_deref().unwrap_or(MANIFEST_PATH);
        ModError::new(&archive.manifest.id, "exports.scripts", message).with_file(file)
    })
}

#[cfg(target_family = "wasm")]
fn check_scripts(_archive: &PackageArchive) -> Result<(), ModError> {
    Ok(())
}

/// Pack and validate a package before returning archive bytes.
pub fn pack_checked(dir: &Path) -> Result<Vec<u8>, ModError> {
    let bytes = pack_dir(dir)?;
    check_package(&PackageArchive::parse(&bytes)?)?;
    Ok(bytes)
}
