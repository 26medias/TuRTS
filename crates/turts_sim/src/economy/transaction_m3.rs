//! M3 transactional resource overlays, extraction, and removal.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::{entity::Entity, world::World};
use turts_mod_api::ContentId;

use crate::{
    Owner, RejectReason, UnitId,
    economy::{
        EconomyOrders, NodeRecord, SurfaceNodes,
        combat::{Healths, Weapons},
        conveyor::{BeltLine, Conveyors, ItemTable},
        events::{
            CostLine, DestroyedLine, DestroyedLocation, EconomyEventKind, NextEventOrdinal,
            PendingEconomyEvents, RemoveCause, RemovedThisTick, SpawnedThisTick,
        },
        extractor::{ExtractorState, Extractors},
        inserter::Inserters,
        ledger::{Account, EconomyLedger, Endpoint, ReservationClaim, ReservationLine},
        research::{Disabled, ResearchState},
    },
};

use super::{RemoveWrite, Transaction, WriteSet};

impl Transaction<'_> {
    pub(crate) fn mark_m3(&mut self) {
        self.writes.strict_m3 = true;
    }

    pub(crate) fn node(&self, id: crate::ids::NodeId) -> Result<NodeRecord, RejectReason> {
        if let Some(staged) = self.writes.nodes.get(&id) {
            return staged.clone().ok_or(RejectReason::UnknownNode);
        }
        self.world
            .get_resource::<SurfaceNodes>()
            .and_then(|nodes| nodes.0.iter().find(|node| node.id == id))
            .cloned()
            .ok_or(RejectReason::UnknownNode)
    }

    fn stage_node(&mut self, node: NodeRecord) {
        self.writes.nodes.insert(node.id, Some(node));
    }

    pub(super) fn preflight(&self) -> Result<(), RejectReason> {
        self.preflight_operating()?;
        for (endpoint, resource) in self.writes.accounts.keys() {
            let missing_main_inventory = match endpoint {
                Endpoint::Inventory(unit) => !self
                    .world
                    .get_resource::<EconomyLedger>()
                    .is_some_and(|ledger| ledger.inventories.contains_key(unit)),
                Endpoint::Slot(_) | Endpoint::Output(_) => false,
            };
            if missing_main_inventory && !self.writes.strict_m3 {
                continue;
            }
            if missing_main_inventory {
                return Err(RejectReason::IntegrityViolation);
            }
            self.validate_endpoint(*endpoint, resource)?;
        }

        let inventory_endpoints = self
            .writes
            .accounts
            .keys()
            .filter_map(|(endpoint, _)| match endpoint {
                Endpoint::Inventory(unit)
                    if self
                        .world
                        .get_resource::<EconomyLedger>()
                        .is_some_and(|ledger| ledger.inventories.contains_key(unit)) =>
                {
                    Some(*endpoint)
                }
                Endpoint::Output(_) => Some(*endpoint),
                Endpoint::Inventory(_) | Endpoint::Slot(_) => None,
            })
            .collect::<BTreeSet<_>>();
        for endpoint in inventory_endpoints {
            let inventory = self.inventory(endpoint)?;
            if self.inventory_used(endpoint)? > u128::from(inventory.capacity) {
                return Err(RejectReason::RefundDestinationFull);
            }
        }

        if !self.writes.nodes.is_empty() {
            let nodes = self
                .world
                .get_resource::<SurfaceNodes>()
                .ok_or(RejectReason::IntegrityViolation)?;
            if self
                .writes
                .nodes
                .keys()
                .any(|id| !nodes.0.iter().any(|node| node.id == *id))
            {
                return Err(RejectReason::IntegrityViolation);
            }
        }
        if (!self.writes.conveyor_lines.is_empty() || !self.writes.piece_line.is_empty())
            && !self.world.contains_resource::<Conveyors>()
        {
            return Err(RejectReason::IntegrityViolation);
        }
        if !self.writes.inserters.is_empty() && !self.world.contains_resource::<Inserters>() {
            return Err(RejectReason::IntegrityViolation);
        }
        if !self.writes.extractors.is_empty() && !self.world.contains_resource::<Extractors>() {
            return Err(RejectReason::IntegrityViolation);
        }
        if !self.writes.weapons.is_empty() && !self.world.contains_resource::<Weapons>() {
            return Err(RejectReason::IntegrityViolation);
        }
        if !self.writes.healths.is_empty() && !self.world.contains_resource::<Healths>() {
            return Err(RejectReason::IntegrityViolation);
        }
        if !self.writes.orders.is_empty() && !self.world.contains_resource::<EconomyOrders>() {
            return Err(RejectReason::IntegrityViolation);
        }
        if !self.writes.research.is_empty() && !self.world.contains_resource::<ResearchState>() {
            return Err(RejectReason::IntegrityViolation);
        }
        if !self.writes.disabled.is_empty() && !self.world.contains_resource::<Disabled>() {
            return Err(RejectReason::IntegrityViolation);
        }
        if !self.writes.removed.is_empty() {
            if !self.world.contains_resource::<RemovedThisTick>() {
                return Err(RejectReason::IntegrityViolation);
            }
            let mut seen = BTreeSet::new();
            for removal in &self.writes.removed {
                if !seen.insert(removal.unit)
                    || self.world.get::<UnitId>(removal.entity) != Some(&UnitId(removal.unit))
                    || self
                        .writes
                        .spawned
                        .iter()
                        .any(|spawn| spawn.id == removal.unit)
                    || self
                        .world
                        .get_resource::<SpawnedThisTick>()
                        .is_some_and(|spawned| {
                            spawned.0.iter().any(|state| state.unit_id == removal.unit)
                        })
                {
                    return Err(RejectReason::IntegrityViolation);
                }
                if self
                    .queues()
                    .0
                    .get(&removal.unit)
                    .is_some_and(|queue| !queue.is_empty())
                {
                    return Err(RejectReason::NotRemovable);
                }
            }
        }
        if !self.writes.events.is_empty()
            && (!self.world.contains_resource::<PendingEconomyEvents>()
                || !self.world.contains_resource::<NextEventOrdinal>())
        {
            return Err(RejectReason::IntegrityViolation);
        }
        Ok(())
    }
}

