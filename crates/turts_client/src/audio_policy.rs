//! Pure audio rules of the client: the pick of a voice line, the attenuation of an effect sound
//! by distance, the cap of effect voices, and the gap between alert sounds. No Bevy type is
//! here, so each rule has a plain test. Industry practice: shipped RTS games pick a random line
//! of a list with no repeat of the last one, cap the effect voices and drop the quietest first,
//! lower an effect sound with the distance from the camera, and space the alert sounds.

use std::collections::BTreeMap;

/// The engine default of `effects_voices` when a package does not set it. Not a promise to a
/// package: it keeps a big fight from filling the audio device (the browser first).
pub const DEFAULT_EFFECTS_VOICES: usize = 24;

/// Index of the next voice line: a uniform pick of the other lines when `last` is known, and a
/// uniform pick of all lines at the first time. A list of one line always gives 0. `roll` is any
/// random number. Needs `len > 0`.
pub fn pick_index(len: usize, last: Option<usize>, roll: u32) -> usize {
    debug_assert!(len > 0);
    match last.filter(|last| *last < len) {
        Some(last) if len > 1 => {
            let other = roll as usize % (len - 1);
            if other >= last { other + 1 } else { other }
        }
        _ => roll as usize % len.max(1),
    }
}

/// The random choice of voice lines. Each list of lines remembers its last pick. The random
/// source is the one of the client (presentation only): it never reads the simulation, and the
/// simulation never reads it.
#[derive(Debug, Default)]
pub struct ResponsePicker {
    last: BTreeMap<String, usize>,
    state: u64,
}

impl ResponsePicker {
    /// A picker with a known seed, for tests.
    pub fn with_seed(seed: u64) -> Self {
        Self {
            last: BTreeMap::new(),
            state: seed | 1,
        }
    }

    fn next_u32(&mut self) -> u32 {
        if self.state == 0 {
            self.state = crate::options::random_player_id() | 1;
        }
        // SplitMix64.
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 32) as u32
    }

    /// One line of `lines`; never the line that this list gave last (when it has two or more).
    pub fn pick<'a>(&mut self, lines: &'a [String]) -> Option<&'a String> {
        if lines.is_empty() {
            return None;
        }
        let key = lines.join("|");
        let roll = self.next_u32();
        let index = pick_index(lines.len(), self.last.get(&key).copied(), roll);
        self.last.insert(key, index);
        lines.get(index)
    }
}

/// The gain factor of an effect sound at `distance` world units from the camera focus. 1 at the
/// focus, 0 at `range` and farther, and a smooth square fall between. `range` of `None`: no
/// distance limit, so the factor is 1.
pub fn attenuation(distance: f32, range: Option<f32>) -> f32 {
    let Some(range) = range.filter(|range| range.is_finite() && *range > 0.0) else {
        return 1.0;
    };
    if !distance.is_finite() {
        return 0.0;
    }
    let left = (1.0 - distance.max(0.0) / range).clamp(0.0, 1.0);
    left * left
}

/// What to do with a new effect sound when `cap` effect voices may play at one time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceSlot {
    /// A voice is free: play it.
    Play,
    /// All voices are used and the new sound is louder than the quietest one: end the voice at
    /// this index of the list, then play the new sound.
    Steal(usize),
    /// All voices are used and the new sound is not louder than any of them: do not play it.
    Drop,
}

/// `active` holds the loudness (the attenuation) of each effect voice that plays now.
pub fn effect_voice_slot(active: &[f32], cap: usize, new: f32) -> VoiceSlot {
    if active.len() < cap {
        return VoiceSlot::Play;
    }
    let quietest = active
        .iter()
        .enumerate()
        .min_by(|a, b| a.1.total_cmp(b.1))
        .map(|(index, loudness)| (index, *loudness));
    match quietest {
        Some((index, loudness)) if new > loudness => VoiceSlot::Steal(index),
        _ => VoiceSlot::Drop,
    }
}

