//! Shell notices and overlays: the focus overlay, the sound-off notice, the sound switch of the
//! play screen, the client notice row, and the rejoin camera.

use super::*;

/// Engine-owned text for targeting, reconnection, and packages without an authored interface.
#[derive(Component)]
pub(crate) struct ClientNotice;

pub(super) fn sync_focus_overlay(
    phase: Option<Res<Phase>>,
    focus: Option<Res<crate::debug_feed::FocusFeed>>,
    audio: Option<Res<crate::debug_feed::AudioFeed>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    overlays: Query<Entity, With<FocusOverlay>>,
    mut commands: Commands,
) {
    // The lobby and the game menu are already interactive start screens. Do not darken their
    // choices.
    if phase
        .as_deref()
        .is_some_and(|phase| matches!(phase, Phase::Lobby | Phase::Menu))
    {
        for entity in &overlays {
            commands.entity(entity).despawn();
        }
        return;
    }
    let Some(focus) = focus else {
        return;
    };
    let Some(window_focused) = windows.iter().next().map(|window| window.focused) else {
        return;
    };
    // Ruling O15: the overlay waits for the first gesture, not for running audio. A browser can
    // keep its context suspended after the gesture; the sound notice covers that case.
    let awaiting_gesture = audio.as_deref().is_some_and(|feed| {
        crate::audio::BrowserAudio::from_feed(feed) == crate::audio::BrowserAudio::AwaitingGesture
    });
    if focus.0 && window_focused && !awaiting_gesture {
        for entity in &overlays {
            commands.entity(entity).despawn();
        }
        return;
    }
    if !overlays.is_empty() {
        return;
    }
    commands
        .spawn((
            FocusOverlay,
            bevy::picking::Pickable::IGNORE,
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
            ZIndex(i32::MAX),
            bevy::ui::FocusPolicy::Pass,
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.55)),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("Click to play"),
                bevy::picking::Pickable::IGNORE,
                TextFont {
                    font_size: FontSize::Px(24.0),
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
        });
}

/// The shell text that shows when audio stays locked after the first gesture.
pub(crate) const SOUND_OFF_NOTICE: &str = "Sound is off. Click or press a key to turn it on.";
/// The resume request of a gesture needs some frames. The notice waits this long first.
const SOUND_NOTICE_DELAY_SECS: f32 = 0.5;
const SOUND_NOTICE_SECS: f32 = 8.0;

/// The shell row of `SOUND_OFF_NOTICE`. It does not capture input.
#[derive(Component)]
pub(crate) struct SoundOffNotice;

/// The time that the current locked period started, from `Time<Real>`.
#[derive(Resource, Default)]
pub(super) struct SoundLockTimer(Option<std::time::Duration>);

/// Show `SOUND_OFF_NOTICE` for 8 s when audio stays locked after the first gesture. Each later
/// gesture asks the browser to resume audio through the page hook (index.html).
pub(super) fn sync_sound_off_notice(
    audio: Option<Res<crate::debug_feed::AudioFeed>>,
    volumes: Option<Res<VolumeSettings>>,
    time: Res<Time<Real>>,
    mut timer: ResMut<SoundLockTimer>,
    notices: Query<Entity, With<SoundOffNotice>>,
    mut commands: Commands,
) {
    // The notice says "click to turn it on". It is true only when the player switched the sound
    // on and the browser still keeps audio locked. With the switch off the sound is off on
    // purpose, and the switch itself shows that.
    let locked = volumes.as_deref().is_some_and(|volumes| volumes.sound_on)
        && audio.as_deref().is_some_and(|feed| {
            crate::audio::BrowserAudio::from_feed(feed) == crate::audio::BrowserAudio::Locked
        });
    let now = time.elapsed();
    let visible = if locked {
        let since = *timer.0.get_or_insert(now);
        let age = now.saturating_sub(since).as_secs_f32();
        (SOUND_NOTICE_DELAY_SECS..SOUND_NOTICE_DELAY_SECS + SOUND_NOTICE_SECS).contains(&age)
    } else {
        timer.0 = None;
        false
    };
    if !visible {
        for entity in &notices {
            commands.entity(entity).despawn();
        }
        return;
    }
    if !notices.is_empty() {
        return;
    }
    commands.spawn((
        SoundOffNotice,
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(16.0),
            left: Val::Percent(50.0),
            width: Val::Px(440.0),
            margin: UiRect::left(Val::Px(-220.0)),
            padding: UiRect::all(Val::Px(8.0)),
            justify_content: JustifyContent::Center,
            ..default()
        },
        ZIndex(i32::MAX - 2),
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.72)),
        bevy::picking::Pickable::IGNORE,
        Text::new(SOUND_OFF_NOTICE),
        TextFont {
            font_size: FontSize::Px(16.0),
            ..default()
        },
        TextColor(Color::WHITE),
        TextLayout::new(Justify::Center, LineBreak::WordBoundary),
    ));
}

