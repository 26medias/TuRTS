//! Audio assets, context readiness, category gains and actual sink evidence.

use std::collections::{BTreeMap, HashMap, HashSet};

#[cfg(not(target_family = "wasm"))]
use crate::volume_settings::SettingsStore;
use crate::{
    audio_policy::{
        DEFAULT_EFFECTS_VOICES, VoiceSlot, alert_gap_allows, attenuation, effect_voice_slot,
    },
    debug_feed::{AudioFeed, AudioSinkObservation, NoticesFeed, StartedSound},
    feedback::{FeedbackSet, FrameFeedback},
    ingest::ReplicaState,
    join::AcquiredPackages,
    volume_settings::{LoadedSettings, VolumeCategory, VolumeSettings},
};
use bevy::{
    audio::{
        AudioPlayer as BevyAudioPlayer, AudioSink, AudioSinkPlayback, AudioSource, GlobalVolume,
        PlaybackSettings, SpatialAudioSink, Volume,
    },
    prelude::*,
};

#[derive(Resource, Default)]
pub(crate) struct SoundCatalog(pub(crate) BTreeMap<String, Handle<AudioSource>>);

#[derive(Component, Clone, Copy, Debug)]
pub struct AudioCategoryPlayer(pub VolumeCategory, pub i16);

#[derive(Component, Clone, Debug)]
pub(crate) struct AudioIdentity(pub(crate) String);

#[derive(Component, Clone, Copy)]
pub(crate) struct AudioRequestFrame(pub(crate) u64);

/// A gain factor on top of the category gain: the fade of a music track.
#[derive(Component, Clone, Copy, Debug)]
pub(crate) struct FadeLevel(pub(crate) f32);

/// The loudness of an effect sound after the distance from the camera focus (`audible_range`).
/// Only the sounds of visual effects have it; the cap `effects_voices` counts only them.
#[derive(Component, Clone, Copy, Debug)]
pub(crate) struct EffectLoudness(pub(crate) f32);

/// Activations of the buttons of the interface of the package since the last frame. A frame with
/// one or more of them plays the button click sound of the package once.
#[derive(Resource, Default)]
struct ButtonClicks(u32);

/// The start time and the priority of the alert sound that started last (`alert_sound_gap_secs`).
#[derive(Resource, Default)]
struct AlertGapState(Option<(f64, i16)>);

#[derive(Resource, Default)]
struct AudioObservationState {
    frame: u64,
    play_id: u64,
    joined: bool,
    observed_players: HashMap<u64, u64>,
}

#[derive(Resource, Default)]
struct SettingsPersistence {
    loaded: bool,
    snapshot: Option<VolumeSettings>,
    controls: Option<crate::client_preferences::ControlSettings>,
    pending_notice: Option<String>,
}

type LivePlayers<'w, 's> = Query<
    'w,
    's,
    (
        &'static AudioCategoryPlayer,
        Option<&'static FadeLevel>,
        Option<&'static EffectLoudness>,
        Option<&'static mut AudioSink>,
        Option<&'static mut SpatialAudioSink>,
    ),
>;

type RealAudioPlayers<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static AudioCategoryPlayer,
        &'static AudioIdentity,
        &'static AudioRequestFrame,
        Option<&'static AudioSink>,
        Option<&'static SpatialAudioSink>,
    ),
>;

/// Audio owner. Browser context readiness comes only from the pre-WASM observation hook.
pub struct AudioPlugin;
impl Plugin for AudioPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<bevy::ui_widgets::SliderPlugin>() {
            app.add_plugins(bevy::ui_widgets::SliderPlugin);
        }
        app.add_observer(bevy::ui_widgets::slider_self_update)
            .init_resource::<VolumeSettings>()
            .init_resource::<Assets<AudioSource>>()
            .init_resource::<SoundCatalog>()
            .init_resource::<AudioObservationState>()
            .init_resource::<SettingsPersistence>()
            .init_resource::<ButtonClicks>()
            .init_resource::<AlertGapState>()
            .init_resource::<AudioRules>()
            .init_resource::<crate::music::MusicRuntime>()
            .init_resource::<crate::music::MusicInputs>()
            .add_observer(count_button_click)
            .insert_resource(GlobalVolume::new(Volume::Linear(1.0)));
        register_settings_systems(app);
        app.add_systems(
            Update,
            (
                load_sound_assets,
                collect_audio_rules,
                silence_while_sound_is_off,
                spawn_requested_sounds,
                crate::music::collect_music_inputs,
                crate::music::drive_music,
                update_live_gains,
            )
                .chain()
                .after(crate::volume_settings::sync_volume_thumb_positions)
                .after(FeedbackSet),
        );
        app.add_systems(
            Last,
            observe_real_sinks.before(crate::core_adapter::FrameCloseSet),
        );
        #[cfg(target_family = "wasm")]
        app.add_systems(
            Update,
            refresh_browser_audio_state.before(spawn_requested_sounds),
        );
    }
}
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SettingsLoadSet;

fn register_settings_systems(app: &mut App) {
    app.add_systems(
        Update,
        load_client_settings_once
            .in_set(SettingsLoadSet)
            .before(crate::core_adapter::CoreAdapterSet),
    );
    app.add_systems(
        Update,
        (
            bootstrap_volume_settings,
            crate::volume_settings::apply_volume_control_changes,
            persist_volume_settings.before(crate::ui_shared::UiPresentationSet),
            crate::volume_settings::sync_volume_controls,
            crate::volume_settings::sync_volume_thumb_positions,
        )
            .chain()
            .after(FeedbackSet),
    );
}

fn initialize_settings(
    settings: &mut VolumeSettings,
    state: &mut SettingsPersistence,
    controls: Option<&mut crate::client_shell::ClientSettings>,
    health: Option<&mut crate::visuals::HealthDisplay>,
    preferences: Option<&mut crate::core_adapter::CorePreferences>,
    root: Option<&crate::persist::PersistenceConfigRoot>,
) {
    let loaded = load_settings(root);
    *settings = loaded.volumes;
    loaded.controls.apply(controls, health, preferences);
    state.controls = Some(loaded.controls);
    state.pending_notice = loaded.notice;
    state.snapshot = Some(*settings);
    state.loaded = true;
}

#[derive(bevy::ecs::system::SystemParam)]
struct RuntimeControlResources<'w> {
    client: Option<ResMut<'w, crate::client_shell::ClientSettings>>,
    health: Option<ResMut<'w, crate::visuals::HealthDisplay>>,
    preferences: Option<ResMut<'w, crate::core_adapter::CorePreferences>>,
}

fn load_client_settings_once(
    mut settings: ResMut<VolumeSettings>,
    mut state: ResMut<SettingsPersistence>,
    mut controls: RuntimeControlResources,
    root: Option<Res<crate::persist::PersistenceConfigRoot>>,
) {
    if state.loaded {
        return;
    }
    initialize_settings(
        &mut settings,
        &mut state,
        controls.client.as_deref_mut(),
        controls.health.as_deref_mut(),
        controls.preferences.as_deref_mut(),
        root.as_deref(),
    );
}

fn bootstrap_volume_settings(
    mut settings: ResMut<VolumeSettings>,
    mut state: ResMut<SettingsPersistence>,
    mut frame: ResMut<FrameFeedback>,
    mut notices: ResMut<NoticesFeed>,
    mut controls: RuntimeControlResources,
    root: Option<Res<crate::persist::PersistenceConfigRoot>>,
) {
    if !state.loaded {
        initialize_settings(
            &mut settings,
            &mut state,
            controls.client.as_deref_mut(),
            controls.health.as_deref_mut(),
            controls.preferences.as_deref_mut(),
            root.as_deref(),
        );
    }
    // Publish after feedback reset, using the one parse decision made before player input.
    if let Some(notice) = state.pending_notice.take() {
        let value = serde_json::json!({"text":notice,"message":notice});
        frame.notices.push(value.clone());
        notices.0.push(value);
    }
}

