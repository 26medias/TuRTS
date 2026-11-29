//! A11 (crate part): the cost of `on_events` with events as objects, 1,000 units in the host, and
//! queries. The numbers are printed; the limit (p99 of 1,024 events under 10 ms) is checked in a
//! release build only (`cargo test --release -p turts_script --test measure -- --nocapture`).
//! The test is red when the 1,024-event call is over the limit, or when the script of the template
//! does not fit the instruction budget of the design (4,000 + 40 for each event).

mod common;

use std::time::Instant;

use common::{MockHost, file, instructions_for};
use turts_script::{Event, Limits, ScriptRuntime};

const TEMPLATE: &str = include_str!("../../../mods/template/scripts/main.rn");

/// The sample script, with a bounty and a query for each event: the work of a real script.
const BUSY: &str = "pub fn init(game) { #{ n: 0 } }
pub fn on_events(state, game, events) {
    for e in events {
        match e.kind {
            \"unit_destroyed\" => {
                state.n += 1;
                if e.killer_slot >= 0 { game.add_balance(e.killer_slot, \"pack:credits\", 5); }
                if state.n % 20 == 0 { game.count_units(e.owner, e.type, \"\"); }
            }
            _ => {}
        }
    }
    state
}
";

fn batch(count: usize) -> Vec<Event> {
    (0..count)
        .map(|i| match i % 4 {
            0 | 1 => Event::UnitDestroyed {
                unit: i as i64,
                r#type: "pack:a".into(),
                owner: (i % 2) as i64,
                cause: "killed".into(),
                killer_unit: (i as i64 + 1) % 1000,
                killer_slot: ((i + 1) % 2) as i64,
            },
            2 => Event::UnitSpawned {
                unit: i as i64,
                r#type: "pack:b".into(),
                owner: 1,
            },
            _ => Event::ProductionCompleted {
                producer: 3,
                recipe: "pack:r".into(),
                output_unit: i as i64,
                owner: 0,
            },
        })
        .collect()
}

fn percentile(sorted: &[u128], p: f64) -> u128 {
    sorted[((sorted.len() as f64 * p).ceil() as usize).clamp(1, sorted.len()) - 1]
}

fn measure(script: &str, events: usize, runs: usize) -> (u128, u128, u128) {
    let host = MockHost::new(1_000);
    let batch = batch(events);
    let mut runtime =
        ScriptRuntime::new(&[file("scripts/main.rn", script)], 9, Limits::default()).unwrap();
    runtime.init(&host).unwrap();
    let mut micros = Vec::new();
    for _ in 0..runs {
        let started = Instant::now();
        let output = runtime
            .on_events(&host, &batch)
            .unwrap_or_else(|e| panic!("{e}"));
        micros.push(started.elapsed().as_micros());
        std::hint::black_box(output);
    }
    micros.sort_unstable();
    (
        percentile(&micros, 0.50),
        percentile(&micros, 0.99),
        *micros.last().unwrap(),
    )
}

#[test]
fn on_events_cost_with_object_events() {
    for (name, script) in [("busy", BUSY)] {
        for (events, runs) in [(16, 2_000), (1_024, 300)] {
            let (p50, p99, max) = measure(script, events, runs);
            println!("A11 {name} events={events} runs={runs} p50={p50}us p99={p99}us max={max}us");
            if events == 1_024 && !cfg!(debug_assertions) {
                assert!(
                    p99 < 10_000,
                    "p99 of 1,024 events is {p99} us; the limit is 10,000 us"
                );
            }
        }
    }
}

#[test]
fn the_sample_script_fits_the_instruction_budget_at_the_cap() {
    // The template script on 1,024 events: kills pay a bounty, so most events do work.
    let host = MockHost::new(1_000);
    let batch = batch(1_024);
    let mut runtime =
        ScriptRuntime::new(&[file("scripts/main.rn", TEMPLATE)], 9, Limits::default()).unwrap();
    runtime.init(&host).unwrap();
    let output = runtime
        .on_events(&host, &batch)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        output.operations.len(),
        256,
        "the 512 bounties are cut at the cap of 256"
    );
    assert_eq!(output.refused.len(), 512 - 256);
    // The cost of one event, found by search on the real batch, is under the 40 instructions that the
    // budget gives for each event (design 14.2: 12 to 22 for the example).
    let used = instructions_for(TEMPLATE, &batch);
    let per_event = used as f64 / 1_024.0;
    println!(
        "A11 template script: {used} instructions for 1,024 events, {per_event:.1} for each event"
    );
    assert!(
        used <= Limits::default().instructions(1_024),
        "{used} instructions are over the budget"
    );
    assert!(per_event < 40.0, "{per_event} instructions for each event");
}
