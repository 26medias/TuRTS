//! Research effects in the audit (API 0.2.31, `turts_audit/src/stats.rs`). Each test runs the real
//! server binary on a scripted match of `mods/showcase_research` with `--audit`. A rule test breaks the
//! ENGINE, never the log: the server runs with the environment variable `TURTS_ENGINE_FAULT` (the feature
//! `test-probes` of `turts_sim`, on in the test build only). Each test names the defect that makes it red.
//!
//! The match (a scripted scenario, no bot, 20 ticks each second): slot 0 owns a lab and researches the 12
//! technologies of the package one after the other (20 ticks each, the first one finishes in tick 22, the
//! last in tick 297). Its units use every stat after the research: a rifle runs (`MoveSpeed`), rifles fight
//! (`WeaponRange`, `WeaponCooldown`), a medic repairs (`RepairRate`), workers gather (`GatherRate`,
//! `CarryAmount`), a barracks and a command post train (`ProductionTime`, `RecipeCost`, `MaxHealth`), the
//! command post builds (`BuildRadius`), a rifle attacks a unit that only the far sight shows
//! (`SightRadius`), and the pylon gives more food (`SupplyProvided`).

mod support;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use turts_mod_runtime::pack::pack_files;

const R: &str = "showcase_research";

/// (name, unit type, slot, x, y). The unit ids are the places in this list, from 1.
const UNITS: [(&str, &str, u8, f32, f32); 15] = [
    ("hq0", "hq", 0, 14.0, 32.0),
    ("w1", "worker", 0, 19.0, 30.0),
    ("w2", "worker", 0, 19.0, 34.0),
    ("lab", "lab", 0, 20.0, 38.0),
    ("barracks", "barracks", 0, 26.0, 24.0),
    ("pylon", "pylon", 0, 16.0, 22.0),
    // The medic stands next to the rifle r1, so that its automatic repair needs no walk.
    ("medic", "medic", 0, 28.6, 32.0),
    ("r1", "rifle", 0, 30.0, 32.0),
    ("r2", "rifle", 0, 28.0, 36.0),
    ("r3", "rifle", 0, 30.0, 28.0),
    ("hq1", "hq", 1, 82.0, 32.0),
    // e1 fights r1 from tick 1. e2 stands 14.2 from r3: only the far sight (radius 16, base 12) shows it.
    ("e1", "rifle", 1, 36.0, 32.0),
    ("e2", "rifle", 1, 44.2, 28.0),
    ("e3", "rifle", 1, 49.0, 28.0),
    ("e5", "rifle", 1, 60.0, 32.0),
];

fn id(name: &str) -> u32 {
    UNITS.iter().position(|unit| unit.0 == name).unwrap() as u32 + 1
}

/// The arena with the medic at `medic` (the default stands next to the rifle r1, so that its repair needs
/// no walk).
fn arena_with(medic: (f32, f32)) -> String {
    let placements: String = UNITS
        .iter()
        .map(|(name, kind, slot, x, y)| {
            let (x, y) = if *name == "medic" { medic } else { (*x, *y) };
            format!("        (unit: \"{R}:{kind}\", owner_slot: {slot}, pos: (x: {x:?}, y: {y:?}), contents: []),\n")
        })
        .collect();
    format!(
        "(\n    id: \"arena\", size: (x: 96.0, y: 64.0),\n    visibility: Some((cell_size: 2.0, sharing: OwnSlot, memory_limit: Some(4096),\n        start_locations: [(slot: 0, pos: (x: 14.0, y: 32.0)), (slot: 1, pos: (x: 82.0, y: 32.0))])),\n    placements: [\n{placements}    ],\n    nodes: [\n        (node: \"{R}:ore_patch\", pos: (x: 20.0, y: 24.0), remaining: 3000),\n        (node: \"{R}:ore_patch\", pos: (x: 30.0, y: 46.0), remaining: 3000),\n    ],\n    slot_economy: [\n        (slot: 0, balances: [(balance: \"{R}:metal\", amount: 5000)]),\n        (slot: 1, balances: [(balance: \"{R}:metal\", amount: 5000)]),\n    ],\n)\n"
    )
}