pub(super) fn apply_overlays(world: &mut World, writes: &mut WriteSet) {
    if !writes.nodes.is_empty() {
        let mut nodes = world.resource_mut::<SurfaceNodes>();
        for (id, node) in std::mem::take(&mut writes.nodes) {
            if let Some(node) = node {
                let index = nodes
                    .0
                    .iter()
                    .position(|current| current.id == id)
                    .expect("node was preflighted before commit");
                nodes.0[index] = node;
            } else {
                nodes.0.retain(|current| current.id != id);
            }
        }
    }
    if !writes.conveyor_lines.is_empty() || !writes.piece_line.is_empty() {
        let mut conveyors = world.resource_mut::<Conveyors>();
        for (id, line) in std::mem::take(&mut writes.conveyor_lines) {
            if let Some(line) = line {
                conveyors.lines.insert(id, line);
            } else {
                conveyors.lines.remove(&id);
            }
        }
        for (piece, line) in std::mem::take(&mut writes.piece_line) {
            if let Some(line) = line {
                conveyors.piece_line.insert(piece, line);
            } else {
                conveyors.piece_line.remove(&piece);
            }
        }
    }
    if !writes.inserters.is_empty() {
        let mut inserters = world.resource_mut::<Inserters>();
        apply_key_overlay(&mut inserters.0, std::mem::take(&mut writes.inserters));
    }
    if !writes.extractors.is_empty() {
        let mut extractors = world.resource_mut::<Extractors>();
        apply_key_overlay(&mut extractors.0, std::mem::take(&mut writes.extractors));
    }
    // A table is written only when the overlay changes a row. Most weapon operations of a tick stage the state that
    // the weapon already has (it waits for a target); a write of an equal value still moves the change tick of the
    // resource, and the audit builds a new state of the world whenever a tick moved (`WorldMark`).
    if !writes.weapons.is_empty() {
        let overlay = std::mem::take(&mut writes.weapons);
        let mut weapons = world.resource_mut::<Weapons>();
        if overlay_changes(&weapons.0, &overlay) {
            apply_key_overlay(&mut weapons.0, overlay);
        }
    }
    if !writes.healths.is_empty() {
        let overlay = std::mem::take(&mut writes.healths);
        let mut healths = world.resource_mut::<Healths>();
        if overlay_changes(&healths.0, &overlay) {
            apply_key_overlay(&mut healths.0, overlay);
        }
    }
    if !writes.statuses.is_empty() {
        let now = world.resource::<crate::world::Tick>().0;
        let mut effects = world.resource_mut::<crate::economy::status::StatusEffects>();
        effects.units.extend(std::mem::take(&mut writes.statuses));
        effects.last_applied = now;
        // A set whose effects all ended is dropped, so the table stays as small as the fight.
        effects.units.retain(|_, set| !set.finished(now));
    }
    if !writes.orders.is_empty() {
        let mut orders = world.resource_mut::<EconomyOrders>();
        apply_key_overlay(&mut orders.0, std::mem::take(&mut writes.orders));
    }
    if !writes.research.is_empty() {
        // API 0.2.31: the slots whose finished technologies change get a new stat table.
        let mut touched = std::collections::BTreeSet::new();
        for ((slot, technology), completed) in std::mem::take(&mut writes.research) {
            touched.insert(slot);
            let has_armour = world
                .get_resource::<crate::bootstrap::InstalledCatalog>()
                .and_then(|catalog| catalog.0.technologies.get(&technology))
                .is_some_and(|definition| {
                    definition.effects.iter().any(|effect| {
                        matches!(effect, turts_mod_api::ResolvedEffect::ArmourModifier { .. })
                    })
                });
            let mut research = world.resource_mut::<ResearchState>();
            if completed.is_some() {
                if research.completed.insert((slot, technology.clone())) && has_armour {
                    research.armour_order.push((slot, technology));
                }
            } else {
                research.completed.remove(&(slot, technology.clone()));
                research
                    .armour_order
                    .retain(|entry| entry != &(slot, technology.clone()));
            }
        }
        crate::economy::stats::rebuild(world, &touched);
    }
    if !writes.disabled.is_empty() {
        let mut disabled = world.resource_mut::<Disabled>();
        for (unit, value) in std::mem::take(&mut writes.disabled) {
            if value.is_some() {
                disabled.0.insert(unit);
            } else {
                disabled.0.remove(&unit);
            }
        }
    }
}

