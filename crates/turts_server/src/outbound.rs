//! Protocol 4 snapshots, world deltas, and fixed-tick order results.

use crate::export;
#[path = "outbound_knowledge.rs"]
pub(crate) mod knowledge;
use crate::session::PendingOrderCommands;
use crate::session::{ReliableTraffic, Session};
use crate::stats::Stats;
use bevy::prelude::*;
use lightyear::prelude::*;
use turts_net_lightyear::{ReliableChannel, StateChannel};
use turts_net_protocol::messages::*;
use turts_sim::{CommandResults, Tick as SimTick, committed_tick, completed_world};

pub fn install(app: &mut App) {
    knowledge::install(app);
    app.add_systems(
        FixedLast,
        (
            send_command_results.after(crate::session::ParticipantTraceComplete),
            send_deltas,
            send_final_snapshots,
            send_match_results,
        )
            .chain(),
    );
}

#[derive(Component)]
struct FinalSnapshotSent;

#[derive(Component)]
struct MatchResultSent;

/// After the end tick, send `MatchResult` (the outcome of each slot and the statistics of each
/// slot) once to every session that already has its final `Snapshot`. The message is reliable.
/// Before the end the builder returns `None`, so no session gets a number of any slot: the
/// statistics are public at the end only (design 6.7.9, row RES1). A session that joins after the
/// end gets its final snapshot and then the result.
pub fn send_match_results(world: &mut World) {
    let Some(result) = crate::match_result::build(world) else {
        return;
    };
    let recipients = world
        .iter_entities()
        .filter(|entity| {
            entity.contains::<FinalSnapshotSent>()
                && !entity.contains::<MatchResultSent>()
                && entity.contains::<Session>()
                && entity.contains::<MessageSender<MatchResult>>()
        })
        .map(|entity| entity.id())
        .collect::<Vec<_>>();
    for entity in recipients {
        world
            .get_mut::<MessageSender<MatchResult>>(entity)
            .unwrap()
            .send::<ReliableChannel>(result.clone());
        world.entity_mut(entity).insert(MatchResultSent);
        world.resource_mut::<ReliableTraffic>().record(entity);
    }
}

/// A result ends the tick stream. Send its complete state on the reliable channel so that
/// loss of the last unreliable delta cannot hide the result or leave the destroyed base alive.
pub fn send_final_snapshots(world: &mut World) {
    if !world
        .get_resource::<turts_sim::outcome::MatchOutcomes>()
        .is_some_and(|state| state.end_tick.is_some())
    {
        return;
    }
    let recipients = world
        .iter_entities()
        .filter_map(|entity| {
            (!entity.contains::<FinalSnapshotSent>()
                && entity.contains::<MessageSender<Snapshot>>())
            .then(|| {
                entity
                    .get::<Session>()
                    .map(|session| (entity.id(), session.slot))
            })
            .flatten()
        })
        .collect::<Vec<_>>();
    for (entity, slot) in recipients {
        let policy = crate::permissions::completed(world);
        let atomic = if world.get::<knowledge::KnowledgeSender>(entity).is_some() {
            knowledge::queue_tick(world, entity, slot)
        } else {
            knowledge::queue_full(world, entity, slot)
        };
        match atomic {
            Ok(true) => {
                world.entity_mut(entity).insert(FinalSnapshotSent);
                continue;
            }
            Err(reason) => {
                knowledge::disconnect(world, entity, reason);
                continue;
            }
            Ok(false) => {}
        }
        let (snapshot, history) =
            export::snapshot_for_with_permissions(completed_world(world), slot, policy.0.as_ref());
        world.entity_mut(entity).insert(history);
        world
            .get_mut::<MessageSender<Snapshot>>(entity)
            .unwrap()
            .send::<ReliableChannel>(snapshot);
        world.entity_mut(entity).insert(FinalSnapshotSent);
        world.resource_mut::<ReliableTraffic>().record(entity);
    }
}

pub fn send_command_results(
    results: Res<CommandResults>,
    tick: Res<SimTick>,
    mut sessions: Query<(Entity, &Session, &mut MessageSender<OrderResult>)>,
    mut pending: ResMut<PendingOrderCommands>,
    mut traffic: ResMut<ReliableTraffic>,
) {
    let mut sent = std::collections::BTreeSet::new();
    for result in &results.0 {
        let key = (result.slot.0, result.seq);
        if !sent.insert(key) {
            continue;
        }
        let Some(command) = pending.0.remove(&key) else {
            continue;
        };
        let command_results: Vec<_> = results
            .0
            .iter()
            .filter(|candidate| candidate.slot == result.slot && candidate.seq == result.seq)
            .cloned()
            .collect();
        let mut message = crate::orders::to_wire(&command_results, &command);
        message.tick = tick.0;
        for (entity, session, mut sender) in &mut sessions {
            if session.slot != result.slot {
                continue;
            }
            sender.send::<ReliableChannel>(message.clone());
            traffic.record(entity);
        }
    }
}

