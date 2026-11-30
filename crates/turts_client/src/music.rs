//! The music of a match (API 0.2.19). A package declares a playlist and, optionally, a stinger
//! for victory and for defeat (`InterfaceDef::music`). The client plays the playlist while the
//! player is in a match and the sound switch is on, in order or shuffled, and it starts the list
//! again when it ends. Two tracks overlap in a fade. When the match ends, the playlist fades out
//! and the stinger of the result plays. Industry practice: every shipped RTS has a playlist with
//! its own volume slider, and a short piece for a win and for a loss.
//!
//! `Director` is the pure state machine (no Bevy type): its tests need no window and no audio
//! device. `drive_music` is the Bevy system that follows its orders with audio players.

use crate::{
    audio::{AudioCategoryPlayer, AudioIdentity, AudioRequestFrame, FadeLevel, SoundCatalog},
    debug_feed::AudioFeed,
    feedback::qualify_sound,
    ingest::ReplicaState,
    join::AcquiredPackages,
    volume_settings::{VolumeCategory, VolumeSettings},
};
use bevy::{
    audio::{AudioPlayer as BevyAudioPlayer, PlaybackSettings, Volume},
    prelude::*,
};
use turts_mod_api::{InterfaceDef, PlaylistOrder};
use turts_net_protocol::Outcome;

/// The least age of a track before the next one may start after it ended by itself.
const MIN_TRACK_SECS: f64 = 1.0;
/// A track that lived less than this long and whose length is not known ended early.
const EARLY_END_SECS: f64 = 5.0;
/// The most seconds between two starts when the tracks keep ending early.
const MAX_BACKOFF_SECS: f64 = 60.0;

/// The wait before the next start after `failures` early ends in a row: 2, 4, 8, 16, 32 and then 60
/// seconds. The wait counts from the start of the track that ended early, in the seconds of the
/// frame clock, so a device that ends every track at once (the null audio device of a test browser)
/// gives a few starts in a minute, not one in each second. Industry practice: a media player that
/// meets a track it cannot play backs off, and stops after a few tries.
fn backoff_secs(failures: u32) -> f64 {
    (MIN_TRACK_SECS * f64::from(2_u32.saturating_pow(failures.min(16)))).min(MAX_BACKOFF_SECS)
}

/// A track of the plan: the qualified sound id and its length in seconds (`None` when the
/// header of the file gives none; the player then waits for the track to end).
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub id: String,
    pub secs: Option<f32>,
}

/// What the package declares, with the ids qualified and the lengths read from the files.
#[derive(Clone, Debug, PartialEq)]
pub struct MusicPlan {
    pub tracks: Vec<Track>,
    pub shuffle: bool,
    pub fade: f32,
    pub victory: Option<Track>,
    pub defeat: Option<Track>,
}

impl MusicPlan {
    /// The plan of an interface, or `None` when it declares no playlist and no stinger.
    pub fn from_interface(
        interface: &InterfaceDef,
        package: &Option<String>,
        music: &std::collections::BTreeMap<String, std::sync::Arc<[u8]>>,
    ) -> Option<Self> {
        let def = interface.music.as_ref()?;
        let track = |id: &String| {
            let id = qualify_sound(package, id);
            let secs = music
                .get(&id)
                .and_then(|bytes| turts_mod_runtime::asset_headers::ogg_duration_seconds(bytes))
                .map(|secs| secs as f32);
            Track { id, secs }
        };
        let plan = Self {
            tracks: def.playlist.iter().map(track).collect(),
            shuffle: def.order == PlaylistOrder::Shuffle,
            fade: def.fade_secs.max(0.0),
            victory: def.victory.as_ref().map(track),
            defeat: def.defeat.as_ref().map(track),
        };
        (!plan.tracks.is_empty() || plan.victory.is_some() || plan.defeat.is_some()).then_some(plan)
    }