/// The technologies in the order of the research, one every 25 ticks from tick 2 (a job of 20 ticks).
const ORDER: [&str; 12] = [
    "swift_boots",
    "quick_trigger",
    "long_barrel",
    "thick_hide",
    "fast_hands",
    "big_backpack",
    "far_sight",
    "rich_pylons",
    "fast_drill",
    "bulk_buying",
    "wide_survey",
    "field_medicine",
];

/// The scripted commands: (tick, slot, order, units, target as JSON).
fn script() -> String {
    use serde_json::json;
    let mut rows: Vec<(u32, u8, &str, Vec<u32>, serde_json::Value)> = Vec::new();
    for (index, technology) in ORDER.iter().enumerate() {
        rows.push((
            2 + 25 * index as u32,
            0,
            "order_research",
            vec![id("lab")],
            json!({ "Content": format!("{R}:{technology}") }),
        ));
    }
    let point = |x: f32, y: f32| json!({ "Point": { "x": x, "y": y } });
    let content = |name: &str| json!({ "Content": format!("{R}:{name}") });
    rows.push((
        3,
        0,
        "order_gather",
        vec![id("w1"), id("w2")],
        json!({ "Node": 1 }),
    ));
    // A run for the rifle r2 (swift boots are finished in tick 22).
    rows.push((30, 0, "order_move", vec![id("r2")], point(28.0, 60.0)));
    rows.push((100, 1, "order_move", vec![id("e5")], point(34.0, 32.0)));
    // Fast drill is finished in tick 222: the job of tick 222 has the time and the cost before it (the
    // commands of a tick come before the production of the tick), the job of tick 223 has the new ones.
    rows.push((
        222,
        0,
        "order_produce",
        vec![id("barracks")],
        content("train_rifle"),
    ));
    rows.push((
        223,
        0,
        "order_produce",
        vec![id("barracks")],
        content("train_rifle"),
    ));
    rows.push((
        305,
        0,
        "order_produce",
        vec![id("barracks")],
        content("train_rifle"),
    ));
    rows.push((
        305,
        0,
        "order_produce",
        vec![id("hq0")],
        content("train_worker"),
    ));
    rows.push((
        306,
        0,
        "order_attack",
        vec![id("r3")],
        json!({ "Unit": id("e2") }),
    ));
    // The command post builds 20 units away: inside the area only with the wide survey (14 + 10).
    let build = |y: f32| json!({ "ContentAtPoint": { "content": format!("{R}:build_pylon"), "point": { "x": 14.0, "y": y }, "facing": null } });
    rows.push((312, 0, "order_construct", vec![id("hq0")], build(52.0)));
    // 28 units away: outside the area (24), inside only for an engine with a build radius 25 percent too big.
    rows.push((313, 0, "order_construct", vec![id("hq0")], build(60.0)));
    rows.sort_by_key(|row| row.0);
    let entries: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(tick, slot, order, units, target)| {
            json!({ "tick": tick, "slot": slot, "envelope": {
                "order": format!("{R}:{order}"), "units": units, "target": target,
                "queue": "Replace", "group": 0 } })
        })
        .collect();
    serde_json::to_string(&entries).unwrap()
}

fn files(root: &Path, here: &Path, output: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(here).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(root, &path, output);
        } else {
            output.insert(
                path.strip_prefix(root).unwrap().to_str().unwrap().into(),
                std::fs::read(path).unwrap(),
            );
        }
    }
}

/// The package with the scenario: our arena, technologies of 1 second, rifles that last (400 health, 3
/// damage), and (`convert`) rifles whose weapon takes control of the enemy rifle after 1 second.
fn package(dir: &Path, convert: bool, script: Option<&str>) -> PathBuf {
    package_with(dir, convert, script, &[], (28.6, 32.0))
}