/// Does the overlay change a row of the table? (A value that is there and equal changes nothing.)
fn overlay_changes<K: Ord, V: PartialEq>(
    table: &BTreeMap<K, V>,
    overlay: &BTreeMap<K, Option<V>>,
) -> bool {
    overlay
        .iter()
        .any(|(key, value)| table.get(key) != value.as_ref())
}

fn apply_key_overlay<K: Ord, V>(table: &mut BTreeMap<K, V>, overlay: BTreeMap<K, Option<V>>) {
    for (key, value) in overlay {
        if let Some(value) = value {
            table.insert(key, value);
        } else {
            table.remove(&key);
        }
    }
}

#[allow(dead_code)] // used from Task 7
pub(crate) fn split_line(
    line: &BeltLine,
    piece_index: usize,
) -> (Option<BeltLine>, Option<BeltLine>) {
    assert!(
        piece_index < line.pieces.len(),
        "piece index must refer to a belt piece"
    );
    let slots_per_piece = usize::from(line.slots_per_piece);
    assert_eq!(line.slots.len(), line.pieces.len() * slots_per_piece);
    let before_slots = piece_index * slots_per_piece;
    let after_slots = (piece_index + 1) * slots_per_piece;
    let left = (piece_index > 0).then(|| BeltLine {
        pieces: line.pieces[..piece_index].to_vec(),
        slots: line.slots[..before_slots].to_vec(),
        ..line.clone()
    });
    let right = (piece_index + 1 < line.pieces.len()).then(|| BeltLine {
        pieces: line.pieces[piece_index + 1..].to_vec(),
        slots: line.slots[after_slots..].to_vec(),
        ..line.clone()
    });
    (left, right)
}

#[allow(dead_code)] // used from Task 6
pub(crate) fn extract_from_node(
    tx: &mut Transaction<'_>,
    node_id: crate::ids::NodeId,
    to: Endpoint,
    item: ContentId,
    amount: u64,
) -> Result<(), RejectReason> {
    if amount == 0 {
        return Err(RejectReason::InvalidAmount);
    }
    let mut node = tx.node(node_id)?;
    let catalog_item = tx
        .catalog()?
        .0
        .nodes
        .get(&node.content_id)
        .map(|definition| &definition.item)
        .ok_or(RejectReason::IntegrityViolation)?;
    if catalog_item != &item {
        return Err(RejectReason::IncompatibleItem);
    }
    if node.remaining < amount {
        return Err(RejectReason::NodeDepleted);
    }
    let unit = match to {
        Endpoint::Inventory(unit) | Endpoint::Output(unit) => unit,
        Endpoint::Slot(_) => return Err(RejectReason::IncompatibleItem),
    };
    tx.validate_endpoint(to, &item)?;
    let destination = tx.inventory(to)?;
    let used = tx.inventory_used(to)?;
    if used
        .checked_add(u128::from(amount))
        .ok_or(RejectReason::ArithmeticOverflow)?
        > u128::from(destination.capacity)
    {
        return Err(RejectReason::RefundDestinationFull);
    }
    let current = tx.account(to, &item);
    let on_hand = current
        .on_hand
        .checked_add(amount)
        .ok_or(RejectReason::RefundDestinationOverflow)?;
    let entity = find_unit_entity(tx.world, unit).ok_or(RejectReason::UnknownUnit)?;
    let owner = tx
        .world
        .get::<Owner>(entity)
        .map(|owner| owner.0.0)
        .ok_or(RejectReason::IntegrityViolation)?;

    tx.mark_m3();
    node.remaining = node
        .remaining
        .checked_sub(amount)
        .ok_or(RejectReason::NodeDepleted)?;
    tx.stage_node(node);
    tx.stage_account(to, item.clone(), Account { on_hand, ..current });
    tx.stage_event(
        owner,
        EconomyEventKind::Extracted {
            node: node_id.0,
            cargo: unit,
            item,
            amount,
        },
    )?;
    Ok(())
}

