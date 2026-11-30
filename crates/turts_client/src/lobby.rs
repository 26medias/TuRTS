//! Engine-owned lobby state and ordinary Ready/colour controls.
use bevy::prelude::*;
use bevy::ui_widgets::{Activate, Button as UiButton};
use lightyear::prelude::*;
use turts_net_lightyear::ReliableChannel;
use turts_net_protocol::{
    LobbyAction, LobbyActionKind, LobbyRefusal, LobbyRefused, LobbyStart, LobbyState, SeatOccupant,
};

use crate::join::{AcquiredPackages, Phase};
use crate::rejoin::RejoinController;
use crate::ui_shared::UiCaptureRoot;
use crate::widgets::primitives::{AuthoredWidgetId, WidgetEnabled};

#[derive(Resource, Default)]
pub struct ClientLobby {
    pub state: Option<LobbyState>,
    desired_ready: Option<bool>,
    desired_colour: Option<u8>,
    /// API 0.2.27 (G1): the latest choice that the player made, as (option, choice).
    desired_option: std::collections::BTreeMap<u8, u8>,
    last_sent: Option<(u32, LobbyActionKind)>,
    notice: Option<String>,
}

type LobbyReaders<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static mut MessageReceiver<LobbyState>>,
        Option<&'static mut MessageReceiver<LobbyRefused>>,
    ),
    (With<Client>, Without<Disconnected>),
>;
type LobbyWriters<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static mut MessageSender<LobbyAction>),
    (With<Client>, Without<Disconnected>),
>;

pub fn receive_states(
    mut clients: LobbyReaders,
    mut lobby: ResMut<ClientLobby>,
    mut phase: ResMut<Phase>,
    mut rejoin: ResMut<RejoinController>,
    time: Res<Time<Real>>,
    mut witnesses: ResMut<crate::ingest::ReceiptWitnesses>,
) {
    for (entity, mut states, mut refusals) in &mut clients {
        let epoch = witnesses.epoch_for(entity.to_bits());
        for received in states
            .iter_mut()
            .flat_map(|states| states.receive_with_tick())
        {
            witnesses.record_message(
                epoch,
                received.channel_kind
                    == lightyear::transport::channel::ChannelKind::of::<ReliableChannel>(),
            );
            let state = received.data;
            if !rejoin.accepts_messages_from_at(entity.to_bits(), time.elapsed_secs_f64())
                || matches!(*phase, Phase::Failed(_) | Phase::Joined { .. })
            {
                continue;
            }
            let Some(you) = state.you.and_then(|you| state.seats.get(usize::from(you))) else {
                *phase = Phase::Failed("The server did not assign a lobby seat.".into());
                continue;
            };
            if matches!(you.occupant, SeatOccupant::Open) {
                *phase = Phase::Failed("The server assigned an open lobby seat.".into());
                continue;
            }
            *phase = Phase::Lobby;
            rejoin.advance_to(time.elapsed_secs_f64(), true);
            lobby.state = Some(state);
        }
        for received in refusals
            .iter_mut()
            .flat_map(|refusals| refusals.receive_with_tick())
        {
            witnesses.record_message(
                epoch,
                received.channel_kind
                    == lightyear::transport::channel::ChannelKind::of::<ReliableChannel>(),
            );
            let refusal = received.data;
            if !rejoin.accepts_messages_from(entity.to_bits()) || !matches!(*phase, Phase::Lobby) {
                continue;
            }
            match refusal.reason {
                LobbyRefusal::LobbyChanged => {}
                LobbyRefusal::ColourTaken => {
                    lobby.desired_colour = None;
                    lobby.notice = Some("Another player has this colour.".into());
                }
                LobbyRefusal::ColourUnknown => {
                    lobby.desired_colour = None;
                    lobby.notice = Some("This colour is unavailable.".into());
                }
                LobbyRefusal::OptionUnknown => {
                    lobby.desired_option.clear();
                    lobby.notice = Some("This choice is unavailable.".into());
                }
                LobbyRefusal::OptionTaken => {
                    lobby.desired_option.clear();
                    lobby.notice = Some("Another player has this choice.".into());
                }
                LobbyRefusal::NotInLobby => {
                    lobby.desired_ready = None;
                    lobby.desired_colour = None;
                    lobby.desired_option.clear();
                    lobby.notice = Some("This lobby has closed.".into());
                }
            }
        }
    }
}

