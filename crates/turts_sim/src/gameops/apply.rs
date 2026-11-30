//! The application of one game operation. Each operation validates first, then changes the world
//! in one transaction (`economy::transaction`) or in the existing order path. A refusal changes
//! nothing.

use bevy_ecs::prelude::*;
use bevy_math::Vec2;
use turts_mod_api::ContentId;

use super::{
    CommandOrigin, GameOp, GameOpApplied, GameOpRefusal, GameOpResult, MAX_FILTER_ROWS,
    MAX_ID_CHARS, MAX_MESSAGE_SECONDS, MAX_TEXT_CHARS, ObjectiveState, SCRIPT_FAULT_MESSAGE,
    SPAWN_REACH, ScriptSpawnLimits, ScriptSpawns, UnitFilter,
    filter::matching_units,
    notices::Notices,
    triggers::{GameAreas, GameTimers},
};
use crate::{
    bootstrap::InstalledCatalog,
    command::{Command, CommandKind, CommandResult, RejectReason, apply_command},
    economy::{
        combat::Healths,
        construction::ConstructionState,
        events::{EconomyEventKind, RemoveCause, SpawnedThisTick},
        income,
        ledger::{EconomyLedger, Endpoint},
        operating, power,
        production::{
            FreePointSearch, ProductionQueues, find_free_point, prepare_unit_at, stage_unit,
        },
        transaction::{self, capture_game_op, remove_unit, transact},
    },
    orders::OrderCommand,
    registry::UnitTypes,
    slots::{SlotId, Slots},
    unit_index::unit_entity,
    world::{MoveTarget, Owner, Tick, UnitType},
};

type Applied = Result<GameOpApplied, GameOpRefusal>;

pub(super) fn apply(world: &mut World, index: u32, tick: u32, op: GameOp) -> GameOpResult {
    let mut orders = Vec::new();
    let outcome = if match_over(world) {
        Err(GameOpRefusal::MatchOver)
    } else {
        match op {
            GameOp::Order { slot, order } => apply_order(world, index, slot, &order, &mut orders),
            GameOp::OrderUnits { filter, order } => {
                apply_order_units(world, index, &filter, &order, &mut orders)
            }
            // One captured operation for each other game operation: the audit checks each one
            // against the events that it staged.
            op => capture_game_op(world, |world| dispatch(world, op)),
        }
    };
    GameOpResult {
        index,
        tick,
        outcome,
        orders,
    }
}

fn match_over(world: &World) -> bool {
    world
        .get_resource::<crate::outcome::MatchOutcomes>()
        .is_some_and(|state| state.end_tick.is_some())
}

