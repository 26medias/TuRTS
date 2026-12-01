//! Client-side player command FIFO and one checked sequence per fresh connection.

use crate::ingest::{CommandResults, ReceiptWitnesses};
use crate::join::Phase;
use crate::scenario::ScenarioState;
use bevy::prelude::*;
use lightyear::prelude::*;
use std::collections::VecDeque;
use turts_mod_api::Behaviour;
use turts_net_lightyear::ReliableChannel;
use turts_net_protocol::{
    JobId, MAX_ORDER_UNITS, NodeId, OrderEnvelope, OrderTarget, PlayerCommand, Pos, QueueMode,
    UnitId,
};

/// Client-side semantic adapter for existing gameplay actions. The wire uses mod-owned orders.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ClientCommand {
    MoveTo {
        unit_ids: Vec<UnitId>,
        target: Pos,
    },
    Gather {
        unit_id: UnitId,
        node_id: NodeId,
    },
    Produce {
        producer_id: UnitId,
        recipe_id: String,
    },
    CancelProduction {
        producer_id: UnitId,
        job_id: JobId,
    },
    Remove {
        unit_id: UnitId,
    },
    SetEnabled {
        unit_id: UnitId,
        enabled: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum PendingCommand {
    Submit {
        kind: ClientCommand,
        trace_step: Option<usize>,
    },
    Order {
        order: OrderEnvelope,
        visual_intent: Option<u64>,
    },
    Repeat {
        envelope: PlayerCommand,
        trace_step: usize,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OrderMarkerIntent {
    pub id: u64,
    pub kind: String,
    pub order: OrderEnvelope,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SentOrderFragment {
    pub intent_id: u64,
    pub seq: u32,
    pub order: OrderEnvelope,
}

#[derive(Resource, Debug, Default)]
pub(crate) struct OrderMarkerFeed {
    /// Intents generated in the current interaction frame; consumed by Task13 before rendering.
    pub intents: Vec<OrderMarkerIntent>,
    /// Actual sequence-assigned fragments, bounded if no renderer is installed to consume them.
    pub sent: VecDeque<SentOrderFragment>,
}

impl OrderMarkerFeed {
    /// Start a CoreAdapter interaction frame before any early return can bypass `core.step`.
    pub(crate) fn begin_interaction_frame(&mut self) {
        self.intents.clear();
    }

    fn record_sent(&mut self, fragment: SentOrderFragment) {
        const MAX_RETAINED_FRAGMENTS: usize = 512;
        self.sent.push_back(fragment);
        while self.sent.len() > MAX_RETAINED_FRAGMENTS {
            self.sent.pop_front();
        }
    }
}

/// The orders that the client sent, by sequence number, for the words of a refusal. The marker feed
/// (`OrderMarkerFeed::sent`) cannot serve: the visuals drain it each frame, before the server
/// answers, and it holds click orders only. This ledger takes every envelope and is never drained.
#[derive(Resource, Debug, Default)]
pub(crate) struct SentOrderLedger {
    sent: VecDeque<(u32, OrderEnvelope)>,
}

impl SentOrderLedger {
    const MAX_RETAINED: usize = 256;

    pub(crate) fn record(&mut self, seq: u32, order: OrderEnvelope) {
        self.sent.push_back((seq, order));
        while self.sent.len() > Self::MAX_RETAINED {
            self.sent.pop_front();
        }
    }

    /// The newest order sent with `seq`. A new connection restarts the sequence, so the newest wins.
    pub(crate) fn find(&self, seq: u32) -> Option<&OrderEnvelope> {
        self.sent
            .iter()
            .rev()
            .find(|(sent, _)| *sent == seq)
            .map(|(_, order)| order)
    }
}

#[derive(Debug, Default, Resource)]
pub struct PendingCommands(pub VecDeque<PendingCommand>);

#[derive(Debug, Resource)]
pub struct CommandSequence {
    pub next: Option<u32>,
}
impl Default for CommandSequence {
    fn default() -> Self {
        Self { next: Some(1) }
    }
}
impl CommandSequence {
    pub fn allocate(&mut self) -> Result<u32, SequenceExhausted> {
        let current = self.next.ok_or(SequenceExhausted)?;
        self.next = current.checked_add(1);
        Ok(current)
    }

    fn allocate_many(&mut self, count: usize) -> Result<u32, SequenceExhausted> {
        let first = self.next.ok_or(SequenceExhausted)?;
        let count = u32::try_from(count).map_err(|_| SequenceExhausted)?;
        let last_offset = count.checked_sub(1).ok_or(SequenceExhausted)?;
        let last = first.checked_add(last_offset).ok_or(SequenceExhausted)?;
        self.next = last.checked_add(1);
        Ok(first)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SequenceExhausted;
#[derive(Debug, Default, Resource)]
pub struct CommandSendStatus {
    pub reconnect_required: bool,
}
pub fn submit(pending: &mut PendingCommands, kind: ClientCommand) {
    pending.0.push_back(PendingCommand::Submit {
        kind,
        trace_step: None,
    });
}

pub fn submit_order(pending: &mut PendingCommands, order: OrderEnvelope) {
    pending.0.push_back(PendingCommand::Order {
        order,
        visual_intent: None,
    });
}

pub(crate) fn submit_visual_order(
    pending: &mut PendingCommands,
    order: OrderEnvelope,
    visual_intent: u64,
) {
    pending.0.push_back(PendingCommand::Order {
        order,
        visual_intent: Some(visual_intent),
    });
}

pub(crate) fn submit_trace(pending: &mut PendingCommands, kind: ClientCommand, trace_step: usize) {
    pending.0.push_back(PendingCommand::Submit {
        kind,
        trace_step: Some(trace_step),
    });
}

pub(crate) fn repeat_trace(
    pending: &mut PendingCommands,
    envelope: PlayerCommand,
    trace_step: usize,
) {
    pending.0.push_back(PendingCommand::Repeat {
        envelope,
        trace_step,
    });
}

/// Owned mobile ids, ascending, for convenience adapters that expand an implicit all-units move
/// before it enters the shared FIFO. Explicit command bodies must remain literal.
pub fn owned_mobile_ids(state: &crate::ingest::ReplicaState) -> Vec<turts_net_protocol::UnitId> {
    let (Some(welcome), Some(replica), Some(content)) = (
        state.welcome,
        state.replica.as_ref(),
        state.content.as_ref(),
    ) else {
        return Vec::new();
    };
    let mut ids: Vec<_> = replica
        .units
        .iter()
        .filter_map(|(&id, unit)| {
            if unit.owner_slot != welcome.slot {
                return None;
            }
            let content_id = turts_mod_api::ContentId::parse(&unit.content_id).ok()?;
            let definition = content.catalog.units.get(&content_id)?;
            definition
                .movement
                .as_ref()
                .map(|_| turts_net_protocol::UnitId(id))
        })
        .collect();
    ids.sort_by_key(|id| id.0);
    ids
}

/// Resolve the legacy client action through package order definitions before sending it.
pub(crate) fn order_envelope(
    content: &crate::content::ClientContent,
    command: ClientCommand,
) -> Option<OrderEnvelope> {
    let (behaviour, units, target) = match command {
        ClientCommand::MoveTo { unit_ids, target } => {
            (Behaviour::Move, unit_ids, OrderTarget::Point(target))
        }
        ClientCommand::Gather { unit_id, node_id } => {
            (Behaviour::Gather, vec![unit_id], OrderTarget::Node(node_id))
        }
        ClientCommand::Produce {
            producer_id,
            recipe_id,
        } => (
            Behaviour::Produce,
            vec![producer_id],
            OrderTarget::Content(recipe_id),
        ),
        ClientCommand::CancelProduction {
            producer_id,
            job_id,
        } => (
            Behaviour::CancelProduction,
            vec![producer_id],
            OrderTarget::Job(job_id),
        ),
        ClientCommand::Remove { unit_id } => (Behaviour::Remove, vec![unit_id], OrderTarget::None),
        ClientCommand::SetEnabled { unit_id, enabled } => (
            Behaviour::SetEnabled(enabled),
            vec![unit_id],
            OrderTarget::None,
        ),
    };
    let order = content
        .catalog
        .orders
        .iter()
        .find(|(_, definition)| definition.behaviour == behaviour)
        .map(|(id, _)| id.to_string())?;
    Some(OrderEnvelope {
        order,
        units,
        target,
        queue: QueueMode::Replace,
        group: 0,
    })
}

/// Build a browser Move envelope from the first catalog order with Move behaviour.
pub fn move_order_envelope(
    content: &crate::content::ClientContent,
    unit_ids: Vec<UnitId>,
    target: Pos,
) -> Option<OrderEnvelope> {
    order_envelope(content, ClientCommand::MoveTo { unit_ids, target })
}

fn split_order(order: OrderEnvelope, first_seq: u32) -> Vec<PlayerCommand> {
    if order.units.len() <= MAX_ORDER_UNITS {
        return vec![PlayerCommand {
            seq: first_seq,
            order,
        }];
    }
    let group = if order.group == 0 {
        first_seq
    } else {
        order.group
    };
    order
        .units
        .chunks(MAX_ORDER_UNITS)
        .enumerate()
        .map(|(index, units)| {
            let mut fragment = order.clone();
            fragment.units = units.to_vec();
            fragment.group = group;
            PlayerCommand {
                seq: first_seq + index as u32,
                order: fragment,
            }
        })
        .collect()
}

/// Send the single shared FIFO only after a fresh session has joined. Ordinary adapters must
/// provide their intended literal bodies before enqueueing; trace steps use the same path.
#[allow(clippy::too_many_arguments)] // Bevy system resources stay explicit at this boundary.
pub(crate) fn send_commands_traced(
    mut pending: ResMut<PendingCommands>,
    mut sequence: ResMut<CommandSequence>,
    mut status: ResMut<CommandSendStatus>,
    phase: Res<Phase>,
    replica_state: Res<crate::ingest::ReplicaState>,
    mut senders: Query<(Entity, &mut MessageSender<PlayerCommand>), With<Connected>>,
    mut witnesses: ResMut<ReceiptWitnesses>,
    mut scenario: ResMut<ScenarioState>,
    results: Res<CommandResults>,
    mut order_marker_feed: Option<ResMut<OrderMarkerFeed>>,
    mut ledger: Option<ResMut<SentOrderLedger>>,
    #[cfg(test)] mut sent_capture: Option<ResMut<SentCommandCapture>>,
) {
    if !matches!(*phase, Phase::Joined { .. }) || senders.is_empty() || status.reconnect_required {
        return;
    }
    for (entity, mut sender) in &mut senders {
        let epoch = witnesses.epoch_for(entity.to_bits());
        while let Some(command) = pending.0.pop_front() {
            let (envelopes, trace_step, submitted, visual_intent) = match command {
                PendingCommand::Submit { kind, trace_step } => {
                    let submitted = kind.clone();
                    let Some(content) = replica_state.content.as_ref() else {
                        pending
                            .0
                            .push_front(PendingCommand::Submit { kind, trace_step });
                        break;
                    };
                    let Some(order) = order_envelope(content, kind) else {
                        continue;
                    };
                    let count = order.units.len().max(1).div_ceil(MAX_ORDER_UNITS);
                    let seq = match sequence.allocate_many(count) {
                        Ok(seq) => seq,
                        Err(_) => {
                            status.reconnect_required = true;
                            pending.0.clear();
                            scenario.error = Some("command sequence exhausted".into());
                            break;
                        }
                    };
                    (split_order(order, seq), trace_step, Some(submitted), None)
                }
                PendingCommand::Order {
                    order,
                    visual_intent,
                } => {
                    let count = order.units.len().max(1).div_ceil(MAX_ORDER_UNITS);
                    let seq = match sequence.allocate_many(count) {
                        Ok(seq) => seq,
                        Err(_) => {
                            status.reconnect_required = true;
                            pending.0.clear();
                            scenario.error = Some("command sequence exhausted".into());
                            break;
                        }
                    };
                    (split_order(order, seq), None, None, visual_intent)
                }
                PendingCommand::Repeat {
                    envelope,
                    trace_step,
                } => (vec![envelope], Some(trace_step), None, None),
            };
            let last_index = envelopes.len().saturating_sub(1);
            for (index, envelope) in envelopes.into_iter().enumerate() {
                if let (Some(intent_id), Some(feed)) =
                    (visual_intent, order_marker_feed.as_deref_mut())
                {
                    feed.record_sent(SentOrderFragment {
                        intent_id,
                        seq: envelope.seq,
                        order: envelope.order.clone(),
                    });
                }
                if let Some(ledger) = ledger.as_deref_mut() {
                    ledger.record(envelope.seq, envelope.order.clone());
                }
                sender.send::<ReliableChannel>(envelope.clone());
                #[cfg(test)]
                if let Some(capture) = sent_capture.as_deref_mut() {
                    capture.0.push(envelope.clone());
                }
                witnesses.record_message(epoch, true);
                if index == last_index
                    && let Some(step) = trace_step
                    && let Err(error) =
                        scenario.record_sent(step, envelope, submitted.clone(), results.0.len())
                {
                    scenario.error = Some(error);
                }
            }
        }
    }
}

#[cfg(test)]
#[derive(Resource, Default)]
pub(crate) struct SentCommandCapture(Vec<PlayerCommand>);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ClientOpts;
    use crate::ingest::{IngestHooks, ReplicaState, WelcomeInfo};
    use crate::join::{Phase, auto_move};
    use crate::options::parse_cli;
    use crate::replica::{Replica, UnitReplica};
    use crate::scenario::{ScenarioState, TraceAction};
    use bevy::prelude::IntoScheduleConfigs;
    use std::time::{SystemTime, UNIX_EPOCH};
    use turts_mod_api::{ContentId, OrderDef, TargetKind};
    use turts_net_protocol::{OrderTarget, QueueMode};

    fn move_test_content() -> crate::content::ClientContent {
        let mut content = crate::content::ClientContent::default();
        for (id, behaviour) in [
            ("acme:order_attack", Behaviour::Attack),
            ("acme:order_move", Behaviour::Move),
            ("acme:order_move_second", Behaviour::Move),
        ] {
            let parsed = ContentId::parse(id).expect("valid test order id");
            content.catalog.orders.insert(
                parsed.clone(),
                OrderDef {
                    id: parsed.local,
                    name: id.into(),
                    behaviour,
                    target: TargetKind::Point,
                    fire: None,
                    engage: None,
                    icon: "move".into(),
                    hotkey: "KeyM".into(),
                    cursor: None,
                    card: None,
                    units: vec![],
                    description: String::new(),
                },
            );
        }
        content
    }

    fn sender_test_app(next_sequence: Option<u32>) -> App {
        use lightyear::prelude::*;

        let mut app = App::new();
        app.insert_resource(PendingCommands::default())
            .insert_resource(OrderMarkerFeed::default())
            .insert_resource(SentOrderLedger::default())
            .insert_resource(CommandSequence {
                next: next_sequence,
            })
            .insert_resource(CommandSendStatus::default())
            .insert_resource(Phase::Joined { slot: 0 })
            .insert_resource(ReplicaState::default())
            .insert_resource(ReceiptWitnesses::default())
            .insert_resource(CommandResults::default())
            .insert_resource(ScenarioState::default())
            .insert_resource(SentCommandCapture::default());
        app.add_systems(Update, send_commands_traced);
        app.world_mut().spawn((
            MessageSender::<PlayerCommand>::default(),
            RemoteId(PeerId::Netcode(5)),
            Connected,
        ));
        app
    }

    #[test]
    fn move_hook_sends_the_first_move_order() {
        use lightyear::prelude::*;

        let args = [
            "--server",
            "http://127.0.0.1:7000",
            "--ws",
            "ws://127.0.0.1:7001",
            "--move",
            "20,8",
            "--move-unit",
            "7",
            "--move-after-ticks",
            "5",
        ]
        .map(str::to_owned);
        let mut options = parse_cli(&args).expect("valid --move test options");
        options.headless = true;

        let mut replica = Replica::new(20);
        replica.snapshot_tick = Some(10);
        replica.units.insert(
            7,
            UnitReplica {
                content_id: "acme:trooper".into(),
                owner_slot: 0,
                facing: None,
                samples: Default::default(),
            },
        );
        let state = ReplicaState {
            replica: Some(replica),
            welcome: Some(WelcomeInfo {
                slot: 0,
                tick: 10,
                tick_hz: 20,
                match_id: 0,
            }),
            content: Some(move_test_content()),
            config: Default::default(),
            match_start: None,
            reorder_grace_override: None,
            ..Default::default()
        };
        let mut app = App::new();
        app.insert_resource(ClientOpts(options))
            .insert_resource(state)
            .insert_resource(IngestHooks {
                highest_delta_tick: Some(15),
                ..Default::default()
            })
            .insert_resource(PendingCommands::default())
            .insert_resource(CommandSequence::default())
            .insert_resource(CommandSendStatus::default())
            .insert_resource(Phase::Joined { slot: 0 })
            .insert_resource(ReceiptWitnesses::default())
            .insert_resource(CommandResults::default())
            .insert_resource(ScenarioState::default())
            .insert_resource(SentCommandCapture::default());
        app.add_systems(Update, (auto_move, send_commands_traced).chain());
        app.world_mut().spawn((
            MessageSender::<PlayerCommand>::default(),
            RemoteId(PeerId::Netcode(5)),
            Connected,
        ));

        app.update();

        let sent = &app.world().resource::<SentCommandCapture>().0;
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].order.order, "acme:order_move");
        assert_eq!(sent[0].order.units, vec![UnitId(7)]);
        assert_eq!(
            sent[0].order.target,
            OrderTarget::Point(Pos { x: 20.0, y: 8.0 })
        );
        assert_eq!(sent[0].order.queue, QueueMode::Replace);
    }

    #[test]
    fn oversized_order_splits_at_k4_with_one_group_and_sequential_ids() {
        let order = OrderEnvelope {
            order: "acme:order_move".into(),
            units: (0..MAX_ORDER_UNITS + 1)
                .map(|unit| UnitId(unit as u32))
                .collect(),
            target: OrderTarget::Point(Pos { x: 8.0, y: 9.0 }),
            queue: QueueMode::Append,
            group: 0,
        };
        let commands = split_order(order, 50);
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].seq, 50);
        assert_eq!(commands[1].seq, 51);
        assert_eq!(commands[0].order.units.len(), MAX_ORDER_UNITS);
        assert_eq!(commands[1].order.units.len(), 1);
        assert_eq!(commands[0].order.group, 50);
        assert_eq!(commands[1].order.group, 50);
        assert_eq!(commands[0].order.units.first(), Some(&UnitId(0)));
        assert_eq!(
            commands[0].order.units.last(),
            Some(&UnitId(MAX_ORDER_UNITS as u32 - 1))
        );
        assert_eq!(
            commands[1].order.units,
            vec![UnitId(MAX_ORDER_UNITS as u32)]
        );
    }

    #[test]
    fn submit_order_preserves_explicit_group_across_split_and_unsplit_envelopes() {
        let first = OrderEnvelope {
            order: "acme:order_move".into(),
            units: (0..4097).map(UnitId).collect(),
            target: OrderTarget::Point(Pos { x: 8.0, y: 9.0 }),
            queue: QueueMode::Append,
            group: 77,
        };
        let second = OrderEnvelope {
            order: "acme:order_move".into(),
            units: vec![UnitId(9000)],
            target: OrderTarget::Point(Pos { x: 8.0, y: 9.0 }),
            queue: QueueMode::Append,
            group: 77,
        };
        let mut app = sender_test_app(Some(1));
        {
            let mut pending = app.world_mut().resource_mut::<PendingCommands>();
            submit_order(&mut pending, first);
            submit_order(&mut pending, second);
        }

        app.update();

        let sent = &app.world().resource::<SentCommandCapture>().0;
        assert_eq!(sent.len(), 3);
        assert_eq!(
            sent.iter().map(|command| command.seq).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(
            sent.iter()
                .map(|command| command.order.units.len())
                .collect::<Vec<_>>(),
            [4096, 1, 1]
        );
        assert!(sent.iter().all(|command| command.order.group == 77));
        assert_eq!(sent[0].order.units[0], UnitId(0));
        assert_eq!(sent[0].order.units[4095], UnitId(4095));
        assert_eq!(sent[1].order.units, [UnitId(4096)]);
        assert_eq!(sent[2].order.units, [UnitId(9000)]);
        assert_eq!(
            sent.iter()
                .map(|command| command.order.order.as_str())
                .collect::<Vec<_>>(),
            ["acme:order_move", "acme:order_move", "acme:order_move"]
        );
        assert_eq!(app.world().resource::<CommandSequence>().next, Some(4));
    }

    /// The ledger holds every sent order by sequence number, also an order with no click marker, and
    /// it keeps it after the visuals drain the marker feed. Red when the sender does not record
    /// into the ledger: a later refusal then has no order to name.
    #[test]
    fn every_sent_order_is_kept_in_the_ledger_after_the_marker_feed_drains() {
        let produce = OrderEnvelope {
            order: "acme:order_move".into(),
            units: vec![UnitId(5)],
            target: OrderTarget::Content("acme:scout_recipe".into()),
            queue: QueueMode::Replace,
            group: 0,
        };
        let click = OrderEnvelope {
            target: OrderTarget::Point(Pos { x: 1.0, y: 2.0 }),
            ..produce.clone()
        };
        let mut app = sender_test_app(Some(30));
        {
            let mut pending = app.world_mut().resource_mut::<PendingCommands>();
            submit_order(&mut pending, produce.clone());
            submit_visual_order(&mut pending, click.clone(), 5);
        }
        app.update();
        // The visuals drain the marker feed in the same frame that the order leaves.
        app.world_mut()
            .resource_mut::<OrderMarkerFeed>()
            .sent
            .clear();
        let ledger = app.world().resource::<SentOrderLedger>();
        assert_eq!(ledger.find(30), Some(&produce));
        assert_eq!(ledger.find(31), Some(&click));
        assert_eq!(ledger.find(32), None);
    }

    #[test]
    fn visual_intent_survives_sequence_assignment_and_k4_fragmentation() {
        let order = OrderEnvelope {
            order: "acme:order_move".into(),
            units: (0..4097).map(UnitId).collect(),
            target: OrderTarget::Point(Pos { x: 8.0, y: 9.0 }),
            queue: QueueMode::Append,
            group: 77,
        };
        let mut app = sender_test_app(Some(50));
        {
            let mut pending = app.world_mut().resource_mut::<PendingCommands>();
            submit_visual_order(&mut pending, order.clone(), 901);
        }

        app.update();

        let sent = &app.world().resource::<OrderMarkerFeed>().sent;
        assert_eq!(sent.len(), 2);
        assert_eq!(
            sent.iter().map(|entry| entry.intent_id).collect::<Vec<_>>(),
            [901, 901]
        );
        assert_eq!(
            sent.iter().map(|entry| entry.seq).collect::<Vec<_>>(),
            [50, 51]
        );
        assert_eq!(sent[0].order.units.len(), 4096);
        assert_eq!(sent[1].order.units, [UnitId(4096)]);
        assert!(sent.iter().all(|entry| entry.order.order == order.order));
        assert!(sent.iter().all(|entry| entry.order.group == order.group));
        assert!(sent.iter().all(|entry| entry.order.target == order.target));
    }

    #[test]
    fn oversized_gesture_sequence_exhaustion_sends_no_partial_commands() {
        let mut app = sender_test_app(Some(u32::MAX));
        let order = OrderEnvelope {
            order: "acme:order_move".into(),
            units: (0..4097).map(UnitId).collect(),
            target: OrderTarget::Point(Pos { x: 8.0, y: 9.0 }),
            queue: QueueMode::Append,
            group: 77,
        };
        submit_order(
            &mut app.world_mut().resource_mut::<PendingCommands>(),
            order,
        );

        app.update();

        assert!(app.world().resource::<SentCommandCapture>().0.is_empty());
        assert!(
            app.world()
                .resource::<CommandSendStatus>()
                .reconnect_required
        );
        assert_eq!(
            app.world().resource::<CommandSequence>().next,
            Some(u32::MAX)
        );
        assert!(app.world().resource::<PendingCommands>().0.is_empty());
        assert_eq!(
            app.world().resource::<ScenarioState>().error.as_deref(),
            Some("command sequence exhausted")
        );
    }

    #[test]
    fn trace_sender_preserves_empty_static_and_foreign_move_bodies() {
        let temp_name = format!(
            "turts-command-literal-{}-{}.json",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        );
        let path = std::env::temp_dir().join(temp_name);
        std::fs::write(
            &path,
            r#"[
                {"after_ticks":0,"command":{"command":"submit","data":{"MoveTo":{"unit_ids":[],"target":{"x":1.0,"y":2.0}}}},"require_result":false},
                {"after_ticks":0,"command":{"command":"submit","data":{"MoveTo":{"unit_ids":[3,99],"target":{"x":4.0,"y":5.0}}}},"require_result":false}
            ]"#,
        )
        .expect("write temporary trace");
        let scenario = ScenarioState::from_path(Some(&path));
        std::fs::remove_file(path).expect("remove temporary trace");

        let mut app = App::new();
        app.insert_resource(PendingCommands::default())
            .insert_resource(CommandSequence::default())
            .insert_resource(CommandSendStatus::default())
            .insert_resource(Phase::Joined { slot: 0 })
            .insert_resource(ReplicaState {
                content: Some(move_test_content()),
                ..Default::default()
            })
            .insert_resource(ReceiptWitnesses::default())
            .insert_resource(CommandResults::default())
            .insert_resource(scenario)
            .insert_resource(SentCommandCapture::default());
        app.add_systems(Update, send_commands_traced);
        app.world_mut().spawn((
            MessageSender::<PlayerCommand>::default(),
            RemoteId(PeerId::Netcode(5)),
            Connected,
        ));

        for step_index in 0..2 {
            let actions = app
                .world_mut()
                .resource_mut::<ScenarioState>()
                .drive(0, 0, &[])
                .expect("trace action");
            let [
                TraceAction::Submit {
                    step_index: actual_step,
                    kind,
                },
            ] = actions.as_slice()
            else {
                panic!("expected one literal MoveTo action, got {actions:?}");
            };
            assert_eq!(*actual_step, step_index);
            let kind = kind.clone();
            app.world_mut()
                .resource_mut::<ScenarioState>()
                .record_trace_action(step_index);
            submit_trace(
                &mut app.world_mut().resource_mut::<PendingCommands>(),
                kind.clone(),
                step_index,
            );
            app.update();
            let scenario = app.world().resource::<ScenarioState>();
            assert_eq!(
                scenario.bindings[step_index]
                    .envelope
                    .as_ref()
                    .unwrap()
                    .order
                    .order,
                "acme:order_move"
            );
        }
        let ordinary_kinds = [
            ClientCommand::MoveTo {
                unit_ids: Vec::new(),
                target: turts_net_protocol::Pos { x: 6.0, y: 7.0 },
            },
            ClientCommand::MoveTo {
                unit_ids: vec![
                    turts_net_protocol::UnitId(3),
                    turts_net_protocol::UnitId(99),
                ],
                target: turts_net_protocol::Pos { x: 8.0, y: 9.0 },
            },
        ];
        for kind in ordinary_kinds.iter().cloned() {
            submit(&mut app.world_mut().resource_mut::<PendingCommands>(), kind);
        }
        app.update();

        let sent = &app.world().resource::<SentCommandCapture>().0;
        let expected_kinds = [
            ClientCommand::MoveTo {
                unit_ids: Vec::new(),
                target: turts_net_protocol::Pos { x: 1.0, y: 2.0 },
            },
            ClientCommand::MoveTo {
                unit_ids: vec![
                    turts_net_protocol::UnitId(3),
                    turts_net_protocol::UnitId(99),
                ],
                target: turts_net_protocol::Pos { x: 4.0, y: 5.0 },
            },
            ordinary_kinds[0].clone(),
            ordinary_kinds[1].clone(),
        ];
        assert_eq!(sent.len(), expected_kinds.len());
        for (index, (command, kind)) in sent.iter().zip(expected_kinds).enumerate() {
            assert_eq!(command.seq, index as u32 + 1);
            assert_eq!(command.order.order, "acme:order_move");
            let ClientCommand::MoveTo { unit_ids, target } = kind else {
                panic!("expected MoveTo test command");
            };
            assert_eq!(command.order.units, unit_ids);
            assert_eq!(command.order.target, OrderTarget::Point(target));
            assert_eq!(command.order.queue, QueueMode::Replace);
        }
        assert_eq!(app.world().resource::<CommandSequence>().next, Some(5));
        assert!(app.world().resource::<PendingCommands>().0.is_empty());
        assert!(app.world().resource::<ScenarioState>().error.is_none());
    }
}
