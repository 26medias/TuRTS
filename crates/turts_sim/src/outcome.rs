//! Server-owned defeat and victory from the completed tick's surviving key units.
//!
//! It runs once for each tick, after every removal and after the death path (the last
//! economy set, combat), and before the `Collect` chain of `FixedPostUpdate` (design 6.7.8).

use bevy_ecs::{prelude::*, world::World};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use turts_mod_api::ContentId;

use crate::{MatchConfig, Tick, economy::views::WorldView};

/// The `DisconnectedFor(secs: N)` clause of the match file (API 0.2.4, row M1): the seconds that a
/// human may stay away before the host defeats the slot. It is a world resource only when the
/// package writes the clause; the host policy reads it (`turts_server::disconnect::install`) and
/// it then replaces the `disconnect_grace_secs` of `server.ron`. Industry: StarCraft II, Age of
/// Empires and Warcraft III all let the match rules, not the engine, decide when a player who left
/// is lost.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectedForSecs(pub u32);

/// Declarative victory data. A team survives while it retains a key unit in each group.
#[derive(Resource, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchRules {
    pub key_groups: Vec<Vec<ContentId>>,
    pub participants: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Victory,
    Defeat,
    Draw,
}

pub use turts_mod_api::ReasonKey;

/// Why a slot has its outcome. `Scripted` and `ScriptFault` belong to the `Scripted` victory rule
/// (design 14.5). The wire carries both (design 14.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutcomeReason {
    KeyUnitsLost,
    OpponentsDefeated,
    /// The slot gave up through a `Surrender` order.
    Surrendered,
    /// The host forfeited the slot: its player did not come back in the grace time.
    Disconnected,
    /// The script decided. The key is the reason key that the script gave.
    Scripted(ReasonKey),
    /// The script stopped for good, and the match ended as a Draw.
    ScriptFault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotOutcome {
    pub outcome: Outcome,
    pub reason: OutcomeReason,
    pub tick: u32,
}

/// The reliable result state. It is written only after the tick's removals.
#[derive(Resource, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchOutcomes {
    pub slots: Vec<Option<SlotOutcome>>,
    pub end_tick: Option<u32>,
}

impl Default for MatchOutcomes {
    fn default() -> Self {
        Self {
            slots: vec![None; usize::from(crate::slots::SLOT_COUNT)],
            end_tick: None,
        }
    }
}

fn team(config: &MatchConfig, slot: u8) -> u8 {
    config.teams.get(usize::from(slot)).copied().unwrap_or(slot)
}

/// The slots that already have a Defeat result. A slot that gave up (or was forfeited) is out of
/// the match: its units no longer keep its team alive.
fn defeated_slots(outcomes: Option<&MatchOutcomes>) -> BTreeSet<u8> {
    outcomes
        .into_iter()
        .flat_map(|state| state.slots.iter().enumerate())
        .filter(|(_, result)| result.is_some_and(|result| result.outcome == Outcome::Defeat))
        .map(|(slot, _)| slot as u8)
        .collect()
}

fn alive_teams(
    view: &WorldView,
    rules: &MatchRules,
    config: &MatchConfig,
    defeated: &BTreeSet<u8>,
) -> BTreeSet<u8> {
    let playing: Vec<u8> = rules
        .participants
        .iter()
        .copied()
        .filter(|slot| !defeated.contains(slot))
        .collect();
    rules
        .participants
        .iter()
        .map(|slot| team(config, *slot))
        .filter(|team_id| {
            rules.key_groups.iter().all(|group| {
                view.units.iter().any(|unit| {
                    playing.contains(&unit.owner_slot)
                        && team(config, unit.owner_slot) == *team_id
                        && group.iter().any(|id| id.to_string() == unit.content_id)
                        && !view.construction.sites.contains_key(&unit.unit_id)
                        && view
                            .m3
                            .raw_healths
                            .iter()
                            .find(|health| health.unit == unit.unit_id)
                            .is_none_or(|health| health.current > 0)
                })
            })
        })
        .collect()
}

/// The victory rule `Scripted` (design 14.5). The script decides outcomes with game operations.
/// The loader inserts this marker with `MatchRules` and `MatchOutcomes` (see
/// `install_scripted_rule`). `MatchRules::key_groups` holds the built-in defeat list: an empty
/// list means no built-in defeat and no built-in end, so only the script, or a fault, ends the
/// match (design 14.11).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScriptedRule;

