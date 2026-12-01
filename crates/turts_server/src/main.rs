//! Headless authoritative server: loads the game package, serves HTTP, and runs the fixed-tick
//! simulation with lightyear sessions.

// The allocator of the host: see `docs/measurements/audit-speed.md` (the audit of a long match is 2.4 times
// slower with the glibc allocator, because the host and the audit coders free what the other allocated).
#[cfg(not(target_env = "msvc"))]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

mod actor_accounting;
mod actors;
mod boot;
#[cfg(test)]
mod bot_profile;
mod bots;
mod command_script;
mod computer;
mod config;
mod disconnect;
mod economylog;
mod export;
mod http;
mod lobby;
mod match_result;
mod matchrecord;
mod net;
mod orderlog;
mod orders;
mod outbound;
mod parent_watch;
mod permissions;
mod room;
mod script_convert;
mod script_hook;
mod script_host;
#[cfg(test)]
mod script_host_tests;
mod script_view;
mod session;
mod session_diagnostics;
mod stats;
mod synthetic;
#[cfg(test)]
#[path = "../tests/terrain_group/peer_sessions.rs"]
mod terrain_peer_sessions;
mod ticklog;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use bevy::app::{App, AppExit, FixedLast, Last, PluginGroup, ScheduleRunnerPlugin};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::prelude::{MessageWriter, MinimalPlugins, Res, ResMut, Resource};
use bevy::time::TimeUpdateStrategy;
use lightyear::prelude::server::ServerPlugins;
use turts_net_lightyear::{ProtocolPlugin, tick_duration};
use turts_sim::{AuditTrail, SimPlugin, Tick as SimTick, audit_state};

use crate::session::Advertised;
use turts_sim::initialize_completed_world;

fn main() {
    if let Err(message) = run() {
        eprintln!("turts_server: {message}");
        std::process::exit(1);
    }
}

/// The app with its time, lightyear and simulation plugins: the one the process runs. The frame
/// clamp and the timestep that bound a catch-up burst come from here (see `frame_tests`).
fn base_app(tick_hz: u16, frame_wait: Duration) -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins.set(ScheduleRunnerPlugin::run_loop(frame_wait)));
    app.add_plugins(ServerPlugins {
        tick_duration: tick_duration(tick_hz),
    });
    app.add_plugins(ProtocolPlugin);
    app.add_plugins(SimPlugin { tick_hz });
    app
}

/// Compile the scripts of the package and install the script step (design 4, 8). A compile error
/// refuses the start of the match with the file and the line. A package with no script gets no
/// script host. The seed of the match is the one in `server.ron`, or one from the operating system.
fn install_script(
    app: &mut App,
    booted: &boot::Booted,
    cfg: &config::HostConfig,
    cli: &config::Cli,
) -> Result<(), String> {
    let scripts = booted
        .archive
        .scripts()
        .map_err(|error| error.to_string())?;
    if scripts.is_empty() {
        return Ok(());
    }
    let seed = match cfg.match_seed {
        Some(seed) => seed,
        None => getrandom::u64().map_err(|e| format!("cannot obtain a match seed: {e}"))?,
    };
    script_host::install(
        app,
        script_host::ScriptSetup {
            files: scripts
                .into_iter()
                .map(|(path, text)| turts_script::SourceFile { path, text })
                .collect(),
            seed,
            limits: turts_script::Limits::default(),
            mode: script_host::ScriptExecutionMode::Live,
            tape: None,
            log_path: cli.script_log.clone(),
        },
    )?;
    eprintln!("turts_server: script runs with match seed {seed}");
    Ok(())
}

/// Stop the app with exit code 0 after this many ticks (`--run-ticks`).
#[derive(Resource)]
struct RunTicks(u32);

