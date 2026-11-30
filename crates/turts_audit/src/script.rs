//! The replay rules of the game operations of a script (design 14.5 and 14.11).
//!
//! A game operation (`turts_sim::gameops`) is one operation of the phase `GameOps`. Its state
//! change must be explained, and only explained, by the events that the operation staged. The
//! rule is two-sided:
//!
//! - Each `Script*` event must be true of the before and after states.
//! - Each change of a balance, of the set of units, of a health, of an owner or of a position
//!   must have an event. A credit with no event is refused.
//!
//! The rule covers balances, units, health, owners and positions. The match outcome, the timers,
//! the areas and the notices are not audited state.

use std::collections::{BTreeMap, BTreeSet};

use turts_mod_api::ContentId;
use turts_sim::economy::events::{EventSource, RemoveCause};
use turts_sim::{AuditState, EconomyEventKind, OperationAudit};

type Balances = BTreeMap<(u8, ContentId), u64>;

fn balances(state: &AuditState) -> Balances {
    state
        .economy
        .balances
        .iter()
        .map(|row| ((row.slot, row.resource.clone()), row.on_hand))
        .collect()
}

fn units(state: &AuditState) -> BTreeMap<u32, (u8, u32, [u32; 2])> {
    state
        .raw_units
        .iter()
        .map(|unit| {
            (
                unit.unit_id,
                (
                    unit.owner_slot,
                    unit.unit_type,
                    [unit.pos.x.to_bits(), unit.pos.y.to_bits()],
                ),
            )
        })
        .collect()
}

fn healths(state: &AuditState) -> BTreeMap<u32, u64> {
    state
        .raw_healths
        .iter()
        .map(|row| (row.unit, row.current))
        .collect()
}