fn dispatch(world: &mut World, op: GameOp) -> Applied {
    match op {
        GameOp::SpawnUnit {
            unit_type,
            owner,
            pos,
        } => spawn_unit(world, &unit_type, owner, Vec2::new(pos[0], pos[1])).map(|unit| {
            GameOpApplied {
                unit: Some(unit),
                affected: 1,
            }
        }),
        GameOp::RemoveUnit { unit } => remove_one(world, unit).map(|()| one()),
        GameOp::Damage { unit, amount } => {
            check_amount(amount)?;
            damage_one(world, unit, amount).map(|_| one())
        }
        GameOp::Heal { unit, amount } => {
            check_amount(amount)?;
            heal_one(world, unit, amount).map(|_| one())
        }
        GameOp::AddBalance {
            slot,
            resource,
            amount,
        } => add_balance(world, slot, &resource, amount).map(|()| GameOpApplied::default()),
        GameOp::ChangeOwner { units, slot } => change_owner(world, &units, slot),
        GameOp::DamageArea { filter, amount } => {
            check_amount(amount)?;
            let units = matching_units(world, &filter)?;
            let affected = units
                .iter()
                .filter(|(unit, _)| damage_one(world, *unit, amount).is_ok())
                .count();
            Ok(counted(affected))
        }
        GameOp::RemoveUnits { filter } => {
            let units = matching_units(world, &filter)?;
            let affected = units
                .iter()
                .filter(|(unit, _)| remove_one(world, *unit).is_ok())
                .count();
            Ok(counted(affected))
        }
        GameOp::Order { .. } | GameOp::OrderUnits { .. } => {
            unreachable!("orders do not go through the captured path")
        }
        GameOp::SetOutcome {
            slot,
            outcome,
            reason,
        } => {
            let key = crate::outcome::ReasonKey::new(&reason).ok_or(GameOpRefusal::BadReasonKey)?;
            crate::outcome::set_slot_outcome(
                world,
                slot,
                outcome,
                crate::outcome::OutcomeReason::Scripted(key),
            )
            .map(|()| GameOpApplied::default())
        }
        GameOp::EndMatch { team, reason } => {
            crate::outcome::end_match(world, team, reason.as_deref())
                .map(|()| GameOpApplied::default())
        }
        GameOp::EndMatchDraw => {
            crate::outcome::end_match_draw(world).map(|()| GameOpApplied::default())
        }
        GameOp::ScriptFault => Ok(counted(script_fault(world) as usize)),
        GameOp::SetTimer { id, ticks, repeat } => {
            let now = world.resource::<Tick>().0;
            world
                .resource_mut::<GameTimers>()
                .set(now, &id, ticks, repeat)
                .map(|()| GameOpApplied::default())
        }
        GameOp::CancelTimer { id } => world
            .resource_mut::<GameTimers>()
            .cancel(&id)
            .map(|()| GameOpApplied::default()),
        GameOp::RegisterArea { id, shape } => world
            .resource_mut::<GameAreas>()
            .register(&id, shape)
            .map(|()| GameOpApplied::default()),
        GameOp::RemoveArea { id } => world
            .resource_mut::<GameAreas>()
            .remove(&id)
            .map(|()| GameOpApplied::default()),
        GameOp::Message {
            slots,
            text,
            seconds,
        } => message(world, &slots, &text, seconds).map(|()| GameOpApplied::default()),
        GameOp::SetObjective {
            slots,
            id,
            text,
            state,
        } => set_objective(world, &slots, &id, &text, state).map(|()| GameOpApplied::default()),
    }
}

fn one() -> GameOpApplied {
    counted(1)
}

fn counted(affected: usize) -> GameOpApplied {
    GameOpApplied {
        unit: None,
        affected: u32::try_from(affected).unwrap_or(u32::MAX),
    }
}

/// The largest amount of one damage or heal operation.
const MAX_AMOUNT: u64 = 1_000_000_000;

fn check_amount(amount: u64) -> Result<(), GameOpRefusal> {
    if amount == 0 || amount > MAX_AMOUNT {
        return Err(GameOpRefusal::AmountOutOfRange);
    }
    Ok(())
}

fn valid_slot(world: &World, slot: u8) -> Result<(), GameOpRefusal> {
    if world
        .get_resource::<Slots>()
        .is_some_and(|slots| slots.contains(SlotId(slot)))
    {
        Ok(())
    } else {
        Err(GameOpRefusal::BadSlot)
    }
}

fn command_refusal(reason: RejectReason) -> GameOpRefusal {
    match reason {
        RejectReason::ArithmeticOverflow => GameOpRefusal::Overflow,
        RejectReason::UnknownUnit => GameOpRefusal::UnknownUnit,
        other => GameOpRefusal::Command(other),
    }
}

struct UnitInfo {
    entity: Entity,
    owner: u8,
    content: String,
}

fn unit_info(world: &World, unit: u32) -> Result<UnitInfo, GameOpRefusal> {
    let entity = unit_entity(world, unit).ok_or(GameOpRefusal::UnknownUnit)?;
    let owner = world
        .get::<Owner>(entity)
        .ok_or(GameOpRefusal::UnknownUnit)?
        .0
        .0;
    let content = world
        .get::<UnitType>(entity)
        .and_then(|kind| world.resource::<UnitTypes>().get(kind.0))
        .map(|entry| entry.content_id.clone())
        .ok_or(GameOpRefusal::UnknownUnit)?;
    Ok(UnitInfo {
        entity,
        owner,
        content,
    })
}