pub fn send_deltas(world: &mut World) {
    // Only the reliable full snapshot can publish the terminal tick. An empty repeated delta
    // could otherwise advance the replica to that tick before the final snapshot arrives.
    if world
        .get_resource::<turts_sim::outcome::MatchOutcomes>()
        .is_some_and(|state| state.end_tick.is_some())
    {
        return;
    }
    if committed_tick(world).tick == 0 {
        return;
    }
    let recipients: Vec<(Entity, turts_sim::SlotId)> = world
        .iter_entities()
        .filter_map(|entity| {
            entity
                .get::<Session>()
                .map(|session| (entity.id(), session.slot))
        })
        .collect();
    if recipients.is_empty() {
        return;
    }
    let policy = crate::permissions::completed(world);
    for (entity, slot) in recipients {
        match knowledge::queue_tick(world, entity, slot) {
            Ok(true) => continue,
            Err(reason) => {
                knowledge::disconnect(world, entity, reason);
                continue;
            }
            Ok(false) => {}
        }
        let previous = world
            .get::<export::ObservationHistory>(entity)
            .cloned()
            .unwrap_or_default();
        let projected = export::delta_for_with_permissions(
            committed_tick(world),
            completed_world(world),
            slot,
            policy.0.as_ref(),
            &previous,
        );
        match projected {
            Ok((delta, history)) => {
                let bytes = payload_bytes(&delta);
                if bytes > turts_net_lightyear::KNOWLEDGE_FRAME_LIMIT_BYTES as u64 {
                    match knowledge::queue_oversized(world, entity, slot) {
                        Ok(true) => continue,
                        Err(reason) => {
                            knowledge::disconnect(world, entity, reason);
                            continue;
                        }
                        Ok(false) => unreachable!("forced atomic baseline must be queued"),
                    }
                }
                if let Some(mut sender) = world.get_mut::<MessageSender<WorldDelta>>(entity) {
                    sender.send::<StateChannel>(delta);
                    world.resource_mut::<Stats>().delta_payload_bytes_total += bytes;
                    world.entity_mut(entity).insert(history);
                }
            }
            Err(_) => {
                let (snapshot, history) = export::snapshot_for_with_permissions(
                    completed_world(world),
                    slot,
                    policy.0.as_ref(),
                );
                if let Some(mut sender) = world.get_mut::<MessageSender<Snapshot>>(entity) {
                    sender.send::<ReliableChannel>(snapshot);
                    world.entity_mut(entity).insert(history);
                    world.resource_mut::<ReliableTraffic>().record(entity);
                }
            }
        }
    }
}