/// `package` with more edits: (file, from, to).
fn package_with(
    dir: &Path,
    convert: bool,
    script: Option<&str>,
    edits: &[(&str, &str, &str)],
    medic: (f32, f32),
) -> PathBuf {
    let root = support::mods_dir().join(R);
    let mut source = BTreeMap::new();
    files(&root, &root, &mut source);
    let edit = |source: &mut BTreeMap<String, Vec<u8>>, file: &str, from: &str, to: &str| {
        let text = String::from_utf8(source[file].clone()).unwrap();
        assert!(text.contains(from), "{file} lacks {from}");
        source.insert(file.into(), text.replace(from, to).into_bytes());
    };
    let technologies: Vec<String> = source
        .keys()
        .filter(|file| file.starts_with("technologies/"))
        .cloned()
        .collect();
    for file in technologies {
        edit(&mut source, &file, "duration_ms: 6000", "duration_ms: 1000");
    }
    edit(
        &mut source,
        "units/rifle.ron",
        "health: Some((max: 100))",
        "health: Some((max: 400))",
    );
    edit(&mut source, "units/rifle.ron", "damage: 12,", "damage: 3,");
    // The repair of the medic starts with no walk: the rifle r1 is next to it (the audit does not model
    // the approach of an automatic repair).
    edit(
        &mut source,
        "units/medic.ron",
        "auto_range: None",
        "auto_range: Some(6.0)",
    );
    if convert {
        edit(
            &mut source,
            "units/rifle.ron",
            "targets: (slots: Enemy))),",
            "targets: (slots: Enemy), convert: Some((channel_ms: 1000, break_on_damage: false, against: [])))),",
        );
    }
    if let Some(script) = script {
        edit(
            &mut source,
            "manifest.ron",
            "bots: [\"bots/opponent.ron\"],",
            "bots: [\"bots/opponent.ron\"], scripts: [\"scripts/main.rn\"],",
        );
        edit(
            &mut source,
            "manifest.ron",
            "capabilities: [],",
            "capabilities: [\"scripts.server\"],",
        );
        source.insert("scripts/main.rn".into(), script.as_bytes().to_vec());
    }
    for (file, from, to) in edits {
        edit(&mut source, file, from, to);
    }
    source.insert("maps/arena.ron".into(), arena_with(medic).into_bytes());
    let tar = dir.join(format!("{R}.tar"));
    std::fs::write(&tar, pack_files(&source).unwrap()).unwrap();
    tar
}

struct Run {
    code: Option<i32>,
    stderr: String,
}

impl Run {
    fn ok_line(&self) -> Option<&str> {
        if self.code != Some(0) {
            return None;
        }
        self.stderr
            .lines()
            .find(|line| line.starts_with("turts_server: AUDIT OK:"))
    }

