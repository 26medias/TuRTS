//! API 0.2.19: `turts-pack` and the script files of a package (design 3, 14.1, A1). Each test
//! copies `mods/template`, makes one edit and runs the packer. A test is red when the packer
//! lets the edit through, or when the message has no file or no line.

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

/// Copy `mods/template` to the scratch folder and apply the edits. An empty `from` makes a new
/// file; any other `from` must occur in the file, so an edit cannot miss.
fn edited(test: &str, edits: &[Edit<'_>]) -> PathBuf {
    let work = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("scripts-{test}"));
    let _ = fs::remove_dir_all(&work);
    let dir = work.join("template");
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/template"),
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

/// The one line that the packer prints when it refuses the package: exit 2, no archive.
fn refused(test: &str, edits: &[Edit<'_>]) -> String {
    let dir = edited(test, edits);
    let output = pack(&dir);
    assert_eq!(output.status.code(), Some(2), "{test}: {output:?}");
    assert!(
        !dir.with_extension("tar").exists(),
        "{test}: an archive was written"
    );
    stderr(&output).trim_end().to_string()
}

fn script_line(needle: &str) -> usize {
    let text = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/template/scripts/main.rn"),
    )
    .expect("read the template script");
    text.lines()
        .position(|line| line.contains(needle))
        .expect("needle in the script")
        + 1
}

#[test]
fn the_template_packs_with_its_script_and_the_hash_covers_the_script() {
    let dir = edited("ok", &[]);
    let output = pack(&dir);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let first = String::from_utf8(output.stdout).unwrap();
    let archive = fs::read(dir.with_extension("tar")).unwrap();
    assert!(
        archive
            .windows(b"scripts/main.rn".len())
            .any(|w| w == b"scripts/main.rn")
    );
    // One changed byte in the script changes the archive hash (S7: the script is part of the lock).
    let dir = edited("ok-changed", &[("scripts/main.rn", "20 * 60", "20 * 61")]);
    let output = pack(&dir);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let second = String::from_utf8(output.stdout).unwrap();
    let hash = |line: &str| line.split_whitespace().last().unwrap().to_string();
    assert_ne!(hash(&first), hash(&second));
}

#[test]
fn a_syntax_error_is_refused_with_the_file_and_the_line() {
    let line = script_line("game.set_timer");
    let text = refused(
        "syntax",
        &[(
            "scripts/main.rn",
            "game.set_timer(\"wave\", 20 * 60, true);",
            "game.set_timer(\"wave\", 20 * 60, ;",
        )],
    );
    assert!(
        text.starts_with("template/scripts/main.rn: exports.scripts: syntax error: "),
        "{text}"
    );
    assert!(text.ends_with(&format!(" at line {line}")), "{text}");
}

#[test]
fn a_call_to_a_function_that_does_not_exist_is_refused_with_its_name_and_line() {
    let line = script_line("game.set_timer");
    let text = refused(
        "missing-call",
        &[(
            "scripts/main.rn",
            "game.set_timer(\"wave\", 20 * 60, true);",
            "wave_timer_helper(20 * 60);",
        )],
    );
    assert!(text.contains("wave_timer_helper"), "{text}");
    assert!(text.ends_with(&format!(" at line {line}")), "{text}");
}

#[test]
fn a_script_without_init_or_on_events_is_refused() {
    let text = refused(
        "no-init",
        &[("scripts/main.rn", "pub fn init(game)", "pub fn start(game)")],
    );
    assert_eq!(
        text,
        "template/manifest.ron: exports.scripts: the script has no `pub fn init(game)`"
    );
    let text = refused(
        "no-on-events",
        &[(
            "scripts/main.rn",
            "pub fn on_events(state, game, events)",
            "pub fn on_event(state, game, events)",
        )],
    );
    assert_eq!(
        text,
        "template/manifest.ron: exports.scripts: the script has no `pub fn on_events(state, game, events)`"
    );
}

#[test]
fn the_capability_and_the_script_list_go_together() {
    let text = refused(
        "no-capability",
        &[(
            "manifest.ron",
            "capabilities: [\"scripts.server\"]",
            "capabilities: []",
        )],
    );
    assert_eq!(
        text,
        "template/manifest.ron: exports.scripts: script files need the capability `scripts.server`; add it to `capabilities`"
    );
    let text = refused(
        "no-scripts",
        &[(
            "manifest.ron",
            "        scripts: [\"scripts/main.rn\"],\n",
            "",
        )],
    );
    assert_eq!(
        text,
        "template/manifest.ron: capabilities: capability `scripts.server` is requested but `exports.scripts` lists no file"
    );
}

#[test]
fn a_script_path_must_end_with_rn_and_be_in_the_archive() {
    let text = refused(
        "suffix",
        &[("manifest.ron", "scripts/main.rn", "scripts/main.txt")],
    );
    assert!(
        text.contains("must be relative, stay inside the archive, and end with .rn"),
        "{text}"
    );
    let text = refused(
        "absent",
        &[("manifest.ron", "scripts/main.rn", "scripts/other.rn")],
    );
    assert!(
        text.contains("exported file `scripts/other.rn` is not in the archive"),
        "{text}"
    );
}

#[test]
fn a_package_has_at_most_16_script_files_and_256_kib_of_source() {
    let many: Vec<String> = (0..17).map(|i| format!("\"scripts/f{i}.rn\"")).collect();
    let text = refused(
        "many",
        &[(
            "manifest.ron",
            "scripts: [\"scripts/main.rn\"]",
            &format!("scripts: [{}]", many.join(", ")),
        )],
    );
    assert!(text.contains("at most 16 script files, found 17"), "{text}");
    let big = format!("// {}\n", "x".repeat(256 * 1024));
    let text = refused(
        "big",
        &[
            ("scripts/big.rn", "", &big),
            (
                "manifest.ron",
                "scripts: [\"scripts/main.rn\"]",
                "scripts: [\"scripts/main.rn\", \"scripts/big.rn\"]",
            ),
        ],
    );
    assert!(text.contains("the limit is 262144"), "{text}");
    assert!(
        text.starts_with("template/scripts/big.rn: exports.scripts:"),
        "{text}"
    );
}

#[test]
fn an_old_engine_requirement_is_refused_by_the_version_table() {
    let text = refused(
        "old-api",
        &[(
            "manifest.ron",
            "engine_api: \"^0.2.19\"",
            "engine_api: \"^0.2.18\"",
        )],
    );
    assert_eq!(
        text,
        "template/manifest.ron: engine_api: `exports.scripts` needs engine api 0.2.19; `^0.2.18` admits 0.2.18"
    );
}

#[test]
fn the_scripted_victory_rule_parses_and_needs_a_script() {
    let scripted = "victory: Some(Scripted(defeat: [KeyUnitsLost(units: [\"template:hq\"])]))";
    let from = "victory: Some(LastTeamStanding(defeat: [KeyUnitsLost(units: [\"template:hq\"])]))";
    let dir = edited("scripted", &[("match.ron", from, scripted)]);
    let output = pack(&dir);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    // An empty defeat list is valid too.
    let dir = edited(
        "scripted-empty",
        &[("match.ron", from, "victory: Some(Scripted(defeat: []))")],
    );
    assert_eq!(pack(&dir).status.code(), Some(0));
    // Without a script, nothing can decide.
    let text = refused(
        "scripted-no-script",
        &[
            ("match.ron", from, scripted),
            (
                "manifest.ron",
                "        scripts: [\"scripts/main.rn\"],\n",
                "",
            ),
            (
                "manifest.ron",
                "capabilities: [\"scripts.server\"]",
                "capabilities: []",
            ),
        ],
    );
    assert!(text.contains("`Scripted` needs a script"), "{text}");
    // An old requirement is refused with the row of the variant or of the scripts list.
    let text = refused(
        "scripted-old",
        &[
            ("match.ron", from, scripted),
            (
                "manifest.ron",
                "engine_api: \"^0.2.19\"",
                "engine_api: \"^0.2.18\"",
            ),
        ],
    );
    assert!(text.contains("needs engine api 0.2.19"), "{text}");
}

#[test]
fn the_help_text_names_the_script_rule() {
    let output = Command::new(env!("CARGO_BIN_EXE_turts-pack"))
        .arg("--help")
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("The script rule (API 0.2.19)"), "{text}");
}