/// How long `--exit-at-match-end` waits after the match is over before it exits. The final
/// snapshot with the result is queued in the `FixedLast` of the end tick
/// (`outbound::send_final_snapshots`) and lightyear sends it in the `PostUpdate` of the same frame,
/// on the reliable channel. 2 seconds are many frames (1 ms each) and several round trips for a
/// resend of a lost packet.
const MATCH_END_EXIT_DELAY: Duration = Duration::from_secs(2);

/// `--exit-at-match-end`: when the exit is due. `None` until the match is over.
#[derive(Resource)]
struct ExitAtMatchEnd {
    delay: Duration,
    due: Option<Instant>,
}

/// Boot the package, serve HTTP and the WebSocket, and run until the process ends.
fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if config::wants_help(&args) {
        println!("{}", config::HELP);
        return Ok(());
    }
    let cli = config::parse_cli(&args)?;
    let mut cfg = config::read_config(&cli.config)?;
    // `--replay` runs a recorded match again with no network, no bot and no script.
    if let Some(record) = cli.replay.as_deref() {
        println!("{}", matchrecord::run_replay_command(&cfg, record)?);
        return Ok(());
    }
    let bytes = std::fs::read(&cfg.game_package)
        .map_err(|error| format!("cannot read `{}`: {error}", cfg.game_package))?;
    let ws_addr: SocketAddr = cfg
        .ws_listen
        .parse()
        .map_err(|error| format!("ws_listen `{}`: {error}", cfg.ws_listen))?;
    // The HTTP socket is bound first. A `http_listen` with port 0 gets a free port from the system, and the
    // package (the lockfile URLs are built from `public_url`) is booted with the real port.
    let http_socket = http::bind_http(cfg.http_addr())?;
    cfg.resolve_http_port(
        http_socket
            .local_addr()
            .map_err(|error| format!("cannot read the HTTP address: {error}"))?,
    );

    // `--max-speed`: no wait between frames, and every frame adds exactly one tick of time
    // (`FixedTimesteps(1)`), so the fixed loop runs one tick for each frame with no sleep.
    let frame_wait = if cli.max_speed {
        Duration::ZERO
    } else {
        Duration::from_millis(1)
    };
    let mut app = base_app(cfg.tick_hz, frame_wait);
    if cli.max_speed {
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
    }

    let booted = std::sync::Arc::new(
        boot::boot_with_options(app.world_mut(), &cfg, &bytes, &cli.slot_options)
            .map_err(|error| error.to_string())?,
    );
    let server_catalog = booted
        .archive
        .content()
        .map_err(|error| error.to_string())?;
    let bot_configuration = computer::configuration(
        &cfg,
        &cli,
        &server_catalog,
        &booted.archive.manifest.id,
        app.world().get_resource::<turts_sim::MatchOptions>(),
    )?;
    if cli.max_speed {
        config::check_max_speed(&bot_configuration)?;
    }
    if cli.exit_at_match_end
        && app
            .world()
            .get_resource::<turts_sim::outcome::MatchOutcomes>()
            .is_none()
    {
        return Err(
            "--exit-at-match-end: the package has no victory rule, so the match never ends".into(),
        );
    }
    app.insert_resource(orders::ServerCatalog(server_catalog));
    // The names of the slots on the result screen: the computer slots and the text of each lobby choice.
    app.insert_resource(match_result::ResultNames::new(
        &booted
            .archive
            .match_defs()
            .map_err(|error| error.to_string())?
            .first()
            .map_or_else(Vec::new, |(_, definition)| definition.options.clone()),
        bot_configuration.iter().map(|bot| bot.slot),
    ));
    app.insert_resource(stats::generate_match_id());
    install_script(&mut app, &booted, &cfg, &cli)?;
    let policy = cfg.start_policy.unwrap_or_else(|| {
        booted
            .archive
            .match_defs()
            .expect("boot validated match definitions")
            .first()
            .map_or(turts_mod_api::StartPolicy::Immediate, |(_, definition)| {
                definition.start
            })
    });
    if !bot_configuration.is_empty() && policy != turts_mod_api::StartPolicy::Immediate {
        return Err("public bots require the Immediate start policy; ready-lobby bot administration is not implemented".into());
    }
    if policy == turts_mod_api::StartPolicy::Immediate {
        app.insert_resource(turts_sim::MatchConfig::immediate(cfg.tick_hz));
    } else {
        let palettes = booted
            .archive
            .interfaces()
            .map_err(|error| error.to_string())?;
        let colours = palettes
            .first()
            .map(|(_, interface)| &interface.slot_colours)
            .ok_or("a lobby needs an interface palette")?;
        turts_mod_runtime::content::validate_lobby_palette(colours)?;
        let mut hosted = lobby::HostedLobby::new(policy, colours.len() as u8);
        if let Some((_, definition)) = booted
            .archive
            .match_defs()
            .map_err(|error| error.to_string())?
            .first()
            .filter(|(_, definition)| !definition.options.is_empty())
        {
            hosted = hosted.with_options(definition, booted.clone());
        }
        app.insert_resource(hosted);
    }
    if let Some(config) = app
        .world()
        .get_resource::<turts_sim::MatchConfig>()
        .cloned()
    {
        let match_id = app.world().resource::<stats::MatchId>().0;
        turts_sim::visibility::initialize_context(app.world_mut(), match_id, &config.teams)?;
        turts_sim::initialize_completed_world(app.world_mut());
    }
    let package = &booted.archive.manifest;
    eprintln!(
        "turts_server: package {} {}, lockfile {}",
        package.id, package.version, booted.lockfile_hash
    );
    let advertised = Advertised {
        lockfile_hash: booted.lockfile_hash.clone(),
        tick_hz: cfg.tick_hz,
    };
    let static_dir = cfg.static_dir.as_ref().map(PathBuf::from);
    // The HTTP thread runs for the life of the process; the app loop below keeps the process up.
    drop(http::serve_http(http_socket, booted.clone(), static_dir));

    session::install(&mut app, advertised);
    disconnect::install(&mut app, cfg.disconnect_grace_secs, cfg.tick_hz);
    bots::install_with_limits(&mut app, &bot_configuration, cfg.bot_limits)?;
    command_script::install(&mut app, cli.command_script.as_deref())?;
    orderlog::install(&mut app, cli.order_log.as_deref())?;
    outbound::install(&mut app);
    outbound::knowledge::install_trace(&mut app, cli.send_trace.as_deref())?;
    net::install(&mut app, cfg.http_addr(), ws_addr);
    ticklog::install(&mut app, &cli);
    stats::install(&mut app, &cli)?;
    synthetic::install(&mut app, &cli);
    if cli.exit_when_stdin_closes {
        parent_watch::install(&mut app);
    }
    initialize_completed_world(app.world_mut());
    if let Some(path) = cli.record.as_deref() {
        matchrecord::install(&mut app, path, &bytes, cli.run_ticks)?;
    }
    let mut audit_handle = None::<economylog::AuditHandle>;
    if cli.economy_log.is_some() || cli.audit {
        {
            let mut trail = app.world_mut().resource_mut::<AuditTrail>();
            trail.enable();
            // The plumbing of the host (the sink, the bot actors) is written in every tick and is no state of
            // the match: a write of it must not make the audit build a new state.
            trail.ignore_resources_named("turts_server::");
        }
        let initial = audit_state(app.world_mut());
        let trail = app.world().resource::<AuditTrail>();
        let sink = economylog::EconomyLogSink::create_with(
            cli.economy_log.as_deref(),
            cli.audit,
            trail,
            initial,
        )
        .map_err(|error| format!("cannot start the economy audit: {error}"))?;
        audit_handle = sink.audit_handle();
        app.insert_resource(sink);
    }
    if let Some(ticks) = cli.run_ticks {
        app.insert_resource(RunTicks(ticks));
        app.add_systems(
            FixedLast,
            (
                economylog::capture_completed_tick.after(session::ParticipantTraceComplete),
                economylog::exit_on_audit_failure,
                exit_after_ticks,
            )
                .chain(),
        );
    } else {
        app.add_systems(
            FixedLast,
            (
                economylog::capture_completed_tick.after(session::ParticipantTraceComplete),
                economylog::exit_on_audit_failure,
            )
                .chain(),
        );
    }

    if cli.exit_at_match_end {
        app.insert_resource(ExitAtMatchEnd {
            // With `--max-speed` a bot plays every slot, so no client waits for the result.
            delay: if cli.max_speed {
                Duration::ZERO
            } else {
                MATCH_END_EXIT_DELAY
            },
            due: None,
        });
        app.add_systems(Last, exit_at_match_end.before(stats::StatsWrite));
    }

    // `App::run` empties the app and drops its world. A system of the last frame copies the errors of
    // the match record and of the bot host to a handle that this function keeps.
    let post_run = PostRunErrors::default();
    app.insert_resource(post_run.clone());
    app.add_systems(Last, collect_post_run_errors);
    let result = match app.run() {
        AppExit::Success => Ok(()),
        AppExit::Error(code) => Err(format!("the app stopped with exit code {code}")),
    };
    // `App::run` has emptied the app and dropped its world, so the sink is gone and the channel of the
    // audit is closed: the thread runs the checks of the end of the log and gives its verdict.
    if let Some(verdict) = audit_handle.and_then(|handle| handle.verdict()) {
        match verdict {
            Ok(summary) => eprintln!(
                "turts_server: AUDIT OK: {} records, {} ticks, {} technologies, {} conversions",
                summary.records, summary.ticks, summary.technologies, summary.conversions
            ),
            Err(message) => return Err(format!("AUDIT FAILED: {message}")),
        }
    }
    let (record_error, bot_error) = post_run.errors();
    if let Some(error) = record_error {
        return Err(format!("match record failed: {error}"));
    }
    if let Some(error) = bot_error {
        return Err(format!("public bot host failed: {error}"));
    }
    result
}