    /// The number before `word` in the line of the verdict.
    fn count(&self, word: &str) -> u32 {
        let line = self
            .ok_line()
            .unwrap_or_else(|| panic!("{:?}: {}", self.code, self.stderr));
        let before = line.split(word).next().unwrap().trim_end();
        before
            .rsplit(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap_or_else(|_| panic!("no number before {word} in {line}"))
    }

    fn failed_with(&self, fragment: &str) -> bool {
        self.code == Some(1)
            && self.stderr.contains("AUDIT FAILED")
            && self.stderr.contains(fragment)
    }
}

/// One scripted match of `ticks` ticks with `--audit`. `fault` is a value of `TURTS_ENGINE_FAULT`.
fn run(name: &str, tar: &Path, ticks: u32, fault: Option<&str>) -> Run {
    run_with(name, tar, ticks, fault, &script())
}

/// `run` with the commands in `script` (a JSON list of (tick, slot, envelope)).
fn run_with(name: &str, tar: &Path, ticks: u32, fault: Option<&str>, script: &str) -> Run {
    let dir = support::test_dir(name);
    let script_path = dir.join("commands.json");
    std::fs::write(&script_path, script).unwrap();
    let http = SocketAddr::from(([127, 0, 0, 1], support::free_port()));
    let ws = SocketAddr::from(([127, 0, 0, 1], support::free_port()));
    let config = dir.join("server.ron");
    std::fs::write(
        &config,
        format!(
            "(\n    game_package: {:?},\n    http_listen: \"{http}\",\n    ws_listen: \"{ws}\",\n    public_url: \"http://{http}\",\n    tick_hz: 20,\n)\n",
            tar.display().to_string()
        ),
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_turts_server"));
    command
        .arg(&config)
        .args(["--exit-at-match-end", "--audit", "--command-script"])
        .arg(&script_path)
        .args(["--run-ticks", &ticks.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(fault) = fault {
        command.env("TURTS_ENGINE_FAULT", fault);
    }
    let mut child = command.spawn().expect("the server starts");
    let stderr = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut { stderr }, &mut text).unwrap();
        text
    });
    let started = Instant::now();
    let code = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code();
        }
        if started.elapsed() > Duration::from_secs(280) {
            let _ = child.kill();
            panic!("the match did not end in 280 seconds");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Run {
        code,
        stderr: reader.join().unwrap(),
    }
}

/// The engine as it ships: all 12 technologies finish and every stat is used after its research. Red when
/// a rule of `stats.rs` (or a rule that reads a stat) refuses a legal match: the audit reads the base value
/// where the engine reads the value of the slot (the defect of the bot match of `showcase_research`: a
/// rifle with the swift boots moved 0.25 in one tick, the limit of the base speed was 0.2).
#[test]
fn the_research_scenario_validates_with_all_twelve_stats() {
    let dir = support::test_dir("audit_research_ok");
    let result = run(
        "audit_research_ok_run",
        &package(&dir, false, None),
        600,
        None,
    );
    assert_eq!(result.count("technologies"), 12, "{}", result.stderr);
}

/// A short match that completes two technologies (swift boots in tick 22, quick trigger in tick 47) and
/// fights, repairs, gathers and runs with them. The size that the CI can run on each push. Red when the
/// audit refuses a legal match, or when the audit does not see the two completions.
#[test]
fn a_short_match_completes_two_technologies_under_the_audit() {
    let dir = support::test_dir("audit_research_short");
    let result = run(
        "audit_research_short_run",
        &package(&dir, false, None),
        60,
        None,
    );
    assert_eq!(result.count("technologies"), 2, "{}", result.stderr);
}

/// Each engine fault below makes the engine apply a wrong value of one stat (or of one rule of the
/// table). The audit must stop the match at the first record that shows it and say which rule. The
/// number is the tick that the match needs to use the stat after its first technology (every fault
/// starts with the first technology of the slot, in tick 22). Red when the audit rule is missing, reads
/// the base value, or accepts the wrong value.
#[test]
fn each_wrong_stat_stops_the_stream() {
    let dir = support::test_dir("audit_research_faults");
    let tar = package(&dir, false, None);
    // (fault, ticks, a text that the reason holds)
    let rows: [(&str, u32, &str); 14] = [
        ("wrong_move_speed", 30, "in one tick; its limit is"),
        (
            "wrong_sight_radius",
            320,
            "all-refused order unit 10 has reason TargetInvalid",
        ),
        ("wrong_max_health", 30, "after a change of its table"),
        ("wrong_weapon_range", 60, "its reach is"),
        ("wrong_weapon_cooldown", 40, "fired and waits"),
        (
            "wrong_production_time",
            230,
            "Produce changed state outside the catalog-derived job",
        ),
        (
            "wrong_supply_provided",
            30,
            "operating live contributions or totals differ",
        ),
        (
            "wrong_build_radius",
            320,
            "should be refused as Some(SiteOutOfArea)",
        ),
        (
            "wrong_recipe_cost",
            230,
            "Produce changed state outside the catalog-derived job",
        ),
        ("wrong_gather_rate", 30, "the carry went"),
        ("wrong_carry_amount", 30, "carry capacity"),
        (
            "wrong_repair_rate",
            30,
            "repair health differs from capped fractional healing",
        ),
        ("wrong_spawn_health", 350, "new unit"),
        ("wrong_spawn_capacity", 400, "carry capacity"),
    ];
    let results: Vec<(&str, &str, Run)> = std::thread::scope(|scope| {
        let handles: Vec<_> = rows
            .iter()
            .map(|(fault, ticks, fragment)| {
                let tar = &tar;
                scope.spawn(move || {
                    (
                        *fault,
                        *fragment,
                        run(&format!("audit_research_{fault}"), tar, *ticks, Some(fault)),
                    )
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });
    for (fault, fragment, result) in results {
        assert!(
            result.failed_with(fragment),
            "fault {fault} must stop the audit with \"{fragment}\": {:?}: {}",
            result.code,
            result.stderr
        );
    }
}

/// The rifles take control of each other (the weapon of the scenario converts after 1 second), so units
/// change their owner in each period of 21 ticks. Slot 0 has researched the thick hide (rifles 420 health)
/// and the big backpack; slot 1 has no technology. A converted unit takes the table of its new owner:
/// the audit checks the health and the capacity of each converted unit. Red when the engine or the audit
/// keeps the stats of the old owner (the fault `convert_keeps_stats` is the engine of the first rule).
#[test]
fn a_converted_unit_takes_the_stats_of_its_new_owner() {
    let dir = support::test_dir("audit_research_convert");
    let tar = package(&dir, true, None);
    let green = run("audit_research_convert_ok", &tar, 160, None);
    assert!(green.count("conversions") >= 4, "{}", green.stderr);
    let red = run(
        "audit_research_convert_red",
        &tar,
        160,
        Some("convert_keeps_stats"),
    );
    assert!(
        red.failed_with("after a change of its table"),
        "{:?}: {}",
        red.code,
        red.stderr
    );
}

/// A script gives units of slot 0 to slot 1 in tick 160 (`change_owner`: the engine function of a conversion).
/// Slot 0 has the thick hide (rifles 420) and the big backpack (workers 20); slot 1 has no technology. The rule
/// must hold for this path too: the health of the rifle (`script.rs`) and the capacity of the worker
/// (`stats.rs`). Red when the engine keeps the stats of the old owner (the fault `convert_keeps_stats`) or the
/// audit does not move them; the two red runs show one rule each.
#[test]
fn a_script_change_of_owner_takes_the_stats_of_the_new_owner() {
    fn script(give: &str) -> String {
        format!(
            r#"
pub fn init(game) {{
    game.set_timer("a", 160, false);
    #{{}}
}}

pub fn on_events(state, game, events) {{
    for e in events {{
        if e.kind != "timer" {{ continue; }}
        let rifles = game.units(#{{ owner: 0, type: "showcase_research:rifle" }}, 0).unwrap();
        let workers = game.units(#{{ owner: 0, type: "showcase_research:worker" }}, 0).unwrap();
        game.change_owner({give}, 1);
    }}
    state
}}
"#
        )
    }
    let dir = support::test_dir("audit_research_script");
    let rifle = package(&dir, false, Some(&script("[rifles[0].id]")));
    let green = run("audit_research_script_ok", &rifle, 200, None);
    assert_eq!(green.count("technologies"), 8, "{}", green.stderr);
    let red = run(
        "audit_research_script_health",
        &rifle,
        200,
        Some("convert_keeps_stats"),
    );
    assert!(
        red.failed_with("but its events explain"),
        "{:?}: {}",
        red.code,
        red.stderr
    );
    let both = package(&dir, false, Some(&script("[rifles[0].id, workers[0].id]")));
    let green = run("audit_research_script_both_ok", &both, 200, None);
    assert_eq!(green.count("technologies"), 8, "{}", green.stderr);
    let red = run(
        "audit_research_script_capacity",
        &both,
        200,
        Some("convert_keeps_stats"),
    );
    assert!(
        red.failed_with("carry capacity"),
        "{:?}: {}",
        red.code,
        red.stderr
    );
}

/// The commands of the two site tests: the lab researches the thick hide (finished in tick 22, now for
/// the pylon: 200 health, 220 after), the command post places a pylon in tick 3 (its site is under
/// construction in tick 22) and, when `late`, another one in tick 60 (placed after the technology).
fn site_script(early: bool, late: bool) -> String {
    use serde_json::json;
    let build = |x: f32, y: f32| {
        json!({ "ContentAtPoint": { "content": format!("{R}:build_pylon"),
            "point": { "x": x, "y": y }, "facing": null } })
    };
    let mut rows = vec![(
        2,
        "order_research",
        vec![id("lab")],
        json!({ "Content": format!("{R}:thick_hide") }),
    )];
    if early {
        rows.push((3, "order_construct", vec![id("hq0")], build(10.0, 40.0)));
    }
    if late {
        rows.push((60, "order_construct", vec![id("hq0")], build(8.0, 26.0)));
    }
    let entries: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(tick, order, units, target)| {
            json!({ "tick": tick, "slot": 0, "envelope": {
                "order": format!("{R}:{order}"), "units": units, "target": target,
                "queue": "Replace", "group": 0 } })
        })
        .collect();
    serde_json::to_string(&entries).unwrap()
}

/// The package of the site tests: the thick hide gives the pylon 20 health (200 to 220) and no rifle.
/// The pylon is paid over time (`payment`), so that the audit checks the step of its site as a paid job.
fn site_package(dir: &Path, payment: &str) -> PathBuf {
    package_with(
        dir,
        false,
        None,
        &[
            (
                "technologies/thick_hide.ron",
                "unit: \"showcase_research:rifle\"",
                "unit: \"showcase_research:pylon\"",
            ),
            (
                "production/build_pylon.ron",
                "payment: ChargeOnQueue",
                &format!("payment: {payment}"),
            ),
        ],
        (28.6, 32.0),
    )
}

/// A MaxHealth technology finishes while a construction site is under construction (tick 22) and
/// before another site is placed (tick 60). The audit derives the maximum of a site from its own table
/// of the owner (`stats.rs`: `Tables::of(before)`), at the placement (`replay.rs`, Construct) and at each
/// step of work (`paid.rs`, `validate_site_health`). Green: the engine ramps both sites up to 220.
/// Red: see the next test.
#[test]
fn a_site_ramps_up_to_the_maximum_that_a_technology_gives() {
    for payment in ["ChargeOverTime", "ChargeOnQueue"] {
        let dir = support::test_dir(&format!("audit_research_site_ok_{payment}"));
        let tar = site_package(&dir, payment);
        let green = run_with(
            &format!("audit_research_site_ok_run_{payment}"),
            &tar,
            200,
            None,
            &site_script(true, true),
        );
        assert_eq!(
            green.count("technologies"),
            1,
            "{payment}: {}",
            green.stderr
        );
    }
}

/// The engine ramps a site up to the base maximum (the fault `site_ignores_max_health`). Red when the
/// audit reads the base maximum of the type too (it then agrees with the engine and passes both runs), or
/// reads the table of the wrong operation. The first run: the technology finishes in the middle of
/// the work of the site of tick 3 (the check of the step, `paid.rs`). The second run: the site is placed
/// in tick 60, after the technology (the check of the placement, `replay.rs`).
#[test]
fn a_site_that_ignores_the_technology_stops_the_stream() {
    // A site that is paid over time is a paid job; a site that is paid at the queue is checked by
    // `validate_unfunded_site_health` (red before 2026-11-30: that audit had no rule for it).
    for payment in ["ChargeOverTime", "ChargeOnQueue"] {
        let dir = support::test_dir(&format!("audit_research_site_red_{payment}"));
        let tar = site_package(&dir, payment);
        let during = run_with(
            &format!("audit_research_site_during_{payment}"),
            &tar,
            200,
            Some("site_ignores_max_health"),
            &site_script(true, false),
        );
        assert!(
            during.failed_with("paid site health differs from scaled progress gain"),
            "{payment}: {:?}: {}",
            during.code,
            during.stderr
        );
        let after = run_with(
            &format!("audit_research_site_after_{payment}"),
            &tar,
            100,
            Some("site_ignores_max_health"),
            &site_script(false, true),
        );
        assert!(
            after.failed_with("Construct"),
            "{payment}: {:?}: {}",
            after.code,
            after.stderr
        );
    }
}

/// The commands of the repair tests: (tick, order, units, target) of slot 0. The medic (unit 7) stands next to
/// the rifle r1 (unit 8) in the default arena; `repair_package` moves it.
fn repair_script(rows: &[(u32, &str, Vec<u32>, serde_json::Value)]) -> String {
    use serde_json::json;
    let entries: Vec<serde_json::Value> = rows
        .iter()
        .map(|(tick, order, units, target)| {
            json!({ "tick": tick, "slot": 0, "envelope": {
                "order": format!("{R}:{order}"), "units": units, "target": target,
                "queue": "Replace", "group": 0 } })
        })
        .collect();
    serde_json::to_string(&entries).unwrap()
}

/// The medic at `medic`. The rifle r1 is hurt by the rifle e1 from tick 1 (3 damage a shot).
fn repair_package(dir: &Path, medic: (f32, f32)) -> PathBuf {
    package_with(dir, false, None, &[], medic)
}

/// The medic is 8 units from the rifle r1: out of its auto range (6), so only an order makes it repair.
const FAR: (f32, f32) = (22.0, 32.0);
/// The medic is 5 units from r1: inside its auto range (6), outside its reach (1.5 and the two radii).
const NEAR: (f32, f32) = (25.0, 32.0);

fn repair_walk_script() -> String {
    repair_script(&[(
        3,
        "order_repair",
        vec![id("medic")],
        serde_json::json!({ "Unit": id("r1") }),
    )])
}

/// A repair order for a medic that must walk to its target, and an automatic repair that walks (the medic
/// is within its auto range). The match has 300 ticks: the walk, the repair until r1 is whole again, the end
/// of the order. Red when the audit refuses an accepted repair order, the walk, or the status of the action
/// (the audit failed on both before 2026-11-30: no rule for the order, and a walk with no order).
#[test]
fn a_repair_order_and_an_automatic_repair_that_walk_validate() {
    let dir = support::test_dir("audit_repair_ok");
    let manual = run_with(
        "audit_repair_manual_ok",
        &repair_package(&dir, FAR),
        300,
        None,
        &repair_walk_script(),
    );
    assert!(
        manual.ok_line().is_some(),
        "{:?}: {}",
        manual.code,
        manual.stderr
    );
    let automatic = run_with(
        "audit_repair_auto_ok",
        &repair_package(&dir, NEAR),
        300,
        None,
        "[]",
    );
    assert!(
        automatic.ok_line().is_some(),
        "{:?}: {}",
        automatic.code,
        automatic.stderr
    );
    // An order in tick 3 takes the medic from an automatic repair that is already walking (tick 2): the
    // action changes from automatic to a repair order, the walk goes on. The state of the repairer keeps
    // its row when the action goes (red before 2026-11-30: the audit dropped the empty row).
    let takeover = run_with(
        "audit_repair_takeover_ok",
        &repair_package(&dir, NEAR),
        300,
        None,
        &repair_walk_script(),
    );
    assert!(
        takeover.ok_line().is_some(),
        "{:?}: {}",
        takeover.code,
        takeover.stderr
    );
}

/// The refusals of a repair order: an enemy unit, a whole unit, a unit that is not a repairer. The audit
/// derives each refusal; the engine must refuse the same ones with the same reason.
#[test]
fn a_repair_order_is_refused_for_an_enemy_a_whole_unit_and_a_rifle() {
    let dir = support::test_dir("audit_repair_refusals");
    let script = repair_script(&[
        (
            3,
            "order_repair",
            vec![id("medic")],
            serde_json::json!({ "Unit": id("e1") }),
        ),
        (
            4,
            "order_repair",
            vec![id("medic")],
            serde_json::json!({ "Unit": id("r2") }),
        ),
        (
            5,
            "order_repair",
            vec![id("r3")],
            serde_json::json!({ "Unit": id("r1") }),
        ),
        (
            6,
            "order_repair",
            vec![id("medic")],
            serde_json::json!({ "Unit": 999 }),
        ),
    ]);
    let green = run_with(
        "audit_repair_refusals_ok",
        &repair_package(&dir, FAR),
        30,
        None,
        &script,
    );
    assert!(
        green.ok_line().is_some(),
        "{:?}: {}",
        green.code,
        green.stderr
    );
    // Red: the engine takes a target outside the filter of the repairer; the audit derives the refusal.
    let red = run_with(
        "audit_repair_refusals_red",
        &repair_package(&dir, FAR),
        30,
        Some("repair_ignores_filter"),
        &script,
    );
    assert!(
        red.failed_with("TargetInvalid"),
        "{:?}: {}",
        red.code,
        red.stderr
    );
}

/// Each engine fault of the repair makes one rule of `repair_rules.rs` red. A fault of the approach (the
/// reach, the point of the walk) on an order and on an automatic repair; a fault of the filter above.
#[test]
fn each_wrong_repair_walk_stops_the_stream() {
    let dir = support::test_dir("audit_repair_faults");
    // (fault, medic, commands, a text that the reason holds)
    let rows: [(&str, (f32, f32), String, &str); 3] = [
        (
            "repair_reach_doubled",
            FAR,
            repair_walk_script(),
            "differs from one approach of its order",
        ),
        (
            "repair_goal_offset",
            FAR,
            repair_walk_script(),
            "differs from one approach of its order",
        ),
        (
            "repair_goal_offset",
            NEAR,
            "[]".to_string(),
            "is not the stand-off point of an eligible target",
        ),
    ];
    for (index, (fault, medic, script, fragment)) in rows.iter().enumerate() {
        let red = run_with(
            &format!("audit_repair_fault_{index}"),
            &repair_package(&dir, *medic),
            300,
            Some(fault),
            script,
        );
        assert!(
            red.failed_with(fragment),
            "fault {fault} must stop the audit with \"{fragment}\": {:?}: {}",
            red.code,
            red.stderr
        );
    }
}