#[allow(dead_code)] // used from Task 11
fn append_desired_refunds(
    charged: &[ReservationLine],
    ratio: turts_mod_api::RefundRatio,
    desired: &mut Vec<ReservationLine>,
) -> Result<(), RejectReason> {
    let ratio = turts_rules::Ratio::new(u64::from(ratio.numerator), u64::from(ratio.denominator))
        .ok_or(RejectReason::IntegrityViolation)?;
    for line in charged {
        let amount = turts_rules::charge::refund(line.amount, ratio);
        if amount != 0 {
            desired.push(ReservationLine {
                amount,
                ..line.clone()
            });
        }
    }
    Ok(())
}

fn split_refund_rows(
    out: &mut Vec<CostLine>,
    endpoint: Endpoint,
    resource: &ContentId,
    mut amount: u128,
) {
    while amount != 0 {
        let part = amount.min(u128::from(u64::MAX)) as u64;
        out.push(crate::economy::production::event_cost_line(
            &ReservationLine {
                endpoint,
                resource: resource.clone(),
                amount: part,
            },
        ));
        amount -= u128::from(part);
    }
}

/// Destination capacity can discard mandatory refunds; it cannot preserve the victim.
fn mandatory_refunds(
    tx: &mut Transaction<'_>,
    unit: u32,
    owner: u8,
    mut desired: Vec<ReservationLine>,
) -> Result<(), RejectReason> {
    if desired.is_empty() {
        return Ok(());
    }
    desired.sort_by(|a, b| {
        (a.endpoint, &a.resource, a.amount).cmp(&(b.endpoint, &b.resource, b.amount))
    });
    let mut destinations = BTreeMap::<Endpoint, BTreeMap<ContentId, u128>>::new();
    for line in &desired {
        let sum = destinations
            .entry(line.endpoint)
            .or_default()
            .entry(line.resource.clone())
            .or_default();
        *sum = sum
            .checked_add(u128::from(line.amount))
            .ok_or(RejectReason::ArithmeticOverflow)?;
    }
    let mut credited = Vec::new();
    let mut discarded = Vec::new();
    for (endpoint, amounts) in destinations {
        match endpoint {
            Endpoint::Slot(_) => {
                for (resource, amount) in amounts {
                    let old = tx.account(endpoint, &resource);
                    let paid = if tx.validate_endpoint_legacy(endpoint, &resource).is_ok() {
                        amount.min(u128::from(u64::MAX - old.on_hand)) as u64
                    } else {
                        0
                    };
                    if paid != 0 {
                        tx.stage_account(
                            endpoint,
                            resource.clone(),
                            Account {
                                on_hand: old.on_hand + paid,
                                ..old
                            },
                        );
                    }
                    split_refund_rows(&mut credited, endpoint, &resource, u128::from(paid));
                    split_refund_rows(
                        &mut discarded,
                        endpoint,
                        &resource,
                        amount - u128::from(paid),
                    );
                }
            }
            Endpoint::Inventory(destination) | Endpoint::Output(destination) => {
                let destroyed = destination == unit
                    || tx.writes.removed.iter().any(|row| row.unit == destination)
                    || tx.writes.healths.get(&destination) == Some(&Some(0));
                let batch: Option<Vec<_>> = amounts
                    .iter()
                    .map(|(resource, amount)| {
                        u64::try_from(*amount).ok().map(|amount| ReservationLine {
                            endpoint,
                            resource: resource.clone(),
                            amount,
                        })
                    })
                    .collect();
                let received = !destroyed
                    && batch
                        .as_ref()
                        .is_some_and(|batch| super::refund_charged(tx, batch, 1, 1).is_ok());
                for (resource, amount) in amounts {
                    split_refund_rows(
                        if received {
                            &mut credited
                        } else {
                            &mut discarded
                        },
                        endpoint,
                        &resource,
                        amount,
                    );
                }
            }
        }
    }
    tx.stage_event(
        owner,
        EconomyEventKind::DestructionRefunded {
            unit,
            desired: desired
                .iter()
                .map(crate::economy::production::event_cost_line)
                .collect(),
            credited,
            discarded,
        },
    )
}

