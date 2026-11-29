//! The HUD alert triggers of the release game (`mods/holdfast`): an idle gatherer, a finished
//! building, a refused order for lack of funds, and the sound rule `QueueEmpty`. Each test runs the
//! real feedback plugin on a real replica and the real alert rules of `mods/holdfast/interface`.

// The shared fixture holds helpers that this target does not use.
#[allow(dead_code)]
mod support;

use std::{collections::HashMap, path::PathBuf};

use bevy::platform::time::Instant;
use support::feedback::{clear_feedback, feedback_app};
use turts_client::{
    acquire::{Acquired, PresentationContent},
    content::ClientContent,
    feedback::FrameFeedback,
    ingest::{CommandResult, CommandResults, ReplicaState, WelcomeInfo},
    join::AcquiredPackages,
    replica::{DeltaOutcome, Replica, ReplicaContext, SnapshotOutcome},
};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_net_protocol::{
    BalanceState, CommandRejectReason, EconomyState, GatherStage, JobId, JobStage, JobState,
    OrderState, Pos, QueueState, SlotId, Snapshot, UnitId, UnitRefusal, UnitSnapshot, WorldDelta,
};

fn holdfast() -> (ClientContent, turts_mod_api::InterfaceDef) {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/holdfast");
    let archive =
        PackageArchive::parse(&pack_dir(&base).expect("pack holdfast")).expect("parse holdfast");
    let content = ClientContent::from_archives(&[archive]).expect("resolve holdfast");
    let interface =
        ron::from_str(&std::fs::read_to_string(base.join("interface/hud.ron")).expect("hud"))
            .expect("holdfast hud parses");
    (content, interface)
}

fn unit(id: u32, content: &str, slot: u8, site: bool) -> UnitSnapshot {
    UnitSnapshot {
        unit_id: UnitId(id),
        content_id: format!("holdfast:{content}"),
        owner_slot: SlotId(slot),
        facing: None,
        pos: Pos {
            x: id as f32 * 3.0,
            y: 8.0,
        },
        site,
    }
}

fn snapshot(tick: u32, units: Vec<UnitSnapshot>, credits: u64) -> Snapshot {
    Snapshot {
        tick,
        units,
        economy: EconomyState {
            balances: vec![BalanceState {
                resource: "holdfast:credits".into(),
                on_hand: credits,
                reserved: 0,
            }],
            inventories: vec![],
            orders: vec![],
            queues: vec![],
        },
        ..Default::default()
    }
}

fn replica(content: &ClientContent, snapshot: &Snapshot) -> Replica {
    let mut replica = Replica::new(20);
    replica.set_context(ReplicaContext::new(content.clone(), 0));
    assert_eq!(
        replica.apply_snapshot(snapshot, Instant::now()),
        SnapshotOutcome::Applied { replayed: 0 }
    );
    replica
}

fn app_for(replica: Replica) -> bevy::app::App {
    let (content, interface) = holdfast();
    let acquired = AcquiredPackages(Acquired {
        lockfile_hash: "test".into(),
        verified_root_mod: None,
        visuals: HashMap::new(),
        map_size: (128.0, 96.0),
        unit_names: HashMap::from([("holdfast:base".into(), "Castle".into())]),
        content: content.clone(),
        presentation: PresentationContent {
            interface: Some(interface),
            interface_package: Some("holdfast".into()),
            ..Default::default()
        },
    });
    let state = ReplicaState {
        replica: Some(replica),
        welcome: Some(WelcomeInfo {
            slot: 0,
            tick: 1,
            tick_hz: 20,
            match_id: 1,
        }),
        content: Some(content),
        config: Default::default(),
        match_start: None,
        reorder_grace_override: None,
        ..Default::default()
    };
    feedback_app(state, acquired)
}

fn set_tick(app: &mut bevy::app::App, tick: u32) {
    app.world_mut()
        .resource_mut::<ReplicaState>()
        .replica
        .as_mut()
        .unwrap()
        .last_applied_tick = Some(tick);
}

