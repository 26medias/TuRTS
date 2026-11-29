//! API 0.2.29: the computer controllers get new data (research, placement rules, conditions,
//! worker targets, counters, retreat and patience). Each test edits the files of `mods/showcase_bots`
//! and reads the result of the packer's content check, as a modder sees it.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_files};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn files() -> BTreeMap<String, Vec<u8>> {
    fn visit(base: &Path, here: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(here).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                visit(base, &p, out)
            } else {
                out.insert(
                    p.strip_prefix(base).unwrap().to_str().unwrap().to_owned(),
                    std::fs::read(p).unwrap(),
                );
            }
        }
    }
    let base = root().join("mods/showcase_bots");
    let mut result = BTreeMap::new();
    visit(&base, &base, &mut result);
    result
}
fn edit(files: &mut BTreeMap<String, Vec<u8>>, path: &str, from: &str, to: &str) {
    let s = String::from_utf8(files[path].clone()).unwrap();
    assert!(s.contains(from), "missing fixture needle {from}");
    files.insert(path.into(), s.replacen(from, to, 1).into_bytes());
}
/// The error text of the content check, or `None` when the package loads.
fn refusal(files: &BTreeMap<String, Vec<u8>>) -> Option<String> {
    let archive = PackageArchive::parse(&pack_files(files).unwrap()).unwrap();
    archive.content().err().map(|error| error.to_string())
}

#[test]
fn the_showcase_package_loads() {
    assert_eq!(refusal(&files()), None);
}

/// Red when the row of the recipe kind Research is missing from the version table: a package that
/// asks its computer to research would load under an engine that cannot do it.
#[test]
fn research_needs_api_0_2_29() {
    let mut f = files();
    edit(&mut f, "manifest.ron", "^0.2.29", "^0.2.24");
    let error = refusal(&f).expect("refused below 0.2.29");
    assert!(
        error.contains("bot recipe kind Research")
            && error.contains("needs engine api 0.2.29")
            && error.contains("admits 0.2.24"),
        "{error}"
    );
}

/// Red when the recipe check still demands a production recipe for every recipe kind.
#[test]
fn a_research_recipe_must_name_a_technology() {
    let mut f = files();
    edit(
        &mut f,
        "bots/opponent.ron",
        "recipe: \"showcase_bots:sharper\"",
        "recipe: \"showcase_bots:train_rifle\"",
    );
    let error = refusal(&f).expect("a unit recipe is not a technology");
    assert!(error.contains("unknown technology"), "{error}");
}

/// A goal Research needs a binding of the kind Research, and a unit goal cannot use one.
#[test]
fn the_research_goal_and_the_unit_goals_keep_their_own_recipe_kinds() {
    let mut f = files();
    edit(
        &mut f,
        "bots/opponent.ron",
        "action: Research(recipe: \"sharper\")",
        "action: Research(recipe: \"rifle\")",
    );
    let error = refusal(&f).expect("Research needs a Research binding");
    assert!(
        error.contains("the goal Research needs a recipe binding of the kind Research"),
        "{error}"
    );
    let mut f = files();
    edit(
        &mut f,
        "bots/opponent.ron",
        "action: Research(recipe: \"sharper\")",
        "action: EnsureUnits(role: \"labs\", count: 1, recipe: \"sharper\")",
    );
    let error = refusal(&f).expect("a unit goal cannot use a Research binding");
    assert!(error.contains("makes no unit"), "{error}");
}
