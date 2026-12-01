//! Server statistics.
//!
//! `Stats` holds the counters that the session and outbound systems write. With `--stats PATH`
//! the server also times every tick and keeps PATH up to date: one JSON object on one line,
//! written every second and when the app exits. The file is replaced as a whole (a temporary
//! file, then a rename), so a reader never sees half a line. A kill without warning leaves the
//! file as it was after the last write. The object also holds `gameplay_entity_count`, the
//! number of entities with a `UnitId` (T3 reads it, M1 verify). It also holds the match result:
//! `match_state` (`"running"` or `"over"`), `match_end_tick` (null while the match runs) and
//! `match_outcomes` (one record for each slot), and `match_statistics` (`null` while the match runs; at
//! the end the `MatchResult` record: slots, outcomes, and the statistics of each slot). A package
//! with no victory rule has no result: the state stays `"running"` and the list is empty.
//! It also holds `unit_types`: for each slot that owns an entity, `alive` (the count of each unit type id, a
//! building under construction not included) and `under_construction` (the count of each building type
//! that is still a site). The neutral owner has its own row (`slot` 255). The rows are built once for each
//! write (once a second), from the unit list that the write already counts.
//! The explicit local hook also creates a private mode-0600 sibling JSONL session observer;
//! it is not exposed by the HTTP statistics endpoint.
//!
//! A tick is timed from `FixedFirst` to the end of `FixedLast`: the simulation, the change
//! collection and the sending of the deltas. The time between two ticks does not count. The
//! tick log is ordered after the timer, so `--tick-log` adds nothing to a tick time.

use std::collections::VecDeque;
use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bevy::app::{AppExit, FixedFirst, FixedLast, Last};
use bevy::prelude::*;
use turts_sim::economy::construction::ConstructionState;
use turts_sim::outcome::MatchOutcomes;
use turts_sim::{Owner, Tick, UnitId, UnitType, UnitTypes};

use crate::config::Cli;
use crate::outbound::{send_command_results, send_deltas};
use crate::session::Session;
use crate::session_diagnostics::{self, SessionDiagnostics};
use crate::synthetic::retarget;

/// How often the file is rewritten.
const WRITE_EVERY: Duration = Duration::from_secs(1);

/// The percentiles cover this many of the newest ticks (about 55 minutes at 20 Hz), so a
/// server that runs for days does not grow without bound.
const SAMPLE_WINDOW: usize = 1 << 16;

/// Bytes in a page for `/proc/self/statm`. Linux uses 4096 on x86-64 and on most arm64 kernels.
const PAGE_BYTES: u64 = 4096;

/// Counters since the start of the process.
#[derive(Resource, Default, Debug)]
pub struct Stats {
    /// `Hello` messages that the server decided (accepted or refused).
    pub hellos: u64,
    /// `ResyncRequest` messages from sessions.
    pub resync_requests: u64,
    /// The postcard size of every `WorldDelta` sent, summed over the sessions.
    pub delta_payload_bytes_total: u64,
}

#[derive(Resource, Clone, Copy, Debug)]
pub struct MatchId(pub u64);

pub fn generate_match_id() -> MatchId {
    let mut hasher = RandomState::new().build_hasher();
    std::process::id().hash(&mut hasher);
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .hash(&mut hasher);
    MatchId(hasher.finish())
}

/// The system that ends the timing of a tick. A system that must run after the timing
/// (the tick log) goes `.after(TickEnd)`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct TickEnd;

/// The system that writes the output file. A system that must run before the write goes
/// `.before(StatsWrite)` (`--exit-at-match-end`), so that the file holds its state.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct StatsWrite;

/// The tick times and the state of the output file.
#[derive(Resource)]
struct TickTimer {
    path: PathBuf,
    /// When the tick that runs now began.
    started: Instant,
    /// The times of the newest ticks, in microseconds, oldest first.
    samples: VecDeque<u32>,
    last_write: Instant,
    /// The time between two writes.
    every: Duration,
}