pub(crate) fn remove_unit(
    tx: &mut Transaction<'_>,
    unit: u32,
    cause: RemoveCause,
) -> Result<(), RejectReason> {
    if tx.writes.removed.iter().any(|removal| removal.unit == unit)
        || tx
            .world
            .get_resource::<SpawnedThisTick>()
            .is_some_and(|spawned| spawned.0.iter().any(|state| state.unit_id == unit))
    {
        return Err(RejectReason::IntegrityViolation);
    }
    let entity = find_unit_entity(tx.world, unit).ok_or(RejectReason::UnknownUnit)?;
    tx.mark_m3();
    let owner = tx
        .world
        .get::<Owner>(entity)
        .map(|owner| owner.0.0)
        .ok_or(RejectReason::IntegrityViolation)?;
    let mut desired = Vec::new();
    let mut construction = tx.construction();
    if let Some(mut site) = construction.sites.remove(&unit)
        && cause != RemoveCause::CancelledConstruction
    {
        let ratio = tx
            .catalog()?
            .0
            .production
            .get(&site.recipe)
            .map(|recipe| recipe.cancel_refunds.destroyed)
            .unwrap_or(turts_mod_api::RefundRatio::ZERO);
        append_desired_refunds(&site.charged, ratio, &mut desired)?;
        crate::economy::production::flush_funding(tx, owner, unit, site.job.0, &mut site.funding)?;
        tx.stage_site_terminal(unit, &site, crate::receipts::TerminalWorkState::Destroyed);
    }
    construction.held.remove(&unit);
    tx.stage_construction(construction);
    let mut queues = tx.queues();
    if let Some(jobs) = queues.0.get_mut(&unit)
        && !jobs.is_empty()
    {
        for job in jobs.iter_mut() {
            if cause != RemoveCause::CancelledConstruction {
                let catalog = &tx.catalog()?.0;
                let ratio = catalog
                    .production
                    .get(&job.recipe)
                    .map(|recipe| recipe.cancel_refunds.destroyed)
                    .or_else(|| {
                        catalog
                            .technologies
                            .get(&job.recipe)
                            .map(|technology| technology.cancel_refunds.destroyed)
                    })
                    .unwrap_or(turts_mod_api::RefundRatio::ZERO);
                append_desired_refunds(&job.charged, ratio, &mut desired)?;
                crate::economy::production::flush_funding(
                    tx,
                    owner,
                    unit,
                    job.id.0,
                    &mut job.funding,
                )?;
            }
            if let Some(reservation) = &job.reservation {
                super::release_reservation(tx, reservation)?;
            }
            tx.stage_job_terminal(unit, job, crate::receipts::TerminalWorkState::Destroyed);
        }
        jobs.clear();
        tx.stage_queues(queues);
    }
    mandatory_refunds(tx, unit, owner, desired)?;

    let ledger = tx
        .world
        .get_resource::<EconomyLedger>()
        .ok_or(RejectReason::IntegrityViolation)?;
    let has_reservation = ledger
        .reservation_claims
        .iter()
        .filter(|(id, _)| !tx.writes.claims.contains_key(id))
        .map(|(_, claim)| claim)
        .chain(tx.writes.claims.values())
        .any(|claim| match claim {
            ReservationClaim::Active(reservation) => reservation.lines.iter().any(|line| {
                matches!(line.endpoint, Endpoint::Inventory(id) | Endpoint::Output(id) if id == unit)
            }),
            ReservationClaim::Closed => false,
        });
    if has_reservation {
        return Err(RejectReason::IntegrityViolation);
    }
    let mut items = Vec::new();
    append_inventory_contents(
        tx,
        &mut items,
        Endpoint::Inventory(unit),
        DestroyedLocation::Inventory(unit),
    )?;
    append_inventory_contents(
        tx,
        &mut items,
        Endpoint::Output(unit),
        DestroyedLocation::Output(unit),
    )?;

    if let Some((line_key, piece_index)) = tx
        .world
        .get_resource::<Conveyors>()
        .and_then(|conveyors| conveyors.piece_line.get(&unit).copied())
    {
        let line = tx
            .world
            .get_resource::<Conveyors>()
            .and_then(|conveyors| conveyors.lines.get(&line_key))
            .cloned()
            .ok_or(RejectReason::IntegrityViolation)?;
        let index = usize::from(piece_index);
        if line.pieces.get(index) != Some(&unit)
            || usize::from(line.slots_per_piece) == 0
            || line.slots.len() != line.pieces.len() * usize::from(line.slots_per_piece)
        {
            return Err(RejectReason::IntegrityViolation);
        }
        let start = index * usize::from(line.slots_per_piece);
        let end = start + usize::from(line.slots_per_piece);
        let table = tx
            .world
            .get_resource::<ItemTable>()
            .ok_or(RejectReason::IntegrityViolation)?;
        let mut destroyed = BTreeMap::<ContentId, u64>::new();
        for item_ix in &line.slots[start..end] {
            if *item_ix == 0 {
                continue;
            }
            let content = table
                .content(*item_ix)
                .ok_or(RejectReason::IntegrityViolation)?;
            let amount = destroyed.entry(content.clone()).or_default();
            *amount = amount
                .checked_add(1)
                .ok_or(RejectReason::ArithmeticOverflow)?;
        }
        items.extend(destroyed.into_iter().map(|(item, amount)| DestroyedLine {
            location: DestroyedLocation::BeltPiece(unit),
            item,
            amount,
        }));
        let (left, right) = split_line(&line, index);
        for piece in &line.pieces {
            tx.writes.piece_line.insert(*piece, None);
        }
        if let Some(left) = left {
            for (piece_index, piece) in left.pieces.iter().enumerate() {
                tx.writes.piece_line.insert(
                    *piece,
                    Some((
                        line_key,
                        u16::try_from(piece_index).map_err(|_| RejectReason::IntegrityViolation)?,
                    )),
                );
            }
            tx.writes.conveyor_lines.insert(line_key, Some(left));
        } else {
            tx.writes.conveyor_lines.insert(line_key, None);
        }
        if let Some(right) = right {
            let right_key = *right
                .pieces
                .first()
                .ok_or(RejectReason::IntegrityViolation)?;
            for (piece_index, piece) in right.pieces.iter().enumerate() {
                tx.writes.piece_line.insert(
                    *piece,
                    Some((
                        right_key,
                        u16::try_from(piece_index).map_err(|_| RejectReason::IntegrityViolation)?,
                    )),
                );
            }
            tx.writes.conveyor_lines.insert(right_key, Some(right));
        }
    }
    items.sort_by(|a, b| (a.location, &a.item).cmp(&(b.location, &b.item)));

    let inserters = tx
        .world
        .get_resource::<Inserters>()
        .ok_or(RejectReason::IntegrityViolation)?;
    for (id, state) in &inserters.0 {
        if *id == unit {
            tx.writes.inserters.insert(*id, None);
            continue;
        }
        if state.source == Some(unit) || state.destination == Some(unit) {
            let mut updated = state.clone();
            if updated.source == Some(unit) {
                updated.source = None;
            }
            if updated.destination == Some(unit) {
                updated.destination = None;
            }
            tx.writes.inserters.insert(*id, Some(updated));
        }
    }
    tx.writes.extractors.insert(unit, None);
    tx.writes.weapons.insert(unit, None);
    tx.writes.healths.insert(unit, None);
    tx.writes.disabled.insert(unit, None);

    let weapons = tx
        .world
        .get_resource::<Weapons>()
        .ok_or(RejectReason::IntegrityViolation)?;
    let ordered_attackers = tx
        .world
        .iter_entities()
        .filter_map(|entity| {
            let attacker = entity.get::<crate::world::UnitId>()?.0;
            entity
                .get::<crate::orders::UnitOrders>()
                .and_then(|orders| orders.current.as_ref())
                .is_some_and(|order| {
                    order.behaviour == turts_mod_api::Behaviour::Attack
                        && order.target == crate::orders::OrderTargetSim::Unit(unit)
                })
                .then_some(attacker)
        })
        .collect::<BTreeSet<_>>();
    let weapon_ids = weapons
        .0
        .keys()
        .chain(tx.writes.weapons.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    for id in weapon_ids {
        if id == unit {
            continue;
        }
        let state = match tx.writes.weapons.get(&id) {
            Some(staged) => staged.as_ref(),
            None => weapons.0.get(&id),
        };
        if let Some(state) = state
            && (state.last_target == Some(unit) || state.ordered_target_fired == Some(unit))
        {
            // `last_target` goes to the owner as `WeaponRecord.last_target`, so it never names
            // a removed unit, also for an ordered attacker (M3 design, check DANGLING). The
            // order-completion evidence `ordered_target_fired` is sim-internal. It stays for an
            // ordered attacker until `run_unit_attack` reads it on the next tick.
            let retained_for_order = ordered_attackers.contains(&id);
            let mut updated = state.clone();
            if updated.last_target == Some(unit) {
                updated.last_target = None;
            }
            if !retained_for_order && updated.ordered_target_fired == Some(unit) {
                updated.ordered_target_fired = None;
            }
            if updated != *state {
                tx.writes.weapons.insert(id, Some(updated));
            }
        }
    }

    let orders = tx
        .world
        .get_resource::<EconomyOrders>()
        .ok_or(RejectReason::IntegrityViolation)?;
    for (id, order) in &orders.0 {
        if *id == unit {
            tx.writes.orders.insert(*id, None);
        } else if order.receiver == Some(unit) {
            let mut updated = order.clone();
            updated.receiver = None;
            tx.writes.orders.insert(*id, Some(updated));
        }
    }
    tx.mark_m3();
    tx.writes.removed.push(RemoveWrite { unit, entity });
    tx.stage_event(owner, EconomyEventKind::Destroyed { unit, cause, items })?;
    stage_destroyed_fact(tx, entity, unit, owner, cause);
    Ok(())
}

/// Capture, while the unit still exists, what a script event `unit_destroyed` needs: its type
/// and owner, the killer unit, and the owner of the killer (design 14.3).
fn stage_destroyed_fact(
    tx: &mut Transaction<'_>,
    entity: Entity,
    unit: u32,
    owner: u8,
    cause: RemoveCause,
) {
    let unit_type = tx
        .world
        .get::<crate::world::UnitType>(entity)
        .and_then(|kind| {
            tx.world
                .resource::<crate::registry::UnitTypes>()
                .get(kind.0)
        })
        .map(|entry| entry.content_id.clone())
        .unwrap_or_default();
    let killer_unit = match cause {
        RemoveCause::Killed { by } => Some(by),
        _ => None,
    };
    // The killer can have died earlier in this tick: then its fact holds its owner.
    let killer_slot =
        killer_unit.and_then(|by| {
            find_unit_entity(tx.world, by)
                .and_then(|killer| tx.world.get::<Owner>(killer))
                .map(|owner| owner.0.0)
                .or_else(|| {
                    tx.world
                        .get_resource::<crate::gameops::events::PendingGameFacts>()
                        .and_then(|facts| {
                            facts.0.iter().find_map(|fact| match fact {
                                crate::gameops::events::GameFact::Destroyed {
                                    unit, owner, ..
                                } if *unit == by => Some(*owner),
                                _ => None,
                            })
                        })
                })
        });
    tx.stage_fact(crate::gameops::events::GameFact::Destroyed {
        unit,
        unit_type,
        owner,
        cause,
        killer_unit,
        killer_slot,
    });
}

fn append_inventory_contents(
    tx: &Transaction<'_>,
    items: &mut Vec<DestroyedLine>,
    endpoint: Endpoint,
    location: DestroyedLocation,
) -> Result<(), RejectReason> {
    let Some(inventory) =
        tx.world
            .get_resource::<EconomyLedger>()
            .and_then(|ledger| match endpoint {
                Endpoint::Inventory(unit) => ledger.inventories.get(&unit),
                Endpoint::Output(unit) => ledger.output_inventories.get(&unit),
                Endpoint::Slot(_) => None,
            })
    else {
        return Ok(());
    };
    let resources = inventory
        .items
        .keys()
        .cloned()
        .chain(
            tx.writes
                .accounts
                .keys()
                .filter(|(candidate, _)| *candidate == endpoint)
                .map(|(_, resource)| resource.clone()),
        )
        .collect::<BTreeSet<_>>();
    for item in resources {
        let account = tx.account(endpoint, &item);
        if account.reserved != 0 {
            return Err(RejectReason::IntegrityViolation);
        }
        if account.on_hand != 0 {
            items.push(DestroyedLine {
                location,
                item,
                amount: account.on_hand,
            });
        }
    }
    Ok(())
}

fn find_unit_entity(world: &World, unit: u32) -> Option<Entity> {
    crate::unit_index::unit_entity(world, unit)
}

// Transport phases stage only the affected line, never the whole conveyor resource.
impl Transaction<'_> {
    pub(crate) fn conveyor_line(&self, id: u32) -> Result<BeltLine, RejectReason> {
        if let Some(staged) = self.writes.conveyor_lines.get(&id) {
            return staged.clone().ok_or(RejectReason::IntegrityViolation);
        }
        self.world
            .get_resource::<Conveyors>()
            .and_then(|conveyors| conveyors.lines.get(&id))
            .cloned()
            .ok_or(RejectReason::IntegrityViolation)
    }

    /// Stage the writes of a finished belt piece that joins a line (API 0.2.28, G7).
    pub(crate) fn stage_conveyor_join(&mut self, plan: crate::economy::conveyor::JoinPlan) {
        self.mark_m3();
        for (key, line) in plan.lines {
            self.writes.conveyor_lines.insert(key, line);
        }
        for (piece, row) in plan.pieces {
            self.writes.piece_line.insert(piece, row);
        }
    }

    pub(crate) fn stage_conveyor_line(&mut self, id: u32, line: BeltLine) {
        self.mark_m3();
        self.writes.conveyor_lines.insert(id, Some(line));
    }
}

