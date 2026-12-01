//! The per-slot notice state: messages and objectives (design 7 and 14.8).
//!
//! This is the state only. The wire records and the HUD are built in another step. A slot reads
//! its own notices and never the notices of another slot.

use bevy_ecs::prelude::Resource;
use serde::{Deserialize, Serialize};

use super::{GameOpRefusal, MAX_OBJECTIVES_PER_SLOT};
use crate::slots::SLOT_COUNT;

/// The most messages that one slot keeps. A new message past this count drops the oldest.
pub const MAX_MESSAGES_PER_SLOT: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ObjectiveState {
    Active,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    /// A number that grows with each message of the slot, so a reader can tell a new message
    /// from one that it knows. It counts the messages of one slot only.
    pub serial: u64,
    pub text: String,
    /// The message is gone from this tick on.
    pub expires_tick: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Objective {
    pub id: String,
    pub text: String,
    pub state: ObjectiveState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotNotices {
    pub messages: Vec<Message>,
    pub objectives: Vec<Objective>,
}

/// The notices of every slot, indexed by slot number.
#[derive(Resource, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notices {
    pub slots: Vec<SlotNotices>,
    /// The last tick in which the notices of each slot changed (a new message, a new or changed
    /// objective, a message that ran out). The wire sends the notices of a slot in the delta of
    /// that tick (design 14.8).
    pub changed_at: Vec<u32>,
    /// The next serial of each slot. One counter for each slot, so the serial of a message
    /// never shows how many messages another slot got (design 14.8: a slot learns nothing of the
    /// notices of another slot).
    next_serial: Vec<u64>,
}

impl Default for Notices {
    fn default() -> Self {
        Self {
            slots: vec![SlotNotices::default(); usize::from(SLOT_COUNT)],
            changed_at: vec![0; usize::from(SLOT_COUNT)],
            next_serial: vec![1; usize::from(SLOT_COUNT)],
        }
    }
}

impl Notices {
    /// True when no slot has a message or an objective.
    pub fn is_empty(&self) -> bool {
        self.slots
            .iter()
            .all(|notices| notices.messages.is_empty() && notices.objectives.is_empty())
    }

    /// Add a message to a slot. It returns the serial of the message.
    pub(crate) fn push_message(
        &mut self,
        slot: u8,
        text: &str,
        expires_tick: u64,
        tick: u32,
    ) -> u64 {
        self.changed_at[usize::from(slot)] = tick;
        let counter = &mut self.next_serial[usize::from(slot)];
        let serial = *counter;
        *counter += 1;
        let notices = &mut self.slots[usize::from(slot)];
        notices.messages.push(Message {
            serial,
            text: text.to_owned(),
            expires_tick,
        });
        if notices.messages.len() > MAX_MESSAGES_PER_SLOT {
            notices.messages.remove(0);
        }
        serial
    }

    /// Take one message away by its serial (a message that ran out or was dropped is not there).
    pub(crate) fn remove_message(&mut self, slot: u8, serial: u64, tick: u32) {
        let notices = &mut self.slots[usize::from(slot)];
        let before = notices.messages.len();
        notices.messages.retain(|message| message.serial != serial);
        if notices.messages.len() != before {
            self.changed_at[usize::from(slot)] = tick;
        }
    }

    /// Set or replace an objective. A new objective past the limit is refused.
    pub(crate) fn set_objective(
        &mut self,
        slot: u8,
        id: &str,
        text: &str,
        state: ObjectiveState,
        tick: u32,
    ) -> Result<(), GameOpRefusal> {
        let notices = &mut self.slots[usize::from(slot)];
        if let Some(existing) = notices.objectives.iter_mut().find(|o| o.id == id) {
            if existing.text != text || existing.state != state {
                existing.text = text.to_owned();
                existing.state = state;
                self.changed_at[usize::from(slot)] = tick;
            }
            return Ok(());
        }
        if notices.objectives.len() >= MAX_OBJECTIVES_PER_SLOT {
            return Err(GameOpRefusal::TooManyObjectives);
        }
        notices.objectives.push(Objective {
            id: id.to_owned(),
            text: text.to_owned(),
            state,
        });
        self.changed_at[usize::from(slot)] = tick;
        Ok(())
    }

    /// Whether a new objective for `slot` would exceed the limit.
    pub(crate) fn objective_would_overflow(&self, slot: u8, id: &str) -> bool {
        let notices = &self.slots[usize::from(slot)];
        notices.objectives.len() >= MAX_OBJECTIVES_PER_SLOT
            && !notices.objectives.iter().any(|o| o.id == id)
    }

    pub(crate) fn expire(&mut self, tick: u64) {
        for (slot, notices) in self.slots.iter_mut().enumerate() {
            let before = notices.messages.len();
            notices
                .messages
                .retain(|message| message.expires_tick > tick);
            if notices.messages.len() != before {
                self.changed_at[slot] = u32::try_from(tick).unwrap_or(u32::MAX);
            }
        }
    }
}