/// What the package loader sets for a `Scripted` victory rule: the three resources, then
/// `initialize_completed_world`. `key_groups` is the built-in defeat list (one group for each
/// `KeyUnitsLost` clause), or empty.
pub fn install_scripted_rule(world: &mut World, key_groups: Vec<Vec<ContentId>>) {
    world.insert_resource(MatchRules {
        key_groups,
        participants: (0..crate::slots::SLOT_COUNT).collect(),
    });
    world.insert_resource(MatchOutcomes::default());
    world.insert_resource(ScriptedRule);
}

/// The participants of a match: the slots that a human or a computer claimed (design 14.11).
/// An empty seat needs no outcome.
pub fn participants(world: &World) -> Vec<u8> {
    world
        .get_resource::<crate::slots::Slots>()
        .map_or_else(Vec::new, |slots| {
            slots
                .owners()
                .iter()
                .enumerate()
                .filter(|(_, owner)| owner.is_some())
                .map(|(slot, _)| slot as u8)
                .collect()
        })
}

use crate::gameops::GameOpRefusal;

/// The checks that every outcome operation shares.
fn scripted_outcomes(world: &World) -> Result<(), GameOpRefusal> {
    if !world.contains_resource::<ScriptedRule>() || !world.contains_resource::<MatchOutcomes>() {
        return Err(GameOpRefusal::NotScripted);
    }
    if world.resource::<MatchOutcomes>().end_tick.is_some() {
        return Err(GameOpRefusal::MatchOver);
    }
    Ok(())
}

/// Give one participant its outcome. Refused when the match has no `Scripted` rule, is over,
/// when the slot is not a participant, or when the slot already has an outcome. The match ends
/// when every participant has an outcome.
pub(crate) fn set_slot_outcome(
    world: &mut World,
    slot: u8,
    outcome: Outcome,
    reason: OutcomeReason,
) -> Result<(), GameOpRefusal> {
    scripted_outcomes(world)?;
    if slot >= crate::slots::SLOT_COUNT {
        return Err(GameOpRefusal::BadSlot);
    }
    if !participants(world).contains(&slot) {
        return Err(GameOpRefusal::NotParticipant);
    }
    let tick = world.resource::<Tick>().0;
    let mut outcomes = world.resource_mut::<MatchOutcomes>();
    let entry = &mut outcomes.slots[usize::from(slot)];
    if entry.is_some() {
        return Err(GameOpRefusal::OutcomeFinal);
    }
    *entry = Some(SlotOutcome {
        outcome,
        reason,
        tick,
    });
    end_if_decided(world);
    Ok(())
}

/// The end rule of the `Scripted` rule: the match ends when every participant has an outcome.
/// A match with no participant does not end.
fn end_if_decided(world: &mut World) {
    let participants = participants(world);
    let tick = world.resource::<Tick>().0;
    let mut outcomes = world.resource_mut::<MatchOutcomes>();
    if outcomes.end_tick.is_none()
        && !participants.is_empty()
        && participants
            .iter()
            .all(|slot| outcomes.slots[usize::from(*slot)].is_some())
    {
        outcomes.end_tick = Some(tick);
    }
}

/// Give each undecided participant an outcome from `pick`, then apply the end rule.
fn decide_undecided(world: &mut World, reason: OutcomeReason, pick: impl Fn(u8) -> Outcome) -> u32 {
    let tick = world.resource::<Tick>().0;
    let participants = participants(world);
    let mut decided = 0;
    let mut outcomes = world.resource_mut::<MatchOutcomes>();
    for slot in participants {
        let entry = &mut outcomes.slots[usize::from(slot)];
        if entry.is_none() {
            *entry = Some(SlotOutcome {
                outcome: pick(slot),
                reason,
                tick,
            });
            decided += 1;
        }
    }
    end_if_decided(world);
    decided
}