/// Add the statistics to the app. The counters always exist. The timing and the output exist
/// only with `--stats`.
pub fn install(app: &mut App, cli: &Cli) -> Result<(), String> {
    app.init_resource::<Stats>();
    let Some(path) = &cli.stats else {
        return Ok(());
    };
    let diagnostics = SessionDiagnostics::open(path).map_err(|error| {
        format!(
            "cannot create private session observer beside --stats `{}`: {error}",
            path.display()
        )
    })?;
    eprintln!(
        "turts_server: private session observer {} (mode 0600)",
        SessionDiagnostics::sibling_path(path).display()
    );
    app.insert_resource(diagnostics);
    app.add_observer(session_diagnostics::on_session_added);
    app.add_observer(session_diagnostics::on_session_removed);
    app.insert_resource(TickTimer {
        path: path.clone(),
        started: Instant::now(),
        samples: VecDeque::new(),
        last_write: Instant::now(),
        every: WRITE_EVERY,
    });
    app.add_systems(FixedFirst, tick_start.before(retarget));
    app.add_systems(
        FixedLast,
        tick_end
            .in_set(TickEnd)
            .after(send_command_results)
            .after(send_deltas),
    );
    app.add_systems(Last, write_when_due.in_set(StatsWrite));
    app.add_systems(Last, owner_checkpoint);
    Ok(())
}

/// Last: retain bounded private owner and active-epoch snapshots at the stats cadence.
fn owner_checkpoint(
    mut diagnostics: ResMut<SessionDiagnostics>,
    slots: Res<turts_sim::Slots>,
    match_id: Res<MatchId>,
    tick: Res<Tick>,
    sessions: Query<(Entity, &Session)>,
    mut last: Local<Option<Instant>>,
) {
    let now = Instant::now();
    if last
        .as_ref()
        .is_some_and(|previous| now.duration_since(*previous) < WRITE_EVERY)
    {
        return;
    }
    *last = Some(now);
    let active = sessions
        .iter()
        .map(|(entity, session)| (entity, session.player_id, session.slot));
    if let Err(error) = diagnostics.owner_checkpoint(&slots.owners(), active, match_id.0, tick.0) {
        panic!("private session observer failed: {error}");
    }
}

/// FixedFirst: note the time at which the tick began.
fn tick_start(mut timer: ResMut<TickTimer>) {
    timer.started = Instant::now();
}

/// FixedLast, after the sending systems: store the time of the tick.
fn tick_end(mut timer: ResMut<TickTimer>) {
    let micros = timer.started.elapsed().as_micros();
    if timer.samples.len() == SAMPLE_WINDOW {
        timer.samples.pop_front();
    }
    timer
        .samples
        .push_back(u32::try_from(micros).unwrap_or(u32::MAX));
}

/// Last: write the file when the interval is over, and in the frame in which the app exits.
/// `--run-ticks` writes `AppExit` in `FixedLast`, and `--exit-at-match-end` writes it in `Last`
/// before this system, so this system sees it in the same frame.
#[allow(clippy::too_many_arguments)] // a system takes one parameter for each resource it reads
fn write_when_due(
    mut timer: ResMut<TickTimer>,
    mut exit: MessageReader<AppExit>,
    stats: Res<Stats>,
    match_id: Res<MatchId>,
    tick: Res<Tick>,
    units: Query<(&UnitId, Option<&Owner>, Option<&UnitType>)>,
    types: Option<Res<UnitTypes>>,
    sites: Option<Res<ConstructionState>>,
    outcomes: Option<Res<MatchOutcomes>>,
    script: Option<Res<crate::script_host::ScriptStatus>>,
    counters: Option<Res<turts_sim::MatchStatistics>>,
    catalog: Option<Res<turts_sim::bootstrap::InstalledCatalog>>,
    config: Option<Res<turts_sim::MatchConfig>>,
    names: Option<Res<crate::match_result::ResultNames>>,
    options: Option<Res<turts_sim::MatchOptions>>,
) {
    let exiting = exit.read().count() > 0;
    if !exiting && timer.last_write.elapsed() < timer.every {
        return;
    }
    timer.last_write = Instant::now();
    let mut json = render(
        &timer,
        &stats,
        match_id.0,
        tick.0,
        units.iter().count(),
        outcomes.as_deref(),
    );
    // The statistics of every slot: the same record that `MatchResult` sends, once the match is
    // over (`null` while it runs: the numbers are public at the end only).
    if let Some(object) = json.as_object_mut() {
        let result = crate::match_result::build_with(
            outcomes.as_deref(),
            counters.as_deref(),
            catalog.as_deref(),
            config.as_deref(),
            names.as_deref(),
            options.as_deref(),
        );
        object.insert(
            "match_statistics".into(),
            result.map_or(serde_json::Value::Null, |result| serde_json::json!(result)),
        );
    }
    if let Some(object) = json.as_object_mut() {
        object.insert(
            "unit_types".into(),
            unit_type_counts(
                units
                    .iter()
                    .filter_map(|(id, owner, unit_type)| Some((id.0, owner?.0.0, unit_type?.0))),
                types.as_deref(),
                sites.as_deref(),
            ),
        );
    }
    // A package with a script: the seed of the match and the state of the script, with the errors
    // (file, line and tick of each).
    if let (Some(script), Some(object)) = (script, json.as_object_mut()) {
        object.insert("match_seed".into(), serde_json::json!(script.match_seed));
        object.insert(
            "script".into(),
            serde_json::to_value(&*script).unwrap_or(serde_json::Value::Null),
        );
    }
    let text = format!("{json}\n");
    if let Err(error) = replace_file(&timer.path, &text) {
        eprintln!(
            "turts_server: cannot write --stats `{}`: {error}",
            timer.path.display()
        );
    }
}