/// Retry an explicit intent on a newer authoritative revision, without a timer or click loop.
pub fn send_intent(
    mut lobby: ResMut<ClientLobby>,
    phase: Res<Phase>,
    rejoin: Res<RejoinController>,
    mut senders: LobbyWriters,
) {
    if !matches!(*phase, Phase::Lobby) {
        return;
    }
    let Some((revision, ready, colour, options)) = lobby.state.as_ref().and_then(|state| {
        state
            .you
            .and_then(|you| state.seats.get(usize::from(you)))
            .map(|seat| {
                (
                    state.revision,
                    seat.ready,
                    seat.colour,
                    seat.options.clone(),
                )
            })
    }) else {
        return;
    };
    // Keep the latest local choice even when an older snapshot already matches it.
    // An opposite action can still be in flight and arrive in the next revision.
    let action = lobby
        .desired_option
        .iter()
        .find(|(option, choice)| options.get(usize::from(**option)) != Some(*choice))
        .map(|(option, choice)| LobbyActionKind::SetOption {
            option: *option,
            choice: *choice,
        })
        .or_else(|| {
            lobby
                .desired_colour
                .filter(|value| *value != colour)
                .map(LobbyActionKind::SetColour)
        })
        .or_else(|| {
            lobby
                .desired_ready
                .filter(|value| *value != ready)
                .map(LobbyActionKind::SetReady)
        });
    let Some(action) = action else {
        return;
    };
    if lobby.last_sent == Some((revision, action)) {
        return;
    }
    for (entity, mut sender) in &mut senders {
        if rejoin.current_attempt_is(entity.to_bits()) {
            sender.send::<ReliableChannel>(LobbyAction { revision, action });
            lobby.last_sent = Some((revision, action));
            break;
        }
    }
}

#[derive(Component)]
pub(crate) enum LobbyButton {
    Ready,
    Colour(u8),
    /// API 0.2.27 (G1): the choice `choice` of the lobby option `option`.
    Option {
        option: u8,
        choice: u8,
    },
}

pub(crate) fn activate(
    trigger: On<Activate>,
    buttons: Query<(&LobbyButton, &WidgetEnabled)>,
    mut lobby: ResMut<ClientLobby>,
) {
    let Ok((button, enabled)) = buttons.get(trigger.entity) else {
        return;
    };
    if !enabled.0 {
        return;
    }
    let Some((ready, colour, options)) = lobby.state.as_ref().and_then(|state| {
        state
            .you
            .and_then(|you| state.seats.get(usize::from(you)))
            .map(|seat| (seat.ready, seat.colour, seat.options.clone()))
    }) else {
        return;
    };
    lobby.notice = None;
    match button {
        LobbyButton::Option { option, choice } => {
            let held = options.get(usize::from(*option)) == Some(choice);
            if !held
                || lobby
                    .desired_option
                    .get(option)
                    .is_some_and(|pending| pending != choice)
            {
                lobby.desired_ready = Some(false);
                lobby.desired_option.insert(*option, *choice);
            }
        }
        LobbyButton::Ready => lobby.desired_ready = Some(!lobby.desired_ready.unwrap_or(ready)),
        LobbyButton::Colour(value)
            if *value != colour
                || lobby
                    .desired_colour
                    .is_some_and(|pending| pending != *value) =>
        {
            lobby.desired_ready = Some(false);
            lobby.desired_colour = Some(*value);
        }
        LobbyButton::Colour(_) => {}
    }
}

#[derive(Resource, Default)]
pub(crate) struct LobbyUi {
    root: Option<Entity>,
    camera: Option<Entity>,
}

#[derive(Component)]
pub(crate) struct LobbySwatch(u8);