/// S7 and design 3: the client reads no script. Its path (`content_for_catalog`, `visuals`) passes a
/// package whose script is not even text, and the archive hash still covers the script. The test
/// is red when the client path reads or compiles the scripts.
#[test]
fn the_client_path_ignores_the_script_and_the_hash_covers_it() {
    use turts_mod_runtime::archive::PackageArchive;
    use turts_mod_runtime::pack::pack_dir;

    let good = edited("client-good", &[]);
    let bad = edited("client-bad", &[]);
    fs::write(bad.join("scripts/main.rn"), [0xff, 0xfe, 0x00, 0x80]).expect("write bytes");
    let good = PackageArchive::parse(&pack_dir(&good).unwrap()).unwrap();
    let bad = PackageArchive::parse(&pack_dir(&bad).unwrap()).unwrap();
    for archive in [&good, &bad] {
        archive
            .content_for_catalog()
            .expect("the client path reads no script");
        archive.visuals().expect("the client path reads no script");
    }
    assert_ne!(good.hash, bad.hash, "the hash must cover the script");
    // The server path reads the script and refuses the bytes.
    let error = bad.scripts().unwrap_err().to_string();
    assert!(
        error.contains("scripts/main.rn") && error.contains("UTF-8"),
        "{error}"
    );
    assert_eq!(good.scripts().unwrap().len(), 1);
}
