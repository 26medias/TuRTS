//! G13 (API 0.2.25): upkeep. A unit type may cost its owner a balance amount in each period while
//! the unit lives. The engine keeps one group for each (slot, unit type, upkeep row): the number of
//! live units, the tick of the next payment, and whether the last payment failed. A payment is one
//! ledger write for the whole group (`count x amount`), so the cost does not grow with the number
//! of units on a tick: a group costs one comparison on each tick and one payment in each period.
//!
//! When the balance cannot pay the whole sum, the group is short: the `when_short` effects apply to
//! every unit of the group, and the payment is tried again on each tick. A late payment starts a
//! new period (no backfill). The unit id decides nothing: all units of a group pay and fall short
//! together.

use bevy_ecs::world::World;
use turts_mod_api::{ContentId, LossEffect};

use crate::{
    SimClock, Tick,
    bootstrap::InstalledCatalog,
    economy::{
        events::EconomyEventKind,
        ledger::{EconomyLedger, Endpoint, ReservationLine},
        power::OperatingResources,
        transaction,
    },
};

/// One group of units that pay the same upkeep row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct UpkeepGroup {
    pub(crate) count: u32,
    /// `None` until the first pass after the first unit joined: the clock starts there.
    pub(crate) next_due: Option<u64>,
    pub(crate) starved: bool,
}

pub(crate) type GroupKey = (u8, ContentId, u8);

/// The length of a period in ticks, rounded up, at least 1 (the rule of `income`).
pub(crate) fn period_ticks(period_ms: u32, hz: u16) -> u64 {
    (u64::from(period_ms) * u64::from(hz)).div_ceil(1000).max(1)
}

/// Run after the income clocks, in the same set (`run_income`): the order is explicit.
pub(crate) fn run_upkeep(world: &mut World) {
    let Some(state) = world.get_resource::<OperatingResources>() else {
        return;
    };
    if state.live_upkeep.is_empty() {
        return;
    }
    let keys: Vec<GroupKey> = state.live_upkeep.keys().cloned().collect();
    let now = u64::from(world.resource::<Tick>().0);
    let hz = world.resource::<SimClock>().tick_hz;
    for key in keys {
        let Some(group) = world
            .resource::<OperatingResources>()
            .live_upkeep
            .get(&key)
            .copied()
        else {
            continue;
        };
        let Some((resource, amount, period)) = definition(world, &key, hz) else {
            continue;
        };
        let Some(due) = group.next_due else {
            // The first pass: the clock starts now.
            set_group(world, &key, |group| group.next_due = Some(now + period));
            continue;
        };
        if now < due {
            continue;
        }
        let total = u64::from(group.count).checked_mul(amount);
        let slot = key.0;
        let affordable = total.is_some_and(|total| {
            world
                .resource::<EconomyLedger>()
                .balances
                .get(&(slot, resource.clone()))
                .is_some_and(|account| {
                    account
                        .on_hand
                        .checked_sub(account.reserved)
                        .is_some_and(|available| available >= total)
                })
        });
        if !affordable {
            if !group.starved {
                set_group(world, &key, |group| group.starved = true);
            }
            continue;
        }
        let total = total.unwrap_or_default();
        let (unit, units) = (key.1.clone(), group.count);
        transaction::capture_operation(world, |world| {
            let line = ReservationLine {
                endpoint: Endpoint::Slot(slot),
                resource: resource.clone(),
                amount: total,
            };
            let paid = transaction::transact(world, |tx| {
                transaction::charge_costs(tx, std::slice::from_ref(&line))?;
                tx.stage_event(
                    slot,
                    EconomyEventKind::UpkeepPaid {
                        unit: unit.clone(),
                        resource: resource.clone(),
                        units,
                        amount: total,
                    },
                )
            });
            if paid.is_ok()
                && let Some(group) = world
                    .resource_mut::<OperatingResources>()
                    .live_upkeep
                    .get_mut(&key)
            {
                group.next_due = Some(now + period);
                group.starved = false;
            }
        });
    }
}

fn set_group(world: &mut World, key: &GroupKey, change: impl FnOnce(&mut UpkeepGroup)) {
    transaction::capture_operation(world, |world| {
        if let Some(group) = world
            .resource_mut::<OperatingResources>()
            .live_upkeep
            .get_mut(key)
        {
            change(group);
        }
    });
}

fn definition(world: &World, key: &GroupKey, hz: u16) -> Option<(ContentId, u64, u64)> {
    let row = world
        .get_resource::<InstalledCatalog>()?
        .0
        .units
        .get(&key.1)?
        .upkeep
        .get(usize::from(key.2))?;
    Some((
        ContentId::parse(&row.resource).ok()?,
        row.amount,
        period_ticks(row.period_ms, hz),
    ))
}

/// True when a unit of this group has `effect` in force because the group is short.
pub(crate) fn short_with(
    world: &World,
    slot: u8,
    unit: &turts_mod_api::ResolvedUnit,
    effect: LossEffect,
) -> bool {
    if unit.upkeep.is_empty() {
        return false;
    }
    let Some(state) = world.get_resource::<OperatingResources>() else {
        return false;
    };
    unit.upkeep.iter().enumerate().any(|(index, row)| {
        row.when_short.contains(&effect)
            && state
                .live_upkeep
                .get(&(slot, unit.id.clone(), index as u8))
                .is_some_and(|group| group.starved)
    })
}