#[cfg(target_family = "wasm")]
fn load_settings(_root: Option<&crate::persist::PersistenceConfigRoot>) -> LoadedSettings {
    match crate::volume_settings::read_web_settings() {
        Ok(Some(json)) => crate::volume_settings::decode_settings_json(&json),
        Ok(None) | Err(_) => LoadedSettings {
            volumes: VolumeSettings::default(),
            notice: None,
            ..Default::default()
        },
    }
}

#[cfg(not(target_family = "wasm"))]
fn load_settings(root: Option<&crate::persist::PersistenceConfigRoot>) -> LoadedSettings {
    native_settings_root(root)
        .map(|dir| {
            SettingsStore::for_path(crate::volume_settings::native_settings_path(&dir)).load()
        })
        .unwrap_or(LoadedSettings {
            volumes: VolumeSettings::default(),
            notice: None,
            ..Default::default()
        })
}

#[cfg(not(target_family = "wasm"))]
fn native_settings_root(
    root: Option<&crate::persist::PersistenceConfigRoot>,
) -> Option<std::path::PathBuf> {
    match root {
        Some(root) => root.0.clone(),
        None => crate::volume_settings::native_user_config_dir(),
    }
}

fn persist_volume_settings(
    settings: Res<VolumeSettings>,
    controls: Option<Res<crate::client_shell::ClientSettings>>,
    health: Option<Res<crate::visuals::HealthDisplay>>,
    preferences: Option<Res<crate::core_adapter::CorePreferences>>,
    root: Option<Res<crate::persist::PersistenceConfigRoot>>,
    mut state: ResMut<SettingsPersistence>,
) {
    if !state.loaded {
        return;
    }
    let controls = crate::client_preferences::ControlSettings::capture(
        controls.as_deref(),
        health.as_deref(),
        preferences.as_deref(),
        state.controls,
    );
    let audio_changed = state.snapshot != Some(*settings);
    let controls_changed = state.controls != Some(controls);
    if !audio_changed && !controls_changed {
        return;
    }
    if save_settings(
        *settings,
        &controls,
        audio_changed,
        controls_changed,
        root.as_deref(),
    )
    .is_ok()
    {
        state.snapshot = Some(*settings);
        state.controls = Some(controls);
    }
}

#[cfg(target_family = "wasm")]
fn save_settings(
    settings: VolumeSettings,
    controls: &crate::client_preferences::ControlSettings,
    audio_changed: bool,
    controls_changed: bool,
    _root: Option<&crate::persist::PersistenceConfigRoot>,
) -> Result<(), String> {
    if !audio_changed && !controls_changed {
        return Ok(());
    }
    let mut json = crate::volume_settings::read_web_settings()?;
    if audio_changed {
        for category in VolumeCategory::ALL {
            json = Some(crate::volume_settings::set_volume_in_json(
                json.as_deref(),
                category,
                settings.value(category),
            )?);
        }
        json = Some(crate::volume_settings::set_sound_on_in_json(
            json.as_deref(),
            settings.sound_on,
        )?);
    }
    if controls_changed {
        json = Some(crate::volume_settings::set_controls_in_json(
            json.as_deref(),
            controls,
        )?);
    }
    crate::volume_settings::write_web_settings(
        json.as_deref()
            .ok_or_else(|| "changed settings document is unavailable".to_string())?,
    )
}

#[cfg(not(target_family = "wasm"))]
fn save_settings(
    settings: VolumeSettings,
    controls: &crate::client_preferences::ControlSettings,
    audio_changed: bool,
    controls_changed: bool,
    root: Option<&crate::persist::PersistenceConfigRoot>,
) -> Result<(), String> {
    if !controls.valid() {
        return Err("client settings are outside their supported ranges".into());
    }
    let dir = native_settings_root(root)
        .ok_or_else(|| "user settings directory is unavailable".to_string())?;
    let store = SettingsStore::for_path(crate::volume_settings::native_settings_path(&dir));
    if audio_changed {
        for category in VolumeCategory::ALL {
            store.set_volume(category, settings.value(category))?;
        }
        store.set_sound_on(settings.sound_on)?;
    }
    if controls_changed {
        store.set_controls(controls)?;
    }
    Ok(())
}

/// True only after an actual player gesture and a nonempty set of actual running contexts.
pub fn browser_contexts_ready(states: &[String], gesture_seen: bool) -> bool {
    gesture_seen && !states.is_empty() && states.iter().all(|state| state == "running")
}

/// The browser audio state that the shell shows (design 10.1, ruling O15). The page hook
/// (`turts_client_web/index.html`) records the contexts and the first gesture, and it asks each
/// suspended context to resume on each pointer down and key down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserAudio {
    /// The hook saw no audio context: the native client, or a page with no context.
    NotObserved,
    /// No pointer down or key down yet. The start overlay shows.
    AwaitingGesture,
    /// A gesture came, but a context is not running. No sound plays.
    Locked,
    /// Every context runs after a gesture. Sound plays.
    Running,
}

impl BrowserAudio {
    pub fn from_feed(feed: &AudioFeed) -> Self {
        if feed.context_states.is_empty() {
            Self::NotObserved
        } else if !feed.gesture_seen {
            Self::AwaitingGesture
        } else if browser_contexts_ready(&feed.context_states, feed.gesture_seen) {
            Self::Running
        } else {
            Self::Locked
        }
    }

    /// True when the browser lets audio play (or there is no browser to ask).
    pub fn lets_audio_play(self) -> bool {
        matches!(self, Self::NotObserved | Self::Running)
    }

    /// The menu label of the browser state alone: "Sound: off" until audio runs. The shell label
    /// also needs the sound switch of the player: see `client_shell::sound_shown_on`.
    pub fn menu_label(self) -> &'static str {
        crate::volume_settings::sound_label(self.lets_audio_play())
    }
}

/// Apply category gain to a sink. Master remains represented in the product; GlobalVolume stays 1.
pub fn set_sink_gain(
    settings: VolumeSettings,
    category: VolumeCategory,
    set_linear_volume: impl FnOnce(f32),
) {
    set_linear_volume(settings.gain(category));
}

fn load_sound_assets(
    packages: Option<Res<AcquiredPackages>>,
    mut catalog: ResMut<SoundCatalog>,
    mut assets: ResMut<Assets<AudioSource>>,
) {
    let Some(packages) = packages else { return };
    for (id, bytes) in packages
        .0
        .presentation
        .sounds
        .iter()
        .chain(&packages.0.presentation.music)
    {
        if !catalog.0.contains_key(id) {
            catalog.0.insert(
                id.clone(),
                assets.add(AudioSource {
                    bytes: bytes.clone(),
                }),
            );
        }
    }
}

/// An activation of a button of the interface of the package. Only the buttons that the mod
/// placed count (they carry `WidgetButtonAction`); the menus of the engine make no click sound.
fn count_button_click(
    trigger: On<bevy::ui_widgets::Activate>,
    buttons: Query<
        &crate::widgets::primitives::WidgetEnabled,
        With<crate::widgets::primitives::WidgetButtonAction>,
    >,
    mut clicks: ResMut<ButtonClicks>,
) {
    if buttons.get(trigger.entity).is_ok_and(|enabled| enabled.0) {
        clicks.0 = clicks.0.saturating_add(1);
    }
}

