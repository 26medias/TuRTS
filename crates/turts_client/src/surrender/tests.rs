use super::*;
use crate::{
    commands::PendingCommand,
    content::ClientContent,
    ingest::WelcomeInfo,
    replica::{Replica, ReplicaContext},
};
use turts_mod_api::{ContentId, OrderDef, TargetKind};

const SURRENDER: &str = "test:order_surrender";

fn content(with_surrender: bool) -> ClientContent {
    let mut content = ClientContent::default();
    let mut orders = vec![("order_move", Behaviour::Move, TargetKind::Point)];
    if with_surrender {
        orders.push(("order_surrender", Behaviour::Surrender, TargetKind::None));
    }
    for (name, behaviour, target) in orders {
        content.catalog.orders.insert(
            ContentId::parse(&format!("test:{name}")).unwrap(),
            OrderDef {
                id: name.into(),
                name: name.into(),
                behaviour,
                target,
                fire: None,
                engage: None,
                icon: String::new(),
                hotkey: String::new(),
                cursor: None,
                card: None,
                units: Vec::new(),
                description: String::new(),
            },
        );
    }
    content
}

pub(crate) fn state(with_surrender: bool) -> ReplicaState {
    let content = content(with_surrender);
    let mut replica = Replica::new(20);
    replica.set_context(ReplicaContext::new(content.clone(), 0));
    ReplicaState {
        replica: Some(replica),
        welcome: Some(WelcomeInfo {
            slot: 0,
            tick: 0,
            tick_hz: 20,
            match_id: 1,
        }),
        content: Some(content),
        ..Default::default()
    }
}

fn app(with_surrender: bool) -> App {
    let mut app = App::new();
    app.insert_resource(state(with_surrender))
        .init_resource::<PendingCommands>()
        .init_resource::<UiPresentationSetStub>();
    app.configure_sets(Update, UiPresentationSet);
    app.add_plugins(SurrenderPlugin);
    app
}

/// `UiPresentationSet` is a set of the client; the plugin orders its system before it.
#[derive(Resource, Default)]
struct UiPresentationSetStub;

fn button(app: &mut App, which: SurrenderButton) -> Entity {
    app.world_mut()
        .query::<(Entity, &SurrenderButton)>()
        .iter(app.world())
        .find(|(_, button)| **button == which)
        .map(|(entity, _)| entity)
        .unwrap_or_else(|| panic!("no {which:?} button on the screen"))
}

fn overlays(app: &mut App) -> usize {
    app.world_mut()
        .query::<&SurrenderPromptOverlay>()
        .iter(app.world())
        .count()
}

fn queued(app: &App) -> Vec<PendingCommand> {
    app.world()
        .resource::<PendingCommands>()
        .0
        .iter()
        .cloned()
        .collect()
}

fn ask(app: &mut App) {
    let state = app.world_mut().remove_resource::<ReplicaState>().unwrap();
    request(
        Some(&mut *app.world_mut().resource_mut::<SurrenderPrompt>()),
        &state,
    );
    app.world_mut().insert_resource(state);
    app.update();
}

fn end_the_match(app: &mut App) {
    let snapshot = turts_net_protocol::Snapshot {
        tick: 5,
        records: turts_net_protocol::SnapshotRecords {
            match_state: Some(turts_net_protocol::MatchState {
                outcomes: vec![Some(turts_net_protocol::SlotOutcome {
                    outcome: turts_net_protocol::Outcome::Victory,
                    reason: turts_net_protocol::OutcomeReason::OpponentsDefeated,
                    tick: 5,
                })],
                ..default()
            }),
            ..default()
        },
        ..default()
    };
    app.world_mut()
        .resource_mut::<ReplicaState>()
        .replica
        .as_mut()
        .unwrap()
        .apply_snapshot(&snapshot, bevy::platform::time::Instant::now());
}

/// Red when `leave_match` sends the order at once (no question), or sends something other than the
/// package `Surrender` order with no unit and no target.
#[test]
fn leave_match_asks_first_and_yes_sends_one_surrender_order() {
    let mut app = app(true);
    ask(&mut app);
    assert_eq!(overlays(&mut app), 1, "the question is on the screen");
    assert!(queued(&app).is_empty(), "nothing is sent before the answer");
    let yes = button(&mut app, SurrenderButton::Yes);
    app.world_mut().trigger(Activate { entity: yes });
    app.world_mut().trigger(Activate { entity: yes });
    app.update();
    assert_eq!(overlays(&mut app), 0, "the question closes");
    assert_eq!(
        queued(&app),
        vec![PendingCommand::Order {
            order: OrderEnvelope {
                order: SURRENDER.into(),
                units: Vec::new(),
                target: OrderTarget::None,
                queue: QueueMode::Replace,
                group: 0,
            },
            visual_intent: None,
        }],
        "one order, even when the button is pressed twice"
    );
}

/// Red when "No" sends the order, or leaves the question open.
#[test]
fn no_keeps_the_match_and_sends_nothing() {
    let mut app = app(true);
    ask(&mut app);
    let no = button(&mut app, SurrenderButton::No);
    app.world_mut().trigger(Activate { entity: no });
    app.update();
    assert_eq!(overlays(&mut app), 0);
    assert!(queued(&app).is_empty());
}

/// Red when the question opens for a package with no `Surrender` order (the answer could send
/// nothing that the server accepts).
#[test]
fn a_package_without_a_surrender_order_gets_no_question() {
    let mut app = app(false);
    ask(&mut app);
    assert_eq!(overlays(&mut app), 0);
    assert!(queued(&app).is_empty());
}

/// Red when the question stays after the match ended (the other player gave up first), or opens
/// on the result screen.
#[test]
fn the_question_closes_when_the_result_comes_and_does_not_open_after_it() {
    let mut app = app(true);
    ask(&mut app);
    assert_eq!(overlays(&mut app), 1);
    end_the_match(&mut app);
    app.update();
    assert_eq!(overlays(&mut app), 0, "the result closes the question");
    ask(&mut app);
    assert_eq!(overlays(&mut app), 0, "no question after the result");
    assert!(queued(&app).is_empty());
}

fn prompt_row(app: &App) -> Option<serde_json::Value> {
    crate::widgets::snapshot::snapshot(app.world())
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "surrender_prompt")
        .cloned()
}

/// Red when the open question has no row in the UI bridge. The buttons probe of the cold-play tool
/// reads that record: with no row, the first click on the Surrender button "changed nothing" and
/// the question that stayed open took every later click (release/v1, 777e70a5).
#[test]
fn the_open_question_is_a_row_of_the_ui_bridge_with_both_answers() {
    let mut app = app(true);
    assert!(
        prompt_row(&app).is_none(),
        "no row while the question is closed"
    );
    ask(&mut app);
    let row = prompt_row(&app).expect("the open question has a row");
    let words: Vec<&str> = row["text_nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| node["text"].as_str().unwrap())
        .collect();
    assert!(words.contains(&"Yes, surrender"), "{words:?}");
    assert!(words.contains(&"No, keep playing"), "{words:?}");
    let no = button(&mut app, SurrenderButton::No);
    app.world_mut().trigger(Activate { entity: no });
    app.update();
    assert!(prompt_row(&app).is_none(), "no row after the answer");
}
