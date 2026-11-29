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

use bevy::prelude::World;
use turts_mod_api::ResourceKind;
use turts_net_protocol::messages as wire;
use turts_sim::bootstrap::InstalledCatalog;
use turts_sim::outcome::MatchOutcomes;
use turts_sim::{MatchConfig, MatchStatistics, SlotStatistics};

/// The label of a slot on the result screen.
pub(crate) fn slot_label(slot: u8) -> String {
    format!("Player {}", u32::from(slot) + 1)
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
    )
}

/// `build` from the four resources, for a system that cannot take the whole world (the `--stats`
/// file writer).
pub(crate) fn build_with(
    outcomes: Option<&MatchOutcomes>,
    counters: Option<&MatchStatistics>,
    catalog: Option<&InstalledCatalog>,
    config: Option<&MatchConfig>,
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
                label: slot_label(slot as u8),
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