/// The errors that the checks after `App::run` report: the first failure of the match record and
/// the first failure of the bot host. The world of the app is gone when those checks run, so a system
/// of the last frame (`collect_post_run_errors`) keeps them here.
#[derive(Resource, Clone, Default)]
struct PostRunErrors(std::sync::Arc<std::sync::Mutex<(Option<String>, Option<String>)>>);

impl PostRunErrors {
    fn errors(&self) -> (Option<String>, Option<String>) {
        self.0.lock().map_or_else(
            |poisoned| poisoned.into_inner().clone(),
            |held| held.clone(),
        )
    }
}

fn collect_post_run_errors(
    recorder: Option<Res<matchrecord::MatchRecorder>>,
    execution: Option<Res<bots::BotExecution>>,
    errors: Res<PostRunErrors>,
) {
    let mut held = errors
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if held.0.is_none() {
        held.0 = recorder.and_then(|recorder| recorder.error.clone());
    }
    if held.1.is_none() {
        held.1 = execution.and_then(|execution| execution.error.clone());
    }
}

/// `--run-ticks N`: ask the app to exit once the simulation has run N ticks. The app finishes
/// the frame first, so a frame that ran several catch-up ticks can end a few ticks past N.
fn exit_after_ticks(tick: Res<SimTick>, limit: Res<RunTicks>, mut exit: MessageWriter<AppExit>) {
    if tick.0 >= limit.0 {
        exit.write(AppExit::Success);
    }
}

