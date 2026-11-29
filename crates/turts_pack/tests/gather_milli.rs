//! API 0.2.20: `gatherer.gather_per_second_milli`, a gather rate that is not whole. The sim adds the
//! rate each tick with an exact remainder (`RateCarry`): the total after N ticks is the exact
//! product, rounded down once, and the independent accounting oracle agrees on every tick.
mod common;

use std::collections::BTreeMap;

use common::{
    accounting::{AccountingOracle, ExpectedOperation, advance_accounted_tick, trail},
    economy_files, scenario_with,
};
use turts_sim::{
    Command, CommandKind, GatherStage, NodeId, SlotId, apply_command, audit_state,
    economy::views::node_view,
};

const START_REMAINING: u64 = 100_000_000;

/// The economy fixture with a worker that never has to leave its node (a huge inventory), and a
/// node that never runs out. `rate` replaces the gather rate of the worker.
fn files(rate: &str) -> BTreeMap<String, String> {
    let mut files: BTreeMap<String, String> = economy_files()
        .into_iter()
        .map(|(path, bytes)| (path, String::from_utf8(bytes).unwrap()))
        .collect();
    let edit = |files: &mut BTreeMap<String, String>, path: &str, from: &str, to: &str| {
        let text = files.get_mut(path).unwrap();
        assert!(text.contains(from), "{path} lacks {from}");
        *text = text.replacen(from, to, 1);
    };
    edit(
        &mut files,
        "manifest.ron",
        "engine_api: \"^0.2\"",
        "engine_api: \"^0.2.20\"",
    );
    edit(
        &mut files,
        "units/worker.ron",
        "capacity: 10,",
        "capacity: 1000000000,",
    );
    edit(
        &mut files,
        "units/worker.ron",
        "gather_per_second: 5,",
        rate,
    );
    let map = files.get_mut("maps/test.ron").unwrap();
    *map = map.replace(
        "remaining: 1000)",
        &format!("remaining: {START_REMAINING})"),
    );
    files
}

fn gather_command() -> Command {
    Command {
        slot: SlotId(0),
        seq: 1,
        kind: CommandKind::Gather {
            unit_id: 3,
            node_id: NodeId(1),
        },
    }
}

fn extracted(app: &bevy_app::App) -> u64 {
    START_REMAINING - node_view(app.world(), NodeId(1)).unwrap().remaining
}

fn stage_of(app: &mut bevy_app::App) -> GatherStage {
    audit_state(app.world_mut())
        .raw_orders
        .iter()
        .find(|order| order.unit == 3)
        .unwrap()
        .stage
}

/// The worker gathers for 10,000 ticks. At every tick the total taken from the node is the exact
/// rational sum for the ticks that the worker spent gathering: `floor(milli * n / (1000 * hz))`.
/// Red on a build that rounds the budget of each tick (a drift), or drops the remainder.
fn run_exact(hz: u16, milli: u64) {
    let rate = format!("gather_per_second_milli: Some({milli}),");
    let mut app = scenario_with(files(&rate), hz);
    let result = apply_command(app.world_mut(), &gather_command());
    assert!(result.outcome.is_ok(), "{result:?}");
    let mut gathering_ticks = 0u128;
    for tick in 1..=10_000u32 {
        // The gather system pays the budget of this tick when the stage is `Gathering` at its
        // start.
        if stage_of(&mut app) == GatherStage::Gathering {
            gathering_ticks += 1;
        }
        app.update();
        // Checked at each tick: a drift shows at once, not only at the end.
        if gathering_ticks > 0 {
            let exact = u128::from(milli) * gathering_ticks / (1000 * u128::from(hz));
            let got = u128::from(extracted(&app));
            assert!(
                got == exact,
                "hz {hz} milli {milli} tick {tick}: took {got}, exact sum {exact} for {gathering_ticks} ticks"
            );
        }
    }
    let exact = u128::from(milli) * gathering_ticks / (1000 * u128::from(hz));
    assert!(
        gathering_ticks > 9_000,
        "the worker walked too long: {gathering_ticks}"
    );
    assert_eq!(u128::from(extracted(&app)), exact, "hz {hz} milli {milli}");
}

#[test]
fn a_fractional_rate_totals_the_exact_rational_sum_over_10000_ticks() {
    for (hz, milli) in [
        (20, 1500),
        (20, 1),
        (10, 333),
        (30, 1999),
        (60, 2500),
        (25, 7),
    ] {
        run_exact(hz, milli);
    }
}