/// The JSON object of one write. The percentiles cover the newest `SAMPLE_WINDOW` ticks;
/// `ticks` and the counters count from the start of the process. `gameplay_entity_count` is
/// the number of entities with a `UnitId` at the time of the write (design section 7, T3).
fn render(
    timer: &TickTimer,
    stats: &Stats,
    match_id: u64,
    ticks: u32,
    gameplay_entities: usize,
    outcomes: Option<&MatchOutcomes>,
) -> serde_json::Value {
    let mut sorted: Vec<u32> = timer.samples.iter().copied().collect();
    sorted.sort_unstable();
    let resident = resident_bytes();
    serde_json::json!({
        "unix_ms": SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64),
        "ticks": ticks,
        "match_id": match_id,
        "tick_p50_us": percentile(&sorted, 50),
        "tick_p99_us": percentile(&sorted, 99),
        "tick_max_us": sorted.last().copied().unwrap_or(0),
        "delta_payload_bytes_total": stats.delta_payload_bytes_total,
        "resync_requests": stats.resync_requests,
        "hellos": stats.hellos,
        "gameplay_entity_count": gameplay_entities,
        "resident_bytes": resident,
        "resident_peak_bytes": resident_peak_bytes().max(resident),
        "match_state": if outcomes.is_some_and(|state| state.end_tick.is_some()) {
            "over"
        } else {
            "running"
        },
        "match_end_tick": outcomes.and_then(|state| state.end_tick),
        "match_outcomes": slot_outcomes(outcomes),
    })
}

/// The unit types of each slot: one row `{"slot", "alive", "under_construction"}` for each owner that has
/// an entity, in the order of the slot number (the neutral owner is slot 255). `alive` counts each unit
/// type id; a building that is still a construction site is counted in `under_construction` and not in
/// `alive`. A unit of a type that the registry does not know is counted under `unknown`.
fn unit_type_counts(
    units: impl Iterator<Item = (u32, u8, turts_mod_api::UnitTypeId)>,
    types: Option<&UnitTypes>,
    sites: Option<&ConstructionState>,
) -> serde_json::Value {
    use std::collections::BTreeMap;
    type Counts = BTreeMap<String, u32>;
    let mut rows: BTreeMap<u8, (Counts, Counts)> = BTreeMap::new();
    for (unit, owner, unit_type) in units {
        let name = types
            .and_then(|types| types.get(unit_type))
            .map_or_else(|| "unknown".to_owned(), |entry| entry.content_id.clone());
        let (alive, building) = rows.entry(owner).or_default();
        let counts = if sites.is_some_and(|sites| sites.sites.contains_key(&unit)) {
            building
        } else {
            alive
        };
        *counts.entry(name).or_insert(0) += 1;
    }
    rows.into_iter()
        .map(|(slot, (alive, building))| {
            serde_json::json!({"slot": slot, "alive": alive, "under_construction": building})
        })
        .collect()
}

