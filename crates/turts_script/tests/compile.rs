//! A1 (crate part): compile errors carry the file and the line; entry points are checked.
//! Each test is red when the diagnostic has no line or the wrong file, or when the check of
//! `init` / `on_events` is missing.

mod common;

use common::file;
use turts_script::{ScriptErrorKind, ScriptRuntime, check_sources};

const GOOD: &str =
    "pub fn init(game) { #{ n: 0 } }\npub fn on_events(state, game, events) { state }\n";

#[test]
fn a_good_script_compiles() {
    check_sources(&[file("scripts/main.rn", GOOD)]).unwrap();
}

#[test]
fn a_syntax_error_names_the_file_and_the_line() {
    let text = "pub fn init(game) {\n    #{ n: 0 }\n}\n\npub fn on_events(state, game, events) {\n    let x = ;\n    state\n}\n";
    let error = check_sources(&[file("scripts/main.rn", text)]).unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::Syntax, "{error}");
    assert_eq!(error.file.as_deref(), Some("scripts/main.rn"));
    assert_eq!(error.line, Some(6), "{error}");
}

#[test]
fn the_error_of_the_second_file_names_the_second_file() {
    let helper = "pub fn helper(x) {\n    x +\n}\n";
    let error = check_sources(&[
        file("scripts/main.rn", GOOD),
        file("scripts/helper.rn", helper),
    ])
    .unwrap_err();
    assert_eq!(error.file.as_deref(), Some("scripts/helper.rn"), "{error}");
    assert!(
        error.line.is_some_and(|line| (2..=3).contains(&line)),
        "{error}"
    );
}

#[test]
fn a_call_to_a_function_that_does_not_exist_names_the_function_and_the_line() {
    let text = "pub fn init(game) {\n    #{ n: nothing_here(3) }\n}\npub fn on_events(state, game, events) { state }\n";
    let error = check_sources(&[file("scripts/main.rn", text)]).unwrap_err();
    assert_eq!(error.line, Some(2), "{error}");
    assert!(error.message.contains("nothing_here"), "{error}");
}

#[test]
fn a_missing_init_is_refused() {
    let text = "pub fn on_events(state, game, events) { state }\n";
    let error = check_sources(&[file("scripts/main.rn", text)]).unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::Missing);
    assert!(error.message.contains("init"), "{error}");
}

#[test]
fn a_missing_on_events_is_refused() {
    let text = "pub fn init(game) { #{} }\n";
    let error = check_sources(&[file("scripts/main.rn", text)]).unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::Missing);
    assert!(error.message.contains("on_events"), "{error}");
}

#[test]
fn an_entry_point_with_the_wrong_number_of_arguments_is_refused() {
    let text = "pub fn init(game) { #{} }\npub fn on_events(state, events) { state }\n";
    let error = check_sources(&[file("scripts/main.rn", text)]).unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::Missing);
    assert!(
        error.message.contains("on_events(state, game, events)"),
        "{error}"
    );
}

#[test]
fn files_share_one_unit_and_can_call_each_other() {
    let main = "pub fn init(game) { #{ n: helper(2) } }\npub fn on_events(state, game, events) { state }\n";
    let helper = "pub fn helper(x) { x * 21 }\n";
    let mut runtime = ScriptRuntime::new(
        &[
            file("scripts/main.rn", main),
            file("scripts/helper.rn", helper),
        ],
        1,
        Default::default(),
    )
    .unwrap();
    runtime.init(&common::MockHost::new(0)).unwrap();
    let state = format!("{:?}", runtime.state().unwrap());
    assert!(state.contains("Int(42)"), "{state}");
}

#[test]
fn too_many_files_or_too_many_bytes_are_refused() {
    let many: Vec<_> = (0..17)
        .map(|i| file(&format!("scripts/f{i}.rn"), ""))
        .collect();
    assert!(check_sources(&many).unwrap_err().message.contains("16"));
    let big = file("scripts/big.rn", &" ".repeat(256 * 1024 + 1));
    assert!(
        check_sources(&[big])
            .unwrap_err()
            .message
            .contains("262144")
    );
}
