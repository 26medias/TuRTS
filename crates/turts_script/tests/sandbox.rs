//! A10: a script cannot reach a file, the clock, the network, the environment, a process, or any
//! output. Each probe is a script that tries; the probe is red when the script compiles or runs.
//! The probes are red on a build that installs a module with that capability.

mod common;

use common::{MockHost, file, runtime};
use turts_script::{ScriptErrorKind, ScriptRuntime, check_sources};

fn compile(body: &str) -> Result<(), turts_script::ScriptError> {
    let text = format!(
        "pub fn init(game) {{ {body} #{{}} }}\npub fn on_events(state, game, events) {{ state }}\n"
    );
    check_sources(&[file("scripts/main.rn", &text)])
}

fn refused(body: &str) {
    let error = compile(body).expect_err(&format!("this script compiled, but it must not: {body}"));
    assert_eq!(error.kind, ScriptErrorKind::Syntax, "{body}: {error}");
    assert_eq!(error.line, Some(1), "{body}: {error}");
}

#[test]
fn the_probe_scripts_compile_when_they_use_nothing_forbidden() {
    compile("let x = [1, 2, 3].len(); let y = std::fmt::format!(\"{}\", x);").unwrap();
}

#[test]
fn no_file() {
    refused("let t = std::fs::read_to_string(\"/etc/passwd\");");
    refused("let t = std::fs::File::open(\"/etc/passwd\");");
    refused("let t = std::path::Path::new(\"/etc\");");
}

#[test]
fn no_clock() {
    refused("let t = std::time::Instant::now();");
    refused("let t = std::time::SystemTime::now();");
    refused("let t = std::time::Duration::from_secs(1);");
}

#[test]
fn no_network() {
    refused("let t = std::net::TcpStream::connect(\"127.0.0.1:80\");");
    refused("let t = std::net::UdpSocket::bind(\"127.0.0.1:0\");");
    refused("let t = std::http::get(\"http://example.com\");");
}

#[test]
fn no_environment_and_no_process() {
    refused("let t = std::env::var(\"HOME\");");
    refused("let t = std::env::args();");
    refused("let t = std::process::Command::new(\"sh\");");
    refused("let t = std::process::exit(1);");
    refused("let t = std::thread::spawn(|| 1);");
}

#[test]
fn no_output_and_no_input() {
    // Output is not a file, but a script must not write to the console of the server.
    for body in [
        "print(\"x\");",
        "println(\"x\");",
        "dbg(1);",
        "let t = std::io::stdin();",
    ] {
        match compile(body) {
            Err(error) => assert_eq!(error.kind, ScriptErrorKind::Syntax, "{body}: {error}"),
            Ok(()) => panic!("`{body}` compiles: the sandbox has an output or input hole"),
        }
    }
}

#[test]
fn no_import_of_a_file_module() {
    // `mod x;` would load `x.rn` from disk with the default source loader. This test cannot go
    // red on its own: the sources have no path, so the default loader fails too (checked: the test
    // stays green without `NoFiles`). The loader `NoFiles` is defence in depth.
    let text =
        "mod helper;\npub fn init(game) { #{} }\npub fn on_events(state, game, events) { state }\n";
    let error =
        check_sources(&[file("scripts/main.rn", text)]).expect_err("a file module compiled");
    assert_eq!(error.kind, ScriptErrorKind::Syntax, "{error}");
}

#[test]
fn the_game_value_has_no_method_that_reaches_the_host_system() {
    for method in ["read_file", "now", "env", "exec", "open", "connect"] {
        let text = format!(
            "pub fn init(game) {{ #{{}} }}\npub fn on_events(state, game, events) {{ game.{method}(\"x\"); state }}\n"
        );
        let mut runtime =
            ScriptRuntime::new(&[file("scripts/main.rn", &text)], 1, Default::default()).unwrap();
        let host = MockHost::new(1);
        runtime.init(&host).unwrap();
        let error = runtime.on_events(&host, &[common::timer("a")]).unwrap_err();
        assert_eq!(error.kind, ScriptErrorKind::Runtime, "{method}: {error}");
        assert!(
            error.message.contains("the methods are"),
            "{method}: {error}"
        );
        assert_eq!(error.line, Some(2), "{method}: {error}");
    }
}

