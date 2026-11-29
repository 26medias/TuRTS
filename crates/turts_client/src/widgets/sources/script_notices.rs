//! The HUD sources of a script: the messages and the objectives that it gave to this slot
//! (design 14.8, `Source::Messages` and `Source::Objectives`). They read the replica only. A text
//! is data and is shown as text; the client never runs it.

use turts_mod_api::ItemField;
use turts_net_protocol::ObjectiveState;

use super::{ItemData, SourceContext, SourceData};

/// The message lines that are on the screen, the newest first. A message is on the screen while
/// its `expires_tick` is above the last applied tick.
pub(in crate::widgets) fn source_messages(context: SourceContext<'_>) -> SourceData {
    let now = context.replica.applied_tick();
    let items = context
        .replica
        .notices
        .iter()
        .flat_map(|notices| notices.messages.iter().rev())
        .filter(|message| message.expires_tick > now)
        .map(|message| text_row(&message.text))
        .collect();
    SourceData {
        scalar: None,
        items,
    }
}

/// The objective lines, in the order of their first `set_objective`. `State` is `Active`, `Done`
/// or `Failed`.
pub(in crate::widgets) fn source_objectives(context: SourceContext<'_>) -> SourceData {
    let items = context
        .replica
        .notices
        .iter()
        .flat_map(|notices| notices.objectives.iter())
        .map(|objective| {
            let mut row = text_row(&objective.text);
            row.set(
                ItemField::State,
                match objective.state {
                    ObjectiveState::Active => "Active",
                    ObjectiveState::Done => "Done",
                    ObjectiveState::Failed => "Failed",
                },
            );
            row
        })
        .collect();
    SourceData {
        scalar: None,
        items,
    }
}

fn text_row(text: &str) -> ItemData {
    let mut row = ItemData::default();
    row.set(ItemField::Name, text);
    row.set(ItemField::Title, text);
    row.set(ItemField::Body, text);
    row
}
