//! The hook point of the script step in the tick (design 14.6 and 14.11).
//!
//! The order of `FixedPreUpdate` between `Construction` and `Commands` is:
//!
//! 1. `SimSet::Construction` (the sim).
//! 2. `disconnect::watch_connections`: the forfeit of a player who did not come back. It is the
//!    first write of the host, so that a script never meets half of it in the same tick.
//! 3. The replay `prepare` (`bots/replay.rs`): it injects the recorded inputs of the tick.
//! 4. `ScriptStep`: the script step of the next build step. One exclusive system runs here. It
//!    reads the committed events of the tick before and queues game operations in
//!    `turts_sim::gameops::GameOpQueue`. No system is in this set yet.
//! 5. `SimSet::GameOps` (the sim): it applies the queued game operations.
//! 6. The bots `drive`, then `session::admit_player_commands`, then `actors::dispatch_staged`,
//!    then `command_script::apply_script` (the file test hook). Each of them is after
//!    `SimSet::GameOps` and before `SimSet::Commands`.
//!
//! Bots read the completed world of the tick before, so they do not see a game operation of
//! the same tick in their observation; only the live validation of their commands sees it
//! (design 14.11). The edge `dispatch_staged` before `apply_script` is explicit: both write
//! `CommandQueue`, and nothing ordered them before.

use bevy::{
    app::{App, FixedPreUpdate},
    ecs::schedule::{IntoScheduleConfigs, SystemSet},
};
use turts_sim::SimSet;

/// The set of the script step. A system of the script host goes `.in_set(ScriptStep)`.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ScriptStep;

/// Place `ScriptStep` between `Construction` and `GameOps`. Calling it twice is harmless.
pub(crate) fn install(app: &mut App) {
    // The same run conditions as the sets of the simulation: the match has started and is not over.
    app.configure_sets(
        FixedPreUpdate,
        ScriptStep
            .after(SimSet::Construction)
            .before(SimSet::GameOps)
            .run_if(turts_sim::match_started)
            .run_if(turts_sim::outcome::match_running),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::schedule::{LogLevel, ScheduleBuildSettings, Schedules};
    use bevy::ecs::world::World;
    use std::fs;

    /// Initialize `FixedPreUpdate` with the ambiguity check set to an error. Nothing runs.
    fn build(mut app: App) -> Result<(), String> {
        let mut schedule = app
            .world_mut()
            .resource_mut::<Schedules>()
            .remove(FixedPreUpdate)
            .expect("FixedPreUpdate exists");
        schedule.set_build_settings(ScheduleBuildSettings {
            ambiguity_detection: LogLevel::Error,
            ..Default::default()
        });
        schedule
            .initialize(app.world_mut())
            .map(|_| ())
            .map_err(|error| format!("{error:?}"))
    }

    fn script_step_system(_world: &mut World) {}

    /// An app with every system of the gap installed through its own install code: the script
    /// step, `GameOps`, the bots `drive`, the replay `prepare`, `admit_player_commands`,
    /// `dispatch_staged`, `apply_script` and the forfeit `watch_connections`. A test on a subset
    /// does not count (design 14.11).
    fn full_app(script_step: bool) -> (App, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "turts_script_hook_{}_{}_{script_step}.json",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));
        fs::write(&path, b"[]").unwrap();
        let mut app = App::new();
        app.add_plugins(bevy::time::TimePlugin)
            .add_plugins(turts_sim::SimPlugin { tick_hz: 20 })
            .insert_resource(turts_sim::MatchConfig::immediate(20));
        crate::session::install(
            &mut app,
            crate::session::Advertised {
                lockfile_hash: String::new(),
                tick_hz: 20,
            },
        );
        crate::actors::install(&mut app);
        // The forfeit of the host (`watch_connections`) is one of the systems of the gap.
        crate::disconnect::install(&mut app, Some(2), 20);
        crate::command_script::install(&mut app, Some(&path)).unwrap();
        crate::bots::add_drive_system(&mut app);
        crate::bots::replay::add_prepare_system(&mut app);
        if script_step {
            // The real script step, installed through its own install code (design 14.11).
            crate::script_host::install(
                &mut app,
                crate::script_host::ScriptSetup {
                    files: vec![turts_script::SourceFile {
                        path: "scripts/main.rn".into(),
                        text: "pub fn init(game) { #{} }\npub fn on_events(state, game, events) { state }".into(),
                    }],
                    seed: 1,
                    limits: turts_script::Limits::default(),
                    mode: crate::script_host::ScriptExecutionMode::Live,
                    tape: None,
                    log_path: None,
                },
            )
            .unwrap();
        }
        (app, path)
    }

    /// A15. Red when the script step has no order against one of the systems of the gap: the
    /// systems are exclusive, so an edge that is missing is an ambiguity, and the check makes
    /// it an error. The app holds the real systems: the script step of the host (`script_host`),
    /// `GameOps`, the bots `drive`, the replay `prepare`, `admit_player_commands`,
    /// `dispatch_staged`, `apply_script` and the forfeit `watch_connections`. Red on the build before
    /// this change (no `ScriptStep`, no edge between `dispatch_staged` and `apply_script`; the
    /// forfeit had no order against `ScriptStep`, `GameOps` and the replay `prepare`).
    #[test]
    fn a15_the_systems_of_the_gap_between_construction_and_commands_have_one_total_order() {
        let (app, path) = full_app(true);
        build(app).unwrap();
        fs::remove_file(path).unwrap();
    }

    /// The probe of the check itself: a script step that is not in `ScriptStep` and has no other
    /// order is ambiguous with the others. Red when the check cannot go red.
    #[test]
    fn a15_the_check_goes_red_for_a_system_with_no_order() {
        let (mut app, path) = full_app(false);
        app.add_systems(FixedPreUpdate, script_step_system);
        let error = build(app).unwrap_err();
        assert!(
            error.contains("Ambig") || error.contains("ambig"),
            "{error}"
        );
        fs::remove_file(path).unwrap();
    }
}