/// One record for each slot: `slot`, and `outcome`, `reason` and `tick` of the decision. The
/// three are null until the slot is decided. No package rules, no records.
fn slot_outcomes(outcomes: Option<&MatchOutcomes>) -> Vec<serde_json::Value> {
    let Some(state) = outcomes else {
        return Vec::new();
    };
    state
        .slots
        .iter()
        .enumerate()
        .map(|(slot, result)| match result {
            Some(result) => serde_json::json!({
                "slot": slot,
                "outcome": result.outcome,
                "reason": result.reason,
                "tick": result.tick,
            }),
            None => serde_json::json!({
                "slot": slot,
                "outcome": null,
                "reason": null,
                "tick": null,
            }),
        })
        .collect()
}

/// The nearest-rank percentile of `sorted` (smallest first): the sample at rank
/// `ceil(len * per_cent / 100)`. An empty list gives 0.
fn percentile(sorted: &[u32], per_cent: usize) -> u32 {
    if sorted.is_empty() {
        return 0;
    }
    let rank = (sorted.len() * per_cent).div_ceil(100);
    sorted[rank.max(1) - 1]
}

/// Put `text` in `path` in one step: write `<path>.tmp`, then rename it over `path`.
fn replace_file(path: &Path, text: &str) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

/// Resident set size: the resident pages in `/proc/self/statm` times the page size. It is 0
/// where that file does not exist.
fn resident_bytes() -> u64 {
    fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|text| text.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map_or(0, |pages| pages * PAGE_BYTES)
}

