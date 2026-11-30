//! Packer checks of `StatModifier` (API 0.2.31). Each case edits a scratch copy of `mods/showcase_research` and
//! expects `pack_dir` to refuse it with a message that names the field. Red when the check is missing: the
//! package then packs and the match runs with a modifier that cannot work.
use std::{
    fs,
    path::{Path, PathBuf},
};
use turts_pack::pack_checked;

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

fn scratch(tag: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("turts-research-val-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/showcase_research"),
        &root,
    );
    root
}

fn refused(tag: &str, file: &str, from: &str, to: &str) -> String {
    let root = scratch(tag);
    let path = root.join(file);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{file} lacks {from}");
    fs::write(&path, text.replacen(from, to, 1)).unwrap();
    let error = pack_checked(&root)
        .map(|_| ())
        .expect_err("the package must be refused")
        .to_string();
    let _ = fs::remove_dir_all(&root);
    error
}

#[test]
fn the_shipped_package_packs() {
    let root = scratch("ok");
    pack_checked(&root).map(|_| ()).unwrap();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_stat_needs_a_unit_with_the_capability() {
    let e = refused(
        "cap",
        "technologies/swift_boots.ron",
        "unit: \"showcase_research:rifle\", op: Percent(25)",
        "unit: \"showcase_research:hq\", op: Percent(25)",
    );
    assert!(
        e.contains("effects[0].unit") && e.contains("movement"),
        "{e}"
    );
    let e = refused(
        "cap2",
        "technologies/field_medicine.ron",
        "showcase_research:medic",
        "showcase_research:worker",
    );
    assert!(e.contains("repairer"), "{e}");
}

#[test]
fn a_recipe_or_resource_filter_is_for_the_stats_that_take_it() {
    let e = refused(
        "recipe",
        "technologies/thick_hide.ron",
        "op: Add(20)",
        "recipe: Some(\"showcase_research:train_rifle\"), op: Add(20)",
    );
    assert!(e.contains("effects[0].recipe"), "{e}");
    let e = refused(
        "resource",
        "technologies/fast_drill.ron",
        "unit: \"showcase_research:barracks\", op",
        "unit: \"showcase_research:barracks\", resource: Some(\"showcase_research:metal\"), op",
    );
    assert!(e.contains("effects[0].resource"), "{e}");
    let e = refused(
        "recipe2",
        "technologies/bulk_buying.ron",
        "showcase_research:train_rifle",
        "showcase_research:train_worker",
    );
    assert!(
        e.contains("effects[0].recipe") && e.contains("not a recipe of this producer"),
        "{e}"
    );
}

#[test]
fn an_operation_must_change_something_and_stay_in_range() {
    let e = refused("zero", "technologies/thick_hide.ron", "Add(20)", "Add(0)");
    assert!(e.contains("effects[0].op"), "{e}");
    let e = refused(
        "percent",
        "technologies/swift_boots.ron",
        "Percent(25)",
        "Percent(-101)",
    );
    assert!(e.contains("effects[0].op"), "{e}");
}

#[test]
fn a_cost_change_is_refused_for_a_recipe_that_pays_over_time() {
    let root = scratch("overtime");
    fs::write(
        root.join("production/train_rifle.ron"),
        fs::read_to_string(root.join("production/train_rifle.ron"))
            .unwrap()
            .replace("ChargeOnQueue", "ChargeOverTime"),
    )
    .unwrap();
    let error = pack_checked(&root)
        .map(|_| ())
        .expect_err("refused")
        .to_string();
    let _ = fs::remove_dir_all(&root);
    assert!(error.contains("pays over time"), "{error}");
}

/// The version table gives each new feature its API: a package that asks for `^0.2.29` and writes a feature of
/// 0.2.31 is refused. Red when the rows are missing from the version table.
#[test]
fn a_feature_of_api_0_2_31_needs_that_api() {
    let e = refused(
        "old_effect",
        "manifest.ron",
        "engine_api: \"^0.2.31\"",
        "engine_api: \"^0.2.29\"",
    );
    assert!(
        e.contains("needs engine api 0.2.31") && e.contains("^0.2.29"),
        "{e}"
    );
    // Without the effects, the other features are still found: the guide page list and the primary fields.
    let root = scratch("old_hud");
    let manifest = fs::read_to_string(root.join("manifest.ron"))
        .unwrap()
        .replace("engine_api: \"^0.2.31\"", "engine_api: \"^0.2.29\"");
    fs::write(root.join("manifest.ron"), manifest).unwrap();
    for tech in fs::read_dir(root.join("technologies")).unwrap() {
        let path = tech.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        let start = text.find("effects: [").unwrap();
        fs::write(&path, format!("{}effects: [],\n)\n", &text[..start])).unwrap();
    }
    let error = pack_checked(&root)
        .map(|_| ())
        .expect_err("refused")
        .to_string();
    let _ = fs::remove_dir_all(&root);
    assert!(
        error.contains("0.2.31")
            && (error.contains("guide.visible")
                || error.contains("PrimaryField")
                || error.contains("Predicate::PrimaryUpgraded")
                || error.contains("ItemField::Upgraded")),
        "{error}"
    );
}