// Immutable item-table lookup keeps compact encoding local to the transaction.
impl Transaction<'_> {
    pub(crate) fn item_content(&self, item: crate::economy::conveyor::ItemIx) -> Option<ContentId> {
        self.world
            .get_resource::<ItemTable>()?
            .content(item)
            .cloned()
    }

    pub(crate) fn item_index(&self, item: &ContentId) -> Option<crate::economy::conveyor::ItemIx> {
        self.world.get_resource::<ItemTable>()?.item_ix(item)
    }
}

// Inserter phases stage only the affected arm, never the whole inserter resource.
impl Transaction<'_> {
    pub(crate) fn inserter_state(
        &self,
        unit: u32,
    ) -> Result<crate::economy::inserter::InserterState, RejectReason> {
        if let Some(staged) = self.writes.inserters.get(&unit) {
            return staged.clone().ok_or(RejectReason::MissingCapability);
        }
        self.world
            .get_resource::<Inserters>()
            .and_then(|inserters| inserters.0.get(&unit))
            .cloned()
            .ok_or(RejectReason::MissingCapability)
    }

    pub(crate) fn stage_inserter(
        &mut self,
        unit: u32,
        state: crate::economy::inserter::InserterState,
    ) {
        self.mark_m3();
        self.writes.inserters.insert(unit, Some(state));
    }

    pub(crate) fn conveyor_piece(&self, piece: u32) -> Result<(u32, usize), RejectReason> {
        if let Some(staged) = self.writes.piece_line.get(&piece) {
            return (*staged)
                .map(|(line, index)| (line, usize::from(index)))
                .ok_or(RejectReason::IntegrityViolation);
        }
        self.world
            .get_resource::<Conveyors>()
            .and_then(|conveyors| conveyors.piece_line.get(&piece))
            .map(|(line, index)| (*line, usize::from(*index)))
            .ok_or(RejectReason::IntegrityViolation)
    }
}