fn label(parent: &mut ChildSpawnerCommands, id: &str, value: String, size: f32) {
    parent.spawn((
        Text::new(value),
        AuthoredWidgetId(id.into()),
        TextFont {
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(Color::WHITE),
        bevy::picking::Pickable::IGNORE,
    ));
}

/// The title of the lobby comes from the package of the match: "Holdfast Siege lobby" for a manifest
/// `title` "Holdfast Siege" (API 0.2.22), else "Holdfast lobby" from the id `holdfast`. With no
/// accepted package the title is "Game lobby".
pub(crate) fn lobby_title(acquired: Option<&AcquiredPackages>) -> String {
    if let Some(title) = acquired
        .and_then(|acquired| acquired.0.presentation.root_title.as_deref())
        .map(str::trim)
        .filter(|title| !title.is_empty())
    {
        return format!("{title} lobby");
    }
    let id = acquired.and_then(|acquired| {
        acquired
            .0
            .verified_root_mod
            .as_ref()
            .map(|root| root.id.as_str())
            .or(acquired.0.presentation.interface_package.as_deref())
    });
    let Some(id) = id else {
        return "Game lobby".into();
    };
    let mut words = id.replace(['_', '-'], " ");
    if let Some(first) = words.chars().next() {
        words = first.to_uppercase().chain(words.chars().skip(1)).collect();
    }
    format!("{words} lobby")
}

#[cfg(test)]
mod title_tests {
    use super::*;
    use crate::acquire::{Acquired, PresentationContent, VerifiedRootMod};

    fn acquired(root: Option<&str>, interface: Option<&str>) -> AcquiredPackages {
        AcquiredPackages(Acquired {
            lockfile_hash: "test".into(),
            verified_root_mod: root.map(|id| VerifiedRootMod {
                id: id.into(),
                version: "0.1.0".into(),
            }),
            visuals: Default::default(),
            map_size: (1.0, 1.0),
            unit_names: Default::default(),
            content: Default::default(),
            presentation: PresentationContent {
                interface_package: interface.map(str::to_owned),
                ..Default::default()
            },
        })
    }

    /// Red when the title is the fixed words "Skirmish lobby" for every package.
    #[test]
    fn the_lobby_title_comes_from_the_package() {
        assert_eq!(
            lobby_title(Some(&acquired(Some("holdfast"), None))),
            "Holdfast lobby"
        );
        assert_eq!(
            lobby_title(Some(&acquired(None, Some("skirmish")))),
            "Skirmish lobby"
        );
        assert_eq!(
            lobby_title(Some(&acquired(Some("old_keep"), None))),
            "Old keep lobby"
        );
        assert_eq!(lobby_title(None), "Game lobby");
    }

    /// Red when the lobby ignores the manifest `title` and derives the words from the package id.
    #[test]
    fn the_lobby_title_prefers_the_manifest_title() {
        let mut packages = acquired(Some("holdfast"), None);
        packages.0.presentation.root_title = Some("Holdfast Siege".into());
        assert_eq!(lobby_title(Some(&packages)), "Holdfast Siege lobby");
        packages.0.presentation.root_title = Some("  ".into());
        assert_eq!(lobby_title(Some(&packages)), "Holdfast lobby");
    }
}

/// The line of a seat: "Player 2 (you): Machines, Ready". The choices of the lobby options come before
/// the state (API 0.2.27); a package with no option has the old line.
fn seat_line(
    seat: &turts_net_protocol::Seat,
    you: u8,
    options: &[turts_mod_api::LobbyOptionDef],
) -> String {
    if matches!(seat.occupant, SeatOccupant::Open) {
        return format!("Player {}: Waiting for player", seat.index + 1);
    }
    let picks = options
        .iter()
        .zip(&seat.options)
        .filter_map(|(option, choice)| option.choices.get(usize::from(*choice)))
        .map(|choice| choice.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Player {}{}: {}{}",
        seat.index + 1,
        if seat.index == you { " (you)" } else { "" },
        if picks.is_empty() {
            String::new()
        } else {
            format!("{picks}, ")
        },
        if seat.ready { "Ready" } else { "Not ready" }
    )
}

/// The label of a slot on the result screen: "You" for the own slot, "Computer" for a computer
/// seat, then the faction choices of the seat in brackets ("You (Machines)"). The server sends "Player N"
/// or "Computer", with the choices in brackets when the match has options ("Computer (Machines)");
/// the client puts its own word in place of the part before the brackets and keeps the brackets. A
/// server label with no brackets gets the choices of the seat, where the client knows the seat (the
/// lobby state that it already holds). It keeps the server label for another human. Industry: the score
/// screens of shipped RTS games name the player and the faction, and "You" or "Computer" for a skirmish.
pub(crate) fn result_slot_label(
    server_label: &str,
    seat: Option<&turts_net_protocol::Seat>,
    own: bool,
    options: &[turts_mod_api::LobbyOptionDef],
) -> String {
    let (base, brackets) = server_label
        .find(" (")
        .map_or((server_label, ""), |at| server_label.split_at(at));
    let who = match seat.map(|seat| &seat.occupant) {
        _ if own => "You".to_owned(),
        Some(SeatOccupant::Bot { .. }) => "Computer".to_owned(),
        _ => base.to_owned(),
    };
    if !brackets.is_empty() {
        return format!("{who}{brackets}");
    }
    let picks = seat
        .map(|seat| {
            options
                .iter()
                .zip(&seat.options)
                .filter_map(|(option, choice)| option.choices.get(usize::from(*choice)))
                .map(|choice| choice.label.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    if picks.is_empty() {
        who
    } else {
        format!("{who} ({picks})")
    }
}

/// Replace the "Player N" labels of the match result with `result_slot_label`. It runs each frame and
/// writes only when a label changes, so the replica is not marked as changed for nothing.
pub(crate) fn relabel_result(
    lobby: Option<Res<ClientLobby>>,
    acquired: Option<Res<AcquiredPackages>>,
    state: Option<ResMut<crate::ingest::ReplicaState>>,
) {
    let (Some(mut state), Some(acquired)) = (state, acquired) else {
        return;
    };
    let Some(own) = state.welcome.map(|welcome| welcome.slot) else {
        return;
    };
    let seats = lobby
        .as_deref()
        .and_then(|lobby| lobby.state.as_ref())
        .map(|lobby| lobby.seats.as_slice())
        .unwrap_or_default();
    let options = &acquired.0.content.lobby_options;
    let wanted: Vec<String> = match state
        .replica
        .as_ref()
        .and_then(|replica| replica.match_result.as_ref())
    {
        Some(result) => result
            .slots
            .iter()
            .map(|slot| {
                let seat = seats.iter().find(|seat| seat.index == slot.slot.0);
                result_slot_label(&slot.label, seat, slot.slot.0 == own, options)
            })
            .collect(),
        None => return,
    };
    let differs = state
        .replica
        .as_ref()
        .and_then(|replica| replica.match_result.as_ref())
        .is_some_and(|result| {
            result
                .slots
                .iter()
                .zip(&wanted)
                .any(|(slot, label)| &slot.label != label)
        });
    if !differs {
        return;
    }
    if let Some(result) = state
        .replica
        .as_mut()
        .and_then(|replica| replica.match_result.as_mut())
    {
        for (slot, label) in result.slots.iter_mut().zip(wanted) {
            slot.label = label;
        }
    }
}

/// True when the lobby option `option` is `distinct` and another seat holds the choice `choice`.
fn option_taken(
    state: &LobbyState,
    you: u8,
    options: &[turts_mod_api::LobbyOptionDef],
    option: u8,
    choice: u8,
) -> bool {
    options
        .get(usize::from(option))
        .is_some_and(|def| def.distinct)
        && state.seats.iter().any(|seat| {
            seat.index != you
                && !matches!(seat.occupant, SeatOccupant::Open)
                && seat.options.get(usize::from(option)) == Some(&choice)
        })
}

pub(crate) fn sync_ui(
    phase: Option<Res<Phase>>,
    lobby: Option<Res<ClientLobby>>,
    acquired: Option<Res<AcquiredPackages>>,
    mut ui: ResMut<LobbyUi>,
    mut commands: Commands,
) {
    let state = lobby
        .as_deref()
        .filter(|_| {
            phase
                .as_deref()
                .is_some_and(|phase| matches!(phase, Phase::Lobby))
        })
        .and_then(|lobby| lobby.state.as_ref());
    let Some(state) = state else {
        if let Some(root) = ui.root.take() {
            commands.entity(root).despawn();
        }
        if let Some(camera) = ui.camera.take() {
            commands.entity(camera).despawn();
        }
        return;
    };
    let lobby = lobby.as_deref().unwrap();
    let remaining = match state.start {
        LobbyStart::Waiting => 0,
        LobbyStart::Countdown { remaining_ms } => remaining_ms.div_ceil(1000),
    };
    if ui.root.is_some() {
        return;
    }
    let camera = *ui.camera.get_or_insert_with(|| {
        commands
            .spawn((
                Camera2d,
                Camera {
                    order: 101,
                    clear_color: ClearColorConfig::None,
                    ..default()
                },
            ))
            .id()
    });
    let colours = acquired
        .as_deref()
        .and_then(|acquired| acquired.0.presentation.interface.as_ref())
        .map(|interface| interface.slot_colours.clone())
        .unwrap_or_default();
    let you = state.you.unwrap();
    let ready = state.seats[usize::from(you)].ready;
    let title = lobby_title(acquired.as_deref());
    let option_defs = acquired
        .as_deref()
        .map(|acquired| acquired.0.content.lobby_options.clone())
        .unwrap_or_default();
    ui.root = Some(
        commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(Color::srgb(0.025, 0.055, 0.045)),
                UiCaptureRoot,
                bevy::ui::FocusPolicy::Block,
                ZIndex(i32::MAX - 3),
                UiTargetCamera(camera),
                AuthoredWidgetId("lobby.root".into()),
            ))
            .with_children(|screen| {
                screen
                    .spawn((
                        Node {
                            width: Val::Px(520.0),
                            max_width: Val::Percent(92.0),
                            padding: UiRect::all(Val::Px(24.0)),
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(18.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.06, 0.12, 0.10)),
                    ))
                    .with_children(|panel| {
                        label(panel, "lobby.title", title.clone(), 28.0);
                        label(
                            panel,
                            "lobby.instructions",
                            if option_defs.is_empty() {
                                "Choose a colour. Press Ready when you want to start."
                            } else {
                                "Choose your side and a colour. Press Ready when you want to start."
                            }
                            .into(),
                            16.0,
                        );
                        for seat in &state.seats {
                            let text = seat_line(seat, you, &option_defs);
                            let colour = colours
                                .get(usize::from(seat.colour))
                                .and_then(|hex| crate::widgets::primitives::parse_colour(hex))
                                .unwrap_or(Color::WHITE);
                            panel
                                .spawn(Node {
                                    flex_direction: FlexDirection::Row,
                                    column_gap: Val::Px(12.0),
                                    align_items: AlignItems::Center,
                                    ..default()
                                })
                                .with_children(|row| {
                                    row.spawn((
                                        Node {
                                            width: Val::Px(18.0),
                                            height: Val::Px(18.0),
                                            ..default()
                                        },
                                        BackgroundColor(colour),
                                        LobbySwatch(seat.index),
                                        bevy::picking::Pickable::IGNORE,
                                    ));
                                    label(row, &format!("lobby.seat.{}", seat.index), text, 19.0);
                                });
                        }
                        for (option_index, option) in option_defs.iter().enumerate() {
                            let option_index = option_index as u8;
                            panel
                                .spawn(Node {
                                    flex_direction: FlexDirection::Row,
                                    column_gap: Val::Px(10.0),
                                    align_items: AlignItems::Center,
                                    flex_wrap: FlexWrap::Wrap,
                                    ..default()
                                })
                                .with_children(|row| {
                                    label(
                                        row,
                                        &format!("lobby.option.{option_index}"),
                                        format!("{}:", option.label),
                                        19.0,
                                    );
                                    for (choice_index, choice) in option.choices.iter().enumerate() {
                                        let choice_index = choice_index as u8;
                                        let enabled = !option_taken(
                                            state,
                                            you,
                                            &option_defs,
                                            option_index,
                                            choice_index,
                                        );
                                        let mut button = row.spawn((
                                            UiButton,
                                            LobbyButton::Option {
                                                option: option_index,
                                                choice: choice_index,
                                            },
                                            WidgetEnabled(enabled),
                                            AuthoredWidgetId(format!(
                                                "lobby.option.{option_index}.{choice_index}"
                                            )),
                                            Node {
                                                padding: UiRect::axes(Val::Px(14.0), Val::Px(7.0)),
                                                border: UiRect::all(Val::Px(2.0)),
                                                ..default()
                                            },
                                            BorderColor::all(
                                                if state.seats[usize::from(you)]
                                                    .options
                                                    .get(usize::from(option_index))
                                                    == Some(&choice_index)
                                                {
                                                    Color::WHITE
                                                } else {
                                                    Color::srgb(0.2, 0.2, 0.2)
                                                },
                                            ),
                                            BackgroundColor(Color::srgb(0.15, 0.30, 0.25)),
                                        ));
                                        if !enabled {
                                            button.insert(bevy::ui::InteractionDisabled);
                                        }
                                        button.with_children(|button| {
                                            label(
                                                button,
                                                &format!(
                                                    "lobby.option.{option_index}.{choice_index}.label"
                                                ),
                                                choice.label.clone(),
                                                19.0,
                                            );
                                        });
                                    }
                                });
                        }
                        panel
                            .spawn(Node {
                                flex_direction: FlexDirection::Row,
                                column_gap: Val::Px(12.0),
                                ..default()
                            })
                            .with_children(|row| {
                                for (index, hex) in colours.iter().enumerate() {
                                    let index = index as u8;
                                    let enabled = !state.seats.iter().any(|seat| {
                                        seat.index != you
                                            && !matches!(seat.occupant, SeatOccupant::Open)
                                            && seat.colour == index
                                    });
                                    let colour = crate::widgets::primitives::parse_colour(hex)
                                        .unwrap_or(Color::WHITE);
                                    let mut button = row.spawn((
                                        UiButton,
                                        LobbyButton::Colour(index),
                                        WidgetEnabled(enabled),
                                        AuthoredWidgetId(format!("lobby.colour.{index}")),
                                        Node {
                                            width: Val::Px(42.0),
                                            height: Val::Px(34.0),
                                            border: UiRect::all(Val::Px(2.0)),
                                            ..default()
                                        },
                                        BorderColor::all(
                                            if state.seats[usize::from(you)].colour == index {
                                                Color::WHITE
                                            } else {
                                                Color::srgb(0.2, 0.2, 0.2)
                                            },
                                        ),
                                        BackgroundColor(colour),
                                        crate::widgets::primitives::WidgetButtonColour(colour),
                                    ));
                                    if !enabled {
                                        button.insert(bevy::ui::InteractionDisabled);
                                    }
                                }
                            });
                        panel
                            .spawn((
                                UiButton,
                                LobbyButton::Ready,
                                WidgetEnabled(true),
                                AuthoredWidgetId("lobby.ready".into()),
                                Node {
                                    padding: UiRect::all(Val::Px(12.0)),
                                    justify_content: JustifyContent::Center,
                                    ..default()
                                },
                                BackgroundColor(Color::srgb(0.15, 0.38, 0.28)),
                            ))
                            .with_children(|button| {
                                label(
                                    button,
                                    "lobby.ready.label",
                                    if ready { "Cancel Ready" } else { "Ready" }.into(),
                                    22.0,
                                )
                            });
                        label(
                            panel,
                            "lobby.status",
                            lobby.notice.clone().unwrap_or_else(|| {
                                if remaining > 0 {
                                    format!("Starting in {remaining}")
                                } else {
                                    "Both players must be ready.".into()
                                }
                            }),
                            17.0,
                        );
                    });
            })
            .id(),
    );
}

pub(crate) fn update_ui(
    phase: Option<Res<Phase>>,
    lobby: Option<Res<ClientLobby>>,
    acquired: Option<Res<AcquiredPackages>>,
    mut texts: Query<(&AuthoredWidgetId, &mut Text)>,
    mut buttons: Query<(Entity, &LobbyButton, &mut WidgetEnabled, &mut BorderColor)>,
    mut swatches: Query<(&LobbySwatch, &mut BackgroundColor)>,
    mut commands: Commands,
) {
    if !phase
        .as_deref()
        .is_some_and(|phase| matches!(phase, Phase::Lobby))
    {
        return;
    }
    let Some(lobby) = lobby.as_deref() else {
        return;
    };
    let Some(state) = &lobby.state else {
        return;
    };
    let Some(you) = state.you else {
        return;
    };
    let Some(own) = state.seats.get(usize::from(you)) else {
        return;
    };
    let option_defs = acquired
        .as_deref()
        .map(|acquired| acquired.0.content.lobby_options.clone())
        .unwrap_or_default();
    let colours = acquired
        .as_deref()
        .and_then(|acquired| acquired.0.presentation.interface.as_ref())
        .map(|interface| &interface.slot_colours);
    let colour_for = |index: u8| {
        colours
            .and_then(|colours| colours.get(usize::from(index)))
            .and_then(|hex| crate::widgets::primitives::parse_colour(hex))
            .unwrap_or(Color::WHITE)
    };
    let status = lobby.notice.clone().unwrap_or_else(|| match state.start {
        LobbyStart::Countdown { remaining_ms } => {
            format!("Starting in {}", remaining_ms.div_ceil(1000))
        }
        LobbyStart::Waiting
            if lobby.desired_ready.is_some_and(|value| value != own.ready)
                || lobby
                    .desired_colour
                    .is_some_and(|value| value != own.colour)
                || lobby.desired_option.iter().any(|(option, choice)| {
                    own.options.get(usize::from(*option)) != Some(choice)
                }) =>
        {
            "Waiting for the server.".into()
        }
        LobbyStart::Waiting => "Both players must be ready.".into(),
    });
    for (id, mut text) in &mut texts {
        let value = if id.0 == "lobby.status" {
            Some(status.clone())
        } else if id.0 == "lobby.ready.label" {
            Some(if own.ready { "Cancel Ready" } else { "Ready" }.to_string())
        } else if let Some(index) =
            id.0.strip_prefix("lobby.seat.")
                .and_then(|index| index.parse::<usize>().ok())
        {
            state
                .seats
                .get(index)
                .map(|seat| seat_line(seat, you, &option_defs))
        } else {
            None
        };
        if let Some(value) = value
            && text.0 != value
        {
            text.0 = value;
        }
    }
    for (entity, action, mut enabled, mut border) in &mut buttons {
        if let LobbyButton::Colour(index) = action {
            let available = !state.seats.iter().any(|seat| {
                seat.index != you
                    && !matches!(seat.occupant, SeatOccupant::Open)
                    && seat.colour == *index
            });
            if enabled.0 != available {
                enabled.0 = available;
                if available {
                    commands
                        .entity(entity)
                        .remove::<bevy::ui::InteractionDisabled>();
                } else {
                    commands
                        .entity(entity)
                        .insert(bevy::ui::InteractionDisabled);
                }
            }
            let value = BorderColor::all(if own.colour == *index {
                Color::WHITE
            } else {
                Color::srgb(0.2, 0.2, 0.2)
            });
            if *border != value {
                *border = value;
            }
        } else if let LobbyButton::Option { option, choice } = action {
            let available = !option_taken(state, you, &option_defs, *option, *choice);
            if enabled.0 != available {
                enabled.0 = available;
                if available {
                    commands
                        .entity(entity)
                        .remove::<bevy::ui::InteractionDisabled>();
                } else {
                    commands
                        .entity(entity)
                        .insert(bevy::ui::InteractionDisabled);
                }
            }
            // The own choice has a white border; a pick that waits for the server shows it at once.
            let shown = lobby
                .desired_option
                .get(option)
                .copied()
                .or_else(|| own.options.get(usize::from(*option)).copied());
            let value = BorderColor::all(if shown == Some(*choice) {
                Color::WHITE
            } else {
                Color::srgb(0.2, 0.2, 0.2)
            });
            if *border != value {
                *border = value;
            }
        }
    }
    for (seat, mut background) in &mut swatches {
        if let Some(seat) = state.seats.get(usize::from(seat.0)) {
            let colour = colour_for(seat.colour);
            if background.0 != colour {
                background.0 = colour;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> LobbyState {
        LobbyState {
            revision: 1,
            you: Some(0),
            seats: vec![
                turts_net_protocol::Seat {
                    index: 0,
                    occupant: SeatOccupant::Human {
                        label: "Player 1".into(),
                    },
                    ready: false,
                    colour: 0,
                    options: Vec::new(),
                },
                turts_net_protocol::Seat {
                    index: 1,
                    occupant: SeatOccupant::Open,
                    ready: false,
                    colour: 1,
                    options: Vec::new(),
                },
            ],
            settings: Vec::new(),
            start: LobbyStart::Waiting,
        }
    }

    fn ready_button(world: &mut World) -> Entity {
        let mut query = world.query::<(Entity, &AuthoredWidgetId)>();
        query
            .iter(world)
            .find(|(_, id)| id.0 == "lobby.ready")
            .unwrap()
            .0
    }

    #[test]
    fn ready_activation_sets_intent_and_countdown_keeps_the_same_button() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Phase::Lobby)
            .insert_resource(ClientLobby {
                state: Some(state()),
                ..default()
            })
            .init_resource::<LobbyUi>()
            .add_systems(Update, (sync_ui, update_ui).chain())
            .add_observer(activate);
        app.update();
        let button = ready_button(app.world_mut());
        app.world_mut().trigger(Activate { entity: button });
        assert_eq!(
            app.world().resource::<ClientLobby>().desired_ready,
            Some(true)
        );
        {
            let mut lobby = app.world_mut().resource_mut::<ClientLobby>();
            let state = lobby.state.as_mut().unwrap();
            state.seats[0].ready = true;
            state.revision += 1;
            state.start = LobbyStart::Countdown { remaining_ms: 3000 };
        }
        app.update();
        assert_eq!(ready_button(app.world_mut()), button);
        app.world_mut()
            .resource_mut::<ClientLobby>()
            .state
            .as_mut()
            .unwrap()
            .start = LobbyStart::Countdown { remaining_ms: 2000 };
        app.update();
        assert_eq!(ready_button(app.world_mut()), button);
        app.world_mut().resource_mut::<ClientLobby>().desired_ready = None;
        app.world_mut().trigger(Activate { entity: button });
        assert_eq!(
            app.world().resource::<ClientLobby>().desired_ready,
            Some(false)
        );
    }

    #[test]
    fn a_waiting_lobby_does_not_expire_the_stored_identity_join_window() {
        let mut rejoin = RejoinController::for_stored_identity();
        assert!(rejoin.start_attempt_at(7, 0.0));
        assert!(rejoin.on_connected_at(7, 0.0));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Phase::Lobby)
            .insert_resource(rejoin)
            .init_resource::<crate::ingest::ReplicaState>()
            .add_systems(Update, crate::join::advance_rejoin);
        app.update();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs(30),
        ));
        app.update();
        assert_eq!(*app.world().resource::<Phase>(), Phase::Lobby);
        assert!(
            app.world()
                .resource::<RejoinController>()
                .terminal_text()
                .is_none()
        );
    }
    #[test]
    fn first_state_reader_does_not_require_a_refusal_that_never_arrived() {
        let mut world = World::new();
        let peer = world
            .spawn((Client, MessageReceiver::<LobbyState>::default()))
            .id();
        let mut query = bevy::ecs::system::SystemState::<LobbyReaders>::new(&mut world);
        assert_eq!(
            query
                .get_mut(&mut world)
                .unwrap()
                .iter_mut()
                .map(|(entity, _, _)| entity)
                .collect::<Vec<_>>()
                .len(),
            1,
            "a lazily inserted state receiver must work without a refusal receiver"
        );
        assert!(world.get::<MessageReceiver<LobbyRefused>>(peer).is_none());
    }

    #[test]
    fn colour_choice_can_return_to_the_current_colour_before_the_echo() {
        let mut app = App::new();
        app.insert_resource(ClientLobby {
            state: Some(state()),
            desired_ready: Some(true),
            desired_colour: Some(2),
            ..default()
        })
        .add_observer(activate);
        let button = app
            .world_mut()
            .spawn((LobbyButton::Colour(0), WidgetEnabled(true)))
            .id();
        app.world_mut().trigger(Activate { entity: button });
        let lobby = app.world().resource::<ClientLobby>();
        assert_eq!(lobby.desired_colour, Some(0));
        assert_eq!(lobby.desired_ready, Some(false));
    }

    #[test]
    fn independent_review_unready_survives_inflight_ready_echo() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Phase::Lobby)
            .insert_resource(ClientLobby {
                state: Some(state()),
                desired_ready: Some(true),
                ..default()
            })
            .add_systems(Update, send_intent);
        let peer = app
            .world_mut()
            .spawn((Client, MessageSender::<LobbyAction>::default()))
            .id();
        let mut rejoin = RejoinController::for_stored_identity();
        assert!(rejoin.start_attempt_at(peer.to_bits(), 0.0));
        assert!(rejoin.on_connected_at(peer.to_bits(), 0.0));
        app.insert_resource(rejoin);
        app.update();
        assert_eq!(
            app.world().resource::<ClientLobby>().last_sent,
            Some((1, LobbyActionKind::SetReady(true)))
        );
        // A second click cancels Ready before the first server echo arrives.
        {
            let mut lobby = app.world_mut().resource_mut::<ClientLobby>();
            lobby.desired_ready = Some(false);
            lobby.last_sent = None;
        }
        app.update();
        {
            let mut lobby = app.world_mut().resource_mut::<ClientLobby>();
            let state = lobby.state.as_mut().unwrap();
            state.revision = 2;
            state.seats[0].ready = true;
        }
        app.update();
        assert_eq!(
            app.world().resource::<ClientLobby>().last_sent,
            Some((2, LobbyActionKind::SetReady(false))),
            "the pending Unready intent must be sent after the in-flight Ready echo"
        );
    }
}