    /// The fade of one track: the fade of the plan, but at most half of the track.
    fn fade_of(&self, track: &Track) -> f32 {
        track
            .secs
            .map_or(self.fade, |secs| self.fade.min(secs / 2.0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Playlist,
    Stinger,
}

/// An order of the director to the audio layer.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Start a voice. It rises from silence over `fade_in` seconds.
    Start {
        track: Track,
        fade_in: f32,
        role: Role,
    },
    /// Let the voices of the playlist fall to silence over `secs` seconds, then end them.
    FadeOut { secs: f32 },
    /// End every voice now.
    Stop,
}

/// What the director needs to know in one frame.
#[derive(Clone, Copy, Debug)]
pub struct Input {
    /// Seconds on one clock that only goes forward.
    pub now: f64,
    /// The sound switch is on and the browser lets audio run.
    pub allowed: bool,
    /// The player is in a match.
    pub in_match: bool,
    /// The result of the match, when it has ended.
    pub outcome: Option<Outcome>,
    /// The voice that the last `Start` of the playlist made still plays.
    pub current_alive: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Idle,
    Playing { started: f64, track: Track },
    Finished,
}

/// The state machine of the playlist. One value for each match.
#[derive(Debug)]
pub struct Director {
    plan: MusicPlan,
    phase: Phase,
    order: Vec<usize>,
    cursor: usize,
    rng: u64,
    /// The tracks in a row that ended early. A track that plays to its end sets it to 0.
    failures: u32,
    /// The time of the first frame in which the voice of the playing track was gone. The track is
    /// early or not by the time that it lived until then, not by the time that this frame comes.
    dead_at: Option<f64>,
}

impl Director {
    pub fn new(plan: MusicPlan, seed: u64) -> Self {
        let mut director = Self {
            plan,
            phase: Phase::Idle,
            order: Vec::new(),
            cursor: 0,
            rng: seed | 1,
            failures: 0,
            dead_at: None,
        };
        director.new_round(None);
        director
    }

    /// `idle`, `playing` or `finished`, for the debug feed.
    pub fn phase_name(&self) -> &'static str {
        match self.phase {
            Phase::Idle => "idle",
            Phase::Playing { .. } => "playing",
            Phase::Finished => "finished",
        }
    }

    /// The id of the track that plays now.
    pub fn current_track(&self) -> Option<&str> {
        match &self.phase {
            Phase::Playing { track, .. } => Some(&track.id),
            _ => None,
        }
    }

    fn next_u32(&mut self) -> u32 {
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 32) as u32
    }

    /// Start a round of the list. In a shuffle the first track is never `avoid` (the last track
    /// of the round before).
    fn new_round(&mut self, avoid: Option<usize>) {
        let count = self.plan.tracks.len();
        self.order = (0..count).collect();
        if self.plan.shuffle && count > 1 {
            for index in (1..count).rev() {
                let other = self.next_u32() as usize % (index + 1);
                self.order.swap(index, other);
            }
            if Some(self.order[0]) == avoid {
                let other = 1 + self.next_u32() as usize % (count - 1);
                self.order.swap(0, other);
            }
        }
        self.cursor = 0;
    }

    fn current_index(&self) -> Option<usize> {
        self.order.get(self.cursor).copied()
    }

    fn start_current(&mut self, now: f64, fade_in: Option<f32>, actions: &mut Vec<Action>) {
        let Some(index) = self.current_index() else {
            return;
        };
        let track = self.plan.tracks[index].clone();
        let fade_in = fade_in.unwrap_or_else(|| self.plan.fade_of(&track));
        actions.push(Action::Start {
            track: track.clone(),
            fade_in,
            role: Role::Playlist,
        });
        self.dead_at = None;
        self.phase = Phase::Playing {
            started: now,
            track,
        };
    }

    fn advance(&mut self) {
        let last = self.current_index();
        self.cursor += 1;
        if self.cursor >= self.order.len() {
            self.new_round(last);
        }
    }