/// The old field still works, and a rate in thousandths of a whole number gives the same run.
#[test]
fn a_whole_rate_in_thousandths_equals_the_old_field_on_every_tick() {
    let run = |rate: &str| {
        let mut app = scenario_with(files(rate), 20);
        assert!(
            apply_command(app.world_mut(), &gather_command())
                .outcome
                .is_ok()
        );
        (0..6_000)
            .map(|_| {
                app.update();
                extracted(&app)
            })
            .collect::<Vec<_>>()
    };
    let old = run("gather_per_second: 5,");
    let new = run("gather_per_second_milli: Some(5000),");
    let first_difference = old.iter().zip(&new).position(|(a, b)| a != b);
    assert!(
        first_difference.is_none(),
        "the runs differ at tick {first_difference:?}"
    );
    assert!(*old.last().unwrap() > 1_000);
}

/// The accounting oracle models the same rate on its own (`tests/common/accounting.rs`). It
/// replays 10,000 ticks of a fractional gather and finds every tick equal.
#[test]
fn the_accounting_oracle_stays_equal_with_a_fractional_rate() {
    let mut app = scenario_with(files("gather_per_second_milli: Some(1500),"), 20);
    let initial = audit_state(app.world_mut());
    let catalog = app
        .world()
        .resource::<turts_sim::bootstrap::InstalledCatalog>()
        .0
        .clone();
    trail(&mut app).enable();
    let mut oracle = AccountingOracle::new(&initial, &catalog);
    let command = gather_command();
    let result = apply_command(app.world_mut(), &command);
    let after = audit_state(app.world_mut());
    let op = trail(&mut app).drain_operations().pop().unwrap();
    oracle
        .observe(
            &ExpectedOperation::Command(command),
            &initial,
            &after,
            &op.events,
            Some(&result),
        )
        .unwrap();
    for tick in 1..=10_000 {
        advance_accounted_tick(&mut app, &mut oracle, tick);
    }
    assert!(oracle.extraction > 0);
    assert!(extracted(&app) > 700, "took {}", extracted(&app));
}

/// What the packer says about a gatherer rate: the error text, or `None` when the package packs.
fn packer_says(rate: &str, engine_api: &str) -> Option<String> {
    let mut files = files(rate);
    let manifest = files.get_mut("manifest.ron").unwrap();
    *manifest = manifest.replace("^0.2.20", engine_api);
    let bytes: BTreeMap<String, Vec<u8>> = files
        .into_iter()
        .map(|(path, text)| (path, text.into_bytes()))
        .collect();
    let packed = turts_mod_runtime::pack::pack_files(&bytes).expect("the fixture packs");
    let archive = turts_mod_runtime::archive::PackageArchive::parse(&packed).expect("it parses");
    archive.content().err().map(|error| error.to_string())
}

#[test]
fn the_packer_checks_the_two_rate_fields() {
    let says = |rate: &str, engine: &str| packer_says(rate, engine).unwrap_or_default();
    assert_eq!(
        packer_says("gather_per_second_milli: Some(1500),", "^0.2.20"),
        None
    );
    assert_eq!(
        packer_says("gather_per_second: 5,", "^0.2.19"),
        None,
        "the old field needs no new API"
    );
    assert!(
        says("gather_per_second_milli: Some(1500),", "^0.2.19").contains(
            "`gatherer.gather_per_second_milli` needs engine api 0.2.20; `^0.2.19` admits 0.2.19"
        ),
        "{}",
        says("gather_per_second_milli: Some(1500),", "^0.2.19")
    );
    assert!(
        says("gather_per_second: 5, gather_per_second_milli: Some(1500),", "^0.2.20")
            .contains("gatherer.gather_per_second_milli: write `gather_per_second` or `gather_per_second_milli`, not both")
    );
    assert!(
        says("gather_per_second_milli: Some(0),", "^0.2.20")
            .contains("gatherer.gather_per_second_milli: must be positive")
    );
    assert!(
        says("gather_per_second: 0,", "^0.2.20")
            .contains("gatherer.gather_per_second: must be positive"),
        "{}",
        says("gather_per_second: 0,", "^0.2.20")
    );
    assert!(says("", "^0.2.20").contains("gatherer.gather_per_second: must be positive"));
}