/// The sound rules of the interface of the package, read once for each change of the package.
/// The ids are qualified. A plain resource, so that a test sets the rules without a package.
#[derive(Resource, Default, Clone, Debug, PartialEq)]
pub(crate) struct AudioRules {
    pub(crate) effects_voices: Option<u16>,
    pub(crate) audible_range: Option<f32>,
    pub(crate) alert_sound_gap_secs: Option<f32>,
    pub(crate) button_click: Option<String>,
}

fn collect_audio_rules(acquired: Option<Res<AcquiredPackages>>, mut rules: ResMut<AudioRules>) {
    let Some(acquired) = acquired else { return };
    let presentation = &acquired.0.presentation;
    let next = presentation
        .interface
        .as_ref()
        .map(|interface| AudioRules {
            effects_voices: interface.effects_voices,
            audible_range: interface.audible_range,
            alert_sound_gap_secs: interface.alert_sound_gap_secs,
            button_click: interface
                .ui_sounds
                .as_ref()
                .and_then(|sounds| sounds.button_click.as_ref())
                .map(|id| crate::feedback::qualify_sound(&presentation.interface_package, id)),
        })
        .unwrap_or_default();
    if *rules != next {
        *rules = next;
    }
}

/// Everything that one frame asks to play, with the distance for the sounds of visual effects.
struct SoundRequest {
    sound: crate::debug_feed::StartedSound,
    distance: Option<f32>,
}

#[allow(clippy::too_many_arguments)]
fn spawn_requested_sounds(
    mut commands: Commands,
    time: Option<Res<Time>>,
    feedback: Res<FrameFeedback>,
    mut effects: Option<ResMut<crate::fx::emitters::EffectSounds>>,
    catalog: Res<SoundCatalog>,
    settings: Res<VolumeSettings>,
    _feed: Res<AudioFeed>,
    frames: Option<Res<crate::core_adapter::FrameFeeds>>,
    rules: Res<AudioRules>,
    mut clicks: ResMut<ButtonClicks>,
    mut alert_gap: ResMut<AlertGapState>,
    active: Query<(Entity, &AudioCategoryPlayer, Option<&EffectLoudness>)>,
) {
    let effect_requests = effects
        .as_deref_mut()
        .map(|effects| std::mem::take(&mut effects.0))
        .unwrap_or_default();
    let click_count = std::mem::take(&mut clicks.0);
    // The sound switch is off by default (CEO decision). A request that comes while it is off is
    // dropped here, not queued: the sound is not requested later, and no sink exists to play it
    // when the player turns the switch on. The alert line and the minimap ping are not affected:
    // they come from the feedback owner.
    if !settings.sound_on {
        return;
    }
    #[cfg(target_family = "wasm")]
    if !browser_contexts_ready(&_feed.context_states, _feed.gesture_seen) {
        return;
    }
    let audible_range = rules.audible_range;
    let effects_cap = rules
        .effects_voices
        .map_or(DEFAULT_EFFECTS_VOICES, usize::from);
    let alert_gap_secs = rules.alert_sound_gap_secs;
    let now = time.map_or(0.0, |time| time.elapsed_secs_f64());
    let mut requests: Vec<SoundRequest> = feedback
        .audio_started
        .iter()
        .map(|sound| SoundRequest {
            sound: sound.clone(),
            distance: None,
        })
        .chain(effect_requests.into_iter().map(|request| SoundRequest {
            sound: request.sound,
            distance: Some(request.distance),
        }))
        .collect();
    if click_count > 0
        && let Some(click) = &rules.button_click
    {
        requests.push(SoundRequest {
            sound: crate::debug_feed::StartedSound {
                id: click.clone(),
                category: "effects".into(),
                priority: 0,
            },
            distance: None,
        });
    }
    let request_frame_index = frames
        .as_deref()
        .map_or(0, |frames| frames.frame_index.saturating_add(1));
    let mut active_voice: Vec<Entity> = active
        .iter()
        .filter_map(|(entity, category, _)| (category.0 == VolumeCategory::Voice).then_some(entity))
        .collect();
    let mut active_alerts: Vec<(Entity, i16)> = active
        .iter()
        .filter_map(|(entity, category, _)| {
            (category.0 == VolumeCategory::Alerts).then_some((entity, category.1))
        })
        .collect();
    // The voices of visual-effect sounds that play now, with their loudness.
    let mut active_effects: Vec<(Entity, f32)> = active
        .iter()
        .filter_map(|(entity, _, loudness)| loudness.map(|loudness| (entity, loudness.0)))
        .collect();
    for SoundRequest { sound, distance } in &requests {
        let Some(handle) = catalog.0.get(&sound.id) else {
            continue;
        };
        let Some(category) = parse_category(&sound.category) else {
            continue;
        };
        // `audible_range`: a sound of a visual effect gets quieter with the distance from the
        // camera focus, and it is silent at the range.
        let loudness = distance.map_or(1.0, |distance| attenuation(distance, audible_range));
        if distance.is_some() {
            if loudness <= 0.0 {
                continue;
            }
            // `effects_voices`: at most this many effect sounds play at one time. A new sound
            // takes the place of the quietest one only when it is louder.
            let loudnesses: Vec<f32> = active_effects
                .iter()
                .map(|(_, loudness)| *loudness)
                .collect();
            match effect_voice_slot(&loudnesses, effects_cap, loudness) {
                VoiceSlot::Play => {}
                VoiceSlot::Drop => continue,
                VoiceSlot::Steal(index) => {
                    let (entity, _) = active_effects.remove(index);
                    commands.entity(entity).despawn();
                }
            }
        }
        if category == VolumeCategory::Alerts
            && !alert_gap_allows(alert_gap.0, now, alert_gap_secs, sound.priority)
        {
            continue;
        }
        if category == VolumeCategory::Voice {
            for entity in active_voice.drain(..) {
                commands.entity(entity).despawn();
            }
        } else if category == VolumeCategory::Alerts && active_alerts.len() >= 2 {
            let Some((lowest_index, (_, lowest_priority))) = active_alerts
                .iter()
                .enumerate()
                .min_by_key(|(_, (_, priority))| *priority)
            else {
                continue;
            };
            if sound.priority <= *lowest_priority {
                continue;
            }
            let (entity, _) = active_alerts.remove(lowest_index);
            commands.entity(entity).despawn();
        }
        let mut player = commands.spawn((
            BevyAudioPlayer(handle.clone()),
            PlaybackSettings::DESPAWN
                .with_volume(Volume::Linear(settings.gain(category) * loudness)),
            AudioCategoryPlayer(category, sound.priority),
            AudioIdentity(sound.id.clone()),
            AudioRequestFrame(request_frame_index),
        ));
        if distance.is_some() {
            player.insert(EffectLoudness(loudness));
        }
        let entity = player.id();
        if distance.is_some() {
            active_effects.push((entity, loudness));
        }
        if category == VolumeCategory::Voice {
            active_voice.push(entity);
        }
        if category == VolumeCategory::Alerts {
            active_alerts.push((entity, sound.priority));
            alert_gap.0 = Some((now, sound.priority));
        }
    }
}

/// While the sound switch is off no sound plays: a sound that started before the switch went
/// off ends now. Its player is removed, so it cannot start to be heard when the switch comes on.
fn silence_while_sound_is_off(
    settings: Res<VolumeSettings>,
    players: Query<Entity, With<AudioCategoryPlayer>>,
    mut commands: Commands,
) {
    if settings.sound_on {
        return;
    }
    for entity in &players {
        commands.entity(entity).despawn();
    }
}

