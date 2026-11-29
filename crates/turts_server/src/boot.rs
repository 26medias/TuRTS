//! Boot: load the package, build the world.
//!
//! The server reads a package only through `turts_mod_runtime` and loads it only through
//! `turts_pack::load_package` (`UnitRegistry` and `load_map` inside). `turts-pack` runs the
//! same call, so a package that it packs is a package that boots. The server never reads the
//! visuals of a package.

use bevy::ecs::world::World;
use turts_mod_api::{ENGINE_API_VERSION, Lockfile, ModError, SLOT_COUNT, SlotOptions};
use turts_mod_runtime::archive::PackageArchive;
use turts_mod_runtime::hash::sha256_hex;
use turts_mod_runtime::lock::write_lockfile;
use turts_net_protocol::{Advertisement, NET_PROTOCOL_VERSION};

use crate::config::{HostConfig, SlotOptionRequest};
#[path = "terrain_seed.rs"]
mod terrain_seed;

/// The private terrain seed of this process (host only; see `terrain_seed.rs`).
#[derive(bevy::ecs::resource::Resource, Clone, Copy)]
#[allow(dead_code)] // read by `reload_with_options`, which only the server binary and its tests call
struct HostTerrainSeed(Option<turts_sim::terrain::PrivateTerrainSeed>);

/// Everything that the HTTP endpoints serve, built once at boot.
#[derive(Debug)]
pub struct Booted {
    pub archive: PackageArchive,
    /// The exact bytes of the archive. The package endpoint serves these bytes, so the hash
    /// in the lockfile matches what a client downloads.
    pub package_bytes: Vec<u8>,
    /// The advertisement as JSON.
    pub advertisement: Vec<u8>,
    /// The lockfile as JSON.
    pub lockfile: Vec<u8>,
    /// Hash of the lockfile bytes. Clients send it in `Hello`.
    pub lockfile_hash: String,
    /// The last part of the package URL.
    pub package_file_name: String,
}

/// Parse the archive, register its unit types, load its map, and build the lockfile and the
/// advertisement. An error in a file of the package carries that file in `ModError::file`.
// The server binary calls `boot_with_options`; the tests call this form (no choices requested).
#[allow(dead_code)]
pub fn boot(world: &mut World, cfg: &HostConfig, archive_bytes: &[u8]) -> Result<Booted, ModError> {
    boot_with_options(world, cfg, archive_bytes, &[])
}

/// The lobby choices that the package declares, for a list of requests (`--slot-option`). Every
/// slot and option that no request names keeps the default. `None` when the package declares no
/// option. A request for an unknown slot, option or choice, or one that breaks a `distinct` option,
/// is an error of the host operator.
pub fn resolve_slot_options(
    archive: &PackageArchive,
    requests: &[SlotOptionRequest],
) -> Result<Option<SlotOptions>, ModError> {
    let matches = archive.match_defs()?;
    let Some((file, definition)) = matches.first() else {
        return refuse_requests(archive, requests, "the package has no match file");
    };
    if definition.options.is_empty() {
        return refuse_requests(archive, requests, "the package declares no lobby option");
    }
    let error = |message: String| {
        ModError::new(&archive.manifest.id, "--slot-option", message).with_file(file)
    };
    let mut slots = SlotOptions::defaults(definition, SLOT_COUNT);
    // A request may swap two slots on a `distinct` option: check the final table only.
    for request in requests {
        if request.slot >= SLOT_COUNT {
            return Err(error(format!(
                "slot {} does not exist; the slots are 0 to {}",
                request.slot,
                SLOT_COUNT - 1
            )));
        }
        let Some((index, choice)) = definition.find_choice(&request.option, &request.choice) else {
            let allowed = match definition.option_index(&request.option) {
                Some(index) => definition.options[index]
                    .choices
                    .iter()
                    .map(|choice| choice.key.clone())
                    .collect::<Vec<_>>(),
                None => definition.options.iter().map(|o| o.key.clone()).collect(),
            };
            return Err(error(format!(
                "no option `{}` with the choice `{}`",
                request.option, request.choice
            ))
            .with_allowed(allowed));
        };
        slots.set(request.slot, index, choice);
    }
    if definition.breaks_distinct(&slots) {
        return Err(error(
            "two slots hold the same choice of a distinct option".into(),
        ));
    }
    Ok(Some(slots))
}