/// True when the player can hear sound now: the sound switch is on, and the browser lets audio
/// run. The switch text, its fill and the menu label all follow this one value.
pub(crate) fn sound_shown_on(
    audio: Option<&crate::debug_feed::AudioFeed>,
    volumes: &VolumeSettings,
) -> bool {
    volumes.sound_on
        && audio
            .map_or(
                crate::audio::BrowserAudio::NotObserved,
                crate::audio::BrowserAudio::from_feed,
            )
            .lets_audio_play()
}

/// Keep every sound switch (the one on the play screen and the one in the settings menu) equal to
/// the sound state: its words and its fill.
pub(super) fn sync_sound_status_label(
    audio: Option<Res<crate::debug_feed::AudioFeed>>,
    volumes: Res<VolumeSettings>,
    mut labels: Query<&mut Text, With<crate::volume_settings::SoundStatusText>>,
    mut fills: Query<&mut BackgroundColor, With<crate::volume_settings::SoundSwitch>>,
) {
    let shown_on = sound_shown_on(audio.as_deref(), &volumes);
    let label = crate::volume_settings::sound_label(shown_on);
    for mut text in &mut labels {
        if text.0 != label {
            text.0 = label.to_owned();
        }
    }
    let fill = crate::volume_settings::sound_fill(shown_on);
    for mut background in &mut fills {
        if background.0 != fill {
            background.0 = fill;
        }
    }
}

/// The fallback sound switch of the play screen: one visible button, bottom, right of the centre,
/// with the state in words. It exists while the player is in the game and no button with the action
/// `toggle_sound` is visible. A mod that places a visible one owns the control and its place
/// (D67); the engine then draws nothing here.
#[derive(Component)]
pub(crate) struct PlayScreenSoundSwitch;

/// The place of the switch. The browser pixel tests find it by its fill and size
/// (`tests/browser/harness/sound-switch-pixels.js`: change both together). It sits at the bottom,
/// right of the centre: the shipped layouts leave this strip free (Muster puts its ore text at the
/// centre, left of it).
pub(crate) const SOUND_SWITCH_WIDTH: f32 = 124.0;
pub(crate) const SOUND_SWITCH_HEIGHT: f32 = 28.0;
const SOUND_SWITCH_OFFSET_FROM_CENTRE: f32 = 104.0;
const SOUND_SWITCH_FROM_BOTTOM: f32 = 8.0;