    /// One frame. The orders come in the order that the audio layer must follow them.
    pub fn step(&mut self, input: Input) -> Vec<Action> {
        let mut actions = Vec::new();
        if self.phase == Phase::Finished {
            return actions;
        }
        if input.in_match
            && let Some(outcome) = input.outcome
        {
            if matches!(self.phase, Phase::Playing { .. }) {
                actions.push(Action::FadeOut {
                    secs: self.plan.fade,
                });
            }
            let stinger = match outcome {
                Outcome::Victory => self.plan.victory.clone(),
                Outcome::Defeat => self.plan.defeat.clone(),
                Outcome::Draw => None,
            };
            if input.allowed
                && let Some(track) = stinger
            {
                actions.push(Action::Start {
                    track,
                    fade_in: 0.0,
                    role: Role::Stinger,
                });
            }
            self.phase = Phase::Finished;
            return actions;
        }
        if !input.in_match {
            if matches!(self.phase, Phase::Playing { .. }) {
                self.phase = Phase::Idle;
                actions.push(Action::FadeOut {
                    secs: self.plan.fade,
                });
            }
            return actions;
        }
        if !input.allowed {
            // The switch is off, or the browser does not let audio run: no voice plays. The
            // list keeps its place, and the same track starts again when sound comes back.
            if matches!(self.phase, Phase::Playing { .. }) {
                self.phase = Phase::Idle;
                actions.push(Action::Stop);
            }
            return actions;
        }
        match self.phase.clone() {
            Phase::Idle => self.start_current(input.now, None, &mut actions),
            Phase::Playing { started, track } => {
                let fade = self.plan.fade_of(&track);
                if input.current_alive {
                    self.dead_at = None;
                }
                if !input.current_alive {
                    // The voice ended by itself (a file that does not decode, or an audio device
                    // that takes the sound at once). The report of the sink is not trusted: the
                    // wall time decides. A track that lived at least most of its length ended in
                    // the normal way and the next one follows after `MIN_TRACK_SECS`. A track that
                    // ended early makes the wait longer for each failure in a row, so a device
                    // that fails never gives a start in each second.
                    let dead_at = *self.dead_at.get_or_insert(input.now);
                    let lived = dead_at - started;
                    let expected = track.secs.map_or(EARLY_END_SECS, |secs| {
                        (f64::from(secs) - f64::from(fade) - 1.0).max(EARLY_END_SECS)
                    });
                    let early = lived < expected;
                    let failures = if early { self.failures + 1 } else { 0 };
                    let wait = if early {
                        backoff_secs(failures)
                    } else {
                        MIN_TRACK_SECS
                    };
                    if input.now - started >= wait {
                        self.failures = failures;
                        self.advance();
                        self.start_current(input.now, None, &mut actions);
                    }
                } else if let Some(secs) = track.secs
                    && input.now - started >= f64::from(secs - fade)
                {
                    self.advance();
                    actions.push(Action::FadeOut { secs: fade });
                    self.start_current(input.now, Some(fade), &mut actions);
                }
            }
            Phase::Finished => {}
        }
        actions
    }
}

/// The gain factor of a voice: it rises over `fade_in` seconds from `started`, and falls over
/// the seconds of `fade_out` (the time it began, the length) to 0.
pub fn fade_level(now: f64, started: f64, fade_in: f32, fade_out: Option<(f64, f32)>) -> f32 {
    let rise = if fade_in > 0.0 {
        ((now - started) / f64::from(fade_in)).clamp(0.0, 1.0) as f32
    } else {
        1.0
    };
    let fall = match fade_out {
        Some((since, secs)) if secs > 0.0 => {
            (1.0 - (now - since) / f64::from(secs)).clamp(0.0, 1.0) as f32
        }
        Some(_) => 0.0,
        None => 1.0,
    };
    rise * fall
}

/// One voice of the music: a playlist track, a track in its fade-out, or a stinger.
#[derive(Component, Debug)]
pub struct MusicVoice {
    pub role: Role,
    pub started: f64,
    pub fade_in: f32,
    pub fade_out: Option<(f64, f32)>,
}

/// What `collect_music_inputs` read from the match this frame.
#[derive(Resource, Default)]
pub struct MusicInputs {
    pub in_match: bool,
    pub match_id: Option<u64>,
    pub outcome: Option<Outcome>,
    /// The plan of the match, set only in the frame in which the match changes.
    pub new_plan: Option<MusicPlan>,
}

#[derive(Resource, Default)]
pub struct MusicRuntime {
    director: Option<Director>,
    match_id: Option<u64>,
    current: Option<Entity>,
}

