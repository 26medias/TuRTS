//! The engine action `leave_match` (API 0.2.4, row H23). It asks "Surrender?" while the match runs
//! (`crate::surrender`); a "Yes" sends the `Surrender` order of the package. After the result it
//! does nothing, and it queues nothing for the interaction core in any case.

use super::*;

pub(super) fn activate(
    prompt: Option<&mut crate::surrender::SurrenderPrompt>,
    state: &ReplicaState,
) {
    crate::surrender::request(prompt, state);
}