fn alert_ids(app: &bevy::app::App) -> Vec<String> {
    app.world()
        .resource::<FrameFeedback>()
        .alerts
        .iter()
        .filter_map(|alert| alert["id"].as_str().map(str::to_owned))
        .collect()
}

fn started_sounds(app: &bevy::app::App) -> Vec<String> {
    app.world()
        .resource::<FrameFeedback>()
        .audio_started
        .iter()
        .map(|sound| sound.id.clone())
        .collect()
}

/// `GathererIdle(8.0)`: red while `alert_state::gatherer_idle` returns no unit.
#[test]
fn an_own_villager_with_no_order_raises_the_idle_alert_after_the_wait_and_not_before() {
    let (content, _) = holdfast();
    let start = snapshot(
        10,
        vec![unit(1, "worker", 0, false), unit(2, "base", 0, false)],
        200,
    );
    let mut app = app_for(replica(&content, &start));
    app.update();
    set_tick(&mut app, 10);
    clear_feedback(&mut app);
    app.update();
    assert!(
        alert_ids(&app).is_empty(),
        "no alert when the idle time starts"
    );
    // 7 s later: below the 8 s of the rule.
    set_tick(&mut app, 10 + 7 * 20);
    clear_feedback(&mut app);
    app.update();
    assert!(
        !alert_ids(&app).contains(&"idle_villager".to_owned()),
        "{:?}",
        alert_ids(&app)
    );
    // 9 s later.
    set_tick(&mut app, 10 + 9 * 20);
    clear_feedback(&mut app);
    app.update();
    assert_eq!(alert_ids(&app), vec!["idle_villager".to_owned()]);
    let alerts = &app.world().resource::<FrameFeedback>().alerts;
    assert_eq!(alerts[0]["unit"], 1, "the event is the idle villager");
    assert_eq!(
        app.world()
            .resource::<turts_client::debug_feed::AlertsFeed>()
            .0[0]["select"],
        true,
        "select_on_click reaches the alert row"
    );
}

/// A villager that has a gather order is not idle, however long the order runs.
#[test]
fn a_villager_with_a_gather_order_raises_no_idle_alert() {
    let (content, _) = holdfast();
    let mut start = snapshot(
        10,
        vec![unit(1, "worker", 0, false), unit(2, "base", 0, false)],
        200,
    );
    start.economy.orders = vec![OrderState {
        unit: UnitId(1),
        node: None,
        receiver: None,
        stage: GatherStage::ToNode,
    }];
    let mut app = app_for(replica(&content, &start));
    app.update();
    for tick in [10u32, 210, 410] {
        set_tick(&mut app, tick);
        clear_feedback(&mut app);
        app.update();
    }
    assert!(alert_ids(&app).is_empty(), "{:?}", alert_ids(&app));
}

/// `ConstructionComplete`: a site that becomes a unit gives the line with the building as the
/// event unit.
#[test]
fn a_site_that_completes_raises_the_construction_complete_alert() {
    let (content, _) = holdfast();
    let start = snapshot(
        10,
        vec![unit(2, "base", 0, false), unit(5, "barracks", 0, true)],
        200,
    );
    let mut replica = replica(&content, &start);
    // The site needs its progress record in a real delta; a snapshot of the unit is enough for
    // the `site` flag.
    let mut app = app_for(replica.clone());
    app.update();
    let mut done = WorldDelta {
        tick: 11,
        base_tick: 10,
        ..Default::default()
    };
    done.records.sites_completed = vec![UnitId(5)];
    assert_eq!(
        replica.apply_delta(&done, Instant::now()),
        DeltaOutcome::Applied
    );
    assert!(!replica.is_site(5));
    app.world_mut()
        .resource_mut::<ReplicaState>()
        .replica
        .replace(replica);
    clear_feedback(&mut app);
    app.update();
    assert_eq!(alert_ids(&app), vec!["building_done".to_owned()]);
    assert_eq!(app.world().resource::<FrameFeedback>().alerts[0]["unit"], 5);
}

