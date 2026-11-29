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
/// The package as shipped.
fn all_files() -> BTreeMap<String, Vec<u8>> {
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
/// The package without the second profile `cautious`, so that a test that lowers `engine_api` meets the
/// feature that it names and not the first feature of the other profile.
fn files() -> BTreeMap<String, Vec<u8>> {
    let mut f = all_files();
    f.remove("bots/cautious.ron");
    edit(&mut f, "manifest.ron", "\"bots/cautious.ron\", ", "");
    f
}
/// The error text of the content check, or `None` when the package loads.
fn refusal(files: &BTreeMap<String, Vec<u8>>) -> Option<String> {
    let archive = PackageArchive::parse(&pack_files(files).unwrap()).unwrap();
    archive.content().err().map(|error| error.to_string())
}

/// A small profile of the showcase package, so that each test names the one feature it checks.
/// `recipe_tail` goes after the `pylon` recipe fields, `opening` is the opening list.
fn mini_bot(recipe_tail: &str, opening: &str) -> String {
    format!(
        r#"(id: "opponent", name: "Mini", decision_ms: 1000, start_when: MatchRunning,
 controllers: [(key: "opening", factory: "engine:opening", config: Null, quota: (queries: 4, candidates: 512, rows: 128, proposals: 4))],
 knowledge: (
  roles: [
   (key: "home", units: ["showcase_bots:hq"]),
   (key: "builders", units: ["showcase_bots:hq"], requires: [Constructor]),
   (key: "labs", units: ["showcase_bots:lab"], requires: [Research]),
   (key: "pylons", units: ["showcase_bots:pylon"]),
   (key: "workers", units: ["showcase_bots:worker"]),
  ],
  orders: [
   (key: "build", order: "showcase_bots:order_construct", actor_role: "builders"),
   (key: "research", order: "showcase_bots:order_research", actor_role: "labs"),
  ],
  recipes: [
   (key: "sharper", recipe: "showcase_bots:sharper", actor_role: "labs", order: "research", kind: Research),
   (key: "pylon", recipe: "showcase_bots:build_pylon", actor_role: "builders", order: "build", kind: Construct{recipe_tail}),
  ],
  opening: [{opening}],
 ),
)
"#
    )
}
fn with_bot(text: String) -> BTreeMap<String, Vec<u8>> {
    let mut f = files();
    f.insert("bots/opponent.ron".into(), text.into_bytes());
    f
}
const PYLON_GOAL: &str = r#"(key: "pylon", priority: 50, action: EnsureUnits(role: "pylons", count: 1, recipe: "pylon"))"#;
const RESEARCH_GOAL: &str =
    r#"(key: "upgrade", priority: 40, action: Research(recipe: "sharper"))"#;
fn refused(text: String) -> String {
    refusal(&with_bot(text)).expect("the package must be refused")
}

#[test]
fn the_showcase_package_loads() {
    assert_eq!(refusal(&all_files()), None);
    assert_eq!(refusal(&files()), None);
    // The mini profile itself is valid, so a refusal below names its own cause.
    assert_eq!(
        refusal(&with_bot(mini_bot(
            "",
            &format!("{PYLON_GOAL}, {RESEARCH_GOAL}")
        ))),
        None
    );
}

/// Red when the row of the recipe kind Research is missing from the version table: a package that
/// asks its computer to research would load under an engine that cannot do it.
#[test]
fn research_needs_api_0_2_29() {
    let mut f = with_bot(mini_bot("", RESEARCH_GOAL));
    edit(&mut f, "manifest.ron", "^0.2.29", "^0.2.24");
    let error = refusal(&f).expect("refused below 0.2.29");
    assert!(
        error.contains("bot recipe kind Research")
            && error.contains("needs engine api 0.2.29")
            && error.contains("admits 0.2.28"),
        "{error}"
    );
}

/// Red when a row of a plain field is missing: a package that writes a placement rule or a
/// condition would load under an engine that ignores it.
#[test]
fn placement_rules_and_conditions_need_api_0_2_29() {
    let rule = ", placement: (avoid_nodes: 2.0)";
    let mut f = with_bot(mini_bot(rule, PYLON_GOAL));
    edit(&mut f, "manifest.ron", "^0.2.29", "^0.2.24");
    let error = refusal(&f).expect("refused below 0.2.29");
    assert!(
        error.contains("knowledge.recipes.placement") && error.contains("needs engine api 0.2.29"),
        "{error}"
    );
    let goal = r#"(key: "pylon", priority: 50, action: EnsureUnits(role: "pylons", count: 1, recipe: "pylon"), when: [RoleAtLeast(role: "workers", count: 2)])"#;
    let mut f = with_bot(mini_bot("", goal));
    edit(&mut f, "manifest.ron", "^0.2.29", "^0.2.24");
    let error = refusal(&f).expect("refused below 0.2.29");
    assert!(error.contains("knowledge.opening.when"), "{error}");
    // At 0.2.29 both load.
    assert_eq!(refusal(&with_bot(mini_bot(rule, goal))), None);
}

