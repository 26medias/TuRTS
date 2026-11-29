//! Protocol 12 notices: the messages and objectives that a script gave to one slot (script
//! runtime design 14.8). A viewer receives only the notices of its own slot. Texts are data: a
//! client shows them as text only.
use serde::{Deserialize, Serialize};

/// The state of an objective line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ObjectiveState {
    Active,
    Done,
    Failed,
}

/// One message line. It is on the screen until the tick `expires_tick`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticeMessage {
    /// Grows with each message of the match, so that a reader can tell a new message from one that
    /// it knows.
    pub serial: u64,
    pub text: String,
    /// The message is gone from this tick on.
    pub expires_tick: u32,
}

/// One objective line, by id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticeObjective {
    pub id: String,
    pub text: String,
    pub state: ObjectiveState,
}

/// The whole notice state of one slot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotNotices {
    pub messages: Vec<NoticeMessage>,
    pub objectives: Vec<NoticeObjective>,
}

impl SlotNotices {
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.objectives.is_empty()
    }
}