fn spawned_this_tick(world: &World, unit: u32) -> bool {
    world
        .get_resource::<SpawnedThisTick>()
        .is_some_and(|spawned| spawned.0.iter().any(|state| state.unit_id == unit))
}

// spawn_unit. Model: `production::prepare_output` (design 14.11). The unit appears as if
// produced, with no cost.
fn spawn_unit(
    world: &mut World,
    unit_type: &ContentId,
    owner: u8,
    pos: Vec2,
) -> Result<u32, GameOpRefusal> {
    valid_slot(world, owner)?;
    if !pos.is_finite() {
        return Err(GameOpRefusal::BadPosition);
    }
    check_spawn_limits(world)?;
    let catalog = &world
        .get_resource::<InstalledCatalog>()
        .ok_or(GameOpRefusal::UnknownType)?
        .0;
    if !catalog.units.contains_key(unit_type) {
        return Err(GameOpRefusal::UnknownType);
    }
    let types = world.resource::<UnitTypes>();
    let type_id = types
        .find(&unit_type.to_string())
        .ok_or(GameOpRefusal::UnknownType)?;
    let radius = types.get(type_id).ok_or(GameOpRefusal::UnknownType)?.radius;
    let first_choices = [pos];
    let point = find_free_point(
        world,
        catalog,
        type_id,
        radius,
        &FreePointSearch {
            origin: pos,
            origin_radius: 0.0,
            first_choices: &first_choices,
            direction: Vec2::Y,
            reach: SPAWN_REACH,
        },
    )
    .map_err(command_refusal)?
    .ok_or(GameOpRefusal::NoFreePlace)?;
    let prepared = prepare_unit_at(world, unit_type, type_id, SlotId(owner), point, point, None)
        .map_err(command_refusal)?;
    let unit = transact(world, |tx| {
        let unit = stage_unit(tx, prepared)?;
        tx.stage_event(
            owner,
            EconomyEventKind::ScriptSpawned {
                unit,
                unit_type: unit_type.clone(),
            },
        )?;
        Ok(unit)
    })
    .map_err(command_refusal)?;
    note_spawn(world, unit);
    Ok(unit)
}

/// The two limits of the spawns of a script (design 14.14). They are checked before the search
/// for a free place, so a refused spawn costs almost nothing.
fn check_spawn_limits(world: &mut World) -> Result<(), GameOpRefusal> {
    let limits = *world.resource::<ScriptSpawnLimits>();
    let tick = world.resource::<Tick>().0;
    let mut spawns = world.resource_mut::<ScriptSpawns>();
    if spawns.tick != tick {
        spawns.tick = tick;
        spawns.accepted_this_tick = 0;
    }
    if spawns.accepted_this_tick >= limits.per_tick {
        return Err(GameOpRefusal::TooManySpawnsThisTick);
    }
    // A unit that died or was removed no longer counts.
    let mut living = std::mem::take(&mut spawns.living);
    living.retain(|unit| unit_entity(world, *unit).is_some());
    let full = living.len() >= limits.living as usize;
    world.resource_mut::<ScriptSpawns>().living = living;
    if full {
        return Err(GameOpRefusal::TooManyScriptUnits);
    }
    Ok(())
}

fn note_spawn(world: &mut World, unit: u32) {
    let mut spawns = world.resource_mut::<ScriptSpawns>();
    spawns.accepted_this_tick += 1;
    spawns.living.insert(unit);
}

fn remove_one(world: &mut World, unit: u32) -> Result<(), GameOpRefusal> {
    let info = unit_info(world, unit)?;
    if spawned_this_tick(world, unit) {
        return Err(GameOpRefusal::SpawnedThisTick);
    }
    transact(world, |tx| {
        remove_unit(tx, unit, RemoveCause::Removed)?;
        tx.stage_event(info.owner, EconomyEventKind::ScriptRemoved { unit })
    })
    .map_err(command_refusal)
}

