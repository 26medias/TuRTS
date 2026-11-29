//! Release 1: `turts-pack` stops the silent authoring mistakes that a modder made. Each test
//! copies a package of `mods/`, makes one edit and runs the packer. Test code may name the
//! example packages.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

type Edit<'a> = (&'a str, &'a str, &'a str);

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create dir");
    for entry in fs::read_dir(from).expect("read dir") {
        let entry = entry.expect("dir entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy file");
        }
    }
}

/// Copy `mods/<package>` to the scratch folder and apply the edits. An empty `from` makes a new
/// file; any other `from` must occur in the file, so an edit cannot miss.
fn edited(test: &str, package: &str, edits: &[Edit<'_>]) -> PathBuf {
    let work = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = fs::remove_dir_all(&work);
    let dir = work.join(package);
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../mods")
            .join(package),
        &dir,
    );
    for (file, from, to) in edits {
        let path = dir.join(file);
        if from.is_empty() {
            fs::write(&path, to).expect("write a new file");
        } else {
            let text = fs::read_to_string(&path).expect("read a package file");
            assert!(text.contains(from), "edit target `{from}` is not in {file}");
            fs::write(&path, text.replacen(from, to, 1)).expect("write a package file");
        }
    }
    dir
}

fn pack(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_turts-pack"))
        .arg(dir)
        .output()
        .expect("turts-pack starts")
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("stderr is UTF-8")
}

