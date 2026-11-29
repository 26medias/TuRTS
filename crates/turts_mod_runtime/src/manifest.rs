//! Manifest validation.

use turts_mod_api::{
    ENGINE_API_VERSION, KNOWN_CAPABILITIES, MAX_SCRIPT_FILES, MAX_TITLE_CHARS, Manifest, ModError,
    PackageId, PackageKind, SCRIPTS_SERVER_CAPABILITY,
};

use crate::archive::{MANIFEST_PATH, is_safe_path};

/// Check a parsed manifest. The first problem found is the error.
// M1 placeholder; format open (spec 15): version and engine_api use semver.
pub fn validate_manifest(m: &Manifest) -> Result<(), ModError> {
    let fail = |field: &str, message: String| {
        ModError::new(&m.id, field, message).with_file(MANIFEST_PATH)
    };

    PackageId::parse(&m.id).map_err(|message| fail("id", message))?;

    // An empty title is no title. A title that is only spaces, too long, or with a control
    // character would reach the menu, the lobby and the host list.
    let title = &m.title;
    let count = title.chars().count();
    if !title.is_empty()
        && (title.trim().is_empty()
            || count > MAX_TITLE_CHARS
            || title.chars().any(char::is_control))
    {
        return Err(fail(
            "title",
            format!(
                "must have some text, at most {MAX_TITLE_CHARS} characters and no control character, found {count} characters"
            ),
        ));
    }

    semver::Version::parse(&m.version).map_err(|error| {
        fail(
            "version",
            format!("version `{}` is not a semantic version: {error}", m.version),
        )
    })?;

    let requirement = semver::VersionReq::parse(&m.engine_api).map_err(|error| {
        fail(
            "engine_api",
            format!(
                "engine api `{}` is not a version requirement: {error}",
                m.engine_api
            ),
        )
    })?;
    let engine = semver::Version::parse(ENGINE_API_VERSION)
        .expect("ENGINE_API_VERSION is a semantic version");
    if !requirement.matches(&engine) {
        return Err(fail(
            "engine_api",
            format!(
                "engine api `{}` does not accept engine `{ENGINE_API_VERSION}`",
                m.engine_api
            ),
        ));
    }

    let mut seen_capabilities = std::collections::HashSet::new();
    for capability in &m.capabilities {
        if !seen_capabilities.insert(capability) {
            return Err(fail(
                "capabilities",
                format!("capability `{capability}` is listed twice"),
            ));
        }
    }
    for capability in &m.capabilities {
        if !KNOWN_CAPABILITIES.contains(&capability.as_str()) {
            let known = if KNOWN_CAPABILITIES.is_empty() {
                "none".to_string()
            } else {
                KNOWN_CAPABILITIES.join(", ")
            };
            return Err(fail(
                "capabilities",
                format!("unknown capability `{capability}`; known: {known}"),
            ));
        }
    }

    validate_scripts(m, &fail)?;

    crate::resolve::validate_dependency_fields(m)?;

    let maps_valid = match m.kind {
        PackageKind::Game => m.exports.maps.len() == 1,
        PackageKind::Library => m.exports.maps.is_empty(),
    };
    if !maps_valid {
        let message = match m.kind {
            PackageKind::Game => format!(
                "a package exports exactly one map at M1, found {}",
                m.exports.maps.len()
            ),
            PackageKind::Library => {
                format!("a library exports no map, found {}", m.exports.maps.len())
            }
        };
        return Err(fail("exports.maps", message));
    }

    let exports = [
        ("exports.units", &m.exports.units),
        ("exports.maps", &m.exports.maps),
        ("exports.visuals", &m.exports.visuals),
        ("exports.resources", &m.exports.resources),
        ("exports.nodes", &m.exports.nodes),
        ("exports.production", &m.exports.production),
        ("exports.recipes", &m.exports.recipes),
        ("exports.technologies", &m.exports.technologies),
        ("exports.bots", &m.exports.bots),
        ("exports.terrain_materials", &m.exports.terrain_materials),
        (
            "exports.terrain_movement_classes",
            &m.exports.terrain_movement_classes,
        ),
        ("exports.terrain_tools", &m.exports.terrain_tools),
    ];
    for (field, paths) in exports {
        for path in paths {
            if !is_safe_path(path) || !path.ends_with(".ron") {
                return Err(fail(
                    field,
                    format!(
                        "export path `{path}` must be relative, stay inside the archive, and end with .ron"
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// The script exports (API 0.2.19, design 3): `.rn` paths, at most 16 files, a Game package only,
/// and the capability `scripts.server` goes with them: both or neither.
fn validate_scripts(m: &Manifest, fail: &dyn Fn(&str, String) -> ModError) -> Result<(), ModError> {
    let scripts = &m.exports.scripts;
    let requested = m
        .capabilities
        .iter()
        .any(|capability| capability == SCRIPTS_SERVER_CAPABILITY);
    if !scripts.is_empty() && m.kind == PackageKind::Library {
        return Err(fail(
            "exports.scripts",
            "a library cannot export scripts; only a game runs scripts".to_string(),
        ));
    }
    if scripts.len() > MAX_SCRIPT_FILES {
        return Err(fail(
            "exports.scripts",
            format!(
                "a package exports at most {MAX_SCRIPT_FILES} script files, found {}",
                scripts.len()
            ),
        ));
    }
    for path in scripts {
        if !is_safe_path(path) || !path.ends_with(".rn") {
            return Err(fail(
                "exports.scripts",
                format!(
                    "script path `{path}` must be relative, stay inside the archive, and end with .rn"
                ),
            ));
        }
    }
    let mut seen = std::collections::HashSet::new();
    if let Some(path) = scripts.iter().find(|path| !seen.insert(path.as_str())) {
        return Err(fail(
            "exports.scripts",
            format!("script path `{path}` is listed twice"),
        ));
    }
    if !scripts.is_empty() && !requested {
        return Err(fail(
            "exports.scripts",
            format!(
                "script files need the capability `{SCRIPTS_SERVER_CAPABILITY}`; add it to `capabilities`"
            ),
        ));
    }
    if scripts.is_empty() && requested {
        return Err(fail(
            "capabilities",
            format!(
                "capability `{SCRIPTS_SERVER_CAPABILITY}` is requested but `exports.scripts` lists no file"
            ),
        ));
    }
    Ok(())
}
