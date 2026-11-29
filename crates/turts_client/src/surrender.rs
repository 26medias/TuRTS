//! The engine action `leave_match` (API 0.2.4, row H23): give up the match, after a question.
//!
//! How shipped RTS games do it: the game asks "Surrender? Yes / No" and a "Yes" ends the match as a
//! defeat for that player only. Here a "Yes" sends the `Surrender` order of the package (an order
//! with no unit and no target) through the shared command FIFO. The server forfeits the slot, and the
//! victory rule of the match decides the rest. The client never infers a result.
//!
//! The action works while the match runs and the package has a `Surrender` order. After the result
//! it does nothing (the result screen stays; the page around the game offers the next step).
//! A package button (`Button(action: Input("leave_match"))`) and the "Surrender" row of the F10
//! menu both open the same question.

use bevy::prelude::*;
use bevy::ui_widgets::{Activate, Button as UiButton};
use turts_mod_api::Behaviour;
use turts_net_protocol::{OrderEnvelope, OrderTarget, QueueMode};

use crate::{
    client_shell::SettingsMenuOverlay,
    commands::{PendingCommands, submit_order},
    ingest::ReplicaState,
    ui_shared::{UiCaptureRoot, UiPresentationSet},
};

/// Whether the question "Surrender?" is on the screen.
#[derive(Resource, Default, Debug)]
pub struct SurrenderPrompt {
    pub open: bool,
}

/// The root of the question; the UI bridge publishes it as the row `surrender_prompt`.
#[derive(Component)]
pub(crate) struct SurrenderPromptOverlay;

/// The buttons of the surrender UI: the menu row that opens the question, and the two answers.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SurrenderButton {
    Open,
    Yes,
    No,
}

/// The `Surrender` order of the package as an envelope, when the player can give up now: the
/// match runs for the slot (no result yet) and the package has such an order.
pub(crate) fn surrender_envelope(state: &ReplicaState) -> Option<OrderEnvelope> {
    let (Some(_), Some(replica), Some(content)) = (
        state.welcome,
        state.replica.as_ref(),
        state.content.as_ref(),
    ) else {
        return None;
    };
    if replica.own_outcome().is_some() {
        return None;
    }
    let (id, _) = content
        .catalog
        .orders
        .iter()
        .find(|(_, definition)| definition.behaviour == Behaviour::Surrender)?;
    Some(OrderEnvelope {
        order: id.to_string(),
        units: Vec::new(),
        target: OrderTarget::None,
        queue: QueueMode::Replace,
        group: 0,
    })
}

/// The activation of `leave_match`: ask the question when the player can give up.
pub(crate) fn request(prompt: Option<&mut SurrenderPrompt>, state: &ReplicaState) {
    if let Some(prompt) = prompt
        && surrender_envelope(state).is_some()
    {
        prompt.open = true;
    }
}

/// Show or hide the question. It closes by itself when the player cannot give up any more (the
/// match ended, for example because the other player gave up first).
fn sync_prompt(
    mut prompt: ResMut<SurrenderPrompt>,
    state: Option<Res<ReplicaState>>,
    overlays: Query<Entity, With<SurrenderPromptOverlay>>,
    mut commands: Commands,
) {
    if prompt.open
        && !state
            .as_deref()
            .is_some_and(|state| surrender_envelope(state).is_some())
    {
        prompt.open = false;
    }
    let shown = overlays.iter().next();
    match (prompt.open, shown) {
        (true, None) => spawn_prompt(&mut commands),
        (false, Some(overlay)) => commands.entity(overlay).despawn(),
        _ => {}
    }
}

fn spawn_prompt(commands: &mut Commands) {
    let overlay = commands
        .spawn((
            SurrenderPromptOverlay,
            UiCaptureRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            // Above the settings menu (`i32::MAX - 1`), so the question is the top layer.
            ZIndex(i32::MAX),
            bevy::ui::FocusPolicy::Block,
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.72)),
        ))
        .id();
    let frame = commands
        .spawn((
            Node {
                width: Val::Px(420.0),
                padding: UiRect::all(Val::Px(22.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(14.0),
                border_radius: BorderRadius::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.075, 0.09, 0.12)),
        ))
        .id();
    commands.entity(overlay).add_child(frame);
    commands.entity(frame).with_children(|frame| {
        frame.spawn((
            Text::new("Surrender?"),
            TextFont {
                font_size: FontSize::Px(26.0),
                ..default()
            },
            TextColor(Color::WHITE),
        ));
        frame.spawn((
            Text::new("You give up this match and your side loses."),
            TextFont {
                font_size: FontSize::Px(16.0),
                ..default()
            },
            TextColor(Color::srgb(0.85, 0.85, 0.85)),
        ));
        frame
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(12.0),
                ..default()
            })
            .with_children(|row| {
                spawn_answer(
                    row,
                    "Yes, surrender",
                    SurrenderButton::Yes,
                    (0.55, 0.16, 0.14),
                );
                spawn_answer(
                    row,
                    "No, keep playing",
                    SurrenderButton::No,
                    (0.13, 0.26, 0.30),
                );
            });
    });
}

fn spawn_answer(
    row: &mut ChildSpawnerCommands,
    label: &str,
    button: SurrenderButton,
    (red, green, blue): (f32, f32, f32),
) {
    row.spawn((
        UiButton,
        button,
        Node {
            flex_grow: 1.0,
            min_height: Val::Px(40.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            padding: UiRect::axes(Val::Px(8.0), Val::Px(6.0)),
            ..default()
        },
        BackgroundColor(Color::srgb(red, green, blue)),
    ))
    .with_child((
        Text::new(label),
        TextFont {
            font_size: FontSize::Px(17.0),
            ..default()
        },
        TextColor(Color::WHITE),
    ));
}

/// The three buttons. "Yes" sends the order once and closes the question and the menu.
fn on_button_activated(
    trigger: On<Activate>,
    buttons: Query<&SurrenderButton>,
    state: Option<Res<ReplicaState>>,
    mut prompt: ResMut<SurrenderPrompt>,
    pending: Option<ResMut<PendingCommands>>,
    menus: Query<Entity, With<SettingsMenuOverlay>>,
    mut commands: Commands,
) {
    let (Ok(button), Some(state), Some(mut pending)) =
        (buttons.get(trigger.entity), state, pending)
    else {
        return;
    };
    match button {
        SurrenderButton::Open => request(Some(&mut prompt), &state),
        SurrenderButton::No => prompt.open = false,
        SurrenderButton::Yes => {
            // Close the question first: a second press in the same frame sends nothing.
            if !prompt.open {
                return;
            }
            prompt.open = false;
            if let Some(order) = surrender_envelope(&state) {
                submit_order(&mut pending, order);
                for menu in &menus {
                    commands.entity(menu).despawn();
                }
            }
        }
    }
}

/// Add the question to the client.
pub struct SurrenderPlugin;

impl Plugin for SurrenderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SurrenderPrompt>()
            .add_observer(on_button_activated)
            .add_systems(Update, sync_prompt.before(UiPresentationSet));
    }
}

#[cfg(test)]
pub(crate) mod tests;