pub(crate) fn collect_music_inputs(
    state: Option<Res<ReplicaState>>,
    acquired: Option<Res<AcquiredPackages>>,
    runtime: Res<MusicRuntime>,
    mut inputs: ResMut<MusicInputs>,
) {
    // No replica resource (a test app): the inputs stay as the test set them.
    let Some(state) = state.as_deref() else {
        return;
    };
    let joined = state.replica.as_ref().and(state.welcome);
    inputs.in_match = joined.is_some();
    inputs.match_id = joined.map(|welcome| welcome.match_id);
    inputs.outcome = state.replica.as_ref().and_then(|replica| replica.outcome());
    inputs.new_plan = None;
    if inputs.match_id.is_some() && inputs.match_id != runtime.match_id {
        inputs.new_plan = acquired.as_deref().and_then(|acquired| {
            let presentation = &acquired.0.presentation;
            presentation.interface.as_ref().and_then(|interface| {
                MusicPlan::from_interface(
                    interface,
                    &presentation.interface_package,
                    &presentation.music,
                )
            })
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn drive_music(
    mut commands: Commands,
    time: Option<Res<Time>>,
    settings: Res<VolumeSettings>,
    mut feed: ResMut<AudioFeed>,
    inputs: Res<MusicInputs>,
    catalog: Res<SoundCatalog>,
    frames: Option<Res<crate::core_adapter::FrameFeeds>>,
    mut runtime: ResMut<MusicRuntime>,
    mut voices: Query<(Entity, &mut MusicVoice, &mut FadeLevel)>,
) {
    let now = time.map_or(0.0, |time| time.elapsed_secs_f64());
    for (entity, voice, mut level) in &mut voices {
        let next = fade_level(now, voice.started, voice.fade_in, voice.fade_out);
        if voice.fade_out.is_some() && next <= 0.0 {
            commands.entity(entity).despawn();
        } else if level.0 != next {
            level.0 = next;
        }
    }
    if inputs.match_id != runtime.match_id {
        runtime.match_id = inputs.match_id;
        runtime.current = None;
        let seed = crate::options::random_player_id();
        runtime.director = inputs
            .new_plan
            .clone()
            .map(|plan| Director::new(plan, seed));
    }
    let allowed = settings.sound_on && audio_may_run(&feed);
    let current_alive = runtime
        .current
        .is_some_and(|entity| voices.get(entity).is_ok());
    let Some(director) = runtime.director.as_mut() else {
        feed.music_phase = None;
        feed.music_track = None;
        return;
    };
    let actions = director.step(Input {
        now,
        allowed,
        in_match: inputs.in_match,
        outcome: inputs.outcome,
        current_alive,
    });
    feed.music_phase = Some(director.phase_name().into());
    feed.music_track = director.current_track().map(str::to_owned);
    let request_frame = frames
        .as_deref()
        .map_or(0, |frames| frames.frame_index.saturating_add(1));
    for action in actions {
        match action {
            Action::Stop => {
                for (entity, ..) in &voices {
                    commands.entity(entity).despawn();
                }
                runtime.current = None;
            }
            Action::FadeOut { secs } => {
                for (entity, mut voice, _) in &mut voices {
                    if voice.role == Role::Playlist && voice.fade_out.is_none() {
                        if secs > 0.0 {
                            voice.fade_out = Some((now, secs));
                        } else {
                            commands.entity(entity).despawn();
                        }
                    }
                }
            }
            Action::Start {
                track,
                fade_in,
                role,
            } => {
                let Some(handle) = catalog.0.get(&track.id) else {
                    continue;
                };
                let level = fade_level(now, now, fade_in, None);
                let entity = commands
                    .spawn((
                        BevyAudioPlayer(handle.clone()),
                        PlaybackSettings::DESPAWN.with_volume(Volume::Linear(
                            settings.gain(VolumeCategory::Music) * level,
                        )),
                        AudioCategoryPlayer(VolumeCategory::Music, 0),
                        AudioIdentity(track.id.clone()),
                        AudioRequestFrame(request_frame),
                        FadeLevel(level),
                        MusicVoice {
                            role,
                            started: now,
                            fade_in,
                            fade_out: None,
                        },
                    ))
                    .id();
                if role == Role::Playlist {
                    runtime.current = Some(entity);
                }
            }
        }
    }
}

/// In the browser, audio runs only after a gesture, with every context running. Elsewhere there
/// is no such rule.
fn audio_may_run(_feed: &AudioFeed) -> bool {
    #[cfg(target_family = "wasm")]
    {
        crate::audio::browser_contexts_ready(&_feed.context_states, _feed.gesture_seen)
    }
    #[cfg(not(target_family = "wasm"))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, secs: f32) -> Track {
        Track {
            id: id.into(),
            secs: Some(secs),
        }
    }

    fn plan(shuffle: bool) -> MusicPlan {
        MusicPlan {
            tracks: vec![track("p:a", 10.0), track("p:b", 10.0), track("p:c", 10.0)],
            shuffle,
            fade: 2.0,
            victory: Some(track("p:win", 5.0)),
            defeat: Some(track("p:lose", 5.0)),
        }
    }

    fn frame(now: f64) -> Input {
        Input {
            now,
            allowed: true,
            in_match: true,
            outcome: None,
            current_alive: true,
        }
    }

    fn started(actions: &[Action]) -> Vec<&str> {
        actions
            .iter()
            .filter_map(|action| match action {
                Action::Start { track, .. } => Some(track.id.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_playlist_plays_in_order_crosses_a_fade_and_starts_again_at_its_end() {
        let mut director = Director::new(plan(false), 1);
        let mut order = Vec::new();
        // One step each 0.5 s for 50 s: the tracks last 10 s, the fade is 2 s.
        for step in 0..100 {
            let now = f64::from(step) * 0.5;
            let actions = director.step(frame(now));
            if let Some(first) = started(&actions).first() {
                order.push((now, first.to_string()));
            }
        }
        let names: Vec<&str> = order.iter().map(|(_, id)| id.as_str()).collect();
        assert_eq!(names, ["p:a", "p:b", "p:c", "p:a", "p:b", "p:c", "p:a"]);
        // The next track starts one fade before the end of the one that plays.
        let times: Vec<f64> = order.iter().map(|(now, _)| *now).collect();
        assert_eq!(times, [0.0, 8.0, 16.0, 24.0, 32.0, 40.0, 48.0]);
    }

    #[test]
    fn a_change_of_track_orders_the_fade_out_before_the_new_start() {
        let mut director = Director::new(plan(false), 1);
        let first = director.step(frame(0.0));
        assert_eq!(
            first,
            [Action::Start {
                track: track("p:a", 10.0),
                fade_in: 2.0,
                role: Role::Playlist
            }]
        );
        assert!(director.step(frame(7.9)).is_empty());
        let change = director.step(frame(8.0));
        assert_eq!(change[0], Action::FadeOut { secs: 2.0 });
        assert!(matches!(&change[1], Action::Start { track, fade_in, .. }
            if track.id == "p:b" && *fade_in == 2.0));
    }

    #[test]
    fn a_shuffle_plays_each_track_once_a_round_and_never_repeats_across_a_round() {
        for seed in 0..200 {
            let mut director = Director::new(plan(true), seed);
            let mut played = Vec::new();
            for step in 0..400 {
                let actions = director.step(frame(f64::from(step) * 0.5));
                played.extend(started(&actions).into_iter().map(str::to_owned));
            }
            assert!(played.len() >= 18, "seed {seed}: {played:?}");
            for round in played.as_chunks::<3>().0 {
                let mut sorted = round.to_vec();
                sorted.sort();
                sorted.dedup();
                assert_eq!(
                    sorted.len(),
                    3,
                    "seed {seed}: a round repeats a track: {round:?}"
                );
            }
            for pair in played.windows(2) {
                assert_ne!(
                    pair[0], pair[1],
                    "seed {seed}: the same track twice in a row"
                );
            }
        }
    }

    #[test]
    fn a_shuffle_is_not_always_the_same_order() {
        let first_rounds: std::collections::BTreeSet<Vec<String>> = (0..50)
            .map(|seed| {
                let mut director = Director::new(plan(true), seed);
                let mut played = Vec::new();
                for step in 0..60 {
                    let actions = director.step(frame(f64::from(step) * 0.5));
                    played.extend(started(&actions).into_iter().map(str::to_owned));
                }
                played
            })
            .collect();
        assert!(first_rounds.len() > 1);
    }

    #[test]
    fn no_voice_plays_while_sound_is_off_and_the_same_track_comes_back_with_sound() {
        let mut director = Director::new(plan(false), 1);
        let off = |now| Input {
            allowed: false,
            ..frame(now)
        };
        assert!(
            director.step(off(0.0)).is_empty(),
            "sound off: nothing starts"
        );
        assert_eq!(director.phase_name(), "idle");
        assert!(director.step(off(5.0)).is_empty());
        assert_eq!(started(&director.step(frame(6.0))), ["p:a"]);
        director.step(frame(14.0)); // crosses to p:b
        assert_eq!(director.current_track(), Some("p:b"));
        assert_eq!(director.step(off(15.0)), [Action::Stop]);
        assert_eq!(director.phase_name(), "idle");
        assert!(director.step(off(16.0)).is_empty());
        assert_eq!(
            started(&director.step(frame(17.0))),
            ["p:b"],
            "the list keeps its place"
        );
    }

    #[test]
    fn a_victory_fades_the_playlist_out_and_plays_the_stinger_once() {
        let mut director = Director::new(plan(false), 1);
        director.step(frame(0.0));
        let end = director.step(Input {
            outcome: Some(Outcome::Victory),
            ..frame(3.0)
        });
        assert_eq!(end[0], Action::FadeOut { secs: 2.0 });
        assert!(matches!(&end[1], Action::Start { track, fade_in, role }
            if track.id == "p:win" && *fade_in == 0.0 && *role == Role::Stinger));
        assert_eq!(director.phase_name(), "finished");
        for step in 0..100 {
            let again = director.step(Input {
                outcome: Some(Outcome::Victory),
                ..frame(4.0 + f64::from(step))
            });
            assert!(
                again.is_empty(),
                "the music does not start again after the result"
            );
        }
    }

    #[test]
    fn a_defeat_plays_the_defeat_stinger_and_a_draw_or_no_sound_plays_none() {
        let result = |outcome, allowed| {
            let mut director = Director::new(plan(false), 1);
            director.step(frame(0.0));
            director.step(Input {
                outcome: Some(outcome),
                allowed,
                ..frame(1.0)
            })
        };
        assert_eq!(started(&result(Outcome::Defeat, true)), ["p:lose"]);
        assert!(started(&result(Outcome::Draw, true)).is_empty());
        assert!(started(&result(Outcome::Victory, false)).is_empty());
        assert_eq!(result(Outcome::Draw, true), [Action::FadeOut { secs: 2.0 }]);
    }

    #[test]
    fn a_package_with_stingers_and_no_playlist_plays_only_the_stinger() {
        let mut plan = plan(false);
        plan.tracks.clear();
        let mut director = Director::new(plan, 1);
        assert!(director.step(frame(0.0)).is_empty());
        assert!(director.step(frame(30.0)).is_empty());
        let end = director.step(Input {
            outcome: Some(Outcome::Defeat),
            ..frame(31.0)
        });
        assert_eq!(started(&end), ["p:lose"]);
    }

    #[test]
    fn a_track_that_ends_at_once_does_not_make_a_new_voice_in_each_frame() {
        let mut director = Director::new(plan(false), 1);
        director.step(frame(0.0));
        let dead = |now| Input {
            current_alive: false,
            ..frame(now)
        };
        for step in 1..20 {
            let now = f64::from(step) * 0.1;
            assert!(
                director.step(dead(now)).is_empty(),
                "no new voice before the ended track is two seconds old (t = {now})"
            );
        }
        assert_eq!(started(&director.step(dead(2.0))), ["p:b"]);
    }

    /// The restart storm of the QA run (play ids 1 to 35 in 20 s): a sink that ends each track at
    /// once. Red when the wait between two starts stays at one second.
    #[test]
    fn a_sink_that_ends_every_track_at_once_gives_few_starts_by_wall_time() {
        let mut director = Director::new(plan(false), 1);
        let mut starts = Vec::new();
        let mut now = 0.0;
        while now <= 20.0 {
            let actions = director.step(Input {
                current_alive: false,
                ..frame(now)
            });
            starts.extend(actions.iter().filter_map(|action| match action {
                Action::Start { .. } => Some(now),
                _ => None,
            }));
            now += 0.05;
        }
        assert!(starts.len() <= 5, "starts in 20 s: {starts:?}");
        // The gaps grow: 2, 4, 8 seconds.
        let gaps: Vec<f64> = starts.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(
            gaps.windows(2).all(|pair| pair[1] >= pair[0] * 1.9),
            "{gaps:?}"
        );
        // Over ten minutes the starts stay rare: the wait ends at a minute.
        while now <= 600.0 {
            let actions = director.step(Input {
                current_alive: false,
                ..frame(now)
            });
            starts.extend(actions.iter().filter_map(|action| match action {
                Action::Start { .. } => Some(now),
                _ => None,
            }));
            now += 0.5;
        }
        assert!(starts.len() <= 16, "starts in 10 minutes: {}", starts.len());
    }

    /// A track that plays to its end and a voice that ends after that: the next track follows after
    /// one second and the count of failures starts again (no punishment for a normal end).
    #[test]
    fn a_track_that_plays_to_its_end_resets_the_backoff() {
        let mut director = Director::new(plan(false), 1);
        director.step(frame(0.0));
        // Two early ends.
        assert_eq!(
            started(&director.step(Input {
                current_alive: false,
                ..frame(2.0)
            })),
            ["p:b"]
        );
        assert_eq!(
            started(&director.step(Input {
                current_alive: false,
                ..frame(6.0)
            })),
            ["p:c"]
        );
        // The third track plays 9.4 s of its 10 s and ends: a normal end, the next one follows.
        assert_eq!(
            started(&director.step(Input {
                current_alive: false,
                ..frame(15.4)
            })),
            ["p:a"]
        );
        // The next one ends at once: the wait is 2 s again, not 8.
        assert!(
            director
                .step(Input {
                    current_alive: false,
                    ..frame(17.0)
                })
                .is_empty()
        );
        assert_eq!(
            started(&director.step(Input {
                current_alive: false,
                ..frame(17.5)
            })),
            ["p:b"]
        );
    }

    #[test]
    fn leaving_the_match_fades_out_and_a_voice_that_ended_is_followed_by_the_next_track() {
        let mut director = Director::new(plan(false), 1);
        director.step(frame(0.0));
        let gone = director.step(Input {
            current_alive: false,
            ..frame(4.0)
        });
        assert_eq!(
            started(&gone),
            ["p:b"],
            "the track ended early: the next one starts"
        );
        let left = director.step(Input {
            in_match: false,
            ..frame(5.0)
        });
        assert_eq!(left, [Action::FadeOut { secs: 2.0 }]);
        assert_eq!(director.phase_name(), "idle");
    }

    #[test]
    fn a_track_shorter_than_two_fades_uses_half_of_its_length() {
        let mut short = plan(false);
        short.tracks = vec![track("p:a", 3.0)];
        let mut director = Director::new(short, 1);
        let start = director.step(frame(0.0));
        assert!(matches!(&start[0], Action::Start { fade_in, .. } if *fade_in == 1.5));
        assert!(director.step(frame(1.4)).is_empty());
        let change = director.step(frame(1.5));
        assert_eq!(started(&change), ["p:a"], "a list of one track plays again");
    }

    #[test]
    fn the_fade_curve_rises_falls_and_ends_at_zero() {
        assert_eq!(fade_level(0.0, 0.0, 2.0, None), 0.0);
        assert!((fade_level(1.0, 0.0, 2.0, None) - 0.5).abs() < 1e-6);
        assert_eq!(fade_level(5.0, 0.0, 2.0, None), 1.0);
        assert_eq!(
            fade_level(5.0, 0.0, 0.0, None),
            1.0,
            "no fade-in: full at once"
        );
        assert!((fade_level(6.0, 0.0, 2.0, Some((5.0, 2.0))) - 0.5).abs() < 1e-6);
        assert_eq!(fade_level(7.0, 0.0, 2.0, Some((5.0, 2.0))), 0.0);
        assert_eq!(fade_level(5.0, 0.0, 2.0, Some((5.0, 0.0))), 0.0);
    }

    /// The interface of the package `holdfast`, with the music of the test.
    fn interface(music: Option<turts_mod_api::MusicDef>) -> InterfaceDef {
        let mut interface: InterfaceDef =
            ron::from_str(include_str!("../../../mods/holdfast/interface/hud.ron")).unwrap();
        interface.music = music;
        interface
    }

    fn music_def(order: PlaylistOrder) -> turts_mod_api::MusicDef {
        turts_mod_api::MusicDef {
            playlist: vec!["a".into(), "other:b".into()],
            order,
            fade_secs: 3.0,
            victory: Some("win".into()),
            defeat: None,
        }
    }

    #[test]
    fn the_plan_qualifies_the_ids_and_an_interface_with_no_music_has_no_plan() {
        let none = interface(None);
        assert_eq!(
            MusicPlan::from_interface(&none, &Some("pkg".into()), &Default::default()),
            None
        );
        let some = interface(Some(music_def(PlaylistOrder::Shuffle)));
        let plan =
            MusicPlan::from_interface(&some, &Some("pkg".into()), &Default::default()).unwrap();
        let ids: Vec<&str> = plan.tracks.iter().map(|track| track.id.as_str()).collect();
        assert_eq!(ids, ["pkg:a", "other:b"]);
        assert!(plan.shuffle);
        assert_eq!(plan.fade, 3.0);
        assert_eq!(
            plan.victory.map(|track| track.id),
            Some("pkg:win".to_string())
        );
        assert_eq!(plan.defeat, None);
        let mut empty = music_def(PlaylistOrder::InOrder);
        empty.playlist.clear();
        empty.victory = None;
        assert_eq!(
            MusicPlan::from_interface(&interface(Some(empty)), &None, &Default::default()),
            None
        );
    }

    mod app {
        use super::*;
        use bevy::audio::AudioSource;

        fn app(sound_on: bool) -> App {
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .init_resource::<Assets<AudioSource>>()
                .init_resource::<AudioFeed>()
                .init_resource::<MusicRuntime>()
                .insert_resource(VolumeSettings {
                    sound_on,
                    music: 0.5,
                    ..Default::default()
                })
                .insert_resource(MusicInputs {
                    in_match: true,
                    match_id: Some(1),
                    outcome: None,
                    new_plan: Some(plan(false)),
                })
                .add_systems(Update, drive_music);
            let mut catalog = SoundCatalog::default();
            let mut assets = app.world_mut().resource_mut::<Assets<AudioSource>>();
            for id in ["p:a", "p:b", "p:c", "p:win", "p:lose"] {
                catalog.0.insert(
                    id.into(),
                    assets.add(AudioSource {
                        bytes: vec![0u8; 4].into(),
                    }),
                );
            }
            app.insert_resource(catalog);
            app
        }

        fn voices(app: &mut App) -> Vec<(String, VolumeCategory)> {
            let world = app.world_mut();
            let mut query = world.query::<(&AudioIdentity, &AudioCategoryPlayer)>();
            query
                .iter(world)
                .map(|(id, category)| (id.0.clone(), category.0))
                .collect()
        }

        #[test]
        fn music_starts_when_the_switch_is_on_in_a_match_and_not_before() {
            let mut off = app(false);
            off.update();
            off.update();
            assert!(
                voices(&mut off).is_empty(),
                "no voice while the switch is off"
            );
            assert_eq!(
                off.world().resource::<AudioFeed>().music_phase.as_deref(),
                Some("idle")
            );
            // The switch comes on.
            off.world_mut().resource_mut::<VolumeSettings>().sound_on = true;
            off.update();
            off.update();
            assert_eq!(
                voices(&mut off),
                [("p:a".to_string(), VolumeCategory::Music)]
            );
            assert_eq!(
                off.world().resource::<AudioFeed>().music_track.as_deref(),
                Some("p:a")
            );
            // Out of a match: no new plan is read, and the voice fades out.
            let mut lobby = app(true);
            lobby.world_mut().resource_mut::<MusicInputs>().in_match = false;
            lobby.world_mut().resource_mut::<MusicInputs>().match_id = None;
            lobby.update();
            lobby.update();
            assert!(voices(&mut lobby).is_empty(), "no music outside a match");
        }

        #[test]
        fn the_switch_going_off_ends_the_music_and_the_result_plays_the_stinger() {
            let mut app = app(true);
            app.update();
            app.update();
            assert_eq!(voices(&mut app).len(), 1);
            app.world_mut().resource_mut::<VolumeSettings>().sound_on = false;
            app.update();
            app.update();
            assert!(voices(&mut app).is_empty());
            app.world_mut().resource_mut::<VolumeSettings>().sound_on = true;
            app.update();
            app.update();
            assert_eq!(voices(&mut app).len(), 1);
            app.world_mut().resource_mut::<MusicInputs>().outcome = Some(Outcome::Defeat);
            app.update();
            app.update();
            let ids: Vec<String> = voices(&mut app).into_iter().map(|(id, _)| id).collect();
            assert!(ids.contains(&"p:lose".to_string()), "{ids:?}");
        }
    }
}
