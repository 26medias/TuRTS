//! Features that left the `UNBUILT_FEATURES` list in the lane "unbuilt" and that the server path
//! of `load_package` carries into the world. Each package is a scratch copy of `mods/holdfast`
//! with one edit; the test removes its folder.
use std::{
    fs,
    path::{Path, PathBuf},
};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::headless_app;

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A scratch copy of holdfast with the edits `(file, from, to)`.
fn scratch_package(name: &str, edits: &[(&str, &str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("turts-lane-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast"),
        &root,
    );
    for (file, from, to) in edits {
        let path = root.join(file);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{file} lacks {from}");
        fs::write(&path, text.replacen(from, to, 1)).unwrap();
    }
    root
}

fn load(root: &Path) -> bevy_app::App {
    let archive = PackageArchive::parse(&pack_dir(root).unwrap()).unwrap();
    let mut app = headless_app(20);
    turts_pack::load_package(app.world_mut(), &archive).unwrap();
    app
}

const CLAUSE: &str = ", DisconnectedFor(secs: 60)";

/// Red while `load_package` refuses the clause (the old text: "disconnection defeat is not
/// supported in this engine build"), and red when it drops the value. Holdfast writes 60; the
/// scratch copy writes 7.
#[test]
fn disconnected_for_reaches_the_world_as_the_grace_time() {
    let root = scratch_package("disc-60", &[]);
    let app = load(&root);
    let _ = fs::remove_dir_all(&root);
    assert_eq!(
        app.world()
            .get_resource::<turts_sim::outcome::DisconnectedForSecs>()
            .copied(),
        Some(turts_sim::outcome::DisconnectedForSecs(60)),
        "mods/holdfast/match.ron writes DisconnectedFor(secs: 60)"
    );
    let root = scratch_package("disc-7", &[("match.ron", "secs: 60", "secs: 7")]);
    let app = load(&root);
    let _ = fs::remove_dir_all(&root);
    assert_eq!(
        app.world()
            .get_resource::<turts_sim::outcome::DisconnectedForSecs>()
            .copied(),
        Some(turts_sim::outcome::DisconnectedForSecs(7))
    );
    // The clause does not become a key-unit group.
    let rules = app.world().resource::<turts_sim::outcome::MatchRules>();
    assert_eq!(rules.key_groups.len(), 1);
}

/// Red when the world gets a grace time from a package that writes no clause: the host default of
/// `server.ron` must stay.
#[test]
fn a_package_with_no_clause_leaves_the_host_grace_time_alone() {
    let root = scratch_package("nodisc", &[("match.ron", CLAUSE, "")]);
    let app = load(&root);
    let _ = fs::remove_dir_all(&root);
    assert!(
        app.world()
            .get_resource::<turts_sim::outcome::DisconnectedForSecs>()
            .is_none()
    );
}
