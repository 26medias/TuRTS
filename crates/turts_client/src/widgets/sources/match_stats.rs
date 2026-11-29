//! The match statistics for the HUD (API 0.2.4, row H7; design 6.7.9): `Value::MatchStats` and the
//! list source `Source::MatchSlots`. They read `Replica::match_result`, the `MatchResult` that the
//! server sends once, after the end tick. Before that the replica holds no numbers of any slot (the
//! server withholds them), so a value is `null` and the list is empty.

use super::{ItemData, SourceContext, SourceData};
use turts_mod_api::{ItemField, StatField};
use turts_net_protocol::{Outcome, SlotStats};

fn stats_of<'a>(context: &SourceContext<'a>, slot: u8) -> Option<&'a SlotStats> {
    context
        .replica
        .match_result
        .as_ref()?
        .stats
        .iter()
        .find(|row| row.slot.0 == slot)
}

fn amount(entries: &[turts_net_protocol::GatheredStat], resource: &str) -> u64 {
    entries
        .iter()
        .find(|entry| entry.resource == resource)
        .map_or(0, |entry| entry.amount)
}

/// One statistic of a slot. `row_slot` is the slot of the list row that the widget sits in; outside
/// a row it is the own slot. `null` until the result has arrived.
pub(in crate::widgets) fn value_match_stats(
    field: &StatField,
    context: SourceContext<'_>,
    row_slot: Option<u8>,
) -> serde_json::Value {
    let Some(slot) = row_slot.or_else(|| context.replica.own_slot()) else {
        return serde_json::Value::Null;
    };
    let Some(row) = stats_of(&context, slot) else {
        return serde_json::Value::Null;
    };
    match field {
        StatField::UnitsTrained => serde_json::json!(row.units_trained),
        StatField::UnitsLost => serde_json::json!(row.units_lost),
        StatField::UnitsDestroyed => serde_json::json!(row.units_destroyed),
        StatField::StructuresCompleted => serde_json::json!(row.structures_completed),
        StatField::StructuresLost => serde_json::json!(row.structures_lost),
        StatField::StructuresDestroyed => serde_json::json!(row.structures_destroyed),
        StatField::NeutralDestroyed => serde_json::json!(row.neutral_destroyed),
        StatField::Gathered(resource) => serde_json::json!(amount(&row.gathered, resource)),
        StatField::Spent(resource) => serde_json::json!(amount(&row.spent, resource)),
    }
}

/// One row for each slot that has a result, in slot order. `Name` and `Title` hold the label of the
/// slot, `State` the outcome, `Body` the reason, `Count` the slot number from 1.
pub(in crate::widgets) fn source_match_slots(context: SourceContext<'_>) -> SourceData {
    let Some(result) = context.replica.match_result.as_ref() else {
        return SourceData::default();
    };
    let items = result
        .slots
        .iter()
        .map(|slot| {
            let mut row = ItemData {
                slot: Some(slot.slot.0),
                ..ItemData::default()
            };
            row.set(ItemField::Name, &slot.label);
            row.set(ItemField::Title, &slot.label);
            row.set(
                ItemField::State,
                match slot.outcome {
                    Outcome::Victory => "Victory",
                    Outcome::Defeat => "Defeat",
                    Outcome::Draw => "Draw",
                },
            );
            row.set(ItemField::Body, super::result::reason_text(slot.reason));
            row.set(ItemField::Count, u32::from(slot.slot.0) + 1);
            row
        })
        .collect();
    SourceData {
        scalar: None,
        items,
    }
}