/// True when an alert sound of `priority` may start at `now`. `last` is the start time and the
/// priority of the alert sound that started last. Two alert sounds need at least `gap` seconds
/// between them, except that a sound of a higher priority than the last one is never held back.
pub fn alert_gap_allows(
    last: Option<(f64, i16)>,
    now: f64,
    gap: Option<f32>,
    priority: i16,
) -> bool {
    let (Some((at, last_priority)), Some(gap)) = (last, gap) else {
        return true;
    };
    priority > last_priority || now - at >= f64::from(gap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pick_never_repeats_the_last_line_and_reaches_every_other_line() {
        for len in 2..=6usize {
            for last in 0..len {
                let mut seen = vec![false; len];
                for roll in 0..(len as u32 * 4) {
                    let index = pick_index(len, Some(last), roll);
                    assert_ne!(index, last, "len {len}, last {last}, roll {roll}");
                    assert!(index < len);
                    seen[index] = true;
                }
                for (index, seen) in seen.iter().enumerate() {
                    assert!(*seen || index == last, "line {index} is never picked");
                }
            }
        }
    }

    #[test]
    fn a_list_of_one_line_gives_that_line_and_the_first_pick_may_be_any_line() {
        assert_eq!(pick_index(1, Some(0), 99), 0);
        assert_eq!(pick_index(1, None, 7), 0);
        let firsts: std::collections::BTreeSet<usize> =
            (0..3).map(|roll| pick_index(3, None, roll)).collect();
        assert_eq!(firsts.len(), 3);
    }

    #[test]
    fn the_picker_gives_no_immediate_repeat_over_many_picks_and_uses_every_line() {
        let lines: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let mut picker = ResponsePicker::with_seed(42);
        let mut last = None;
        let mut used = std::collections::BTreeSet::new();
        for _ in 0..500 {
            let line = picker.pick(&lines).unwrap().clone();
            assert_ne!(Some(&line), last.as_ref(), "the same line twice in a row");
            used.insert(line.clone());
            last = Some(line);
        }
        assert_eq!(used.len(), 3);
        assert_eq!(picker.pick(&[]), None);
    }

    #[test]
    fn two_lists_keep_their_own_last_line() {
        let a: Vec<String> = ["a1", "a2"].map(String::from).to_vec();
        let b: Vec<String> = ["b1", "b2"].map(String::from).to_vec();
        let mut picker = ResponsePicker::with_seed(7);
        let mut last_a = None;
        for _ in 0..50 {
            let line = picker.pick(&a).unwrap().clone();
            assert_ne!(Some(&line), last_a.as_ref());
            last_a = Some(line);
            picker.pick(&b);
        }
    }

    #[test]
    fn attenuation_is_one_at_the_focus_zero_at_the_range_and_falls_between() {
        assert_eq!(attenuation(0.0, Some(30.0)), 1.0);
        assert_eq!(attenuation(30.0, Some(30.0)), 0.0);
        assert_eq!(attenuation(45.0, Some(30.0)), 0.0);
        assert!((attenuation(15.0, Some(30.0)) - 0.25).abs() < 1e-6);
        let mut previous = 1.0;
        for step in 1..=30 {
            let now = attenuation(step as f32, Some(30.0));
            assert!(now < previous, "the factor must fall with the distance");
            previous = now;
        }
        assert_eq!(attenuation(500.0, None), 1.0, "no range: no limit");
        assert_eq!(attenuation(f32::NAN, Some(30.0)), 0.0);
    }

    #[test]
    fn the_voice_cap_plays_steals_the_quietest_or_drops() {
        assert_eq!(effect_voice_slot(&[], 2, 0.1), VoiceSlot::Play);
        assert_eq!(effect_voice_slot(&[0.5], 2, 0.1), VoiceSlot::Play);
        assert_eq!(effect_voice_slot(&[0.5, 0.2], 2, 0.1), VoiceSlot::Drop);
        assert_eq!(effect_voice_slot(&[0.5, 0.2], 2, 0.2), VoiceSlot::Drop);
        assert_eq!(effect_voice_slot(&[0.5, 0.2], 2, 0.9), VoiceSlot::Steal(1));
        assert_eq!(effect_voice_slot(&[0.1, 0.4], 2, 0.3), VoiceSlot::Steal(0));
    }

    #[test]
    fn the_alert_gap_holds_back_a_second_alert_unless_it_has_a_higher_priority() {
        assert!(alert_gap_allows(None, 10.0, Some(2.0), 0));
        assert!(
            alert_gap_allows(Some((9.5, 0)), 10.0, None, 0),
            "no gap set"
        );
        assert!(!alert_gap_allows(Some((9.5, 0)), 10.0, Some(2.0), 0));
        assert!(alert_gap_allows(Some((9.5, 0)), 11.5, Some(2.0), 0));
        assert!(!alert_gap_allows(Some((9.5, 5)), 10.0, Some(2.0), 5));
        assert!(alert_gap_allows(Some((9.5, 5)), 10.0, Some(2.0), 6));
        assert!(
            alert_gap_allows(Some((9.5, 0)), 10.0, Some(0.0), 0),
            "gap 0 holds back nothing"
        );
    }
}
