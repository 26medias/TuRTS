//! The result of the match with the statistics of every slot (design 6.7.9, decision D-K).
//!
//! `MatchResult` is the one message that carries the statistics. The counters are sim state
//! (`turts_sim::MatchStatistics`) and appear in no delta and no snapshot, so a slot learns nothing
//! of the numbers of another slot while the match runs. After the end tick they are public: every
//! session gets the whole message once, after the final `Snapshot`. A session that connects after
//! the end gets it too (a reconnecting owner reads the result screen of the match).
//!
//! Industry: every RTS shows the statistics of all players on its result screen, and none shows
//! them during the match.

use bevy::prelude::{Resource, World};
use std::collections::BTreeSet;
use turts_mod_api::{LobbyOptionDef, ResourceKind};
use turts_net_protocol::messages as wire;
use turts_sim::bootstrap::InstalledCatalog;
use turts_sim::outcome::MatchOutcomes;
use turts_sim::{MatchConfig, MatchOptions, MatchStatistics, SlotStatistics};

/// What the server knows about the seats of the match and the client cannot know: which slots the
/// computer plays, and the text of each lobby choice. The choices of a slot are in `MatchOptions`;
/// this resource never changes after the start. It adds no field to the wire: the result of a slot
/// is a text (`wire::ResultSlot::label`, `records.rs`).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ResultNames {
    bot_slots: BTreeSet<u8>,
    options: Vec<LobbyOptionDef>,
}

impl ResultNames {
    pub(crate) fn new(options: &[LobbyOptionDef], bot_slots: impl IntoIterator<Item = u8>) -> Self {
        Self {
            bot_slots: bot_slots.into_iter().collect(),
            options: options.to_vec(),
        }
    }
}