#[cfg(test)]
mod result_label_tests {
    use super::*;
    use turts_net_protocol::Seat;

    fn options() -> Vec<turts_mod_api::LobbyOptionDef> {
        vec![
            ron::from_str(
                r#"(key: "faction", label: "Faction", choices: [(key: "humans", label: "Humans"), (key: "machines", label: "Machines")], default: "humans")"#,
            )
            .unwrap(),
        ]
    }

    fn seat(index: u8, occupant: SeatOccupant, faction: u8) -> Seat {
        Seat {
            index,
            occupant,
            ready: true,
            colour: 0,
            options: vec![faction],
        }
    }

    /// Red when the result screen shows the seat labels "Player 1" and "Player 2" (the QA picture).
    #[test]
    fn the_result_names_you_the_computer_and_the_faction() {
        let options = options();
        let me = seat(
            0,
            SeatOccupant::Human {
                label: "Player 1".into(),
            },
            0,
        );
        let bot = seat(
            1,
            SeatOccupant::Bot {
                content: "hvm:bot_standard".into(),
            },
            1,
        );
        assert_eq!(
            result_slot_label("Player 1", Some(&me), true, &options),
            "You (Humans)"
        );
        assert_eq!(
            result_slot_label("Player 2", Some(&bot), false, &options),
            "Computer (Machines)"
        );
    }