/// `--exit-at-match-end`: once the match is over, ask the app to exit after the delay. It runs in
/// `Last`, before the statistics write, so the final `--stats` file holds the result.
fn exit_at_match_end(
    outcomes: Option<Res<turts_sim::outcome::MatchOutcomes>>,
    mut exit_at: ResMut<ExitAtMatchEnd>,
    mut exit: MessageWriter<AppExit>,
) {
    if !outcomes.is_some_and(|state| state.end_tick.is_some()) {
        return;
    }
    let delay = exit_at.delay;
    if Instant::now() >= *exit_at.due.get_or_insert_with(|| Instant::now() + delay) {
        exit.write(AppExit::Success);
    }
}

/// The errors of the last frame reach the checks after the run. Red when `collect_post_run_errors` keeps
/// nothing (the checks then read an empty world, as before).
#[cfg(test)]
mod post_run_tests {
    use super::*;

    #[test]
    #[allow(clippy::field_reassign_with_default)] // `BotExecution` has a private field.
    fn a_bot_host_error_reaches_the_checks_after_the_run() {
        let mut app = App::new();
        let errors = PostRunErrors::default();
        app.insert_resource(errors.clone());
        let mut execution = bots::BotExecution::default();
        execution.error = Some("the bot host broke".into());
        app.insert_resource(execution);
        app.add_systems(Last, collect_post_run_errors);
        assert_eq!(errors.errors(), (None, None), "nothing before the frame");
        app.update();
        let (record, bots) = errors.errors();
        assert_eq!(record, None);
        assert_eq!(bots.as_deref(), Some("the bot host broke"));
        // The world is dropped, as `App::run` does: the handle still holds the error.
        drop(app);
        assert_eq!(errors.errors().1.as_deref(), Some("the bot host broke"));
    }
}