pub(super) fn sync_sound_switch(
    phase: Option<Res<Phase>>,
    mod_buttons: Query<(
        &crate::widgets::primitives::WidgetButtonAction,
        &InheritedVisibility,
    )>,
    audio: Option<Res<crate::debug_feed::AudioFeed>>,
    volumes: Res<VolumeSettings>,
    existing: Query<Entity, With<PlayScreenSoundSwitch>>,
    mut commands: Commands,
) {
    let joined = phase
        .as_deref()
        .is_some_and(|phase| matches!(phase, Phase::Joined { .. }));
    // The engine draws its own switch in each frame in which no button with the action
    // `toggle_sound` is visible (design 6.10, row H25; D67: the play screen is the mod's). A mod
    // that places a visible switch owns the control. A switch that is hidden (a `visible` list that
    // never holds, or a button that the layout puts away) does not count: a static check of the
    // lists is not complete. So the silent default always has a way back to sound on the play
    // screen, and F10 opens the settings menu, which holds the switch too.
    let mod_switch_is_visible = mod_buttons.iter().any(|(button, visible)| {
        visible.get()
            && matches!(
                &button.0,
                crate::widgets::primitives::WidgetAction::Input { name } if name == "toggle_sound"
            )
    });
    if !joined || mod_switch_is_visible {
        for entity in &existing {
            commands.entity(entity).despawn();
        }
        return;
    }
    if !existing.is_empty() {
        return;
    }
    commands.spawn((
        PlayScreenSoundSwitch,
        UiCaptureRoot,
        ZIndex(i32::MAX - 3),
        crate::volume_settings::sound_switch(
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                margin: UiRect::left(Val::Px(SOUND_SWITCH_OFFSET_FROM_CENTRE)),
                bottom: Val::Px(SOUND_SWITCH_FROM_BOTTOM),
                width: Val::Px(SOUND_SWITCH_WIDTH),
                height: Val::Px(SOUND_SWITCH_HEIGHT),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            sound_shown_on(audio.as_deref(), &volumes),
        ),
    ));
}

/// The place of the engine notice in the UI stack: over each widget of the mod (the top layer of a
/// mod widget is far below), under the sound switch and the menus of the engine.
pub(crate) const CLIENT_NOTICE_LAYER: i32 = i32::MAX - 4;