fn damage_one(world: &mut World, unit: u32, amount: u64) -> Result<u64, GameOpRefusal> {
    let info = unit_info(world, unit)?;
    let current = world
        .get_resource::<Healths>()
        .and_then(|healths| healths.0.get(&unit))
        .copied()
        .ok_or(GameOpRefusal::NoHealth)?;
    let applied = amount.min(current);
    let remaining = current - applied;
    if remaining == 0 && spawned_this_tick(world, unit) {
        return Err(GameOpRefusal::SpawnedThisTick);
    }
    transact(world, |tx| {
        tx.stage_health(unit, remaining);
        tx.stage_event(
            info.owner,
            EconomyEventKind::ScriptDamaged {
                unit,
                applied,
                remaining,
            },
        )?;
        if remaining == 0 {
            remove_unit(tx, unit, RemoveCause::KilledNoKiller)?;
        }
        Ok(())
    })
    .map_err(command_refusal)?;
    Ok(applied)
}

fn heal_one(world: &mut World, unit: u32, amount: u64) -> Result<u64, GameOpRefusal> {
    let info = unit_info(world, unit)?;
    let current = world
        .get_resource::<Healths>()
        .and_then(|healths| healths.0.get(&unit))
        .copied()
        .ok_or(GameOpRefusal::NoHealth)?;
    let maximum = ContentId::parse(&info.content)
        .ok()
        .and_then(|content| {
            world
                .resource::<InstalledCatalog>()
                .0
                .units
                .get(&content)
                .and_then(|definition| definition.health)
        })
        .map(|health| health.max)
        .ok_or(GameOpRefusal::NoHealth)?;
    // API 0.2.31: the maximum health that research gives to the owner of the unit.
    let maximum =
        crate::economy::stats::unit_u64(world, unit, turts_mod_api::StatKind::MaxHealth, maximum);
    let health = current.saturating_add(amount).min(maximum);
    let applied = health.saturating_sub(current);
    if applied == 0 {
        return Ok(0);
    }
    transact(world, |tx| {
        tx.stage_health(unit, health);
        tx.stage_event(
            info.owner,
            EconomyEventKind::ScriptHealed {
                unit,
                applied,
                health,
            },
        )
    })
    .map_err(command_refusal)?;
    Ok(applied)
}

fn add_balance(
    world: &mut World,
    slot: u8,
    resource: &ContentId,
    amount: i64,
) -> Result<(), GameOpRefusal> {
    if amount == 0 {
        return Err(GameOpRefusal::AmountOutOfRange);
    }
    valid_slot(world, slot)?;
    if !world
        .get_resource::<EconomyLedger>()
        .is_some_and(|ledger| ledger.balances.contains_key(&(slot, resource.clone())))
    {
        return Err(GameOpRefusal::UnknownResource);
    }
    transact(world, |tx| {
        let endpoint = Endpoint::Slot(slot);
        let mut account = tx.account(endpoint, resource);
        if amount > 0 {
            let amount = amount.unsigned_abs();
            account.on_hand = account
                .on_hand
                .checked_add(amount)
                .ok_or(RejectReason::ArithmeticOverflow)?;
            tx.stage_account(endpoint, resource.clone(), account);
            return tx.stage_event(
                slot,
                EconomyEventKind::ScriptCredited {
                    resource: resource.clone(),
                    amount,
                },
            );
        }
        // A debit never goes below zero and never takes what a reservation holds.
        let free = account.on_hand.saturating_sub(account.reserved);
        let taken = amount.unsigned_abs().min(free);
        if taken == 0 {
            return Ok(());
        }
        account.on_hand -= taken;
        tx.stage_account(endpoint, resource.clone(), account);
        tx.stage_event(
            slot,
            EconomyEventKind::ScriptDebited {
                resource: resource.clone(),
                amount: taken,
            },
        )
    })
    .map_err(command_refusal)
}

fn change_owner(world: &mut World, units: &[u32], slot: u8) -> Applied {
    valid_slot(world, slot)?;
    if units.is_empty() {
        return Err(GameOpRefusal::UnknownUnit);
    }
    if units.len() > MAX_FILTER_ROWS {
        return Err(GameOpRefusal::TooManyUnits);
    }
    let mut ids = units.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let mut changed = 0;
    let mut first_refusal = None;
    for unit in ids {
        match change_owner_one(world, unit, slot) {
            Ok(true) => changed += 1,
            Ok(false) => {}
            Err(refusal) => {
                first_refusal.get_or_insert(refusal);
            }
        }
    }
    match first_refusal {
        Some(refusal) if changed == 0 => Err(refusal),
        _ => Ok(counted(changed)),
    }
}