// Extractor phase accessors retain the per-key overlay boundary.
impl Transaction<'_> {
    pub(crate) fn extractor_state(&self, unit: u32) -> Result<ExtractorState, RejectReason> {
        if let Some(staged) = self.writes.extractors.get(&unit) {
            return staged.clone().ok_or(RejectReason::MissingCapability);
        }
        self.world
            .get_resource::<Extractors>()
            .and_then(|states| states.0.get(&unit))
            .cloned()
            .ok_or(RejectReason::MissingCapability)
    }

    pub(crate) fn stage_extractor(&mut self, unit: u32, state: ExtractorState) {
        self.mark_m3();
        self.writes.extractors.insert(unit, Some(state));
    }
}

// Research completion is a per-slot, per-technology overlay entry.
impl Transaction<'_> {
    pub(crate) fn research_complete(&self, slot: u8, technology: &ContentId) -> bool {
        let key = (slot, technology.clone());
        if let Some(staged) = self.writes.research.get(&key) {
            return staged.is_some();
        }
        self.world
            .get_resource::<ResearchState>()
            .is_some_and(|state| state.completed.contains(&key))
    }

    pub(crate) fn stage_research_complete(&mut self, slot: u8, technology: ContentId) {
        self.mark_m3();
        self.writes.research.insert((slot, technology), Some(()));
    }
}