/// The client reorder grace (`turts_client::replica::max_catchup_ticks`) rests on two facts about
/// this app. These tests read them from the app that `run` builds, so a change goes red here.
#[cfg(test)]
mod frame_tests {
    use super::*;
    use bevy::prelude::{PostUpdate, Schedules};
    use bevy::time::{Fixed, Time, Virtual};

    /// The app after its plugins finished and one frame ran (the Startup systems have run).
    fn running_app(tick_hz: u16) -> App {
        let mut app = base_app(tick_hz, Duration::from_millis(1));
        app.finish();
        app.cleanup();
        app.update();
        app
    }

    #[test]
    fn server_frame_clamp_and_timestep_are_pinned() {
        for hz in [20u16, 30, 60] {
            let app = running_app(hz);
            let virtual_time = app.world().resource::<Time<Virtual>>();
            assert_eq!(
                virtual_time.max_delta(),
                Duration::from_millis(250),
                "Time<Virtual> max_delta of the server app: the grace assumes 250 ms"
            );
            assert_eq!(
                app.world().resource::<Time<Fixed>>().timestep(),
                tick_duration(hz),
                "Time<Fixed> timestep of the server app is the tick duration"
            );
        }
    }

    /// One flush for each frame: lightyear sends in `PostUpdate`, once a frame, never in the fixed
    /// schedules (`lightyear_transport-0.31.0/src/plugin.rs:674-679`, `Self::buffer_send`).
    #[test]
    fn lightyear_flushes_once_a_frame_in_post_update() {
        let app = running_app(20);
        let schedules = app.world().resource::<Schedules>();
        let sends = |label| {
            schedules
                .iter()
                .filter(|(l, _)| format!("{l:?}") == label)
                .map(|(_, schedule)| {
                    schedule
                        .systems()
                        .map(|systems| {
                            systems
                                .filter(|(_, system)| {
                                    system.name().to_string().contains("buffer_send")
                                })
                                .count()
                        })
                        .unwrap_or(0)
                })
                .sum::<usize>()
        };
        assert_eq!(
            sends(format!("{:?}", PostUpdate)),
            1,
            "one transport send in PostUpdate"
        );
        for fixed in [
            "FixedFirst",
            "FixedPreUpdate",
            "FixedUpdate",
            "FixedPostUpdate",
            "FixedLast",
        ] {
            assert_eq!(sends(fixed.to_string()), 0, "no transport send in {fixed}");
        }
    }
}