/// A unit changes its owner and stops. A building that gives supply or income starts to give
/// it to the new owner, with the same checks as a new unit. A site, or a unit with queued
/// work, is busy: its payments belong to the old owner.
fn change_owner_one(world: &mut World, unit: u32, slot: u8) -> Result<bool, GameOpRefusal> {
    change_owner_core(world, unit, slot, OwnerChangeCause::Script)
}

/// Why a unit changes its owner. The cause picks the event of the audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnerChangeCause {
    /// The game operation `change_owner` of a script.
    Script,
    /// A weapon with `convert` finished its channel (API 0.2.26). `by` is the weapon unit.
    Conversion { by: u32 },
}

/// The one change of owner of the engine (a script operation and a conversion). A unit changes
/// its owner and stops: its orders, its movement and every pending order of the old owner for it
/// end. Orders of other units against it that are no longer legal end too.
pub(crate) fn change_owner_core(
    world: &mut World,
    unit: u32,
    slot: u8,
    cause: OwnerChangeCause,
) -> Result<bool, GameOpRefusal> {
    let info = unit_info(world, unit)?;
    if info.owner == slot {
        return Ok(false);
    }
    if world
        .get_resource::<ConstructionState>()
        .is_some_and(|state| state.sites.contains_key(&unit) || state.held.contains_key(&unit))
        || world
            .get_resource::<ProductionQueues>()
            .is_some_and(|queues| queues.0.get(&unit).is_some_and(|jobs| !jobs.is_empty()))
    {
        return Err(GameOpRefusal::UnitBusy);
    }
    let content = ContentId::parse(&info.content).map_err(|_| GameOpRefusal::UnknownType)?;
    let activation = if world.contains_resource::<power::OperatingResources>() {
        let definition = world
            .resource::<InstalledCatalog>()
            .0
            .units
            .get(&content)
            .cloned()
            .ok_or(GameOpRefusal::UnknownType)?;
        Some(operating::prepare_activation(world, &definition, slot).map_err(command_refusal)?)
    } else {
        None
    };
    transact(world, |tx| {
        tx.stage_event(
            info.owner,
            match cause {
                OwnerChangeCause::Script => EconomyEventKind::ScriptOwnerChanged {
                    unit,
                    from: info.owner,
                    to: slot,
                },
                OwnerChangeCause::Conversion { by } => EconomyEventKind::UnitConverted {
                    unit,
                    from: info.owner,
                    to: slot,
                    by,
                },
            },
        )
    })
    .map_err(command_refusal)?;
    power::remove_active(world, unit);
    income::on_remove(world, unit);
    // The old owner gave the orders: stop the unit, and end the movement that the old owner
    // still has pending for it.
    crate::orders::clear_replaced_movement(world, SlotId(info.owner), info.entity, unit);
    crate::orders::writer::set_unit_orders(world, info.entity, crate::UnitOrders::default());
    world.entity_mut(info.entity).remove::<MoveTarget>();
    if let Some(mut gather) = world.get_resource_mut::<crate::economy::EconomyOrders>()
        && let Some(order) = gather.0.get_mut(&unit)
    {
        order.node = None;
        order.deposit = None;
        order.receiver = None;
        order.stage = crate::economy::gather::GatherStage::Idle;
        order.carry = crate::economy::gather::RateCarry::default();
    }
    world.get_mut::<Owner>(info.entity).expect("owner exists").0 = SlotId(slot);
    // API 0.2.31: stats follow the owner (health and carry capacity move to the table of the new owner).
    crate::economy::stats::retune_owner_change(world, unit, info.owner, slot);
    // The wire carries the new owner (protocol 14); the sim keeps no other copy of it.
    world
        .resource_mut::<crate::economy::events::OwnerChangesThisTick>()
        .0
        .push((unit, slot));
    crate::economy::convert::forget_channel(world, unit);
    fail_attacks_on(world, unit, slot);
    if let Some((grant, clock)) = activation {
        power::commit_activate(world, unit, grant);
        income::on_activate(world, unit, clock);
    }
    Ok(true)
}