/// `InsufficientFunds`: an own order that the server refused for lack of funds gives the alert
/// when the slot cannot pay a recipe of that unit, and gives nothing when it can.
#[test]
fn a_refused_order_for_lack_of_credits_raises_the_alert_only_when_the_credits_are_short() {
    let (content, _) = holdfast();
    for (credits, expected) in [(10u64, true), (5000, false)] {
        let start = snapshot(10, vec![unit(2, "base", 0, false)], credits);
        let mut app = app_for(replica(&content, &start));
        app.update();
        app.world_mut()
            .resource_mut::<CommandResults>()
            .0
            .push(CommandResult::Order {
                seq: 1,
                tick: 11,
                accepted: vec![],
                refused: vec![UnitRefusal {
                    unit: UnitId(2),
                    reason: CommandRejectReason::InsufficientBalance,
                }],
                envelope: None,
                job_id: None,
            });
        set_tick(&mut app, 11);
        clear_feedback(&mut app);
        app.update();
        assert_eq!(
            alert_ids(&app).contains(&"no_credits".to_owned()),
            expected,
            "credits {credits}: {:?}",
            alert_ids(&app)
        );
        if expected {
            assert_eq!(
                started_sounds(&app).len(),
                2,
                "the error voice and the alert sound"
            );
        }
    }
}

/// `sound_when: QueueEmpty`: the line shows for each completion; the sound plays only when the
/// producer has no job left.
#[test]
fn the_unit_ready_sound_plays_only_when_the_queue_is_empty_but_the_line_always_shows() {
    let (content, _) = holdfast();
    let job = |id: u64| JobState {
        id: JobId(id),
        recipe: "holdfast:train_worker".into(),
        stage: JobStage::Running,
        duration_ticks: 100,
        charged: vec![],
        reserved: vec![],
    };
    let mut start = snapshot(10, vec![unit(2, "base", 0, false)], 200);
    start.economy.queues = vec![QueueState {
        producer: UnitId(2),
        enabled: true,
        jobs: vec![job(1), job(2)],
    }];
    let mut app = app_for(replica(&content, &start));
    app.update();
    // The first job ends and its worker exists; a second job stays.
    let step = |app: &mut bevy::app::App, jobs: Vec<JobState>, worker: u32, tick: u32| {
        {
            let mut state = app.world_mut().resource_mut::<ReplicaState>();
            let replica = state.replica.as_mut().unwrap();
            replica.economy.queues[0].jobs = jobs;
            replica.units.insert(
                worker,
                turts_client::replica::UnitReplica {
                    content_id: "holdfast:worker".into(),
                    owner_slot: 0,
                    facing: None,
                    samples: std::collections::VecDeque::from([(tick, Pos { x: 1.0, y: 1.0 })]),
                },
            );
            replica.last_applied_tick = Some(tick);
        }
        clear_feedback(app);
        app.update();
    };
    step(&mut app, vec![job(2)], 90, 11);
    assert!(
        alert_ids(&app).contains(&"training_done".to_owned()),
        "line 1"
    );
    assert!(
        started_sounds(&app).is_empty(),
        "a job is left: no sound {:?}",
        started_sounds(&app)
    );
    // The rule has a 2 s cooldown. One update advances the clock by at most 0.25 s (the virtual
    // clock clamps a long step), so ten updates pass the cooldown.
    for _ in 0..10 {
        app.update();
    }
    step(&mut app, vec![], 91, 12);
    assert!(
        alert_ids(&app).contains(&"training_done".to_owned()),
        "line 2"
    );
    assert_eq!(
        started_sounds(&app).len(),
        1,
        "the queue is empty now: one sound"
    );
}