fn refuse_requests(
    archive: &PackageArchive,
    requests: &[SlotOptionRequest],
    why: &str,
) -> Result<Option<SlotOptions>, ModError> {
    if requests.is_empty() {
        Ok(None)
    } else {
        Err(ModError::new(
            &archive.manifest.id,
            "--slot-option",
            format!("{why}, so --slot-option has nothing to pick"),
        ))
    }
}

/// `boot` with lobby choices (API 0.2.27, G1): the start of each slot comes from its choices.
pub fn boot_with_options(
    world: &mut World,
    cfg: &HostConfig,
    archive_bytes: &[u8],
    requests: &[SlotOptionRequest],
) -> Result<Booted, ModError> {
    let archive = PackageArchive::parse(archive_bytes)?;
    let options = resolve_slot_options(&archive, requests)?;
    boot_archive(world, cfg, archive, archive_bytes, options.as_ref())
}

/// `boot` for choices that are already resolved (the replay of a record).
#[allow(dead_code)] // used by the replay of the server binary
pub fn boot_resolved(
    world: &mut World,
    cfg: &HostConfig,
    archive_bytes: &[u8],
    options: Option<&SlotOptions>,
) -> Result<Booted, ModError> {
    let archive = PackageArchive::parse(archive_bytes)?;
    boot_archive(world, cfg, archive, archive_bytes, options)
}

/// Load the package again for new choices (the start of a lobby match, API 0.2.27): every unit
/// that the first load placed goes, and the package loads with the choices that the seats made. The
/// terrain seed is the one of the first load.
#[allow(dead_code)] // used by the lobby start of the server binary
pub fn reload_with_options(
    world: &mut World,
    booted: &Booted,
    options: &SlotOptions,
) -> Result<(), ModError> {
    turts_sim::clear_installed_package(world);
    let seed = world
        .get_resource::<HostTerrainSeed>()
        .and_then(|seed| seed.0);
    turts_pack::load_package_with_options(world, &booted.archive, Some(options), seed)
}

fn boot_archive(
    world: &mut World,
    cfg: &HostConfig,
    archive: PackageArchive,
    archive_bytes: &[u8],
    options: Option<&SlotOptions>,
) -> Result<Booted, ModError> {
    let terrain_enabled = archive.maps()?.iter().any(|(_, map)| map.terrain.is_some());
    let private_terrain = terrain_seed::prepare(
        cfg,
        &archive.manifest.id,
        &sha256_hex(archive_bytes),
        terrain_enabled,
    )?;
    let terrain_seed = private_terrain.as_ref().map(|prepared| prepared.seed());
    turts_pack::load_package_with_options(world, &archive, options, terrain_seed)?;
    // The seed stays in the world of this process, for a reload at the start of a lobby match. It is
    // never in `Booted`, which the HTTP side holds.
    world.insert_resource(HostTerrainSeed(terrain_seed));
    if let Some(prepared) = private_terrain {
        prepared.commit();
    }
    // The limits of the spawns of a script: `server.ron` can lower them, a package cannot raise them.
    world.insert_resource(turts_sim::gameops::ScriptSpawnLimits::lowered(
        cfg.script_spawns_per_tick,
        cfg.script_units_max,
    ));

    let public_url = cfg.public_url.trim_end_matches('/');
    // M1 placeholder; format open (spec 15): the archive is a ustar file named <id>-<version>.tar.
    let package_file_name = format!("{}-{}.tar", archive.manifest.id, archive.manifest.version);
    let entry = archive.lock_entry(vec![format!("{public_url}/packages/{package_file_name}")]);
    let lockfile = write_lockfile(&Lockfile {
        packages: vec![entry],
    });
    let lockfile_hash = sha256_hex(&lockfile);
    let advertisement = Advertisement {
        mod_id: archive.manifest.id.clone(),
        mod_version: archive.manifest.version.clone(),
        engine_version: ENGINE_API_VERSION.to_string(),
        protocol_version: NET_PROTOCOL_VERSION,
        lockfile_url: format!("{public_url}/lockfile.json"),
        lockfile_hash: lockfile_hash.clone(),
    };
    Ok(Booted {
        archive,
        package_bytes: archive_bytes.to_vec(),
        advertisement: serde_json::to_vec(&advertisement)
            .expect("an advertisement serializes to JSON"),
        lockfile,
        lockfile_hash,
        package_file_name,
    })
}