#[test]
fn the_only_random_source_is_the_seeded_one() {
    let text = "pub fn init(game) { #{ r: [] } }
pub fn on_events(state, game, events) {
    let i = 0;
    while i < 8 { state.r.push(game.random(1000)); i += 1; }
    state
}
";
    let run = |seed: u64| {
        let mut runtime =
            ScriptRuntime::new(&[file("scripts/main.rn", text)], seed, Default::default()).unwrap();
        let host = MockHost::new(1);
        runtime.init(&host).unwrap();
        runtime.on_events(&host, &[common::timer("a")]).unwrap();
        runtime.on_events(&host, &[common::timer("a")]).unwrap();
        runtime.state().unwrap().clone()
    };
    assert_eq!(run(5), run(5));
    assert_ne!(run(5), run(6));
}

/// The default Rune context has `HashMap` and `HashSet`. They iterate in a random order for each
/// new map (two runtimes of one process gave two orders in the run that found this), which is a
/// hidden input (S6). The script context leaves the collections out.
#[test]
fn no_hash_map_and_no_hash_set() {
    refused("let m = std::collections::HashMap::new();");
    refused("let m = std::collections::HashSet::new();");
    refused("use std::collections::HashMap; let m = HashMap::new();");
}

#[test]
fn objects_iterate_in_the_same_order_in_two_runtimes() {
    // The object `#{}` is the map of a script. Its order must be the same in each runtime.
    let text = "pub fn init(game) { #{} }
pub fn on_events(state, game, events) {
    let m = #{};
    let i = 0;
    while i < 200 { m.insert(`key${i}`, i); i += 1; }
    let out = [];
    for (k, v) in m { out.push(k); }
    #{ order: out }
}
";
    let run = || {
        let mut runtime = ScriptRuntime::new(
            &[file("scripts/main.rn", text)],
            1,
            turts_script::Limits {
                instructions_base: 100_000,
                ..Default::default()
            },
        )
        .unwrap();
        let host = MockHost::new(1);
        runtime.init(&host).unwrap();
        runtime.on_events(&host, &[common::timer("a")]).unwrap();
        runtime.state().unwrap().clone()
    };
    let first = run();
    assert_eq!(first, run());
    // The order is printed so that two processes can be compared (see the report).
    println!("OBJECT_ORDER {:x}", {
        let text = format!("{first:?}");
        text.bytes()
            .fold(0u64, |h, b| h.wrapping_mul(131).wrapping_add(u64::from(b)))
    });
}

#[test]
fn the_prelude_names_work_in_every_file_and_keep_the_line_numbers() {
    let main = "pub fn init(game) { #{ a: Some(1), b: helper() } }\npub fn on_events(state, game, events) { state }\n";
    let second = "pub fn helper() {\n    let v = Vec::new();\n    v.push(Ok(2));\n    v.len()\n}\n";
    let mut runtime = ScriptRuntime::new(
        &[
            file("scripts/main.rn", main),
            file("scripts/second.rn", second),
        ],
        1,
        Default::default(),
    );
    // Some(1) is an Option: it is not plain data, so init faults on the state, not on the compile.
    let error = runtime
        .as_mut()
        .unwrap()
        .init(&MockHost::new(1))
        .unwrap_err();
    assert_eq!(error.kind, ScriptErrorKind::State, "{error}");
    let bad = "pub fn init(game) { #{} }\npub fn on_events(state, game, events) {\n    let x = ;\n    state\n}\n";
    let error = check_sources(&[file("scripts/main.rn", bad)]).unwrap_err();
    assert_eq!(error.line, Some(3), "{error}");
}

#[test]
fn the_runtime_helper_builds_a_script() {
    runtime("pub fn init(game) { #{} }\npub fn on_events(state, game, events) { state }\n");
}