/// True when the interface of the mod has a widget for the placement mode: a widget, at any
/// depth, whose `visible` list names `Placing`. The engine then does not show its own target
/// prompt in the placement mode, so the player reads one hint, not two.
pub(crate) fn has_placing_widget(interface: &turts_mod_api::InterfaceDef) -> bool {
    use turts_mod_api::{Predicate, Primitive, Widget};
    fn walk(widget: &Widget) -> bool {
        widget.visible.contains(&Predicate::Placing)
            || match &widget.widget {
                Primitive::Box { children, .. } => children.iter().any(walk),
                Primitive::List { item, .. } | Primitive::Grid { item, .. } => walk(item),
                _ => false,
            }
    }
    interface.root.iter().any(walk)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Each parameter declares Bevy resource or component access."
)]
pub(crate) fn sync_client_notice(
    state: Option<Res<ReplicaState>>,
    phase: Option<Res<Phase>>,
    acquired: Option<Res<AcquiredPackages>>,
    runtime: Option<Res<crate::core_adapter::CoreRuntime>>,
    notices: Option<Res<NoticesFeed>>,
    rejoin: Option<Res<RejoinController>>,
    mut rows: Query<(Entity, &mut Text, &mut Node), With<ClientNotice>>,
    mut commands: Commands,
) {
    let rejoin_text = rejoin
        .as_deref()
        .and_then(RejoinController::visible_text)
        .filter(|text| {
            // The rejection screen owns this failure and shows its player-word copy.
            !(crate::client_screens::player_rejection_owns_reason(text)
                && phase
                    .as_deref()
                    .is_some_and(|phase| matches!(phase, Phase::Failed(_))))
        });
    let joined = phase
        .as_deref()
        .is_some_and(|phase| matches!(phase, Phase::Joined { .. }))
        && state
            .as_deref()
            .is_some_and(|state| state.welcome.is_some());
    let target_prompt = joined
        .then(|| {
            let id = runtime.as_deref()?.pending_order_id()?;
            let packages = acquired.as_deref()?;
            // One hint only: a mod that has a widget for the placement mode owns that line.
            let placing = runtime
                .as_deref()
                .and_then(|runtime| runtime.core())
                .is_some_and(|core| core.placement_state().taking_input);
            if placing
                && packages
                    .0
                    .presentation
                    .interface
                    .as_ref()
                    .is_some_and(has_placing_widget)
            {
                return None;
            }
            let id = turts_mod_api::ContentId::parse(id).ok()?;
            let order = packages.0.content.catalog.orders.get(&id)?;
            // An armed terrain tool names the gesture itself (operator, 2026-11-26).
            if order.target == turts_mod_api::TargetKind::TerrainDesignation {
                let hint = "Drag on the ground to choose the area. Right-click or Esc cancels.";
                // A refused or unusable area says why above the hint.
                let reason = runtime
                    .as_deref()
                    .and_then(|r| r.terrain_preview.as_ref())
                    .and_then(|preview| preview.reason.as_deref());
                return Some(reason.map_or_else(|| hint.into(), |why| format!("{why}\n{hint}")));
            }
            let target = match order.target {
                turts_mod_api::TargetKind::Point
                | turts_mod_api::TargetKind::PointOrUnit
                | turts_mod_api::TargetKind::ContentAtPoint => "click the map",
                turts_mod_api::TargetKind::Unit => "click a unit",
                turts_mod_api::TargetKind::Node => "click a resource",
                turts_mod_api::TargetKind::Job => "choose a job",
                turts_mod_api::TargetKind::Content => "choose an item",
                turts_mod_api::TargetKind::TerrainDesignation => return None,
                turts_mod_api::TargetKind::UtilityRoute => {
                    "click the start, then the end of the line"
                }
                turts_mod_api::TargetKind::None => return None,
            };
            Some(format!("{}: {target}. Right-click cancels.", order.name))
        })
        .flatten();
    let active = rejoin_text.is_some()
        || target_prompt.is_some()
        || (joined
            && acquired
                .as_deref()
                .is_some_and(|packages| packages.0.presentation.interface.is_none()));
    if !active {
        for (entity, _, _) in &mut rows {
            commands.entity(entity).despawn();
        }
        return;
    }
    let fallback_text = notices
        .as_deref()
        .and_then(|notices| notices.0.last())
        .and_then(|notice| notice.get("text").or_else(|| notice.get("message")))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let text = rejoin_text
        .as_deref()
        .or(target_prompt.as_deref())
        .unwrap_or(fallback_text);
    if text.is_empty() {
        for (entity, _, _) in &mut rows {
            commands.entity(entity).despawn();
        }
        return;
    }
    let targeting = rejoin_text.is_none() && target_prompt.is_some();
    let node = Node {
        position_type: PositionType::Absolute,
        left: if targeting {
            Val::Percent(30.0)
        } else {
            Val::Px(16.0)
        },
        bottom: Val::Px(if targeting { 128.0 } else { 16.0 }),
        width: if targeting {
            Val::Percent(40.0)
        } else {
            Val::Px(420.0)
        },
        padding: UiRect::all(Val::Px(8.0)),
        ..default()
    };
    if let Some((_, mut existing, mut current_node)) = rows.iter_mut().next() {
        if existing.0.as_str() != text {
            *existing = Text::new(text);
        }
        if *current_node != node {
            *current_node = node;
        }
        return;
    }
    commands.spawn((
        ClientNotice,
        node,
        // Over the widgets of the mod: a panel of the mod must not cut the line of the engine.
        ZIndex(CLIENT_NOTICE_LAYER),
        bevy::picking::Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        BackgroundColor(Color::srgba(0.04, 0.06, 0.08, 0.95)),
        Text::new(text),
        TextFont {
            font_size: FontSize::Px(16.0),
            ..default()
        },
        TextColor(Color::WHITE),
    ));
}

pub(crate) fn sync_rejoin_camera(
    rejoin: Option<Res<RejoinController>>,
    mut cameras: Query<(Entity, &mut Camera), With<RejoinOverlayCamera>>,
    mut commands: Commands,
) {
    let should_show = rejoin
        .as_deref()
        .is_some_and(|rejoin| rejoin.visible_text().is_some());
    if should_show {
        if cameras.is_empty() {
            commands.spawn((Camera2d, RejoinOverlayCamera));
        }
        return;
    }
    for (entity, mut camera) in &mut cameras {
        camera.is_active = false;
        commands.entity(entity).despawn();
    }
}