fn payload_bytes<T: serde::Serialize>(message: &T) -> u64 {
    postcard::experimental::serialized_size(message).expect("a wire message serializes to postcard")
        as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use lightyear::link::recv_payload_from_bytes;
    use lightyear::prelude::server::{ClientOf, ServerPlugins};
    use lightyear::transport::channel::ChannelKind;
    use std::time::Duration;

    #[test]
    fn terminal_tick_reaches_the_wire_as_one_reliable_full_snapshot() {
        let mut app = App::new();
        app.add_plugins(ServerPlugins {
            tick_duration: Duration::from_millis(50),
        });
        app.add_plugins(turts_net_lightyear::ProtocolPlugin);
        app.add_plugins(turts_sim::SimPlugin { tick_hz: 20 });
        app.init_resource::<ReliableTraffic>();
        app.init_resource::<Stats>();
        app.finish();
        app.cleanup();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::ZERO,
        ));
        app.update();
        let registry = app.world().resource::<ChannelRegistry>();
        let mut transport = Transport::default();
        transport.add_channel_send_from_registry::<ReliableChannel>(registry);
        transport.add_channel_send_from_registry::<StateChannel>(registry);
        let source = app
            .world_mut()
            .spawn((
                ClientOf,
                Link::default(),
                transport,
                RemoteId(PeerId::Local(42)),
                Linked,
                Connected,
                Session {
                    slot: turts_sim::SlotId(0),
                    player_id: 42,
                    last_seq: None,
                },
                MessageSender::<Snapshot>::default(),
                MessageSender::<WorldDelta>::default(),
            ))
            .id();
        let destination = app
            .world_mut()
            .spawn((
                Client,
                Link::default(),
                Transport::default(),
                RemoteId(PeerId::Server),
                Linked,
                Connected,
                MessageReceiver::<Snapshot>::default(),
                MessageReceiver::<WorldDelta>::default(),
            ))
            .id();
        let outcomes = turts_sim::outcome::MatchOutcomes {
            end_tick: Some(1),
            ..Default::default()
        };
        app.insert_resource(outcomes);
        send_deltas(app.world_mut());
        send_final_snapshots(app.world_mut());
        assert!(app.world().get::<FinalSnapshotSent>(source).is_some());
        app.update();
        let mut packets = Vec::new();
        while let Some(packet) = app.world_mut().get_mut::<Link>(source).unwrap().send.pop() {
            packets.push(packet);
        }
        assert!(
            !packets.is_empty(),
            "the final snapshot produced no wire packet"
        );
        for packet in packets {
            app.world_mut()
                .get_mut::<Link>(destination)
                .unwrap()
                .recv
                .push_raw(recv_payload_from_bytes(packet));
        }
        // Observe before Last clears the receivers.
        #[derive(Resource, Default)]
        struct Received(Vec<(Snapshot, ChannelKind)>, usize);
        app.init_resource::<Received>();
        app.add_systems(
            PreUpdate,
            (|mut snapshots: Query<&mut MessageReceiver<Snapshot>>,
              mut deltas: Query<&mut MessageReceiver<WorldDelta>>,
              mut received: ResMut<Received>| {
                for mut receiver in &mut snapshots {
                    for message in receiver.receive_with_tick() {
                        received.0.push((message.data, message.channel_kind));
                    }
                }
                for mut receiver in &mut deltas {
                    received.1 += receiver.receive().count();
                }
            })
            .after(MessageSystems::Receive),
        );
        app.update();
        let received = app.world().resource::<Received>();
        assert_eq!(received.0.len(), 1);
        assert_eq!(received.0[0].1, ChannelKind::of::<ReliableChannel>());
        assert_eq!(
            received.1, 0,
            "terminal unreliable delta can hide the final snapshot"
        );
        send_final_snapshots(app.world_mut());
        app.update();
        assert_eq!(app.world().resource::<Received>().0.len(), 1);
    }

    #[derive(Resource, Default)]
    struct SeenResults(Vec<turts_net_protocol::MatchResult>);

    /// Move the packets of the session to the client side, run one frame, and return the
    /// `MatchResult` messages that the client read.
    fn deliver(
        app: &mut App,
        source: Entity,
        destination: Entity,
    ) -> Vec<turts_net_protocol::MatchResult> {
        // One frame sends what the systems queued, then the packets cross, then one frame receives.
        app.update();
        while let Some(packet) = app.world_mut().get_mut::<Link>(source).unwrap().send.pop() {
            app.world_mut()
                .get_mut::<Link>(destination)
                .unwrap()
                .recv
                .push_raw(recv_payload_from_bytes(packet));
        }
        app.update();
        std::mem::take(&mut app.world_mut().resource_mut::<SeenResults>().0)
    }

    /// `MatchResult` is the one message that carries the statistics (design 6.7.9, row RES1). The
    /// sim holds different numbers for each slot all the time. Before the end tick no session gets the
    /// message, so a slot never learns a number of another slot. Two gates hold the message back: `build`
    /// returns `None` before `end_tick`, and a session needs its `FinalSnapshotSent` mark. The test is
    /// red when BOTH are removed (the first assertion then sees one message); with one gate removed the
    /// other still holds, as intended. After the
    /// end tick the session gets exactly one message with the numbers of both slots, and a second
    /// call sends nothing (red when the `MatchResultSent` mark is missing).
    #[test]
    fn the_statistics_reach_a_session_only_after_the_end_tick_and_once() {
        use turts_net_protocol::MatchResult;
        use turts_sim::outcome::{MatchOutcomes, Outcome, OutcomeReason, SlotOutcome};
        let mut app = App::new();
        app.add_plugins(ServerPlugins {
            tick_duration: Duration::from_millis(50),
        });
        app.add_plugins(turts_net_lightyear::ProtocolPlugin);
        app.add_plugins(turts_sim::SimPlugin { tick_hz: 20 });
        app.init_resource::<ReliableTraffic>();
        app.init_resource::<Stats>();
        app.init_resource::<SeenResults>();
        app.add_systems(
            PreUpdate,
            (|mut results: Query<&mut MessageReceiver<MatchResult>>,
              mut seen: ResMut<SeenResults>| {
                for mut receiver in &mut results {
                    seen.0.extend(receiver.receive());
                }
            })
            .after(MessageSystems::Receive),
        );
        app.finish();
        app.cleanup();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::ZERO,
        ));
        app.update();
        let registry = app.world().resource::<ChannelRegistry>();
        let mut transport = Transport::default();
        transport.add_channel_send_from_registry::<ReliableChannel>(registry);
        transport.add_channel_send_from_registry::<StateChannel>(registry);
        let source = app
            .world_mut()
            .spawn((
                ClientOf,
                Link::default(),
                transport,
                RemoteId(PeerId::Local(42)),
                Linked,
                Connected,
                Session {
                    slot: turts_sim::SlotId(0),
                    player_id: 42,
                    last_seq: None,
                },
                MessageSender::<Snapshot>::default(),
                MessageSender::<WorldDelta>::default(),
                MessageSender::<MatchResult>::default(),
            ))
            .id();
        let destination = app
            .world_mut()
            .spawn((
                Client,
                Link::default(),
                Transport::default(),
                RemoteId(PeerId::Server),
                Linked,
                Connected,
                MessageReceiver::<Snapshot>::default(),
                MessageReceiver::<MatchResult>::default(),
            ))
            .id();
        // The sim counted something for each slot: slot 0 trained 7 units, slot 1 trained 9 and
        // gathered 4321.
        {
            let mut stats = app.world_mut().resource_mut::<turts_sim::MatchStatistics>();
            stats.slots[0].units_trained = 7;
            stats.slots[1].units_trained = 9;
            stats.slots[1]
                .gathered
                .insert("test:credits".to_owned(), 4321);
        }
        // The per-slot export of a tick before the end does not depend on the statistics: two
        // different counters give byte-equal snapshots (row RES1; a leak of any field into the
        // export makes the two differ).
        let export_bytes = |app: &App| {
            serde_json::to_vec(&crate::export::snapshot_for(
                turts_sim::completed_world(app.world()),
                turts_sim::SlotId(0),
            ))
            .unwrap()
        };
        let before_change = export_bytes(&app);
        {
            let mut stats = app.world_mut().resource_mut::<turts_sim::MatchStatistics>();
            stats.slots[1].units_trained = 1234;
            stats.slots[1].units_destroyed = 99;
            stats.slots[0].spent.insert("test:credits".to_owned(), 55);
        }
        assert_eq!(
            before_change,
            export_bytes(&app),
            "the per-slot export carries a statistic before the end tick"
        );
        {
            let mut stats = app.world_mut().resource_mut::<turts_sim::MatchStatistics>();
            stats.slots[0].spent.clear();
            stats.slots[1].units_trained = 9;
            stats.slots[1].units_destroyed = 0;
        }
        // Before the end the package has its outcome table (a victory rule), and no slot has a result.
        app.insert_resource(MatchOutcomes::default());
        // The whole chain runs and sends nothing of the statistics.
        send_final_snapshots(app.world_mut());
        send_match_results(app.world_mut());
        assert!(
            deliver(&mut app, source, destination).is_empty(),
            "a session got the statistics before the end tick"
        );
        assert!(app.world().get::<MatchResultSent>(source).is_none());
        // The match ends at tick 5: slot 0 wins, slot 1 loses.
        let decided = |outcome, reason| {
            Some(SlotOutcome {
                outcome,
                reason,
                tick: 5,
            })
        };
        app.insert_resource(MatchOutcomes {
            slots: vec![
                decided(Outcome::Victory, OutcomeReason::OpponentsDefeated),
                decided(Outcome::Defeat, OutcomeReason::KeyUnitsLost),
            ],
            end_tick: Some(5),
        });
        send_final_snapshots(app.world_mut());
        send_match_results(app.world_mut());
        send_match_results(app.world_mut());
        let results = deliver(&mut app, source, destination);
        assert_eq!(
            results.len(),
            1,
            "exactly one MatchResult after the end tick"
        );
        let result = &results[0];
        assert_eq!(result.end_tick, 5);
        assert_eq!(result.slots.len(), 2);
        assert_eq!(result.slots[1].outcome, turts_net_protocol::Outcome::Defeat);
        assert_eq!(result.slots[1].label, "Player 2");
        assert_eq!(result.stats[0].units_trained, 7);
        assert_eq!(result.stats[1].units_trained, 9);
        // No catalog in this fixture, so no Balance resource has an entry: the gathered list is the
        // list of the package resources, and it is empty here. The number of slot 1 is in the file
        // of the stats test of the sim.
        assert!(result.stats[1].gathered.is_empty());
        assert_eq!(result.duration_ticks, 5);
        send_match_results(app.world_mut());
        assert!(
            deliver(&mut app, source, destination).is_empty(),
            "a second call sent the result again"
        );
    }
}