    /// Red when the client has no seat (a match against the computer starts with no lobby) and the
    /// result shows "Player 2": the server label carries the name and the choice, the client keeps them.
    #[test]
    fn a_server_label_with_its_choice_is_kept_where_the_seat_is_unknown() {
        assert_eq!(
            result_slot_label("Computer (Machines)", None, false, &[]),
            "Computer (Machines)"
        );
        assert_eq!(
            result_slot_label("Player 1 (Humans)", None, true, &[]),
            "You (Humans)"
        );
        assert_eq!(
            result_slot_label("Player 2 (Machines)", None, false, &[]),
            "Player 2 (Machines)"
        );
        // The relabel runs each frame on its own result: a second pass changes nothing, with a seat too.
        let other = seat(
            1,
            SeatOccupant::Human {
                label: "Player 2".into(),
            },
            1,
        );
        let once = result_slot_label("Player 2 (Machines)", Some(&other), false, &options());
        assert_eq!(
            result_slot_label(&once, Some(&other), false, &options()),
            "Player 2 (Machines)"
        );
    }

    #[test]
    fn where_the_seat_is_unknown_the_client_keeps_what_it_can_say() {
        // No lobby state: the own slot is still "You"; another slot keeps the server label.
        assert_eq!(result_slot_label("Player 1", None, true, &[]), "You");
        assert_eq!(result_slot_label("Player 2", None, false, &[]), "Player 2");
        // Another human keeps the server label and shows the faction.
        let other = seat(
            1,
            SeatOccupant::Human {
                label: "Player 2".into(),
            },
            1,
        );
        assert_eq!(
            result_slot_label("Player 2", Some(&other), false, &options()),
            "Player 2 (Machines)"
        );
    }
}