/// Check one `GameOps` operation against its events.
pub(crate) fn validate_game_op(operation: &OperationAudit) -> Result<(), String> {
    let (before, after) = (&operation.before, &operation.after);
    // 1. Balances. The expected change of each account comes from the events alone: a credit, a
    // debit, and the credited rows of a destruction refund.
    let mut expected: BTreeMap<(u8, ContentId), i128> = BTreeMap::new();
    let mut spawned: BTreeMap<u32, (u8, &ContentId)> = BTreeMap::new();
    let mut removed: BTreeSet<u32> = BTreeSet::new();
    let mut destroyed: BTreeMap<u32, RemoveCause> = BTreeMap::new();
    let mut damage: BTreeMap<u32, (u64, u64)> = BTreeMap::new();
    let mut heal: BTreeMap<u32, u64> = BTreeMap::new();
    let mut owners: BTreeMap<u32, (u8, u8)> = BTreeMap::new();
    for event in &operation.events {
        match &event.kind {
            EconomyEventKind::ScriptCredited { resource, amount } => {
                *expected
                    .entry((event.owner_slot, resource.clone()))
                    .or_default() += i128::from(*amount);
            }
            EconomyEventKind::ScriptDebited { resource, amount } => {
                *expected
                    .entry((event.owner_slot, resource.clone()))
                    .or_default() -= i128::from(*amount);
            }
            EconomyEventKind::DestructionRefunded { credited, .. } => {
                for row in credited {
                    if let EventSource::Slot(slot) = row.source {
                        *expected.entry((slot, row.resource.clone())).or_default() +=
                            i128::from(row.amount);
                    }
                }
            }
            EconomyEventKind::ScriptSpawned { unit, unit_type } => {
                if spawned
                    .insert(*unit, (event.owner_slot, unit_type))
                    .is_some()
                {
                    return Err(format!("game operation spawns unit {unit} twice"));
                }
            }
            EconomyEventKind::ScriptRemoved { unit } => {
                removed.insert(*unit);
            }
            EconomyEventKind::Destroyed { unit, cause, .. } => {
                if destroyed.insert(*unit, *cause).is_some() {
                    return Err(format!("game operation destroys unit {unit} twice"));
                }
            }
            EconomyEventKind::ScriptDamaged {
                unit,
                applied,
                remaining,
            } => {
                let row = damage.entry(*unit).or_default();
                row.0 += applied;
                row.1 = *remaining;
            }
            EconomyEventKind::ScriptHealed { unit, applied, .. } => {
                *heal.entry(*unit).or_default() += applied;
            }
            EconomyEventKind::ScriptOwnerChanged { unit, from, to } => {
                let repeated = owners.insert(*unit, (*from, *to)).is_some();
                if repeated {
                    return Err(format!("game operation changes the owner of {unit} twice"));
                }
            }
            _ => {}
        }
    }
    let (old_balances, new_balances) = (balances(before), balances(after));
    let keys: BTreeSet<_> = old_balances
        .keys()
        .chain(new_balances.keys())
        .chain(expected.keys())
        .collect();
    for key in keys {
        let old = i128::from(old_balances.get(key).copied().unwrap_or(0));
        let new = i128::from(new_balances.get(key).copied().unwrap_or(0));
        let want = expected.get(key).copied().unwrap_or(0);
        if new - old != want {
            return Err(format!(
                "game operation {} changes the balance of slot {} {} by {} but its events explain {}",
                operation.operation_id,
                key.0,
                key.1,
                new - old,
                want
            ));
        }
    }
    // 2. Units that appear and units that leave.
    let (old_units, new_units) = (units(before), units(after));
    let appeared: BTreeSet<u32> = new_units
        .keys()
        .filter(|id| !old_units.contains_key(id))
        .copied()
        .collect();
    let vanished: BTreeSet<u32> = old_units
        .keys()
        .filter(|id| !new_units.contains_key(id))
        .copied()
        .collect();
    if appeared != spawned.keys().copied().collect() {
        return Err(format!(
            "game operation {} changed the units {appeared:?} but spawned {:?}",
            operation.operation_id,
            spawned.keys().collect::<Vec<_>>()
        ));
    }
    for (unit, (owner, content)) in &spawned {
        let (new_owner, type_id, _) = new_units[unit];
        let name = after
            .unit_types
            .iter()
            .find(|kind| kind.type_id == type_id)
            .map(|kind| kind.content_id.as_str());
        if new_owner != *owner || name != Some(content.to_string().as_str()) {
            return Err(format!(
                "spawned unit {unit} differs from its event (owner {new_owner}, type {name:?})"
            ));
        }
    }
    let (next_unit, next_node, next_job) = before.allocators.next_values();
    let expected_next = next_unit
        .checked_add(u32::try_from(spawned.len()).map_err(|_| "too many spawned units")?)
        .ok_or("unit id allocation overflows")?;
    if after.allocators.next_values() != (expected_next, next_node, next_job) {
        return Err("game operation spawned units without the matching id allocation".into());
    }
    if vanished != destroyed.keys().copied().collect() {
        return Err(format!(
            "game operation {} lost the units {vanished:?} but destroyed {:?}",
            operation.operation_id,
            destroyed.keys().collect::<Vec<_>>()
        ));
    }
    for unit in &removed {
        if destroyed.get(unit) != Some(&RemoveCause::Removed) {
            return Err(format!("removed unit {unit} has no removal cause Removed"));
        }
    }
    for (unit, (_, remaining)) in &damage {
        if *remaining == 0 && destroyed.get(unit) != Some(&RemoveCause::KilledNoKiller) {
            return Err(format!("unit {unit} lost all health and was not destroyed"));
        }
    }
    for (unit, cause) in &destroyed {
        let explained = match cause {
            RemoveCause::Removed => removed.contains(unit),
            RemoveCause::KilledNoKiller => damage.get(unit).is_some_and(|row| row.1 == 0),
            RemoveCause::Killed { .. } | RemoveCause::CancelledConstruction => false,
        };
        if !explained {
            return Err(format!("destroyed unit {unit} has no game operation event"));
        }
    }
    // 3. Units that stay: the same position, an owner that changes only with an event, and a
    // health that changes only by the damage and the heal of the events.
    let (old_health, new_health) = (healths(before), healths(after));
    // API 0.2.31: stats follow the owner. A unit that changes its owner has its health moved from the
    // table of its old owner to the table of its new owner; a heal stops at the maximum of its owner.
    let tables = crate::stats::Tables::of(before);
    for (unit, (old_owner, _, old_pos)) in &old_units {
        let Some((new_owner, _, new_pos)) = new_units.get(unit) else {
            continue;
        };
        if old_pos != new_pos {
            return Err(format!("game operation moved unit {unit}"));
        }
        match owners.get(unit) {
            Some((from, to)) => {
                if from != old_owner || to != new_owner || from == to {
                    return Err(format!(
                        "owner change of unit {unit} differs from its event"
                    ));
                }
            }
            None => {
                if old_owner != new_owner {
                    return Err(format!("unit {unit} changed its owner with no event"));
                }
            }
        }
        let gained = heal.get(unit).copied().unwrap_or(0);
        let lost = damage.get(unit).map_or(0, |row| row.0);
        let old = old_health.get(unit).copied();
        let old = match (
            old,
            owners.get(unit),
            crate::stats::unit_info(before, *unit),
        ) {
            (Some(current), Some((from, to)), Some((_, content, definition))) => {
                Some(definition.health_max.map_or(current, |base| {
                    crate::stats::retuned_health(&tables, *from, *to, content, base, current)
                }))
            }
            _ => old,
        };
        let new = new_health.get(unit).copied();
        match (old, new) {
            (Some(old), Some(new)) => {
                if i128::from(new) != i128::from(old) - i128::from(lost) + i128::from(gained) {
                    return Err(format!(
                        "health of unit {unit} went {old} to {new} but its events explain -{lost} +{gained}"
                    ));
                }
            }
            (None, None) if lost == 0 && gained == 0 => {}
            _ => return Err(format!("health row of unit {unit} appeared or vanished")),
        }
    }
    for event in &operation.events {
        if let EconomyEventKind::ScriptHealed { unit, health, .. } = &event.kind
            && let Some((_, _, definition)) = crate::stats::unit_info(after, *unit)
            && let Some(base) = definition.health_max
            && *health > crate::stats::max_health(&tables, before, *unit, base)
        {
            return Err(format!("heal of unit {unit} went above its maximum health"));
        }
    }
    for unit in owners.keys() {
        if !new_units.contains_key(unit) {
            return Err(format!("owner change of the missing unit {unit}"));
        }
    }
    Ok(())
}