/// A unit that changed its owner to `slot` may be the target of an Attack order or of an acquired
/// target of a unit whose weapon can no longer hit it (the target is now an ally). Those orders
/// end with the reason `TargetInvalid`, as when a target is gone.
fn fail_attacks_on(world: &mut World, target: u32, slot: u8) {
    let tick = world.resource::<Tick>().0;
    let mut attackers = Vec::new();
    for entity in world.iter_entities() {
        let (Some(id), Some(owner), Some(orders)) = (
            entity.get::<crate::UnitId>(),
            entity.get::<Owner>(),
            entity.get::<crate::UnitOrders>(),
        ) else {
            continue;
        };
        let attacks = orders.current.as_ref().is_some_and(|order| {
            order.behaviour == turts_mod_api::Behaviour::Attack
                && order.target == crate::OrderTargetSim::Unit(target)
        });
        let acquired = orders.acquired.is_some_and(|state| state.target == target);
        if (attacks || acquired) && id.0 != target {
            attackers.push((id.0, entity.id(), owner.0, attacks, acquired));
        }
    }
    for (unit, entity, owner, attacks, acquired) in attackers {
        let Some(relation) = world
            .get::<crate::UnitType>(entity)
            .and_then(|kind| world.resource::<crate::UnitTypes>().get(kind.0))
            .and_then(|entry| ContentId::parse(&entry.content_id).ok())
            .and_then(|id| world.resource::<InstalledCatalog>().0.units.get(&id))
            .and_then(|definition| definition.weapon.as_ref())
            .map(|weapon| weapon.targets.slots)
        else {
            continue;
        };
        if crate::rules_adapter::holds_own_team(relation, owner.0, slot) {
            continue;
        }
        crate::orders::clear_replaced_movement(world, owner, entity, unit);
        crate::orders::writer::edit_unit_orders(world, entity, |orders| {
            if attacks && let Some(order) = orders.current.take() {
                orders.last_failure = Some(crate::orders::OrderFailure {
                    order: order.order,
                    reason: RejectReason::TargetInvalid,
                    tick,
                });
            }
            if acquired {
                orders.acquired = None;
            }
        });
        world.entity_mut(entity).remove::<MoveTarget>();
    }
}

/// A weapon with `convert` finished its channel: `unit` changes its owner to `slot`. One captured
/// operation of the audit.
pub(crate) fn convert_unit(
    world: &mut World,
    unit: u32,
    slot: u8,
    by: u32,
) -> Result<bool, GameOpRefusal> {
    crate::economy::transaction::capture_operation(world, |world| {
        change_owner_core(world, unit, slot, OwnerChangeCause::Conversion { by })
    })
}

// order and order_units. The command goes through the same validation as a player command
// (`apply_command`), with the slot of the owner, so the fog of the owner applies. The origin
// is Script in the audit, and the result stays in `GameOpResult::orders`.
fn apply_order(
    world: &mut World,
    index: u32,
    slot: u8,
    order: &OrderCommand,
    orders: &mut Vec<CommandResult>,
) -> Applied {
    valid_slot(world, slot)?;
    let result = run_order(world, index, slot, order);
    let outcome = match &result.outcome {
        Ok(_) => Ok(counted(result.units.accepted.len().max(1))),
        Err(reason) => Err(GameOpRefusal::Command(*reason)),
    };
    orders.push(result);
    outcome
}

