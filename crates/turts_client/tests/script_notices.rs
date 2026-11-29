//! The notices of a script reach the HUD: the server writer, the replica and the two list sources
//! (design 14.8). The simulation is real; the notices are put in its state as the game operations
//! put them (the operations are tested in turts_sim and in the server).
#![allow(dead_code)]
use std::collections::BTreeMap;

use bevy::app::{App, FixedPostUpdate, FixedPreUpdate, FixedUpdate};
use bevy::platform::time::Instant;
use turts_client::{
    content::ClientContent,
    replica::{DeltaOutcome, Replica, ReplicaContext, SnapshotOutcome},
    widgets::sources,
};
use turts_mod_api::{Source, Value};
use turts_mod_runtime::{archive::PackageArchive, pack::pack_dir};
use turts_sim::{
    SlotId, committed_tick, completed_world,
    gameops::notices::{Message, Notices, Objective, ObjectiveState},
    outcome::{MatchOutcomes, Outcome, OutcomeReason, SlotOutcome},
};
#[path = "../../turts_server/src/export.rs"]
mod export;
#[path = "../../turts_server/src/permissions.rs"]
mod permissions;

fn tick(app: &mut App) {
    app.world_mut().run_schedule(FixedPreUpdate);
    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut().run_schedule(FixedPostUpdate);
}

fn tick_now(app: &App) -> u32 {
    app.world().resource::<turts_sim::Tick>().0
}

fn replica_for(content: &ClientContent, slot: u8) -> Replica {
    let mut replica = Replica::new(20);
    replica.set_context(ReplicaContext::new(content.clone(), slot));
    replica
}

