//! Protocol 12 notices: the messages and objectives that a script gave to one slot (design 14.8).
//!
//! A viewer gets the notices of its own slot only. A snapshot holds `None` when the slot has
//! none. A delta holds `Some` (the whole state of the slot) only in the tick in which the notices
//! of the slot changed, so a notice of another slot changes neither the bytes nor the size of a
//! delta. A slot whose last message ran out gets `Some` with no row: the replica clears it.

use turts_net_protocol as proto;
use turts_sim::{
    SlotId, WorldView,
    gameops::notices::{Notices, ObjectiveState},
};

/// The notices of the slot, or `None` when it has no message and no objective.
pub(super) fn snapshot(view: &WorldView, slot: SlotId) -> Option<proto::SlotNotices> {
    let notices = view.notices.as_deref()?;
    Some(convert(notices, slot)).filter(|rows| !rows.is_empty())
}

/// The whole notice state of the slot when it changed at `tick`, else `None` (no change).
pub(super) fn delta(view: &WorldView, slot: SlotId, tick: u32) -> Option<proto::SlotNotices> {
    let notices = view.notices.as_deref()?;
    (notices.changed_at.get(usize::from(slot.0)).copied() == Some(tick))
        .then(|| convert(notices, slot))
}

/// A baseline diff: the new state when the two permitted baselines differ. A state that became
/// empty is sent as an empty `Some`, so the replica clears its rows.
pub(super) fn changed(
    old: &Option<proto::SlotNotices>,
    new: &Option<proto::SlotNotices>,
) -> Option<proto::SlotNotices> {
    (old != new).then(|| new.clone().unwrap_or_default())
}

fn convert(notices: &Notices, slot: SlotId) -> proto::SlotNotices {
    let Some(own) = notices.slots.get(usize::from(slot.0)) else {
        return proto::SlotNotices::default();
    };
    proto::SlotNotices {
        messages: own
            .messages
            .iter()
            .map(|message| proto::NoticeMessage {
                serial: message.serial,
                text: message.text.clone(),
                expires_tick: u32::try_from(message.expires_tick).unwrap_or(u32::MAX),
            })
            .collect(),
        objectives: own
            .objectives
            .iter()
            .map(|objective| proto::NoticeObjective {
                id: objective.id.clone(),
                text: objective.text.clone(),
                state: match objective.state {
                    ObjectiveState::Active => proto::ObjectiveState::Active,
                    ObjectiveState::Done => proto::ObjectiveState::Done,
                    ObjectiveState::Failed => proto::ObjectiveState::Failed,
                },
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use turts_sim::{
        CommittedTick,
        gameops::notices::{Message, Objective, ObjectiveState as SimState},
    };

    use super::*;

    /// A view in which only slot 0 has a message and an objective, changed in tick 7.
    fn view() -> WorldView {
        let mut notices = Notices::default();
        notices.slots[0].messages.push(Message {
            serial: 1,
            text: "for slot 0 only".into(),
            expires_tick: 400,
        });
        notices.slots[0].objectives.push(Objective {
            id: "hill".into(),
            text: "Hold the hill".into(),
            state: SimState::Active,
        });
        notices.changed_at[0] = 7;
        WorldView {
            tick: 7,
            notices: Some(Arc::new(notices)),
            ..WorldView::default()
        }
    }

    fn batch(tick: u32) -> CommittedTick {
        CommittedTick {
            tick,
            ..CommittedTick::default()
        }
    }

    /// A17. Slot 1 receives no notice of slot 0, in a snapshot and in a delta. Slot 0 receives its
    /// own. Red when the filter of the slot is removed: the writer then gives the notices of slot 0
    /// to every viewer (a text that a script meant for one player reaches the other).
    #[test]
    fn a17_slot_1_receives_no_notice_of_slot_0() {
        let view = view();
        let own = super::super::snapshot_for(&view, SlotId(0)).records.notices;
        let own = own.expect("slot 0 gets its own notices in the snapshot");
        assert_eq!(own.messages[0].text, "for slot 0 only");
        assert_eq!(own.messages[0].expires_tick, 400);
        assert_eq!(own.objectives[0].id, "hill");
        assert_eq!(own.objectives[0].state, proto::ObjectiveState::Active);
        assert_eq!(
            super::super::snapshot_for(&view, SlotId(1)).records.notices,
            None,
            "slot 1 gets nothing in the snapshot"
        );
        let delta = super::super::delta_for(&batch(7), &view, SlotId(0));
        assert_eq!(delta.records.notices, Some(own));
        let other = super::super::delta_for(&batch(7), &view, SlotId(1));
        assert_eq!(
            other.records.notices, None,
            "slot 1 gets nothing in the delta"
        );
        // A tick in which nothing changed carries no notice (no byte for a quiet slot).
        let quiet = super::super::delta_for(&batch(8), &view, SlotId(0));
        assert_eq!(quiet.records.notices, None);
    }

    /// A state that became empty is sent as an empty state, so that the replica clears its rows. A
    /// view with no notice at all sends none.
    #[test]
    fn an_empty_state_clears_the_replica_and_no_view_sends_nothing() {
        let full = snapshot(&view(), SlotId(0));
        assert_eq!(changed(&full, &None), Some(proto::SlotNotices::default()));
        assert_eq!(changed(&None, &full), full);
        assert_eq!(changed(&full, &full), None);
        let bare = WorldView::default();
        assert_eq!(snapshot(&bare, SlotId(0)), None);
        assert_eq!(delta(&bare, SlotId(0), 0), None);
    }
}