/// `end_match(team)`: Victory for each participant of the team, Defeat for each other undecided
/// participant. Refused when no participant belongs to the team (`UnknownTeam`), and when every
/// participant of the team has an outcome already (`OutcomeFinal`, as `set_outcome` does).
pub(crate) fn end_match(
    world: &mut World,
    team_id: u8,
    reason: Option<&str>,
) -> Result<(), GameOpRefusal> {
    scripted_outcomes(world)?;
    let key = match reason {
        Some(text) => ReasonKey::new(text).ok_or(GameOpRefusal::BadReasonKey)?,
        None => ReasonKey::new("end_match").expect("a valid key"),
    };
    let config = world.resource::<MatchConfig>().clone();
    let members: Vec<u8> = participants(world)
        .into_iter()
        .filter(|slot| team(&config, *slot) == team_id)
        .collect();
    if members.is_empty() {
        return Err(GameOpRefusal::UnknownTeam);
    }
    // The team has no slot that is undecided: a forfeit (a surrender, a player who did not come
    // back) gave each of its slots a result. Deciding the rest as Defeat would leave nobody as
    // the winner. `set_outcome` refuses a decided slot with `OutcomeFinal`; so does this.
    let decided = |slot: &u8| world.resource::<MatchOutcomes>().slots[usize::from(*slot)].is_some();
    if members.iter().all(decided) {
        return Err(GameOpRefusal::OutcomeFinal);
    }
    decide_undecided(world, OutcomeReason::Scripted(key), |slot| {
        if members.contains(&slot) {
            Outcome::Victory
        } else {
            Outcome::Defeat
        }
    });
    Ok(())
}

/// `end_match_draw()`: a Draw for each undecided participant.
pub(crate) fn end_match_draw(world: &mut World) -> Result<(), GameOpRefusal> {
    scripted_outcomes(world)?;
    let key = ReasonKey::new("draw").expect("a valid key");
    decide_undecided(world, OutcomeReason::Scripted(key), |_| Outcome::Draw);
    Ok(())
}

/// The script faulted for good. When the rule is `Scripted` with no built-in defeat, each
/// undecided participant gets a Draw with the reason `ScriptFault` and the match ends. With a
/// built-in defeat list the match can end by itself, and nothing changes. It returns the number
/// of slots that got an outcome.
pub(crate) fn fault_draw(world: &mut World) -> u32 {
    if scripted_outcomes(world).is_err()
        || world
            .get_resource::<MatchRules>()
            .is_some_and(|rules| !rules.key_groups.is_empty())
    {
        return 0;
    }
    decide_undecided(world, OutcomeReason::ScriptFault, |_| Outcome::Draw)
}

pub fn match_running(outcomes: Option<Res<MatchOutcomes>>) -> bool {
    outcomes.is_none_or(|outcomes| outcomes.end_tick.is_none())
}

pub fn slot_defeated(world: &World, slot: u8) -> bool {
    world
        .get_resource::<MatchOutcomes>()
        .and_then(|state| state.slots.get(usize::from(slot)))
        .copied()
        .flatten()
        .is_some_and(|result| result.outcome == Outcome::Defeat)
}

/// Mark `slot` as Defeated for `reason` now (a surrender, or a host forfeit for a player that did
/// not come back). It returns false, and changes nothing, when the package has no victory rule, the
/// match is over, the slot is not a participant, or the slot has a result already. The victory rule
/// of the tick (`run_outcome_check`) then decides the match as for any other defeat.
pub fn forfeit(world: &mut World, slot: u8, reason: OutcomeReason) -> bool {
    write_forfeit(world, slot, reason, true)
}

/// The forfeit of a `Surrender` order. The command is the audit record of the change.
pub(crate) fn forfeit_by_command(world: &mut World, slot: u8, reason: OutcomeReason) -> bool {
    write_forfeit(world, slot, reason, false)
}

fn write_forfeit(world: &mut World, slot: u8, reason: OutcomeReason, own_record: bool) -> bool {
    let Some(rules) = world.get_resource::<MatchRules>() else {
        return false;
    };
    if !rules.participants.contains(&slot) {
        return false;
    }
    let tick = world.resource::<Tick>().0;
    let Some(outcomes) = world.get_resource::<MatchOutcomes>() else {
        return false;
    };
    if outcomes.end_tick.is_some() || outcomes.slots.get(usize::from(slot)) != Some(&None) {
        return false;
    }
    let write = |world: &mut World| {
        world.resource_mut::<MatchOutcomes>().slots[usize::from(slot)] = Some(SlotOutcome {
            outcome: Outcome::Defeat,
            reason,
            tick,
        });
    };
    // A forfeit of the host is one audited operation (the phase `Forfeit`, before the movement of its tick). The forfeit of a
    // surrender is inside its command, and the audit checks it with the rule of the order.
    if own_record {
        crate::economy::transaction::capture_forfeit_operation(world, write);
    } else {
        write(world);
    }
    true
}