fn parse_category(category: &str) -> Option<VolumeCategory> {
    match category {
        "voice" => Some(VolumeCategory::Voice),
        "alerts" => Some(VolumeCategory::Alerts),
        "effects" => Some(VolumeCategory::Effects),
        "music" => Some(VolumeCategory::Music),
        _ => None,
    }
}

fn update_live_gains(settings: Res<VolumeSettings>, mut players: LivePlayers<'_, '_>) {
    // AudioSink components can arrive after their AudioPlayer was spawned. Keep
    // applying the current value so a sink created after a slider change does
    // not retain the older PlaybackSettings gain.
    for (category, fade, loudness, sink, spatial) in &mut players {
        let gain = Volume::Linear(
            settings.gain(category.0)
                * fade.map_or(1.0, |fade| fade.0)
                * loudness.map_or(1.0, |l| l.0),
        );
        if let Some(mut sink) = sink {
            sink.set_volume(gain);
        }
        if let Some(mut sink) = spatial {
            sink.set_volume(gain);
        }
    }
}

fn observe_real_sinks(
    players: RealAudioPlayers<'_, '_>,
    replica: Option<Res<ReplicaState>>,
    frames: Option<Res<crate::core_adapter::FrameFeeds>>,
    settings: Res<VolumeSettings>,
    mut state: ResMut<AudioObservationState>,
    mut feed: ResMut<AudioFeed>,
) {
    state.frame = state.frame.saturating_add(1);
    feed.sound_on = settings.sound_on;
    let joined = replica
        .as_deref()
        .is_some_and(|state| state.welcome.is_some() && state.replica.is_some());
    let observed_core_frame_index = frames
        .as_deref()
        .map_or(0, |frames| frames.frame_index.saturating_add(1));
    if joined && !state.joined {
        feed.started.clear();
        feed.active_by_category.clear();
        feed.peak_active_by_category.clear();
        feed.sink_observations.clear();
        feed.current_sinks.clear();
        feed.gain_samples.clear();
        state.observed_players.clear();
    }
    state.joined = joined;
    let mut active = BTreeMap::<String, usize>::new();
    let mut live_players = HashSet::new();
    let mut total = 0usize;
    feed.started.clear();
    feed.current_sinks.clear();
    for (entity, category, identity, request_frame, sink, spatial) in &players {
        total += 1;
        live_players.insert(entity.to_bits());
        let label = category_name(category.0).to_string();
        *active.entry(label.clone()).or_default() += 1;
        let gain = sink
            .map(AudioSinkPlayback::volume)
            .or_else(|| spatial.map(AudioSinkPlayback::volume))
            .map(|volume| volume.to_linear());
        if let Some(gain) = gain.filter(|_| sink.is_some() || spatial.is_some()) {
            feed.started.push(StartedSound {
                id: identity.0.clone(),
                category: label.clone(),
                priority: category.1,
            });
            let player_entity = entity.to_bits();
            let play_id = if let Some(play_id) = state.observed_players.get(&player_entity) {
                *play_id
            } else {
                state.play_id = state.play_id.saturating_add(1);
                let play_id = state.play_id;
                state.observed_players.insert(player_entity, play_id);
                play_id
            };
            let observation = AudioSinkObservation {
                play_id,
                player_entity,
                sound_id: identity.0.clone(),
                category: label.clone(),
                gain,
                request_frame_index: request_frame.0,
                observed_core_frame_index,
                frame_index: state.frame,
            };
            feed.current_sinks.push(observation.clone());
            feed.gain_samples.push_back(observation.clone());
            while feed.gain_samples.len() > 4096 {
                feed.gain_samples.pop_front();
            }
            retain_sink_onset(&mut feed, observation);
        }
    }
    state
        .observed_players
        .retain(|entity, _| live_players.contains(entity));
    for (category, count) in &active {
        let peak = feed
            .peak_active_by_category
            .entry(category.clone())
            .or_default();
        *peak = (*peak).max(*count);
    }
    feed.player_entities = total;
    feed.active_by_category = active;
}

fn retain_sink_onset(feed: &mut AudioFeed, observation: AudioSinkObservation) {
    if feed
        .sink_observations
        .iter()
        .any(|prior| prior.player_entity == observation.player_entity)
    {
        return;
    }
    feed.sink_observations.push_back(observation);
    while feed.sink_observations.len() > 512 {
        feed.sink_observations.pop_front();
    }
}

fn category_name(category: VolumeCategory) -> &'static str {
    match category {
        VolumeCategory::Master => "master",
        VolumeCategory::Voice => "voice",
        VolumeCategory::Alerts => "alerts",
        VolumeCategory::Effects => "effects",
        VolumeCategory::Music => "music",
    }
}

/// An isolated native settings root for tests that run the real audio plugin. The plugin loads
/// the stored settings at the first frame, so a test that needs a known switch state writes it
/// into a document of this kind and never reads the user's own settings.
#[cfg(all(test, not(target_family = "wasm")))]
mod isolated_settings {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