fn apply_order_units(
    world: &mut World,
    index: u32,
    filter: &UnitFilter,
    order: &OrderCommand,
    orders: &mut Vec<CommandResult>,
) -> Applied {
    let units = matching_units(world, filter)?;
    let mut by_owner: std::collections::BTreeMap<u8, Vec<u32>> = Default::default();
    for (unit, owner) in units {
        by_owner.entry(owner).or_default().push(unit);
    }
    let mut accepted = 0;
    let mut first_refusal = None;
    for (slot, units) in by_owner {
        let mut command = order.clone();
        command.units = units;
        let result = run_order(world, index, slot, &command);
        match &result.outcome {
            Ok(_) => accepted += result.units.accepted.len().max(1),
            Err(reason) => {
                first_refusal.get_or_insert(*reason);
            }
        }
        orders.push(result);
    }
    match first_refusal {
        Some(reason) if accepted == 0 => Err(GameOpRefusal::Command(reason)),
        _ => Ok(counted(accepted)),
    }
}

fn run_order(world: &mut World, index: u32, slot: u8, order: &OrderCommand) -> CommandResult {
    let command = Command {
        slot: SlotId(slot),
        seq: index,
        kind: CommandKind::Order(Box::new(order.clone())),
    };
    transaction::with_command_origin(world, CommandOrigin::Script, |world| {
        apply_command(world, &command)
    })
}

fn message(world: &mut World, slots: &[u8], text: &str, seconds: u32) -> Result<(), GameOpRefusal> {
    if text.is_empty() {
        return Err(GameOpRefusal::EmptyText);
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(GameOpRefusal::TextTooLong);
    }
    if seconds == 0 || seconds > MAX_MESSAGE_SECONDS {
        return Err(GameOpRefusal::AmountOutOfRange);
    }
    let slots = valid_slot_list(world, slots)?;
    let hz = u64::from(world.resource::<crate::SimClock>().tick_hz);
    let now = world.resource::<Tick>().0;
    let expires = u64::from(now) + u64::from(seconds) * hz;
    let mut notices = world.resource_mut::<Notices>();
    for slot in slots {
        notices.push_message(slot, text, expires, now);
    }
    Ok(())
}

fn set_objective(
    world: &mut World,
    slots: &[u8],
    id: &str,
    text: &str,
    state: ObjectiveState,
) -> Result<(), GameOpRefusal> {
    if id.is_empty() || id.chars().count() > MAX_ID_CHARS {
        return Err(GameOpRefusal::BadId);
    }
    if text.is_empty() {
        return Err(GameOpRefusal::EmptyText);
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(GameOpRefusal::TextTooLong);
    }
    let slots = valid_slot_list(world, slots)?;
    let now = world.resource::<Tick>().0;
    let mut notices = world.resource_mut::<Notices>();
    // All slots or none: check the limit of each slot before the first write.
    if slots
        .iter()
        .any(|slot| notices.objective_would_overflow(*slot, id))
    {
        return Err(GameOpRefusal::TooManyObjectives);
    }
    for slot in slots {
        notices.set_objective(slot, id, text, state, now)?;
    }
    Ok(())
}

/// The slots of a notice: not empty, each one configured, no repeat.
fn valid_slot_list(world: &World, slots: &[u8]) -> Result<Vec<u8>, GameOpRefusal> {
    if slots.is_empty() {
        return Err(GameOpRefusal::BadSlot);
    }
    for slot in slots {
        valid_slot(world, *slot)?;
    }
    let mut list = slots.to_vec();
    list.sort_unstable();
    list.dedup();
    Ok(list)
}

/// The script stopped for good (three faults, design section 8). Every claimed slot gets the
/// message `SCRIPT_FAULT_MESSAGE`. When the victory rule is `Scripted` with no built-in defeat,
/// every undecided participant gets a Draw with the reason `ScriptFault`, and the match ends
/// (design 14.11). A match never continues with no way to end. It returns the number of slots
/// that got an outcome. A host calls it at once, or queues `GameOp::ScriptFault`.
pub fn script_fault(world: &mut World) -> u32 {
    let hz = u64::from(world.resource::<crate::SimClock>().tick_hz);
    let now = world.resource::<Tick>().0;
    let expires = u64::from(now) + 10 * hz;
    let participants = crate::outcome::participants(world);
    {
        let mut notices = world.resource_mut::<Notices>();
        for slot in &participants {
            notices.push_message(*slot, SCRIPT_FAULT_MESSAGE, expires, now);
        }
    }
    crate::outcome::fault_draw(world)
}