/// The rows of a list source of a replica, as text fields.
fn rows(replica: &Replica, source: Source, field: turts_mod_api::ItemField) -> Vec<String> {
    let content = ClientContent::default();
    let groups = BTreeMap::new();
    let bindings = BTreeMap::new();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let context = sources::SourceContext {
        binding_labels: None,
        replica,
        content: &content,
        selection: &[],
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &[],
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    sources::read_source(&source, context)
        .items
        .iter()
        .map(|row| row.get(field).unwrap().as_str().unwrap().to_owned())
        .collect()
}

fn value(replica: &Replica, value: Value) -> serde_json::Value {
    let content = ClientContent::default();
    let groups = BTreeMap::new();
    let bindings = BTreeMap::new();
    let input_map = turts_mod_api::InputMapDef {
        actions: Vec::new(),
        engine_overrides: Vec::new(),
    };
    let context = sources::SourceContext {
        binding_labels: None,
        replica,
        content: &content,
        selection: &[],
        owner_slot: 0,
        interface: None,
        interface_package: Some("test"),
        control_groups: &groups,
        alerts: &[],
        bindings: &bindings,
        input_map: &input_map,
        guide: &[],
        guide_open: false,
        sound_on: false,
        last_notice: None,
        core: sources::CoreFeed::empty(),
    };
    sources::read_value(&value, context)
}

/// The notices of slot 0 reach the replica of slot 0 and the two list sources, in a snapshot and in
/// a delta; slot 1 gets none; a message leaves the list when its time is up; the reason of a
/// script result reads as words. Red when: the writer, the replica or a source drops the notices,
/// a notice reaches the other slot, a message does not expire, or the reason text is the old one.
#[test]
fn notices_reach_the_hud_sources_and_a_script_reason_reads_as_words() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/skirmish");
    let archive = PackageArchive::parse(&pack_dir(&root).unwrap()).unwrap();
    let content = ClientContent {
        catalog: archive.content().unwrap(),
        ..Default::default()
    };
    let mut app = turts_sim::headless_app(20);
    turts_pack::load_package(app.world_mut(), &archive).unwrap();
    tick(&mut app);
    let start = tick_now(&app);
    {
        let mut notices = app.world_mut().resource_mut::<Notices>();
        notices.slots[0].messages.push(Message {
            serial: 1,
            text: "Wave 1 is coming".into(),
            expires_tick: u64::from(start) + 4,
        });
        notices.slots[0].objectives.push(Objective {
            id: "hill".into(),
            text: "Hold the hill: 0 / 60 s".into(),
            state: ObjectiveState::Active,
        });
        notices.changed_at[0] = start + 1;
    }
    tick(&mut app);
    let now = Instant::now();
    let mut own = replica_for(&content, 0);
    let mut other = replica_for(&content, 1);
    for (replica, slot) in [(&mut own, 0), (&mut other, 1)] {
        let snapshot = export::snapshot_for(completed_world(app.world()), SlotId(slot));
        assert!(matches!(
            replica.apply_snapshot(&snapshot, now),
            SnapshotOutcome::Applied { .. }
        ));
    }
    use turts_mod_api::ItemField::{Body, State};
    assert_eq!(rows(&own, Source::Messages, Body), ["Wave 1 is coming"]);
    assert_eq!(
        rows(&own, Source::Objectives, Body),
        ["Hold the hill: 0 / 60 s"]
    );
    assert_eq!(rows(&own, Source::Objectives, State), ["Active"]);
    // A17 on the replica: slot 1 has no notice of slot 0.
    assert!(other.notices.is_none());
    assert!(rows(&other, Source::Messages, Body).is_empty());
    assert!(rows(&other, Source::Objectives, Body).is_empty());

    // A delta: the objective text changes and the state becomes Done.
    {
        let mut notices = app.world_mut().resource_mut::<Notices>();
        notices.slots[0].objectives[0].text = "You held the hill".into();
        notices.slots[0].objectives[0].state = ObjectiveState::Done;
        notices.changed_at[0] = start + 2;
    }
    tick(&mut app);
    for (replica, slot) in [(&mut own, 0), (&mut other, 1)] {
        let delta = export::delta_for(
            committed_tick(app.world()),
            completed_world(app.world()),
            SlotId(slot),
        );
        assert!(matches!(
            replica.apply_delta(&delta, now),
            DeltaOutcome::Applied
        ));
    }
    assert_eq!(rows(&own, Source::Objectives, Body), ["You held the hill"]);
    assert_eq!(rows(&own, Source::Objectives, State), ["Done"]);
    assert!(rows(&other, Source::Objectives, Body).is_empty());

    // The message is on the screen until its tick; then it is gone.
    assert_eq!(rows(&own, Source::Messages, Body), ["Wave 1 is coming"]);
    for _ in 0..3 {
        tick(&mut app);
        for (replica, slot) in [(&mut own, 0), (&mut other, 1)] {
            let delta = export::delta_for(
                committed_tick(app.world()),
                completed_world(app.world()),
                SlotId(slot),
            );
            assert!(matches!(
                replica.apply_delta(&delta, now),
                DeltaOutcome::Applied
            ));
        }
    }
    assert!(
        rows(&own, Source::Messages, Body).is_empty(),
        "the message ran out at tick {}",
        start + 4
    );

    // The result of a script: the reason key reads as words in the result text.
    {
        let tick = tick_now(&app);
        let mut outcomes = app.world_mut().resource_mut::<MatchOutcomes>();
        let reason = OutcomeReason::Scripted(turts_mod_api::ReasonKey::new("hill_held").unwrap());
        outcomes.slots[0] = Some(SlotOutcome {
            outcome: Outcome::Victory,
            reason,
            tick,
        });
        outcomes.slots[1] = Some(SlotOutcome {
            outcome: Outcome::Defeat,
            reason,
            tick,
        });
        outcomes.end_tick = Some(tick);
    }
    let snapshot = export::snapshot_for(completed_world(app.world()), SlotId(0));
    let mut ended = replica_for(&content, 0);
    // The completed world has not seen the change yet: take the final snapshot after a tick.
    drop(snapshot);
    tick(&mut app);
    let snapshot = export::snapshot_for(completed_world(app.world()), SlotId(0));
    assert!(matches!(
        ended.apply_snapshot(&snapshot, now),
        SnapshotOutcome::Applied { .. }
    ));
    assert_eq!(
        value(&ended, Value::OutcomeReason),
        serde_json::json!("Hill held")
    );
    assert_eq!(value(&ended, Value::Outcome), serde_json::json!("Victory"));
}
