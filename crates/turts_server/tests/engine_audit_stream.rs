//! The streaming audit (`turts_server --audit`) and the invariants of the combat phase
//! (`turts_audit/src/combat_rules.rs`). Each test runs the real server binary with two bots. A rule
//! test breaks the ENGINE: the server runs with the environment variable `TURTS_ENGINE_FAULT` (the
//! feature `test-probes` of `turts_sim`, on in the test build only), never a hand-edited log. Each test
//! names the defect that makes it red.

mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use turts_mod_runtime::pack::pack_files;

struct Run {
    code: Option<i32>,
    stderr: String,
}

impl Run {
    fn ok(&self) -> bool {
        self.code == Some(0) && self.stderr.contains("turts_server: AUDIT OK:")
    }

    fn failed_with(&self, fragment: &str) -> bool {
        self.code == Some(1)
            && self.stderr.contains("AUDIT FAILED")
            && self.stderr.contains(fragment)
    }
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

/// `mods/<name>` packed with the text edits (file, from, to) and with every computer profile set to
/// start with the match (`MatchRunning`: a bot against a bot has no person to wait for).
fn pack_edited(name: &str, edits: &[(&str, &str, &str)], dir: &Path) -> PathBuf {
    let root = support::mods_dir().join(name);
    let mut source = BTreeMap::new();
    files(&root, &root, &mut source);
    for (file, bytes) in source.iter_mut() {
        if file.starts_with("bots/") {
            let text = String::from_utf8(bytes.clone()).unwrap();
            *bytes = text
                .replace("start_when: HumanPresent", "start_when: MatchRunning")
                .into_bytes();
        }
    }
    for (file, from, to) in edits {
        let text = String::from_utf8(source[*file].clone()).unwrap();
        assert!(text.contains(from), "{file} lacks {from}");
        source.insert((*file).into(), text.replacen(from, to, 1).into_bytes());
    }
    let tar = dir.join(format!("{name}.tar"));
    std::fs::write(&tar, pack_files(&source).unwrap()).unwrap();
    tar
}

/// One match of two bots with `--audit` (and the extra arguments). `fault` is a value of
/// `TURTS_ENGINE_FAULT`.
fn run_audited(dir_name: &str, tar: &Path, args: &[&str], fault: Option<&str>) -> Run {
    let dir = support::test_dir(dir_name);
    let config = support::write_server_config(&dir, tar, "");
    let mut command = Command::new(env!("CARGO_BIN_EXE_turts_server"));
    command
        .arg(&config)
        .args(["--max-speed", "--exit-at-match-end", "--audit"])
        .args(args)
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

const COMBAT_BOTS: [&str; 4] = [
    "--bot",
    "0,showcase_combat:opponent,1",
    "--bot",
    "1,showcase_combat:opponent,2",
];

fn combat_tar(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    pack_edited("showcase_combat", &[], dir)
}

/// The engine as it ships: the combat showcase (stun, slow, conversion, a field) plays to its end and
/// every record passes the audit, with the new combat rules on. Red when a rule of
/// `combat_rules.rs` refuses a legal match (a false alarm).
#[test]
fn the_combat_showcase_validates_to_its_end_with_the_combat_rules() {
    let dir = support::test_dir("audit_stream_combat_ok");
    let run = run_audited(
        "audit_stream_combat_ok_run",
        &combat_tar(&dir),
        &COMBAT_BOTS,
        None,
    );
    assert!(run.ok(), "{:?}: {}", run.code, run.stderr);
}

/// The sapper of the combat showcase stuns any target (the shipped one stuns machines only, and in
/// the shipped match its hits land on persons), so the stun rules have records to check.
const STUN_EDIT: (&str, &str, &str) = (
    "units/sapper.ron",
    "Stun, duration_ms: 3000, against: [\"showcase_combat:machine\"]",
    "Stun, duration_ms: 3000, against: []",
);

/// The Grid Pylons heal 7 health each second, not 5 (the field keeps its 9 units). The fault `over_repair` heals past the maximum only when the
/// damage of a machine is not a multiple of the heal; since 2026-12-01 the machines of the match go round the Pylons and the walls (static
/// bodies on their line), the fights moved, and every machine that a field healed had lost a multiple of 5.
const HEAL_OF_SEVEN_EDIT: (&str, &str, &str) = (
    "units/pylon.ron",
    "repair: Some((amount: 5, period_ms: 1000))",
    "repair: Some((amount: 7, period_ms: 1000))",
);

/// An enemy Fighter stands 3 units from the Tower of slot 0, which has no Pylon in range.
const FIGHTER_NEAR_TOWER_EDIT: (&str, &str, &str) = (
    "maps/duel.ron",
    "(unit: \"showcase_economy:tower\", owner_slot: 0, pos: (x: 14.0, y: 16.0), contents: []),",
    "(unit: \"showcase_economy:tower\", owner_slot: 0, pos: (x: 14.0, y: 16.0), contents: []),\n        (unit: \"showcase_economy:fighter\", owner_slot: 1, pos: (x: 17.0, y: 16.0), contents: []),",
);

/// An enemy Sapper stands 3 units from the Tank of slot 0 and stuns it for a minute. The Tank has an
/// attack-move order, so it would walk on: only a stun that the movement ignores lets it walk.
const STUN_MINUTE_EDIT: (&str, &str, &str) = (
    "units/sapper.ron",
    "Stun, duration_ms: 3000, against: [\"showcase_combat:machine\"]",
    "Stun, duration_ms: 60000, against: []",
);
const SAPPER_NEAR_TANK_EDIT: (&str, &str, &str) = (
    "maps/arena.ron",
    "(unit: \"showcase_combat:pylon\", owner_slot: 0,",
    "(unit: \"showcase_combat:sapper\", owner_slot: 1, pos: (x: 21.0, y: 17.0), contents: []),\n        (unit: \"showcase_combat:pylon\", owner_slot: 0,",
);

/// The bot gives no order to a Tank or to a Hacker, so the units that the two map edits below add
/// stand where the map puts them.
const BOT_LEAVES_TANKS_AND_HACKERS_EDIT: (&str, &str, &str) = (
    "bots/opponent.ron",
    "\"showcase_combat:tank\", \"showcase_combat:drone\", \"showcase_combat:sapper\", \"showcase_combat:hacker\"]",
    "\"showcase_combat:drone\", \"showcase_combat:sapper\"]",
);

/// A Hacker of slot 0 and a Tank of slot 1 stand 4 units apart in a corner, away from the fight. The
/// Tank takes 12 health from the Hacker (60 health) in the ticks 1, 31, 61, 91 and 121: the Hacker
/// dies in tick 121.
const HACKER_NEAR_TANK_EDIT: (&str, &str, &str) = (
    "maps/arena.ron",
    "(unit: \"showcase_combat:flak\", owner_slot: 1,",
    "(unit: \"showcase_combat:hacker\", owner_slot: 0, pos: (x: 76.0, y: 37.0), contents: []),\n        (unit: \"showcase_combat:tank\", owner_slot: 1, pos: (x: 72.0, y: 37.0), contents: []),\n        (unit: \"showcase_combat:flak\", owner_slot: 1,",
);

/// The channel of the Hacker is 121 ticks, and damage does not start it again: it ends in tick 121,
/// the tick in which the Hacker of `HACKER_NEAR_TANK_EDIT` dies.
const CHANNEL_OF_121_TICKS_EDIT: (&str, &str, &str) = (
    "units/hacker.ron",
    "convert: Some((channel_ms: 4000, break_on_damage: true,",
    "convert: Some((channel_ms: 6050, break_on_damage: false,",
);

/// Two Hackers, of slot 0 and of slot 1, stand 4 units apart in a corner, away from the fight. Each
/// is the nearest target of the other, and both channels (80 ticks) start in tick 1.
const MIRRORED_HACKERS_EDIT: (&str, &str, &str) = (
    "maps/arena.ron",
    "(unit: \"showcase_combat:flak\", owner_slot: 1,",
    "(unit: \"showcase_combat:hacker\", owner_slot: 0, pos: (x: 76.0, y: 37.0), contents: []),\n        (unit: \"showcase_combat:hacker\", owner_slot: 1, pos: (x: 72.0, y: 37.0), contents: []),\n        (unit: \"showcase_combat:flak\", owner_slot: 1,",
);

/// A Hacker takes control of any unit (the shipped one: of a machine), so of a Hacker too.
const HACKER_CONVERTS_ANY_UNIT_EDIT: (&str, &str, &str) = (
    "units/hacker.ron",
    "against: [\"showcase_combat:machine\"]",
    "against: []",
);

/// The two conversion rows end after 150 ticks: the armies meet later, so only the units of the map
/// edit are in a fight.
const COMBAT_BOTS_150_TICKS: [&str; 6] = [
    "--bot",
    "0,showcase_combat:opponent,1",
    "--bot",
    "1,showcase_combat:opponent,2",
    "--run-ticks",
    "150",
];

const ECONOMY_BOTS: [&str; 6] = [
    "--bot",
    "0,showcase_economy:opponent,1",
    "--bot",
    "1,showcase_economy:opponent,2",
    "--run-ticks",
    "2500",
];

/// The Barracks needs a Pylon within 10 to make anything; there is none on the map.
const BARRACKS_POWER_EDIT: (&str, &str, &str) = (
    "units/barracks.ron",
    "id: \"barracks\",",
    "id: \"barracks\", powered_by: Some((sources: [\"showcase_economy:pylon\"], range: 10.0, when_unpowered: [StopProduction])),",
);

/// Each engine fault below is one rule that the engine drops. The server runs with the fault and
/// `--audit`: the audit must stop the match at the first record that breaks the rule and say which.
/// A row is the package, the fault, a part of the audit message, the edits of the package, and the
/// arguments of the server (the bots, and the length of the match when it does not play to its end).
/// Each row also runs the same match with no fault: it must pass (so a red row is the fault, not the
/// match). Red when the audit rule is missing or accepts the broken engine.
#[test]
fn each_dropped_combat_rule_stops_the_stream() {
    let dir = support::test_dir("audit_stream_faults");
    std::fs::create_dir_all(&dir).unwrap();
    type Row = (
        &'static str,
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str, &'static str)],
        &'static [&'static str],
    );
    let rows: [Row; 10] = [
        (
            "showcase_combat",
            "stunned_weapon_fires",
            "while a stun or a disabled weapon held its weapon",
            &[STUN_EDIT],
            &COMBAT_BOTS,
        ),
        (
            "showcase_combat",
            "stunned_unit_moves",
            "while it was stunned",
            &[STUN_MINUTE_EDIT, SAPPER_NEAR_TANK_EDIT],
            &COMBAT_BOTS,
        ),
        (
            "showcase_combat",
            "wrong_damage",
            "the damage table gives",
            &[],
            &COMBAT_BOTS,
        ),
        (
            "showcase_combat",
            "early_conversion",
            "the channel needs",
            &[],
            &COMBAT_BOTS,
        ),
        // A dead converter does not convert: the Hacker dies in tick 121, the tick in which its
        // channel on the Tank ends. With the fault the Tank changes owner, and the converter is not in
        // the state. Red on a build whose audit accepts a conversion by a unit that is gone.
        (
            "showcase_combat",
            "dead_converter_converts",
            "by the absent unit",
            &[
                CHANNEL_OF_121_TICKS_EDIT,
                HACKER_NEAR_TANK_EDIT,
                BOT_LEAVES_TANKS_AND_HACKERS_EDIT,
            ],
            &COMBAT_BOTS_150_TICKS,
        ),
        // A converted converter does not convert: two mirrored Hackers end their channels on each
        // other in tick 80, with the same start, and neither converts (the match with no fault has
        // the same tie). With the fault both convert. Red on a build whose audit has no rule for it.
        (
            "showcase_combat",
            "converted_converter_converts",
            "after it was converted itself",
            &[
                HACKER_CONVERTS_ANY_UNIT_EDIT,
                MIRRORED_HACKERS_EDIT,
                BOT_LEAVES_TANKS_AND_HACKERS_EDIT,
            ],
            &COMBAT_BOTS_150_TICKS,
        ),
        // Simultaneous damage (2026-12-01): the fault lands the damage of each shot at once, so a later
        // weapon of the tick fires after damage landed. Red on a build that has no audit rule for it.
        (
            "showcase_combat",
            "sequential_damage",
            "after the damage of this tick had landed",
            &[],
            &COMBAT_BOTS,
        ),
        (
            "showcase_combat",
            "over_repair",
            "a field repaired unit",
            &[HEAL_OF_SEVEN_EDIT],
            &COMBAT_BOTS,
        ),
        (
            "showcase_economy",
            "unpowered_weapon_fires",
            "while it had no source (powered_by, DisableWeapon)",
            &[FIGHTER_NEAR_TOWER_EDIT],
            &ECONOMY_BOTS,
        ),
        (
            "showcase_economy",
            "unpowered_producer_advances",
            "while it had no source (powered_by, StopProduction)",
            &[BARRACKS_POWER_EDIT],
            &ECONOMY_BOTS,
        ),
    ];
    let mut report = Vec::new();
    let mut failures = Vec::new();
    for (package, fault, fragment, edits, bots) in rows {
        let tar_dir = dir.join(fault);
        std::fs::create_dir_all(&tar_dir).unwrap();
        let tar = pack_edited(package, edits, &tar_dir);
        let clean = run_audited(&format!("audit_stream_clean_{fault}"), &tar, bots, None);
        if !clean.ok() {
            failures.push(format!(
                "{fault}: the match with no fault does not pass: {:?}: {}",
                clean.code, clean.stderr
            ));
            continue;
        }
        let run = run_audited(
            &format!("audit_stream_fault_{fault}"),
            &tar,
            bots,
            Some(fault),
        );
        report.push(format!(
            "{fault}: code {:?}: {}",
            run.code,
            run.stderr
                .lines()
                .filter(|line| line.contains("AUDIT"))
                .collect::<Vec<_>>()
                .join(" / ")
        ));
        if !run.failed_with(fragment) {
            failures.push(format!(
                "the fault {fault} was not found: {:?}: {}",
                run.code, run.stderr
            ));
        }
    }
    eprintln!("{}", report.join("\n"));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The stream and the file give one verdict. The same match runs with `--audit --economy-log FILE`:
/// the validator thread reads the lines that the file receives, so the file audit of the same bytes
/// must agree. A valid match passes both ways; a match with a planted violation (the engine fault
/// `wrong_damage`) fails both ways with the same reason. Red when the stream validator and the
/// file validator are two different rule sets.
#[test]
fn the_stream_and_the_file_give_the_same_verdict() {
    let dir = support::test_dir("audit_stream_parity");
    let tar = combat_tar(&dir);
    for (fault, fragment) in [(None, ""), (Some("wrong_damage"), "the damage table gives")] {
        let file = dir.join(format!("economy-{}.jsonl", fault.unwrap_or("valid")));
        let mut args = COMBAT_BOTS.to_vec();
        args.extend(["--economy-log", file.to_str().unwrap()]);
        let run = run_audited(
            &format!("audit_stream_parity_{}", fault.unwrap_or("valid")),
            &tar,
            &args,
            fault,
        );
        let from_file = turts_audit::read_jsonl_file(&file);
        match fault {
            None => {
                assert!(run.ok(), "{:?}: {}", run.code, run.stderr);
                assert!(
                    from_file.is_ok(),
                    "the file audit refused a valid match: {from_file:?}"
                );
            }
            Some(_) => {
                assert!(run.failed_with(fragment), "{:?}: {}", run.code, run.stderr);
                let error = from_file.expect_err("the file audit accepted the planted violation");
                assert!(error.contains(fragment), "{error}");
                // The stream names the record; the file error is the same reason.
                let reason = error.rsplit(": ").next().unwrap();
                assert!(run.stderr.contains(reason), "{reason}: {}", run.stderr);
            }
        }
        let _ = std::fs::remove_file(&file);
    }
}

/// Gap 1 of the audit (found 2026-11-29): an order on a unit that its slot cannot see ends with no
/// failure ("lost sight is not proof of death"). The factions showcase plays under fog; the full match
/// (911 ticks) must pass. Red before the rule `target_hidden_at_start` (operation 2348, tick 178).
#[test]
fn the_factions_showcase_with_fog_validates_to_its_end() {
    let dir = support::test_dir("audit_stream_factions");
    let tar = pack_edited("showcase_factions", &[], &dir);
    let run = run_audited(
        "audit_stream_factions_run",
        &tar,
        &[
            "--slot-option",
            "0,faction,rushers",
            "--slot-option",
            "1,faction,builders",
            "--bot",
            "0,showcase_factions:opponent_rushers,1",
            "--bot",
            "1,showcase_factions:opponent_builders,2",
        ],
        None,
    );
    assert!(run.ok(), "{:?}: {}", run.code, run.stderr);
}

/// Gap 2: the retreat of the cautious bot replaces an Attack order on a unit with a group Move (the
/// dispatch of a deferred Replace), and the default profile attacks under fog. Both play 2,100 ticks
/// (the first failure was at tick 1,961). Red before the dispatch check came before the Attack branch.
#[test]
fn the_bot_showcase_retreat_and_attack_validate() {
    let dir = support::test_dir("audit_stream_bots");
    let tar = pack_edited("showcase_bots", &[], &dir);
    for profile in ["cautious", "opponent"] {
        let bot = format!("1,showcase_bots:{profile},2");
        let run = run_audited(
            &format!("audit_stream_bots_{profile}"),
            &tar,
            &[
                "--bot",
                "0,showcase_bots:idle,1",
                "--bot",
                &bot,
                "--run-ticks",
                "2100",
            ],
            None,
        );
        assert!(run.ok(), "{profile}: {:?}: {}", run.code, run.stderr);
    }
}

/// Gap 3: a constructor at its limit holds the order, and the held site is placed in a tick in which
/// units also move. The Command post of the bot showcase gets `concurrent_sites: 1` (the shipped one
/// has 4 to avoid the gap). Red before the phase `Construction` (tick 681: "operation before snapshot
/// is discontinuous from the prior modeled state").
#[test]
fn a_held_construction_that_is_placed_in_a_tick_of_movement_validates() {
    let dir = support::test_dir("audit_stream_held");
    let tar = pack_edited(
        "showcase_bots",
        &[("units/hq.ron", "concurrent_sites: 4", "concurrent_sites: 1")],
        &dir,
    );
    let run = run_audited(
        "audit_stream_held_run",
        &tar,
        &[
            "--bot",
            "0,showcase_bots:idle,1",
            "--bot",
            "1,showcase_bots:opponent,2",
            "--run-ticks",
            "1500",
        ],
        None,
    );
    assert!(run.ok(), "{:?}: {}", run.code, run.stderr);
}