/// Red when the recipe check still demands a production recipe for every recipe kind.
#[test]
fn a_research_recipe_must_name_a_technology() {
    let text = mini_bot("", RESEARCH_GOAL).replace(
        "recipe: \"showcase_bots:sharper\"",
        "recipe: \"showcase_bots:train_rifle\"",
    );
    assert!(refused(text).contains("unknown technology"));
}

/// A goal Research needs a binding of the kind Research, and a unit goal cannot use one.
#[test]
fn the_research_goal_and_the_unit_goals_keep_their_own_recipe_kinds() {
    let error = refused(mini_bot(
        "",
        r#"(key: "upgrade", priority: 40, action: Research(recipe: "pylon"))"#,
    ));
    assert!(
        error.contains("the goal Research needs a recipe binding of the kind Research"),
        "{error}"
    );
    let error = refused(mini_bot(
        "",
        r#"(key: "upgrade", priority: 40, action: EnsureUnits(role: "labs", count: 1, recipe: "sharper"))"#,
    ));
    assert!(error.contains("makes no unit"), "{error}");
}

/// Each reference of a placement rule or a condition resolves, and each distance is a finite number.
#[test]
fn bad_placement_rules_and_conditions_are_refused_with_their_path() {
    for (tail, expect) in [
        (
            ", placement: (around: Role(role: \"nobody\", reach: 8.0))",
            "unknown role",
        ),
        (
            ", placement: (around: Role(role: \"pylons\", reach: 0.0))",
            "finite number above 0",
        ),
        (
            ", placement: (toward: Field(resources: [\"showcase_bots:nothing\"], covered_by: \"home\", radius: 9.0))",
            "unknown resource",
        ),
        (
            ", placement: (keep_apart: [(role: \"pylons\", distance: -1.0)])",
            "finite number above 0",
        ),
        (", placement: (avoid_nodes: -2.0)", "0 or more"),
    ] {
        let error = refused(mini_bot(tail, PYLON_GOAL));
        assert!(error.contains(expect), "{tail}: {error}");
        assert!(error.contains("recipes[1].placement"), "{tail}: {error}");
    }
    // A placement rule needs a Construct recipe.
    let text = mini_bot("", RESEARCH_GOAL).replace(
        "kind: Research)",
        "kind: Research, placement: (avoid_nodes: 1.0))",
    );
    assert!(refused(text).contains("kind Construct"));
    for (when, expect) in [
        (r#"RoleAtLeast(role: "nobody", count: 1)"#, "unknown role"),
        (
            r#"RoleBelow(role: "workers", count: 0)"#,
            "must be positive",
        ),
        (
            r#"StockAtLeast(resource: "showcase_bots:ore", amount: 5)"#,
            "needs a Balance resource",
        ),
        (
            r#"FieldBelow(resources: ["showcase_bots:crystal"], near_role: "home", radius: 0.0, below: 5)"#,
            "finite number above 0",
        ),
    ] {
        let goal = format!(
            r#"(key: "pylon", priority: 50, action: EnsureUnits(role: "pylons", count: 1, recipe: "pylon"), when: [{when}])"#
        );
        let error = refused(mini_bot("", &goal));
        assert!(
            error.contains(expect) && error.contains("opening[0].when[0]"),
            "{when}: {error}"
        );
    }
}

/// Red when the rows of the worker target and of the pending count are missing from the version table.
#[test]
fn worker_targets_and_pending_supply_need_api_0_2_29() {
    let gather = r#"(key: "crystal", priority: 95, action: Gather(role: "workers", resource: "showcase_bots:crystal", order: "gather", workers: Some(2)))"#;
    let with_gather = |bot: String| {
        bot.replace(
            "(key: \"research\", order: \"showcase_bots:order_research\", actor_role: \"labs\"),",
            "(key: \"research\", order: \"showcase_bots:order_research\", actor_role: \"labs\"),\n   (key: \"gather\", order: \"showcase_bots:order_gather\", actor_role: \"workers\"),",
        )
        .replace(
            "(key: \"workers\", units: [\"showcase_bots:worker\"]),",
            "(key: \"workers\", units: [\"showcase_bots:worker\"], requires: [Gatherer]),",
        )
    };
    let mut f = with_bot(with_gather(mini_bot("", gather)));
    assert_eq!(
        refusal(&f),
        None,
        "the mini profile with a worker target loads at 0.2.29"
    );
    edit(&mut f, "manifest.ron", "^0.2.29", "^0.2.24");
    let error = refusal(&f).expect("refused below 0.2.29");
    assert!(error.contains("bot goal Gather workers"), "{error}");
    let supply = r#"(key: "food", priority: 110, action: EnsureSupply(resource: "showcase_bots:food", amount: 4, provider_role: "pylons", recipe: "pylon", include_pending: true))"#;
    let mut f = with_bot(mini_bot("", supply));
    assert_eq!(refusal(&f), None);
    edit(&mut f, "manifest.ron", "^0.2.29", "^0.2.24");
    let error = refusal(&f).expect("refused below 0.2.29");
    assert!(
        error.contains("bot goal EnsureSupply include_pending"),
        "{error}"
    );
    // A target of 0 workers is no target.
    let zero = gather.replace("Some(2)", "Some(0)");
    let error = refused(with_gather(mini_bot("", &zero)));
    assert!(
        error.contains("opening[0].workers") && error.contains("must be positive"),
        "{error}"
    );
}

/// Red when the row of the counter rules is missing, or when a counter rule may name a target that
/// does not exist (it would never act, and nobody would know why).
#[test]
fn counter_rules_need_api_0_2_29_and_name_a_real_target_and_roles() {
    let mut f = files();
    assert_eq!(refusal(&f), None);
    edit(&mut f, "manifest.ron", "^0.2.29", "^0.2.24");
    let error = refusal(&f).expect("refused below 0.2.29");
    assert!(
        error.contains("knowledge.counters") && error.contains("needs engine api 0.2.29"),
        "{error}"
    );
    for (from, to, expect) in [
        (
            "target: \"lancers\"",
            "target: \"nothing\"",
            "unknown production target",
        ),
        (
            "seen_roles: [\"riders\"]",
            "seen_roles: [\"nobody\"]",
            "unknown role",
        ),
        (
            "seen_roles: [\"riders\"]",
            "seen_roles: []",
            "must not be empty",
        ),
        ("per: 1, target", "per: 0, target", "per and add above 0"),
        (
            "add: 1, max_add: 5",
            "add: 3, max_add: 2",
            "max_add of at least add",
        ),
    ] {
        let mut f = files();
        edit(&mut f, "bots/opponent.ron", from, to);
        let error = refusal(&f).unwrap_or_else(|| panic!("{from} -> {to} must be refused"));
        assert!(
            error.contains(expect) && error.contains("counters[0]"),
            "{from}: {error}"
        );
    }
}

/// Red when the rows of the patience and the retreat are missing, or when a retreat rule may hold a
/// number that makes no sense (a zero regroup time would turn the squad back and forth every decision).
#[test]
fn patience_and_retreat_need_api_0_2_29_and_check_their_numbers() {
    let mut f = files();
    edit(
        &mut f,
        "bots/opponent.ron",
        "search_starts: true)",
        "search_starts: true, patience_secs: 120, retreat: Some((enemy_radius: 20.0, strength_percent: 50, regroup_secs: 30)))",
    );
    assert_eq!(refusal(&f), None);
    let mut old = f.clone();
    edit(&mut old, "manifest.ron", "^0.2.29", "^0.2.24");
    let error = refusal(&old).expect("refused below 0.2.29");
    assert!(
        error.contains("knowledge.squads.patience_secs")
            && error.contains("needs engine api 0.2.29"),
        "{error}"
    );
    for (from, to) in [
        ("regroup_secs: 30", "regroup_secs: 0"),
        ("strength_percent: 50", "strength_percent: 0"),
        ("enemy_radius: 20.0", "enemy_radius: -3.0"),
    ] {
        let mut bad = f.clone();
        edit(&mut bad, "bots/opponent.ron", from, to);
        let error = refusal(&bad).unwrap_or_else(|| panic!("{to} must be refused"));
        assert!(error.contains("squads[0].retreat"), "{to}: {error}");
    }
    let mut bad = f.clone();
    edit(
        &mut bad,
        "bots/opponent.ron",
        "patience_secs: 120",
        "patience_secs: 120, patience_min_units: 0",
    );
    assert!(
        refusal(&bad)
            .expect("refused")
            .contains("patience_min_units")
    );
}