/// The rule of a forfeit under every victory rule: when a slot gave up (Surrendered) or was
/// forfeited by the host (Disconnected), and only one team has slots that are not Defeated, each
/// undecided slot of that team gets Victory (OpponentsDefeated) and the match ends. A match with
/// one team is not ended by this rule, and a match with no forfeit is left to the script. The
/// other rules reach the same result through their own check (`alive_teams` skips the defeated
/// slots), so this function serves the `Scripted` rule with no built-in defeat.
fn last_team_standing_after_forfeit(world: &mut World) {
    let Some(outcomes) = world.get_resource::<MatchOutcomes>() else {
        return;
    };
    let forfeited = outcomes.slots.iter().flatten().any(|result| {
        result.outcome == Outcome::Defeat
            && matches!(
                result.reason,
                OutcomeReason::Surrendered | OutcomeReason::Disconnected
            )
    });
    if outcomes.end_tick.is_some() || !forfeited {
        return;
    }
    let config = world.resource::<MatchConfig>();
    let everyone = participants(world);
    let all_teams: BTreeSet<u8> = everyone.iter().map(|slot| team(config, *slot)).collect();
    let standing: Vec<u8> = everyone
        .into_iter()
        .filter(|slot| {
            !outcomes.slots[usize::from(*slot)]
                .is_some_and(|result| result.outcome == Outcome::Defeat)
        })
        .collect();
    let standing_teams: BTreeSet<u8> = standing.iter().map(|slot| team(config, *slot)).collect();
    if all_teams.len() < 2 || standing_teams.len() != 1 {
        return;
    }
    let tick = world.resource::<Tick>().0;
    let mut next = outcomes.clone();
    for slot in standing {
        next.slots[usize::from(slot)].get_or_insert(SlotOutcome {
            outcome: Outcome::Victory,
            reason: OutcomeReason::OpponentsDefeated,
            tick,
        });
    }
    next.end_tick = Some(tick);
    crate::economy::transaction::capture_outcome_operation(world, |world| {
        world.insert_resource(next);
    });
}

pub(crate) fn run_outcome_check(world: &mut World) {
    let Some(rules) = world.get_resource::<MatchRules>().cloned() else {
        return;
    };
    // `Scripted` with an empty defeat list has no built-in defeat and no built-in end: the
    // "one team left" end would end a one-team match at tick 1 (design 14.11). A forfeit still
    // gives the match to the last team that stands (design 14.11).
    if world.contains_resource::<ScriptedRule>() && rules.key_groups.is_empty() {
        last_team_standing_after_forfeit(world);
        return;
    }
    if world
        .get_resource::<MatchOutcomes>()
        .is_some_and(|state| state.end_tick.is_some())
    {
        return;
    }
    let config = world.resource::<MatchConfig>().clone();
    let before = &world.resource::<crate::economy::events::CompletedWorld>().0;
    let defeated = defeated_slots(world.get_resource::<MatchOutcomes>());
    let alive_before = alive_teams(before, &rules, &config, &defeated);
    let current = crate::economy::views::world_view(world);
    let alive = alive_teams(&current, &rules, &config, &defeated);
    let tick = world.resource::<Tick>().0;
    let mut outcomes = world
        .get_resource::<MatchOutcomes>()
        .cloned()
        .unwrap_or_else(|| MatchOutcomes {
            slots: vec![None; usize::from(crate::slots::SLOT_COUNT)],
            end_tick: None,
        });
    for slot in &rules.participants {
        let team = team(&config, *slot);
        let result = if alive.is_empty() && alive_before.contains(&team) {
            Some((Outcome::Draw, OutcomeReason::KeyUnitsLost))
        } else if !alive.contains(&team) {
            Some((Outcome::Defeat, OutcomeReason::KeyUnitsLost))
        } else if alive.len() == 1 {
            Some((Outcome::Victory, OutcomeReason::OpponentsDefeated))
        } else {
            None
        };
        if let Some((outcome, reason)) = result {
            let entry = &mut outcomes.slots[usize::from(*slot)];
            if entry.is_none() {
                *entry = Some(SlotOutcome {
                    outcome,
                    reason,
                    tick,
                });
            }
        }
    }
    if alive.len() <= 1 {
        outcomes.end_tick = Some(tick);
    }
    // The write is one audited operation, and only when the table changes.
    if world.get_resource::<MatchOutcomes>() != Some(&outcomes) {
        crate::economy::transaction::capture_outcome_operation(world, |world| {
            world.insert_resource(outcomes);
        });
    }
}