/// The largest resident set size so far: `VmHWM` in `/proc/self/status`, which the kernel keeps
/// for the whole life of the process. It is 0 where that file does not exist.
fn resident_peak_bytes() -> u64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            let line = text.lines().find(|line| line.starts_with("VmHWM:"))?;
            line.split_whitespace().nth(1)?.parse::<u64>().ok()
        })
        .map_or(0, |kilobytes| kilobytes * 1024)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use turts_sim::headless_app;

    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("turts_stats_{}_{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cli(stats: Option<&Path>) -> Cli {
        Cli {
            computer_slot: None,
            slot_options: Vec::new(),
            bots: vec![],
            config: PathBuf::from("server.ron"),
            tick_log: None,
            stats: stats.map(Path::to_path_buf),
            economy_log: None,
            audit: false,
            command_script: None,
            order_log: None,
            send_trace: None,
            synthetic_units: 0,
            run_ticks: None,
            exit_at_match_end: false,
            max_speed: false,
            exit_when_stdin_closes: false,
            script_log: None,
            record: None,
            replay: None,
        }
    }

    /// A headless app with the statistics installed. `sleep_in_tick` makes every fixed tick
    /// take at least 2 ms, so the timer has something to measure.
    fn stats_app(path: Option<&Path>, sleep_in_tick: bool) -> App {
        let mut app = headless_app(20);
        app.insert_resource(generate_match_id());
        install(&mut app, &cli(path)).expect("statistics test fixture setup must succeed");
        if sleep_in_tick {
            app.add_systems(FixedUpdate, || {
                std::thread::sleep(Duration::from_millis(2));
            });
        }
        app
    }

    fn read_json(path: &Path) -> serde_json::Value {
        let text = fs::read_to_string(path).unwrap();
        assert!(
            text.ends_with('\n'),
            "one line, ended by a newline: {text:?}"
        );
        assert_eq!(
            text.trim_end().lines().count(),
            1,
            "one JSON object: {text:?}"
        );
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn percentile_is_the_nearest_rank() {
        let hundred: Vec<u32> = (1..=100).collect();
        assert_eq!(percentile(&hundred, 50), 50);
        assert_eq!(percentile(&hundred, 99), 99);
        assert_eq!(percentile(&hundred, 100), 100);
        // Two samples: the 99th percentile is the larger one, the median the smaller one.
        assert_eq!(percentile(&[10, 20], 50), 10);
        assert_eq!(percentile(&[10, 20], 99), 20);
        assert_eq!(percentile(&[7], 99), 7);
        assert_eq!(percentile(&[], 99), 0);
    }

    #[test]
    fn the_file_holds_the_counters_and_one_timed_tick_per_tick() {
        let dir = test_dir("counters");
        let path = dir.join("stats.json");
        let mut app = stats_app(Some(&path), true);
        {
            let mut stats = app.world_mut().resource_mut::<Stats>();
            stats.hellos = 3;
            stats.resync_requests = 2;
            stats.delta_payload_bytes_total = 12_345;
        }
        // Two gameplay entities, and one entity without a `UnitId` that must not count.
        app.world_mut().spawn(UnitId(1));
        app.world_mut().spawn(UnitId(2));
        app.world_mut().spawn(Name::new("not a unit"));
        for _ in 0..5 {
            app.update();
            // Time between the ticks does not belong to a tick.
            std::thread::sleep(Duration::from_millis(40));
        }
        assert!(
            !path.exists(),
            "nothing is written before the first interval is over"
        );
        app.world_mut().write_message(AppExit::Success);
        app.update();

        let json = read_json(&path);
        let ticks = app.world().resource::<Tick>().0;
        assert_eq!(ticks, 6);
        assert_eq!(json["ticks"], ticks);
        assert_eq!(json["hellos"], 3);
        assert_eq!(json["resync_requests"], 2);
        assert_eq!(json["delta_payload_bytes_total"], 12_345);
        assert_eq!(json["gameplay_entity_count"], 2);
        let (p50, p99, max) = (
            json["tick_p50_us"].as_u64().unwrap(),
            json["tick_p99_us"].as_u64().unwrap(),
            json["tick_max_us"].as_u64().unwrap(),
        );
        assert!(
            2_000 <= p50 && p50 <= p99 && p99 <= max,
            "{p50} {p99} {max}"
        );
        assert!(
            max < 40_000,
            "a tick is not the time between ticks: {max} us"
        );
        let resident = json["resident_bytes"].as_u64().unwrap();
        let peak = json["resident_peak_bytes"].as_u64().unwrap();
        assert!(
            resident > 1_000_000,
            "a process holds more than 1 MB: {resident}"
        );
        assert!(peak >= resident, "{peak} {resident}");
        assert!(json["unix_ms"].as_u64().unwrap() > 1_700_000_000_000);
        let mut files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        files.sort();
        assert_eq!(
            files,
            vec![path.clone(), dir.join("stats.json.sessions.jsonl")],
            "only stats and its private observer remain; temporary files are gone"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The match result in the file: running with no result, then over with the end tick and one
    /// outcome for each slot. The older fields stay.
    #[test]
    fn the_file_says_if_the_match_runs_or_is_over_and_how_each_slot_ended() {
        use turts_sim::outcome::{Outcome, OutcomeReason, SlotOutcome};
        let dir = test_dir("match_result");
        let path = dir.join("stats.json");
        let mut app = stats_app(Some(&path), false);
        app.world_mut().resource_mut::<TickTimer>().every = Duration::ZERO;
        app.update();
        let json = read_json(&path);
        assert_eq!(json["match_state"], "running", "no victory rule: {json}");
        assert_eq!(json["match_end_tick"], serde_json::Value::Null);
        assert_eq!(json["match_outcomes"], serde_json::json!([]));

        app.insert_resource(MatchOutcomes::default());
        app.update();
        let json = read_json(&path);
        assert_eq!(json["match_state"], "running", "{json}");
        assert_eq!(json["match_end_tick"], serde_json::Value::Null);
        assert_eq!(json["match_outcomes"][0]["slot"], 0);
        assert_eq!(
            json["match_outcomes"][0]["outcome"],
            serde_json::Value::Null
        );
        assert_eq!(json["match_outcomes"].as_array().unwrap().len(), 2);

        app.insert_resource(MatchOutcomes {
            slots: vec![
                Some(SlotOutcome {
                    outcome: Outcome::Victory,
                    reason: OutcomeReason::OpponentsDefeated,
                    tick: 7,
                }),
                Some(SlotOutcome {
                    outcome: Outcome::Defeat,
                    reason: OutcomeReason::KeyUnitsLost,
                    tick: 7,
                }),
            ],
            end_tick: Some(7),
        });
        app.update();
        let json = read_json(&path);
        assert_eq!(json["match_state"], "over", "{json}");
        assert_eq!(json["match_end_tick"], 7);
        assert_eq!(
            json["match_outcomes"],
            serde_json::json!([
                {"slot": 0, "outcome": "Victory", "reason": "OpponentsDefeated", "tick": 7},
                {"slot": 1, "outcome": "Defeat", "reason": "KeyUnitsLost", "tick": 7},
            ])
        );
        assert!(
            json["ticks"].is_u64() && json["hellos"].is_u64() && json["tick_p99_us"].is_u64(),
            "the older fields stay: {json}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A unit definition with the fields that the registry reads. Nothing else matters here.
    fn unit_def(id: &str) -> turts_mod_api::UnitDef {
        turts_mod_api::UnitDef {
            upkeep: Vec::new(),
            powered_by: None,
            terrain_class: None,
            terrain_cargo: None,
            terrain_foundation: None,
            terrain_tools: Vec::new(),
            vision: None,
            id: id.to_string(),
            name: id.to_string(),
            movement: None,
            inventory: None,
            gatherer: None,
            drop_off: None,
            producer: None,
            footprint: turts_mod_api::Footprint::Circle { radius: 1.0 },
            output_inventory: None,
            extractor: None,
            conveyor: None,
            inserter: None,
            machine: None,
            research: None,
            health: None,
            weapon: None,
            removal: None,
            armour: None,
            acquire: None,
            provides: Vec::new(),
            consumes: Vec::new(),
            income: None,
            spawn_order: None,
            constructor: None,
            placement: None,
            build_area: None,
            repairer: None,
            field: None,
        }
    }

    /// The file holds a count for each unit type of each slot, and a building that is a site
    /// counts apart. Red when the `unit_types` field is missing, when a site counts as alive, or
    /// when one slot reads the units of another.
    #[test]
    fn the_file_counts_the_unit_types_of_each_slot_with_the_sites_apart() {
        use turts_mod_api::{PackageId, UnitRegistry};
        let dir = test_dir("unit_types");
        let path = dir.join("stats.json");
        let mut app = stats_app(Some(&path), false);
        app.world_mut().resource_mut::<TickTimer>().every = Duration::ZERO;
        let package = PackageId::parse("t").unwrap();
        let mut types = UnitTypes::default();
        let worker = types
            .register_unit_type(&package, unit_def("worker"))
            .unwrap();
        let tower = types
            .register_unit_type(&package, unit_def("tower"))
            .unwrap();
        app.insert_resource(types);
        let spawn = |app: &mut App, id: u32, slot: u8, unit_type| {
            app.world_mut().spawn((
                UnitId(id),
                Owner(turts_sim::SlotId(slot)),
                UnitType(unit_type),
            ));
        };
        spawn(&mut app, 1, 0, worker);
        spawn(&mut app, 2, 0, worker);
        spawn(&mut app, 3, 0, tower);
        spawn(&mut app, 4, 1, worker);
        spawn(&mut app, 5, 1, tower);
        spawn(&mut app, 6, turts_mod_api::NEUTRAL_OWNER, worker);
        // Unit 5 is a tower that is still a construction site.
        let mut state = ConstructionState::default();
        state.sites.insert(
            5,
            serde_json::from_value(serde_json::json!({
                "constructor": 4, "owner_slot": 1, "job": 1, "done": 0, "total": 10, "charged": [],
                "recipe": serde_json::to_value(turts_mod_api::ContentId::parse("t:tower").unwrap()).unwrap(),
            }))
            .unwrap(),
        );
        app.insert_resource(state);
        app.update();
        let json = read_json(&path);
        assert_eq!(
            json["unit_types"],
            serde_json::json!([
                {"slot": 0, "alive": {"t:worker": 2, "t:tower": 1}, "under_construction": {}},
                {"slot": 1, "alive": {"t:worker": 1}, "under_construction": {"t:tower": 1}},
                {"slot": 255, "alive": {"t:worker": 1}, "under_construction": {}},
            ]),
            "{json}"
        );
        assert_eq!(json["gameplay_entity_count"], 6, "the older field stays");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_file_is_rewritten_when_the_interval_is_over() {
        let dir = test_dir("interval");
        let path = dir.join("stats.json");
        let mut app = stats_app(Some(&path), false);
        app.world_mut().resource_mut::<TickTimer>().every = Duration::ZERO;
        app.update();
        assert_eq!(read_json(&path)["ticks"], 1);
        app.update();
        app.update();
        assert_eq!(
            read_json(&path)["ticks"],
            3,
            "the file holds the newest line"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_a_stats_path_only_the_counters_exist() {
        let mut app = stats_app(None, false);
        app.update();
        assert!(app.world().get_resource::<Stats>().is_some());
        assert!(app.world().get_resource::<TickTimer>().is_none());
    }
}