    pub(super) struct Fixture(pub(super) PathBuf);
    impl Fixture {
        pub(super) fn new(json: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "turts-controls-{}-{nonce}-{}",
                std::process::id(),
                NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
            ));
            let path = crate::volume_settings::native_settings_path(&root);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, json).unwrap();
            Self(root)
        }
        pub(super) fn json(&self) -> serde_json::Value {
            serde_json::from_slice(
                &fs::read(crate::volume_settings::native_settings_path(&self.0)).unwrap(),
            )
            .unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod audio_policy_tests {
    use super::isolated_settings::Fixture;
    use super::*;

    /// The documents of these tests start with the sound switch on: they test the playing path.
    const SOUND_ON: &str = r#"{"audio":{"sound_on":true}}"#;

    fn sound_on_root(fixture: &Fixture) -> crate::persist::PersistenceConfigRoot {
        crate::persist::PersistenceConfigRoot(Some(fixture.0.clone()))
    }

    #[test]
    fn a_queued_player_without_a_real_sink_is_not_reported_as_started_audio() {
        let fixture = Fixture::new(SOUND_ON);
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(sound_on_root(&fixture))
            .add_plugins(AudioPlugin)
            .insert_resource(AudioFeed::default())
            .insert_resource(NoticesFeed::default())
            .insert_resource(FrameFeedback::default());
        app.world_mut().spawn((
            AudioCategoryPlayer(VolumeCategory::Alerts, 10),
            AudioIdentity("muster:muster_alert".into()),
            AudioRequestFrame(7),
        ));

        app.update();

        let audio = app.world().resource::<AudioFeed>();
        assert_eq!(
            audio.player_entities, 1,
            "the queued player count remains separately observable"
        );
        assert!(
            audio.started.is_empty(),
            "started requires an actual Bevy AudioSink or SpatialAudioSink"
        );
        assert!(audio.current_sinks.is_empty());
        assert!(audio.gain_samples.is_empty());
        assert!(audio.sink_observations.is_empty());
    }

    #[test]
    fn onset_history_keeps_the_first_sample_when_live_gain_is_sampled_for_over_96_frames() {
        let mut feed = AudioFeed::default();
        let first = AudioSinkObservation {
            play_id: 1,
            player_entity: 12,
            sound_id: "muster:muster_alert".into(),
            category: "alerts".into(),
            gain: 0.4,
            request_frame_index: 20,
            observed_core_frame_index: 20,
            frame_index: 20,
        };
        retain_sink_onset(&mut feed, first);
        for frame_index in 21..=140 {
            feed.current_sinks = vec![AudioSinkObservation {
                play_id: 1,
                player_entity: 12,
                sound_id: "muster:muster_alert".into(),
                category: "alerts".into(),
                gain: 0.8,
                request_frame_index: 20,
                observed_core_frame_index: 20,
                frame_index,
            }];
            feed.gain_samples.push_back(feed.current_sinks[0].clone());
            let current = feed.current_sinks[0].clone();
            retain_sink_onset(&mut feed, current);
        }
        assert_eq!(
            feed.sink_observations.len(),
            1,
            "one actual entity has one stable onset record"
        );
        assert_eq!(
            feed.sink_observations[0].frame_index, 20,
            "repeated current samples cannot replace its onset frame"
        );
        assert_eq!(
            feed.current_sinks[0].frame_index, 140,
            "current actual sink data remains independently fresh"
        );
        assert_eq!(
            feed.current_sinks[0].gain, 0.8,
            "current volume checks see the live gain"
        );
        assert_eq!(
            feed.gain_samples.back().unwrap().frame_index,
            140,
            "recent actual gain history remains distinct from the stable onset"
        );
    }

    #[test]
    fn a_new_voice_response_replaces_the_existing_voice_entity() {
        let fixture = Fixture::new(SOUND_ON);
        let mut app = App::new();
        app.insert_resource(sound_on_root(&fixture))
            .add_plugins(AudioPlugin)
            .insert_resource(AudioFeed::default())
            .insert_resource(NoticesFeed::default())
            .insert_resource(FrameFeedback {
                audio_started: vec![StartedSound {
                    id: "muster:new_voice".into(),
                    category: "voice".into(),
                    priority: 0,
                }],
                ..Default::default()
            });
        let old = app
            .world_mut()
            .spawn((
                AudioCategoryPlayer(VolumeCategory::Voice, 0),
                AudioIdentity("muster:old_voice".into()),
            ))
            .id();
        let handle = app
            .world_mut()
            .resource_mut::<Assets<AudioSource>>()
            .add(AudioSource {
                bytes: std::sync::Arc::from(Vec::<u8>::new()),
            });
        app.world_mut()
            .resource_mut::<SoundCatalog>()
            .0
            .insert("muster:new_voice".into(), handle);

        app.update();

        let voices = {
            let world = app.world_mut();
            let mut query = world.query::<(Entity, &AudioCategoryPlayer, &AudioIdentity)>();
            query
                .iter(world)
                .filter(|(_, category, _)| category.0 == VolumeCategory::Voice)
                .map(|(entity, _, identity)| (entity, identity.0.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            voices.len(),
            1,
            "only one voice entity remains after a response starts"
        );
        assert_ne!(
            voices[0].0, old,
            "the prior voice is replaced by the new response"
        );
        assert_eq!(voices[0].1, "muster:new_voice");
    }

    #[test]
    fn higher_priority_alert_replaces_the_lowest_of_two_live_alerts() {
        let fixture = Fixture::new(SOUND_ON);
        let mut app = App::new();
        app.insert_resource(sound_on_root(&fixture))
            .add_plugins(AudioPlugin)
            .insert_resource(AudioFeed::default())
            .insert_resource(NoticesFeed::default())
            .insert_resource(FrameFeedback {
                audio_started: vec![StartedSound {
                    id: "muster:priority_alert".into(),
                    category: "alerts".into(),
                    priority: 20,
                }],
                ..Default::default()
            });
        let low = app
            .world_mut()
            .spawn((
                AudioCategoryPlayer(VolumeCategory::Alerts, 1),
                AudioIdentity("muster:low".into()),
            ))
            .id();
        app.world_mut().spawn((
            AudioCategoryPlayer(VolumeCategory::Alerts, 10),
            AudioIdentity("muster:high".into()),
        ));
        let handle = app
            .world_mut()
            .resource_mut::<Assets<AudioSource>>()
            .add(AudioSource {
                bytes: std::sync::Arc::from(Vec::<u8>::new()),
            });
        app.world_mut()
            .resource_mut::<SoundCatalog>()
            .0
            .insert("muster:priority_alert".into(), handle);

        app.update();

        let alerts = {
            let world = app.world_mut();
            let mut query = world.query::<(Entity, &AudioCategoryPlayer, &AudioIdentity)>();
            query
                .iter(world)
                .filter(|(_, category, _)| category.0 == VolumeCategory::Alerts)
                .map(|(entity, _, identity)| (entity, identity.0.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(alerts.len(), 2, "the simultaneous alert cap remains two");
        assert!(
            !alerts.iter().any(|(entity, _)| *entity == low),
            "the lower priority live alert is retired"
        );
        assert!(alerts.iter().any(|(_, id)| id == "muster:priority_alert"));
    }

    // ---- API 0.2.19 and rows H16, H20: the voice cap, the distance, the alert gap, the click ----

    /// An app with the real audio plugin, the switch on, and a catalog of the given ids.
    fn rules_app(fixture: &Fixture, ids: &[&str], rules: AudioRules) -> App {
        let mut app = App::new();
        app.insert_resource(sound_on_root(fixture))
            .add_plugins(AudioPlugin)
            .insert_resource(AudioFeed::default())
            .insert_resource(NoticesFeed::default())
            .insert_resource(FrameFeedback::default())
            .insert_resource(crate::fx::emitters::EffectSounds::default())
            .insert_resource(rules);
        for id in ids {
            let handle = app
                .world_mut()
                .resource_mut::<Assets<AudioSource>>()
                .add(AudioSource {
                    bytes: std::sync::Arc::from(Vec::<u8>::new()),
                });
            app.world_mut()
                .resource_mut::<SoundCatalog>()
                .0
                .insert((*id).into(), handle);
        }
        app
    }

    fn effect_request(id: &str, distance: f32) -> crate::fx::emitters::EffectSoundRequest {
        crate::fx::emitters::EffectSoundRequest {
            sound: StartedSound {
                id: id.into(),
                category: "effects".into(),
                priority: 0,
            },
            distance,
        }
    }

    fn players(app: &mut App, category: VolumeCategory) -> Vec<(String, Option<f32>)> {
        let world = app.world_mut();
        let mut query = world.query::<(
            &AudioCategoryPlayer,
            &AudioIdentity,
            Option<&EffectLoudness>,
        )>();
        let mut found: Vec<_> = query
            .iter(world)
            .filter(|(player, _, _)| player.0 == category)
            .map(|(_, id, loudness)| (id.0.clone(), loudness.map(|loudness| loudness.0)))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.partial_cmp(&b.1).unwrap()));
        found
    }

    #[test]
    fn an_effect_sound_falls_with_the_distance_and_is_silent_at_the_audible_range() {
        let fixture = Fixture::new(SOUND_ON);
        let mut app = rules_app(
            &fixture,
            &["pkg:boom"],
            AudioRules {
                audible_range: Some(30.0),
                ..Default::default()
            },
        );
        app.world_mut()
            .resource_mut::<crate::fx::emitters::EffectSounds>()
            .0
            .extend([
                effect_request("pkg:boom", 0.0),
                effect_request("pkg:boom", 15.0),
                effect_request("pkg:boom", 30.0),
                effect_request("pkg:boom", 80.0),
            ]);
        app.update();
        let found = players(&mut app, VolumeCategory::Effects);
        assert_eq!(
            found,
            [
                ("pkg:boom".to_string(), Some(0.25)),
                ("pkg:boom".to_string(), Some(1.0))
            ],
            "the sounds at the range and beyond it are silent, and are not played"
        );
    }

    #[test]
    fn with_no_audible_range_an_effect_sound_keeps_its_full_loudness_at_any_distance() {
        let fixture = Fixture::new(SOUND_ON);
        let mut app = rules_app(&fixture, &["pkg:boom"], AudioRules::default());
        app.world_mut()
            .resource_mut::<crate::fx::emitters::EffectSounds>()
            .0
            .push(effect_request("pkg:boom", 500.0));
        app.update();
        assert_eq!(
            players(&mut app, VolumeCategory::Effects),
            [("pkg:boom".to_string(), Some(1.0))]
        );
    }

    #[test]
    fn effects_voices_caps_the_effect_sounds_and_a_louder_one_replaces_the_quietest() {
        let fixture = Fixture::new(SOUND_ON);
        let mut app = rules_app(
            &fixture,
            &["pkg:boom"],
            AudioRules {
                effects_voices: Some(2),
                audible_range: Some(100.0),
                ..Default::default()
            },
        );
        // Three sounds arrive in one frame: the third is not louder than the quietest of two.
        app.world_mut()
            .resource_mut::<crate::fx::emitters::EffectSounds>()
            .0
            .extend([
                effect_request("pkg:boom", 10.0),
                effect_request("pkg:boom", 20.0),
                effect_request("pkg:boom", 90.0),
            ]);
        app.update();
        assert_eq!(
            players(&mut app, VolumeCategory::Effects).len(),
            2,
            "the cap is two"
        );
        // A sound that is nearer than both takes the place of the quietest.
        app.world_mut()
            .resource_mut::<crate::fx::emitters::EffectSounds>()
            .0
            .push(effect_request("pkg:boom", 0.0));
        app.update();
        app.update();
        let loudness: Vec<f32> = players(&mut app, VolumeCategory::Effects)
            .into_iter()
            .map(|(_, loudness)| loudness.unwrap())
            .collect();
        assert_eq!(loudness.len(), 2, "still two voices: {loudness:?}");
        assert!(
            loudness.contains(&1.0),
            "the near sound plays: {loudness:?}"
        );
        assert!(
            loudness
                .iter()
                .any(|loudness| (loudness - 0.81).abs() < 1e-6),
            "the voice at distance 10 stays: {loudness:?}"
        );
        assert!(
            !loudness
                .iter()
                .any(|loudness| (loudness - 0.64).abs() < 1e-6),
            "the quietest voice (distance 20, loudness 0.64) was replaced: {loudness:?}"
        );
    }

    #[test]
    fn the_default_cap_of_effect_voices_is_the_engine_default() {
        let fixture = Fixture::new(SOUND_ON);
        let mut app = rules_app(&fixture, &["pkg:boom"], AudioRules::default());
        app.world_mut()
            .resource_mut::<crate::fx::emitters::EffectSounds>()
            .0
            .extend((0..40).map(|_| effect_request("pkg:boom", 0.0)));
        app.update();
        assert_eq!(
            players(&mut app, VolumeCategory::Effects).len(),
            DEFAULT_EFFECTS_VOICES
        );
    }

    #[test]
    fn a_button_click_plays_the_sound_of_the_package_once_for_any_number_of_clicks() {
        let fixture = Fixture::new(SOUND_ON);
        let mut app = rules_app(
            &fixture,
            &["pkg:ui_click"],
            AudioRules {
                button_click: Some("pkg:ui_click".into()),
                ..Default::default()
            },
        );
        app.update();
        assert!(
            players(&mut app, VolumeCategory::Effects).is_empty(),
            "no click, no sound"
        );
        app.world_mut().resource_mut::<ButtonClicks>().0 = 3;
        app.update();
        assert_eq!(
            players(&mut app, VolumeCategory::Effects),
            [("pkg:ui_click".to_string(), None)],
            "the click is not a visual-effect sound: no loudness, no cap"
        );
        assert_eq!(app.world().resource::<ButtonClicks>().0, 0);
    }

    #[test]
    fn no_click_plays_when_the_package_declares_none_or_the_sound_is_off() {
        let fixture = Fixture::new(SOUND_ON);
        let mut none = rules_app(&fixture, &["pkg:ui_click"], AudioRules::default());
        none.world_mut().resource_mut::<ButtonClicks>().0 = 1;
        none.update();
        assert!(players(&mut none, VolumeCategory::Effects).is_empty());
        // A settings document with no switch: the sound is off (the first state of the game).
        let off_fixture = Fixture::new("{}");
        let mut off = rules_app(
            &off_fixture,
            &["pkg:ui_click"],
            AudioRules {
                button_click: Some("pkg:ui_click".into()),
                ..Default::default()
            },
        );
        off.world_mut().resource_mut::<ButtonClicks>().0 = 1;
        off.update();
        assert!(players(&mut off, VolumeCategory::Effects).is_empty());
    }

    #[test]
    fn the_alert_gap_holds_back_a_second_alert_sound_unless_it_has_a_higher_priority() {
        let fixture = Fixture::new(SOUND_ON);
        let mut app = rules_app(
            &fixture,
            &["pkg:a", "pkg:b", "pkg:c"],
            AudioRules {
                alert_sound_gap_secs: Some(600.0),
                ..Default::default()
            },
        );
        let alert = |id: &str, priority: i16| FrameFeedback {
            audio_started: vec![StartedSound {
                id: id.into(),
                category: "alerts".into(),
                priority,
            }],
            ..Default::default()
        };
        *app.world_mut().resource_mut::<FrameFeedback>() = alert("pkg:a", 5);
        app.update();
        *app.world_mut().resource_mut::<FrameFeedback>() = alert("pkg:b", 5);
        app.update();
        let ids: Vec<String> = players(&mut app, VolumeCategory::Alerts)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids, ["pkg:a"], "the second alert is inside the gap");
        *app.world_mut().resource_mut::<FrameFeedback>() = alert("pkg:c", 9);
        app.update();
        let ids: Vec<String> = players(&mut app, VolumeCategory::Alerts)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids, ["pkg:a", "pkg:c"], "a higher priority passes the gap");
    }

    #[test]
    fn with_no_alert_gap_two_alert_sounds_in_a_row_both_play() {
        let fixture = Fixture::new(SOUND_ON);
        let mut app = rules_app(&fixture, &["pkg:a", "pkg:b"], AudioRules::default());
        for id in ["pkg:a", "pkg:b"] {
            *app.world_mut().resource_mut::<FrameFeedback>() = FrameFeedback {
                audio_started: vec![StartedSound {
                    id: id.into(),
                    category: "alerts".into(),
                    priority: 5,
                }],
                ..Default::default()
            };
            app.update();
        }
        assert_eq!(players(&mut app, VolumeCategory::Alerts).len(), 2);
    }

    #[test]
    fn only_an_enabled_button_of_the_package_counts_as_a_click() {
        use crate::widgets::primitives::{WidgetAction, WidgetButtonAction, WidgetEnabled};
        let fixture = Fixture::new(SOUND_ON);
        let mut app = rules_app(&fixture, &[], AudioRules::default());
        let action = || WidgetButtonAction(WidgetAction::Input { name: "x".into() });
        let package_button = app.world_mut().spawn((action(), WidgetEnabled(true))).id();
        let disabled_button = app.world_mut().spawn((action(), WidgetEnabled(false))).id();
        let engine_button = app.world_mut().spawn_empty().id();
        for entity in [disabled_button, engine_button] {
            app.world_mut()
                .trigger(bevy::ui_widgets::Activate { entity });
        }
        assert_eq!(
            app.world().resource::<ButtonClicks>().0,
            0,
            "a menu button or a disabled button is no click"
        );
        app.world_mut().trigger(bevy::ui_widgets::Activate {
            entity: package_button,
        });
        app.world_mut().trigger(bevy::ui_widgets::Activate {
            entity: package_button,
        });
        assert_eq!(app.world().resource::<ButtonClicks>().0, 2);
    }

    #[test]
    fn music_volume_is_a_category_with_its_own_gain_under_the_master() {
        let settings = VolumeSettings {
            master: 0.5,
            music: 0.4,
            ..Default::default()
        };
        assert!((settings.gain(VolumeCategory::Music) - 0.2).abs() < f32::EPSILON);
        assert_eq!(category_name(VolumeCategory::Music), "music");
        assert_eq!(parse_category("music"), Some(VolumeCategory::Music));
    }
}

#[cfg(target_family = "wasm")]
fn refresh_browser_audio_state(mut feed: ResMut<AudioFeed>) {
    use wasm_bindgen::JsCast;
    let snapshot = js_sys::Reflect::get(&js_sys::global(), &"__turts_audio_snapshot".into())
        .ok()
        .and_then(|value| value.dyn_into::<js_sys::Function>().ok())
        .and_then(|function| function.call0(&js_sys::global()).ok());
    let Some(snapshot) = snapshot else {
        feed.context_state = None;
        feed.context_states.clear();
        feed.gesture_seen = false;
        return;
    };
    let states = js_sys::Reflect::get(&snapshot, &"states".into())
        .ok()
        .and_then(|value| value.dyn_into::<js_sys::Array>().ok())
        .map(|array| {
            array
                .iter()
                .filter_map(|value| value.as_string())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    feed.gesture_seen = js_sys::Reflect::get(&snapshot, &"gesture_seen".into())
        .ok()
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    feed.context_state = if states.is_empty() {
        None
    } else if states.iter().all(|state| state == "running") {
        Some("running".into())
    } else if states.iter().any(|state| state == "suspended") {
        Some("suspended".into())
    } else {
        Some("closed".into())
    };
    feed.context_states = states;
}

#[cfg(all(test, not(target_family = "wasm")))]
mod control_settings_persistence_contract {
    use super::isolated_settings::Fixture;
    use super::*;

    impl Fixture {
        fn app(&self) -> App {
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .insert_resource(crate::persist::PersistenceConfigRoot(Some(self.0.clone())))
                .init_resource::<VolumeSettings>()
                .init_resource::<SettingsPersistence>()
                .init_resource::<FrameFeedback>()
                .init_resource::<NoticesFeed>()
                .init_resource::<crate::client_shell::ClientSettings>()
                .init_resource::<crate::visuals::HealthDisplay>()
                .init_resource::<crate::core_adapter::CorePreferences>();
            register_settings_systems(&mut app);
            app
        }
    }
    fn valid_document() -> &'static str {
        r#"{"audio":{"master":0.35,"voice":0.2,"alerts":0.6,"effects":0.8},"controls":{"scroll_speed":2.0,"edge_scroll":false,"ui_scale":1.25,"cursor_lock":true,"double_click_ms":650,"double_click_pixels":6.0,"health_mode":"always","future":"keep"},"unknown":{"keep":true}}"#
    }

    #[derive(Resource, Default)]
    struct FirstCoreSettings(Option<(f32, f32, f32)>);

    fn observe_first_core_settings(
        controls: Res<crate::client_shell::ClientSettings>,
        preferences: Res<crate::core_adapter::CorePreferences>,
        volume: Res<VolumeSettings>,
        mut seen: ResMut<FirstCoreSettings>,
    ) {
        if seen.0.is_none() {
            seen.0 = Some((
                controls.scroll_speed,
                preferences.interaction.double_click_pixels,
                volume.master,
            ));
        }
    }

    #[test]
    fn stored_preferences_reach_the_first_core_input_before_feedback_and_save() {
        let fixture = Fixture::new(valid_document());
        let mut app = fixture.app();
        app.init_resource::<FirstCoreSettings>()
            .configure_sets(
                Update,
                crate::core_adapter::CoreAdapterSet.before(FeedbackSet),
            )
            .add_systems(
                Update,
                observe_first_core_settings.in_set(crate::core_adapter::CoreAdapterSet),
            );
        app.update();
        assert_eq!(
            app.world().resource::<VolumeSettings>().master,
            0.35,
            "isolated file was actually loaded"
        );
        assert_eq!(
            app.world().resource::<FirstCoreSettings>().0,
            Some((2.0, 6.0, 0.35)),
            "saved preferences must reach the first Core input before feedback or save"
        );
    }

    #[test]
    fn existing_settings_bootstrap_restores_control_resources_from_the_isolated_native_store() {
        let fixture = Fixture::new(valid_document());
        let mut app = fixture.app();
        app.update();
        assert_eq!(
            app.world().resource::<VolumeSettings>().master,
            0.35,
            "actual injected store must load before judging controls"
        );
        let controls = app
            .world()
            .resource::<crate::client_shell::ClientSettings>();
        assert_eq!(
            controls.scroll_speed, 2.0,
            "stored scroll speed must survive client startup"
        );
        assert!(!controls.edge_scroll);
        assert_eq!(controls.ui_scale, 1.25);
        assert!(controls.cursor_lock);
        assert_eq!(controls.double_click_ms, 650);
        assert!(matches!(
            app.world().resource::<crate::visuals::HealthDisplay>().0,
            crate::visuals::HealthMode::Always
        ));
        let preferences = app
            .world()
            .resource::<crate::core_adapter::CorePreferences>();
        assert_eq!(preferences.interaction.double_click_pixels, 6.0);
        assert_eq!(preferences.interaction.double_click_ms, 650);
        assert!(app.world().resource::<NoticesFeed>().0.is_empty());
        assert_eq!(
            fixture.json(),
            serde_json::from_str::<serde_json::Value>(valid_document()).unwrap(),
            "bootstrap does not rewrite a valid document"
        );
    }

    #[test]
    fn control_edits_persist_through_the_existing_settings_owner_and_preserve_other_fields() {
        let fixture = Fixture::new(valid_document());
        let mut app = fixture.app();
        app.update();
        {
            let mut settings = app
                .world_mut()
                .resource_mut::<crate::client_shell::ClientSettings>();
            settings.scroll_speed = 1.75;
            settings.edge_scroll = true;
            settings.ui_scale = 1.0;
            settings.cursor_lock = false;
            settings.double_click_ms = 450;
        }
        app.world_mut()
            .resource_mut::<crate::visuals::HealthDisplay>()
            .0 = crate::visuals::HealthMode::Selected;
        app.world_mut()
            .resource_mut::<crate::core_adapter::CorePreferences>()
            .interaction
            .double_click_pixels = 5.0;
        app.update();
        let saved = fixture.json();
        assert_eq!(
            saved["controls"]["scroll_speed"], 1.75,
            "actual client control edits must write the existing settings document"
        );
        assert_eq!(saved["controls"]["health_mode"], "selected");
        assert_eq!(saved["controls"]["double_click_pixels"], 5.0);
        assert_eq!(saved["controls"]["future"], "keep");
        assert_eq!(saved["unknown"]["keep"], true);
        let original = serde_json::from_str::<serde_json::Value>(valid_document()).unwrap();
        assert_eq!(
            saved["audio"], original["audio"],
            "a control edit preserves every audio field"
        );
        let mut reloaded = fixture.app();
        reloaded.update();
        assert_eq!(
            reloaded
                .world()
                .resource::<crate::client_shell::ClientSettings>()
                .scroll_speed,
            1.75
        );
        assert!(
            !reloaded
                .world()
                .resource::<crate::client_shell::ClientSettings>()
                .cursor_lock
        );
        assert_eq!(
            reloaded
                .world()
                .resource::<crate::core_adapter::CorePreferences>()
                .interaction
                .double_click_pixels,
            5.0
        );
    }

    #[test]
    fn legacy_audio_defaults_controls_and_each_corrupt_value_emits_one_notice() {
        for (json, corrupt) in [
            (r#"{"audio":{"master":0.35}}"#, false),
            (
                r#"{"audio":{"master":0.35},"controls":{"ui_scale":"bad"}}"#,
                true,
            ),
            (
                r#"{"audio":{"master":0.35},"controls":{"health_mode":"unknown"}}"#,
                true,
            ),
            ("{not-json", true),
        ] {
            let fixture = Fixture::new(json);
            let mut app = fixture.app();
            for _ in 0..3 {
                app.update();
            }
            assert_eq!(
                app.world()
                    .resource::<crate::client_shell::ClientSettings>()
                    .scroll_speed,
                1.0,
                "defaults for {json}"
            );
            assert_eq!(
                app.world().resource::<NoticesFeed>().0.len(),
                usize::from(corrupt),
                "exactly one notice per corrupt settings value for {json}"
            );
            assert_eq!(
                app.world().resource::<VolumeSettings>().master,
                if corrupt { 1.0 } else { 0.35 },
                "audio shares the same corrupt-value decision for {json}"
            );
        }
    }

    const LEVELS_NO_FLAG: &str =
        r#"{"audio":{"master":0.35,"voice":0.2,"alerts":0.6,"effects":0.8},"future":{"keep":1}}"#;
    const LEVELS_ON: &str = r#"{"audio":{"master":0.35,"voice":0.2,"alerts":0.6,"effects":0.8,"sound_on":true},"future":{"keep":1}}"#;
    const ALERT: &str = "muster:muster_alert";

    /// The real audio plugin on an isolated settings root, with one sound in the catalog.
    fn audio_app(fixture: &Fixture) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(crate::persist::PersistenceConfigRoot(Some(
                fixture.0.clone(),
            )))
            .insert_resource(AudioFeed::default())
            .insert_resource(NoticesFeed::default())
            .insert_resource(FrameFeedback::default())
            .add_plugins(AudioPlugin);
        let handle = app
            .world_mut()
            .resource_mut::<Assets<AudioSource>>()
            .add(AudioSource {
                bytes: std::sync::Arc::from(Vec::<u8>::new()),
            });
        app.world_mut()
            .resource_mut::<SoundCatalog>()
            .0
            .insert(ALERT.into(), handle);
        app
    }

    fn request_alert(app: &mut App) {
        app.world_mut()
            .resource_mut::<FrameFeedback>()
            .audio_started = vec![StartedSound {
            id: ALERT.into(),
            category: "alerts".into(),
            priority: 10,
        }];
    }

    fn clear_requests(app: &mut App) {
        app.world_mut()
            .resource_mut::<FrameFeedback>()
            .audio_started
            .clear();
    }

    fn player_count(app: &mut App) -> usize {
        let world = app.world_mut();
        world.query::<&AudioCategoryPlayer>().iter(world).count()
    }

    fn set_sound(app: &mut App, on: bool) {
        app.world_mut().resource_mut::<VolumeSettings>().sound_on = on;
    }

    #[test]
    fn with_the_sound_off_no_player_starts_and_a_request_is_not_queued_for_later() {
        let fixture = Fixture::new(LEVELS_NO_FLAG);
        let mut app = audio_app(&fixture);
        request_alert(&mut app);
        app.update();
        assert!(
            !app.world().resource::<VolumeSettings>().sound_on,
            "a stored profile with no flag loads with the sound off"
        );
        assert_eq!(
            player_count(&mut app),
            0,
            "no sink starts while the sound is off"
        );
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(
            player_count(&mut app),
            0,
            "a held request still starts nothing"
        );

        // The alert is over. Turn the sound on. The alert that came while the sound was off
        // must not start now.
        clear_requests(&mut app);
        set_sound(&mut app, true);
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(
            player_count(&mut app),
            0,
            "the alert from the silent period is not queued"
        );
        request_alert(&mut app);
        app.update();
        assert_eq!(
            player_count(&mut app),
            1,
            "a new alert plays with the sound on"
        );
    }

    #[test]
    fn a_stored_sound_on_flag_starts_the_requested_sound_at_the_slider_gain() {
        let fixture = Fixture::new(LEVELS_ON);
        let mut app = audio_app(&fixture);
        request_alert(&mut app);
        app.update();
        assert!(app.world().resource::<VolumeSettings>().sound_on);
        assert_eq!(player_count(&mut app), 1);
        let world = app.world_mut();
        let mut query = world.query::<&PlaybackSettings>();
        let gain = query.single(world).unwrap().volume.to_linear();
        assert!(
            (gain - 0.35 * 0.6).abs() < 1e-6,
            "the sound keeps the slider gain (master times alerts), not a hidden zero: {gain}"
        );
    }

    #[test]
    fn turning_the_sound_off_stops_a_sound_that_is_playing() {
        let fixture = Fixture::new(LEVELS_ON);
        let mut app = audio_app(&fixture);
        request_alert(&mut app);
        app.update();
        clear_requests(&mut app);
        assert_eq!(player_count(&mut app), 1);
        set_sound(&mut app, false);
        app.update();
        assert_eq!(
            player_count(&mut app),
            0,
            "off removes the live player, so it cannot be heard when the sound comes back"
        );
        set_sound(&mut app, true);
        app.update();
        assert_eq!(player_count(&mut app), 0);
    }

    #[test]
    fn the_debug_audio_state_shows_the_sound_flag() {
        let fixture = Fixture::new(LEVELS_ON);
        let mut app = audio_app(&fixture);
        app.update();
        assert!(app.world().resource::<AudioFeed>().sound_on);
        set_sound(&mut app, false);
        app.update();
        assert!(!app.world().resource::<AudioFeed>().sound_on);
        let json = serde_json::to_value(app.world().resource::<AudioFeed>()).unwrap();
        assert_eq!(json["sound_on"], false);
    }

    #[test]
    fn the_switch_is_saved_with_the_levels_and_survives_a_new_session() {
        let fixture = Fixture::new(LEVELS_NO_FLAG);
        let mut app = audio_app(&fixture);
        app.update();
        set_sound(&mut app, true);
        app.update();
        let saved = fixture.json();
        assert_eq!(saved["audio"]["sound_on"], true, "the switch is saved");
        assert_eq!(saved["future"]["keep"], 1, "other fields stay");
        assert_eq!(
            saved["audio"]["master"]
                .as_f64()
                .map(|v| (v * 100.0).round()),
            Some(35.0)
        );
        set_sound(&mut app, false);
        app.update();
        assert_eq!(fixture.json()["audio"]["sound_on"], false);
        set_sound(&mut app, true);
        app.update();

        let mut next = audio_app(&fixture);
        next.update();
        let volumes = *next.world().resource::<VolumeSettings>();
        assert!(
            volumes.sound_on,
            "the next session starts with the sound on"
        );
        assert_eq!(
            (
                volumes.master,
                volumes.voice,
                volumes.alerts,
                volumes.effects
            ),
            (0.35, 0.2, 0.6, 0.8),
            "the slider values are kept across off and on"
        );
    }
}
