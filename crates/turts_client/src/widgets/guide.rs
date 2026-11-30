//! Task12 guide state test seam.

use bevy::prelude::Resource;

use crate::join::Phase;

#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct GuideOpen {
    pub is_open: bool,
    _first_join_seen: bool,
}

/// Open the guide once, on the first joined phase.
pub fn observe_phase(phase: &Phase, guide: &mut GuideOpen) {
    observe_phase_with(phase, guide, true);
}

/// `observe_phase` for a package that may start with the guide closed (API 0.2.33:
/// `InterfaceDef::guide_open_at_start`). The first join counts as seen either way, so a later joined
/// phase never opens the guide.
pub fn observe_phase_with(phase: &Phase, guide: &mut GuideOpen, open_at_start: bool) {
    if !guide._first_join_seen && matches!(phase, Phase::Joined { .. }) {
        guide._first_join_seen = true;
        guide.is_open = open_at_start;
    }
}

/// Apply the `toggle_guide` shell action or guide close-button action.
///
pub fn toggle_guide(guide: &mut GuideOpen) {
    guide.is_open = !guide.is_open;
}

pub fn close_guide(guide: &mut GuideOpen) {
    guide.is_open = false;
}