/// The label of a slot on the result screen: "Player 3" for a person, "Computer" for a slot that a
/// bot plays, then the lobby choices of the slot in brackets ("Computer (Machines)"). The client
/// puts its own word ("You") in place of the part before the brackets and keeps the brackets.
/// Industry: the score screens of shipped RTS games name the player and the faction.
pub(crate) fn slot_label(
    slot: u8,
    names: Option<&ResultNames>,
    options: Option<&MatchOptions>,
) -> String {
    let computer = names.is_some_and(|names| names.bot_slots.contains(&slot));
    let who = if computer {
        "Computer".to_owned()
    } else {
        format!("Player {}", u32::from(slot) + 1)
    };
    let picks = match (names, options) {
        (Some(names), Some(options)) => names
            .options
            .iter()
            .filter_map(|option| {
                let key = options.choice_key(slot, &option.key)?;
                option.choices.iter().find(|choice| choice.key == key)
            })
            .map(|choice| choice.label.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    };
    if picks.is_empty() {
        who
    } else {
        format!("{who} ({picks})")
    }
}

/// The `Balance` resources of the package, in id order: one statistics entry for each.
fn balance_resources(catalog: Option<&InstalledCatalog>) -> Vec<String> {
    catalog
        .map(|catalog| {
            catalog
                .0
                .resources
                .iter()
                .filter(|(_, resource)| matches!(resource.kind, ResourceKind::Balance))
                .map(|(id, _)| id.to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// One entry for each `Balance` resource, zero when the slot never touched it.
fn entries(
    resources: &[String],
    counted: &std::collections::BTreeMap<String, u64>,
) -> Vec<wire::GatheredStat> {
    resources
        .iter()
        .map(|resource| wire::GatheredStat {
            resource: resource.clone(),
            amount: counted.get(resource).copied().unwrap_or(0),
        })
        .collect()
}

fn slot_stats(slot: u8, row: &SlotStatistics, resources: &[String]) -> wire::SlotStats {
    wire::SlotStats {
        slot: wire::SlotId(slot),
        units_trained: row.units_trained,
        units_lost: row.units_lost,
        units_destroyed: row.units_destroyed,
        neutral_destroyed: row.neutral_destroyed,
        structures_completed: row.structures_completed,
        structures_lost: row.structures_lost,
        structures_destroyed: row.structures_destroyed,
        gathered: entries(resources, &row.gathered),
        spent: entries(resources, &row.spent),
    }
}

/// The result of a match that is over, `None` while it runs (or when the package has no victory
/// rule, so that no end exists). `duration_ticks` is the end tick minus the start tick plus one.
pub(crate) fn build(world: &World) -> Option<wire::MatchResult> {
    build_with(
        world.get_resource::<MatchOutcomes>(),
        world.get_resource::<MatchStatistics>(),
        world.get_resource::<InstalledCatalog>(),
        world.get_resource::<MatchConfig>(),
        world.get_resource::<ResultNames>(),
        world.get_resource::<MatchOptions>(),
    )
}

/// `build` from the six resources, for a system that cannot take the whole world (the `--stats`
/// file writer).
pub(crate) fn build_with(
    outcomes: Option<&MatchOutcomes>,
    counters: Option<&MatchStatistics>,
    catalog: Option<&InstalledCatalog>,
    config: Option<&MatchConfig>,
    names: Option<&ResultNames>,
    options: Option<&MatchOptions>,
) -> Option<wire::MatchResult> {
    let outcomes = outcomes?;
    let end_tick = outcomes.end_tick?;
    let state = crate::export::outcome_state(outcomes);
    let slots: Vec<wire::ResultSlot> = state
        .outcomes
        .iter()
        .enumerate()
        .filter_map(|(slot, result)| {
            result.map(|result| wire::ResultSlot {
                slot: wire::SlotId(slot as u8),
                label: slot_label(slot as u8, names, options),
                outcome: result.outcome,
                reason: result.reason,
                tick: result.tick,
            })
        })
        .collect();
    let resources = balance_resources(catalog);
    let stats = slots
        .iter()
        .map(|slot| {
            let row = counters
                .and_then(|stats| stats.slots.get(usize::from(slot.slot.0)))
                .cloned()
                .unwrap_or_default();
            slot_stats(slot.slot.0, &row, &resources)
        })
        .collect();
    let start_tick = config.map_or(1, |config| config.start_tick);
    Some(wire::MatchResult {
        end_tick,
        slots,
        stats,
        duration_ticks: end_tick.saturating_sub(start_tick).saturating_add(1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use turts_mod_api::{MatchDef, OptionChoiceDef, SlotOptions};
    use turts_sim::outcome::{Outcome, OutcomeReason, SlotOutcome};

    fn faction() -> LobbyOptionDef {
        let choice = |key: &str, label: &str| OptionChoiceDef {
            key: key.into(),
            label: label.into(),
        };
        LobbyOptionDef {
            key: "faction".into(),
            label: "Faction".into(),
            choices: vec![choice("humans", "Humans"), choice("machines", "Machines")],
            default: "humans".into(),
            distinct: false,
        }
    }

    /// Slot 0 holds the first choice, slot 1 the second.
    fn chosen() -> MatchOptions {
        let definition = MatchDef {
            options: vec![faction()],
            ..Default::default()
        };
        MatchOptions::new(&definition, SlotOptions::from_rows(vec![vec![0], vec![1]]))
    }

    /// Red when a computer slot reads "Player 2" (the QA picture of a match against the computer).
    #[test]
    fn a_computer_slot_is_named_computer_with_its_choice() {
        let names = ResultNames::new(&[faction()], [1]);
        let options = chosen();
        assert_eq!(
            slot_label(1, Some(&names), Some(&options)),
            "Computer (Machines)"
        );
        assert_eq!(
            slot_label(0, Some(&names), Some(&options)),
            "Player 1 (Humans)"
        );
    }

    /// Red when a package with no option or a server with no names changes the old label.
    #[test]
    fn with_no_option_and_no_names_the_label_stays_player_n() {
        assert_eq!(slot_label(1, None, None), "Player 2");
        let names = ResultNames::new(&[], [1]);
        assert_eq!(slot_label(0, Some(&names), None), "Player 1");
        assert_eq!(slot_label(1, Some(&names), None), "Computer");
    }

    /// Red when the result message of a match carries the old labels: this is the text that goes on the wire.
    #[test]
    fn the_result_message_carries_the_computer_label() {
        let names = ResultNames::new(&[faction()], [1]);
        let options = chosen();
        let decided = |outcome| {
            Some(SlotOutcome {
                outcome,
                reason: OutcomeReason::OpponentsDefeated,
                tick: 5,
            })
        };
        let outcomes = MatchOutcomes {
            slots: vec![decided(Outcome::Victory), decided(Outcome::Defeat)],
            end_tick: Some(5),
        };
        let result = build_with(
            Some(&outcomes),
            None,
            None,
            None,
            Some(&names),
            Some(&options),
        )
        .expect("the match is over");
        let labels: Vec<&str> = result
            .slots
            .iter()
            .map(|slot| slot.label.as_str())
            .collect();
        assert_eq!(labels, ["Player 1 (Humans)", "Computer (Machines)"]);
    }
}
