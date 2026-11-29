//! Native client binary.
//!
//! `turts_client --server URL --ws URL [--headless] [test hooks]`, `turts_client --solo PACKAGE`,
//! or `turts_client` with no options (a window with the game menu). `--help` lists the options
//! (`turts_client::options::USAGE`). Exit codes: 0 ended well, 1 the client rejected a package or
//! the join, or the solo server did not start (the reason is on stderr), 2 the command line is wrong.

use std::process::ExitCode;

use turts_client::options::{USAGE, menu_options, parse_cli, wants_help};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if wants_help(&args) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    // No options at all: the game menu. Every other command line goes through `parse_cli`.
    let mut options = if args.is_empty() {
        menu_options()
    } else {
        match parse_cli(&args) {
            Ok(options) => options,
            Err(message) => {
                eprintln!("turts_client: {message}\nRun `turts_client --help` for the options.");
                return ExitCode::from(2);
            }
        }
    };
    // `--solo`: the server runs before the app is built, so the join starts at once. The value
    // stops the server when it drops, after the app has ended.
    let _solo_server = match start_solo(&mut options) {
        Ok(server) => server,
        Err(message) => {
            eprintln!("turts_client: {message}");
            return ExitCode::from(1);
        }
    };
    let mut app = turts_client::build_app(options);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let retained_player_id = app
            .world()
            .resource::<turts_client::ClientOpts>()
            .0
            .player_id
            .is_some();
        let has_window = !app
            .world()
            .resource::<turts_client::ClientOpts>()
            .0
            .headless;
        if has_window {
            turts_client::client_screens::install_native_reload(&mut app);
            if retained_player_id {
                app.insert_resource(turts_client::rejoin::RejoinController::for_stored_identity());
            }
        }
    }
    let exit = app.run();
    // The app drops the menu's server with its world. The server of `--solo` (`_solo_server`) is
    // declared before the app, so it drops after it, at the end of `main`.
    drop(app);
    match exit {
        bevy::app::AppExit::Success => ExitCode::SUCCESS,
        bevy::app::AppExit::Error(code) => ExitCode::from(code.get()),
    }
}

/// Start the server of `--solo` and put its addresses in `options`. `None` without `--solo`.
#[cfg(not(target_family = "wasm"))]
fn start_solo(
    options: &mut turts_client::options::ClientOptions,
) -> Result<Option<turts_client::solo::SoloServer>, String> {
    let Some(solo) = options.solo.clone() else {
        return Ok(None);
    };
    let server = turts_client::solo::SoloServer::start(&solo, options.server_bin.as_deref())?;
    eprintln!(
        "turts_client: solo server pid {} at {} {}",
        server.pid(),
        server.http_url,
        server.ws_url
    );
    options.server_url = server.http_url.clone();
    options.ws_url = server.ws_url.clone();
    Ok(Some(server))
}

/// The browser has no child processes: `--solo` is a native option.
#[cfg(target_family = "wasm")]
fn start_solo(_: &mut turts_client::options::ClientOptions) -> Result<Option<()>, String> {
    Ok(None)
}