/// The package packs (exit 0, an archive) and prints these warning lines among its others.
fn assert_packs_with(test: &str, package: &str, edits: &[Edit<'_>], warnings: &[&str]) {
    let dir = edited(test, package, edits);
    let output = pack(&dir);
    assert_eq!(output.status.code(), Some(0), "{test}: {output:?}");
    assert!(dir.with_extension("tar").exists(), "{test}: no archive");
    let text = stderr(&output);
    let lines: Vec<&str> = text.lines().collect();
    for warning in warnings {
        assert!(
            lines.contains(warning),
            "{test}: no line `{warning}` in\n{text}"
        );
    }
}

/// The package is refused with exactly this one line, exit 2, and no archive.
fn assert_refused(test: &str, package: &str, edits: &[Edit<'_>], message: &str) {
    let dir = edited(test, package, edits);
    let output = pack(&dir);
    assert_eq!(output.status.code(), Some(2), "{test}: {output:?}");
    assert_eq!(stderr(&output).trim_end(), message, "{test}");
    assert!(output.stdout.is_empty(), "{test}: {output:?}");
    assert!(
        !dir.with_extension("tar").exists(),
        "{test}: archive written"
    );
}

const HUD: &str = "interface/hud.ron";

#[test]
fn unchanged_packages_print_no_authoring_warning() {
    // Red when a rule warns on a package that is right. `quarry` shows its work order with a
    // `TerrainTools` list, `skirmish` serves most orders by smart rules.
    for package in ["skirmish", "quarry", "forge"] {
        let dir = edited(&format!("authoring_clean_{package}"), package, &[]);
        let output = pack(&dir);
        assert_eq!(output.status.code(), Some(0), "{package}: {output:?}");
        let text = stderr(&output);
        assert!(
            !text.contains("is not listed in exports"),
            "{package}: {text}"
        );
        assert!(
            !text.contains("no HUD widget can show"),
            "{package}: {text}"
        );
    }
}

#[test]
fn a_ron_file_that_no_export_names_is_a_warning() {
    // Red when `unlisted_ron_warnings` returns nothing. The README and the images are not
    // `.ron` files; the manifest and the exported files are listed.
    assert_packs_with(
        "authoring_unlisted",
        "skirmish",
        &[
            ("orders/spare.ron", "", "(id: \"spare\")"),
            ("README.md", "", "A note, not part of the game."),
        ],
        &["skirmish: orders/spare.ron is not listed in exports and is not part of the game"],
    );
    let output = pack(&edited(
        "authoring_unlisted_other",
        "skirmish",
        &[("README.md", "", "x")],
    ));
    assert!(!stderr(&output).contains("README.md"), "{output:?}");
}

#[test]
fn a_colour_that_the_client_cannot_read_is_refused() {
    // Red when `check_hud` does not look at `Text.colour`: the pack succeeds.
    assert_refused(
        "authoring_colour",
        "skirmish",
        &[(HUD, "colour: \"#ffffff\"", "colour: \"white\"")],
        "skirmish/interface/hud.ron: root[2].widget.children[0].widget.colour: `white` is not a colour; write # and 6 hex digits (#RRGGBB), or 8 with alpha (#RRGGBBAA)",
    );
    // A fill that is a bad colour is refused too, with its own field.
    assert_refused(
        "authoring_fill",
        "forge",
        &[(HUD, "Colour(\"#07111ed0\")", "Colour(\"#07111ed\")")],
        "forge/interface/hud.ron: root[10].widget.fill: `#07111ed` is not a colour; write # and 6 hex digits (#RRGGBB), or 8 with alpha (#RRGGBBAA)",
    );
}

#[test]
fn the_colour_forms_that_the_client_reads_are_accepted() {
    // The client reads #RGB, #RGBA, #RRGGBB and #RRGGBBAA. Red when the rule is #RRGGBB only
    // (`forge` writes #RRGGBBAA in its HUD).
    for (index, colour) in ["#fff", "#FFF8", "#ffffff", "#ffffff80"]
        .into_iter()
        .enumerate()
    {
        let to = format!("colour: \"{colour}\"");
        let output = pack(&edited(
            &format!("authoring_forms_{index}"),
            "skirmish",
            &[(HUD, "colour: \"#ffffff\"", &to)],
        ));
        assert_eq!(output.status.code(), Some(0), "{colour}: {output:?}");
    }
}

#[test]
fn a_format_placeholder_without_a_value_is_refused() {
    // Red when `check_format` is absent. The client counts from 0, so `{1}` of one value
    // stays in the text as `{1}`.
    assert_refused(
        "authoring_format_number",
        "skirmish",
        &[(HUD, "Format(\"Credits: {0}\"", "Format(\"Credits: {1}\"")],
        "skirmish/interface/hud.ron: root[7].widget.text: placeholder {1} has no value: the Format has 1 value, {0} (numbers start at 0)",
    );
}

#[test]
fn a_format_value_that_no_placeholder_shows_is_refused() {
    assert_refused(
        "authoring_format_unused",
        "skirmish",
        &[(HUD, "Format(\"Building {0}\"", "Format(\"Building\"")],
        "skirmish/interface/hud.ron: root[3].item.widget.children[0].widget.text: value 0 is never shown: the text has no placeholder {0}",
    );
}

#[test]
fn a_hud_without_a_build_menu_list_warns_for_each_producer() {
    // Red when `hud_coverage_warnings` has no BuildMenu rule: both lines are missing.
    assert_packs_with(
        "authoring_no_build_menu",
        "skirmish",
        &[(HUD, "source: BuildMenu", "source: ProductionQueue")],
        &[
            "skirmish/interface/hud.ron: root: unit `skirmish:barracks` has production recipes, but no HUD widget can show them (no List or Grid with the BuildMenu source)",
            "skirmish/interface/hud.ron: root: unit `skirmish:base` has production recipes, but no HUD widget can show them (no List or Grid with the BuildMenu source)",
        ],
    );
}

#[test]
fn an_order_with_no_button_and_no_command_card_warns() {
    // Red when `unshown_orders` is absent. `order_stop` is in no smart rule of `skirmish`.
    assert_packs_with(
        "authoring_no_order_button",
        "skirmish",
        &[(HUD, "Order(\"skirmish:order_stop\")", "Input(\"menu\")")],
        &[
            "skirmish/interface/hud.ron: root: unit `skirmish:soldier` can receive order `skirmish:order_stop`, but no HUD widget can show it (no Button with Order(\"skirmish:order_stop\") and no List or Grid with the CommandCard source)",
        ],
    );
}

#[test]
fn an_unknown_controller_factory_is_refused_with_the_known_names() {
    // Red when `check_bot_factories` is absent: the host refuses it only at start.
    assert_refused(
        "authoring_factory",
        "skirmish",
        &[("bots/opponent.ron", "engine:economy", "engine:econmy")],
        "skirmish/bots/opponent.ron: controllers[1].factory: unknown controller factory `engine:econmy`; did you mean `engine:economy`? (allowed: engine:economy, engine:opening, engine:production, engine:squads)",
    );
}