// Combat uses per-subject overlays for cooldown and hit points.
impl Transaction<'_> {
    pub(crate) fn weapon_state(
        &self,
        unit: u32,
    ) -> Result<crate::economy::combat::WeaponState, RejectReason> {
        if let Some(staged) = self.writes.weapons.get(&unit) {
            return staged.clone().ok_or(RejectReason::IntegrityViolation);
        }
        self.world
            .get_resource::<Weapons>()
            .and_then(|states| states.0.get(&unit))
            .cloned()
            .ok_or(RejectReason::IntegrityViolation)
    }

    pub(crate) fn stage_weapon(&mut self, unit: u32, state: crate::economy::combat::WeaponState) {
        self.mark_m3();
        self.writes.weapons.insert(unit, Some(state));
    }

    pub(crate) fn health(&self, unit: u32) -> Result<u64, RejectReason> {
        if let Some(staged) = self.writes.healths.get(&unit) {
            return (*staged).ok_or(RejectReason::IntegrityViolation);
        }
        self.world
            .get_resource::<Healths>()
            .and_then(|states| states.0.get(&unit))
            .copied()
            .ok_or(RejectReason::IntegrityViolation)
    }

    pub(crate) fn stage_health(&mut self, unit: u32, health: u64) {
        self.mark_m3();
        self.writes.healths.insert(unit, Some(health));
    }

    /// API 0.2.26: set the status effects of a unit (a hit applied an effect).
    pub(crate) fn stage_status(&mut self, unit: u32, set: crate::economy::status::StatusSet) {
        self.mark_m3();
        self.writes.statuses.insert(unit, set);
    }
}

// Toggle commands change one unit's disabled membership atomically.
impl Transaction<'_> {
    pub(crate) fn disabled_contains(&self, unit: u32) -> bool {
        if let Some(staged) = self.writes.disabled.get(&unit) {
            return staged.is_some();
        }
        self.world
            .get_resource::<Disabled>()
            .is_some_and(|disabled| disabled.0.contains(&unit))
    }

    pub(crate) fn stage_disabled(&mut self, unit: u32, disabled: bool) {
        self.mark_m3();
        self.writes.disabled.insert(unit, disabled.then_some(()));
    }
}

#[cfg(test)]
mod unit_index_tests {
    use super::find_unit_entity;
    use crate::unit_index::{index_entry_for_test, unit_entity};
    use crate::{UnitId, headless_app};

    #[test]
    fn find_unit_entity_reads_the_unit_index_and_does_not_scan() {
        let mut app = headless_app(20);
        let real = app.world_mut().spawn(UnitId(3)).id();
        assert_eq!(find_unit_entity(app.world(), 3), Some(real));
        assert_eq!(
            find_unit_entity(app.world(), 3),
            unit_entity(app.world(), 3)
        );
        // An entry for an id that no unit has: a scan finds nothing; the index answers.
        let entry = index_entry_for_test(app.world_mut(), 99);
        assert_eq!(
            find_unit_entity(app.world(), 99),
            Some(entry),
            "find_unit_entity scanned the world"
        );
    }
}
